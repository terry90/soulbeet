#!/usr/bin/env python3
"""Endless sonic analysis worker.

Standalone JSON-lines subprocess worker that decodes a 60-second middle crop of
an audio file or HTTP stream via ffmpeg/ffprobe and computes:
  - 1280-dim L2-normalized Discogs-EffNet embedding + pre-normalization norm
  - Discogs-400 style activations and Essentia semantic/moodtheme head scores
  - BPM estimate (pure numpy onset flux + harmonic autocorrelation)
  - Camelot key (pure numpy chromagram + Krumhansl-Schmuckler profiles)
  - Energy in [0.0, 1.0] (RMS loudness mapped from dBFS)

Designed to run in Python isolated mode (`python3 -I /opt/sonic/worker.py`) so
beets' /opt/venv site-packages never collide with /opt/sonic's pinned wheels.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any


def _bootstrap_site_packages() -> None:
    """Add the worker's isolated site-packages when running under `python3 -I`."""
    candidates: list[Path] = []
    for env_var in ("SOULBEET_SONIC_SITE_PACKAGES", "SONIC_SITE_PACKAGES"):
        env_site = os.environ.get(env_var)
        if env_site:
            candidates.append(Path(env_site))
    script_dir = Path(__file__).resolve().parent
    ver = f"python{sys.version_info.major}.{sys.version_info.minor}"
    candidates.append(script_dir / "lib" / ver / "site-packages")
    candidates.append(script_dir / "lib" / "python3.11" / "site-packages")

    for path in candidates:
        if path.is_dir():
            s = str(path)
            if s not in sys.path:
                sys.path.insert(0, s)
            break


_bootstrap_site_packages()

import numpy as np  # noqa: E402

MODEL_NAME = "discogs-effnet-bsdynamic-1"
MODEL_FILENAME = "discogs-effnet-bsdynamic-1.onnx"
EMBEDDING_DIM = 1280
DISCOGS_ACTIVATIONS_DIM = 400

# Essentia UPF classification/regression heads:
# (output_field, onnx_filename, positive_class_idx, is_regression)
# Note: mood_relaxed, mood_sad, and mood_party have reversed class order [non_X, X].
SCALAR_HEAD_SPECS: list[tuple[str, str, int, bool]] = [
    ("p_instrumental", "voice_instrumental-discogs-effnet-1.onnx", 0, False),
    ("p_danceable", "danceability-discogs-effnet-1.onnx", 0, False),
    ("p_acoustic", "mood_acoustic-discogs-effnet-1.onnx", 0, False),
    ("p_aggressive", "mood_aggressive-discogs-effnet-1.onnx", 0, False),
    ("p_relaxed", "mood_relaxed-discogs-effnet-1.onnx", 1, False),
    ("p_happy", "mood_happy-discogs-effnet-1.onnx", 0, False),
    ("p_sad", "mood_sad-discogs-effnet-1.onnx", 1, False),
    ("p_party", "mood_party-discogs-effnet-1.onnx", 1, False),
    ("p_engagement", "engagement_regression-discogs-effnet-1.onnx", 0, True),
    ("p_approachability", "approachability_regression-discogs-effnet-1.onnx", 0, True),
]
MOODTHEME_HEAD_FILE = "mtg_jamendo_moodtheme-discogs-effnet-1.onnx"

DISCOGS_PINNED_INDICES: set[int] = {
    15, 16, 17, 27, 265, 266, 267, 268, 270, 271, 272, 273, 274, 275, 276, 277,
    289, 396, 397, 398, 399,
}
MOODTHEME_PINNED_INDICES: set[int] = {6, 7, 21, 24, 28, 36, 52}

SAMPLE_RATE = 16000
CROP_SECONDS = 60.0
N_FFT = 512
HOP_LENGTH = 256
N_MELS = 96
PATCH_SIZE = 128
PATCH_HOP = 62
INFERENCE_BATCH_SIZE = 32

CHROMA_N_FFT = 4096
CHROMA_HOP_LENGTH = 2048
CHROMA_MIN_HZ = 65.0
CHROMA_MAX_HZ = 4000.0

MIN_BPM = 60.0
MAX_BPM = 190.0
FFMPEG_TIMEOUT_SECONDS = 35
FFPROBE_TIMEOUT_SECONDS = 8
HTTP_DOWNLOAD_TIMEOUT_SECONDS = 15
MAX_HTTP_DOWNLOAD_BYTES = 256 * 1024 * 1024
HTTP_READ_CHUNK_BYTES = 64 * 1024
MIN_AUDIO_SAMPLES = N_FFT

# Krumhansl-Schmuckler tonal key profiles (pitch classes C, C#, D, ..., B).
_KS_MAJOR = np.array(
    [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88],
    dtype=np.float64,
)
_KS_MINOR = np.array(
    [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17],
    dtype=np.float64,
)

# Pitch class index 0..11 (C..B) -> Camelot wheel notation.
_CAMELOT_MAJOR = (
    "8B",   # C major
    "3B",   # Db / C# major
    "10B",  # D major
    "5B",   # Eb major
    "12B",  # E major
    "7B",   # F major
    "2B",   # F# / Gb major
    "9B",   # G major
    "4B",   # Ab major
    "11B",  # A major
    "6B",   # Bb major
    "1B",   # B major
)
_CAMELOT_MINOR = (
    "5A",   # C minor
    "12A",  # C# / Db minor
    "7A",   # D minor
    "2A",   # Eb / D# minor
    "9A",   # E minor
    "4A",   # F minor
    "11A",  # F# minor
    "6A",   # G minor
    "1A",   # G# / Ab minor
    "8A",   # A minor
    "3A",   # Bb minor
    "10A",  # B minor
)

_MEL_FILTERBANK: np.ndarray | None = None
_HANN_WINDOW: np.ndarray | None = None
_CHROMA_HANN_WINDOW: np.ndarray | None = None


def default_model_path() -> Path:
    for env_var in ("SOULBEET_SONIC_MODEL", "SONIC_MODEL_PATH"):
        env_path = os.environ.get(env_var)
        if env_path:
            return Path(env_path)
    return Path(__file__).resolve().parent / "models" / MODEL_FILENAME


def _resolve_ffmpeg_bin() -> str:
    return os.environ.get("SOULBEET_FFMPEG_BIN") or "ffmpeg"


def _resolve_ffprobe_bin() -> str:
    ffmpeg_env = os.environ.get("SOULBEET_FFMPEG_BIN")
    if ffmpeg_env:
        sibling = Path(ffmpeg_env).parent / "ffprobe"
        if sibling.is_file():
            return str(sibling)
    return "ffprobe"


def _hz_to_mel_slaney(hz: float) -> float:
    """Slaney mel scale matching Essentia's hz2melSlaney."""
    min_log_hz = 1000.0
    lin_slope = 3.0 / 200.0
    if hz < min_log_hz:
        return hz * lin_slope
    min_log_mel = min_log_hz * lin_slope
    log_step = math.log(6.4) / 27.0
    return min_log_mel + math.log(hz / min_log_hz) / log_step


def _mel_to_hz_slaney(mel: float) -> float:
    """Inverse Slaney mel scale matching Essentia's mel2hzSlaney."""
    min_log_hz = 1000.0
    lin_slope = 3.0 / 200.0
    min_log_mel = min_log_hz * lin_slope
    if mel < min_log_mel:
        return mel / lin_slope
    log_step = math.log(6.4) / 27.0
    return min_log_hz * math.exp((mel - min_log_mel) * log_step)


def build_slaney_mel_filterbank(
    sample_rate: int = SAMPLE_RATE,
    n_fft: int = N_FFT,
    n_mels: int = N_MELS,
) -> np.ndarray:
    """Build Essentia-compatible Slaney mel filterbank with unit_tri normalization.

    Matches Essentia's TensorflowInputMusiCNN -> MelBands(warpingFormula='slaneyMel',
    weighting='linear', normalize='unit_tri', type='power').
    Returns shape (n_fft // 2 + 1, n_mels) float64.
    """
    n_bins = n_fft // 2 + 1
    nyquist = sample_rate / 2.0
    freq_scale = nyquist / (n_bins - 1)

    low_mel = _hz_to_mel_slaney(0.0)
    high_mel = _hz_to_mel_slaney(nyquist)
    mel_points = np.linspace(low_mel, high_mel, n_mels + 2, dtype=np.float64)
    band_freqs = np.array([_mel_to_hz_slaney(float(m)) for m in mel_points], dtype=np.float64)

    fb = np.zeros((n_bins, n_mels), dtype=np.float64)
    for i in range(n_mels):
        f_left = band_freqs[i]
        f_center = band_freqs[i + 1]
        f_right = band_freqs[i + 2]
        fstep1 = f_center - f_left
        fstep2 = f_right - f_center

        j_begin = max(0, int(math.ceil(f_left / freq_scale)))
        j_end = min(n_bins - 1, int(math.floor(f_right / freq_scale)))

        for j in range(j_begin, j_end + 1):
            bin_freq = j * freq_scale
            if bin_freq < f_center:
                w = (bin_freq - f_left) / fstep1
            else:
                w = (f_right - bin_freq) / fstep2
            if w > 0.0:
                fb[j, i] = w

        # Essentia TriangularBands normalize='unit_tri': divide by theoretical triangle area.
        area = (fstep1 + fstep2) / 2.0
        if area > 0.0:
            fb[:, i] /= area

    return fb


def _get_mel_filterbank() -> np.ndarray:
    global _MEL_FILTERBANK
    if _MEL_FILTERBANK is None:
        _MEL_FILTERBANK = build_slaney_mel_filterbank()
    return _MEL_FILTERBANK


def _get_hann_window() -> np.ndarray:
    global _HANN_WINDOW
    if _HANN_WINDOW is None:
        # Essentia Windowing(type='hann', symmetric=True, normalized=False).
        n = np.arange(N_FFT, dtype=np.float64)
        _HANN_WINDOW = 0.5 - 0.5 * np.cos(2.0 * np.pi * n / (N_FFT - 1))
    return _HANN_WINDOW


def _get_chroma_hann_window() -> np.ndarray:
    global _CHROMA_HANN_WINDOW
    if _CHROMA_HANN_WINDOW is None:
        n = np.arange(CHROMA_N_FFT, dtype=np.float64)
        _CHROMA_HANN_WINDOW = 0.5 - 0.5 * np.cos(2.0 * np.pi * n / (CHROMA_N_FFT - 1))
    return _CHROMA_HANN_WINDOW


def compute_log_mel_spectrogram(audio: np.ndarray) -> np.ndarray:
    """Compute Essentia MusiCNN/Discogs-EffNet log-mel spectrogram.

    Args:
        audio: 1-D float32/float64 mono waveform sampled at 16 kHz.

    Returns:
        Array of shape (n_frames, 96) with dtype float32.
    """
    samples = np.asarray(audio, dtype=np.float64).ravel()
    if samples.size < MIN_AUDIO_SAMPLES:
        raise ValueError(f"audio too short ({samples.size} samples)")
    if not np.all(np.isfinite(samples)):
        raise ValueError("audio contains non-finite samples")

    # Essentia FrameCutter default (startFromZero=False): zero-center first frame
    # by left-padding frame_size // 2 samples, and zero-pad the end so the last
    # partial hop still forms a full 512-sample frame.
    left_pad = N_FFT // 2
    hops = (samples.size - left_pad) / float(HOP_LENGTH)
    n_frames = max(1, 1 + int(math.ceil(hops)))
    total_len = (n_frames - 1) * HOP_LENGTH + N_FFT
    right_pad = max(0, total_len - (left_pad + samples.size))
    padded = np.pad(samples, (left_pad, right_pad), mode="constant")

    frames = np.lib.stride_tricks.sliding_window_view(padded, N_FFT)[::HOP_LENGTH]
    frames = frames[:n_frames]

    windowed = frames * _get_hann_window()
    spec = np.fft.rfft(windowed, n=N_FFT, axis=-1)
    power = spec.real * spec.real + spec.imag * spec.imag

    mel = power @ _get_mel_filterbank()
    # Essentia TensorflowInputMusiCNN: log10(10000 * mel + 1).
    log_mel = np.log10(10000.0 * np.maximum(mel, 0.0) + 1.0)
    return log_mel.astype(np.float32, copy=False)


def frame_mel_patches(
    log_mel: np.ndarray,
    patch_size: int = PATCH_SIZE,
    patch_hop: int = PATCH_HOP,
) -> np.ndarray:
    """Slice a (n_frames, 96) log-mel spectrogram into (n_patches, 128, 96) patches."""
    if log_mel.ndim != 2 or log_mel.shape[1] != N_MELS:
        raise ValueError(f"unexpected mel shape: {log_mel.shape}")

    n_frames = log_mel.shape[0]
    if n_frames == 0:
        raise ValueError("empty mel spectrogram")

    if n_frames < patch_size:
        repeats = int(math.ceil(patch_size / float(n_frames)))
        tiled = np.tile(log_mel, (repeats, 1))[:patch_size]
        return np.ascontiguousarray(tiled[np.newaxis, :, :], dtype=np.float32)

    starts = list(range(0, n_frames - patch_size + 1, patch_hop))
    last_start = n_frames - patch_size
    if starts[-1] != last_start and (last_start - starts[-1]) >= patch_hop // 2:
        starts.append(last_start)

    patches = np.stack([log_mel[s : s + patch_size] for s in starts], axis=0)
    return np.ascontiguousarray(patches, dtype=np.float32)


_BPM_OVERSAMPLE = 4
_BPM_PRIOR_CENTER = 108.0
_BPM_PRIOR_SIGMA = 1.2


def _tempo_prior(bpm: float | np.ndarray) -> Any:
    """Broad log-normal tempo prior centered at 108 BPM (sigma = 1.2 octaves)."""
    return np.exp(-0.5 * (np.log2(bpm / _BPM_PRIOR_CENTER) / _BPM_PRIOR_SIGMA) ** 2)


def _prepare_onset_envelope(flux: np.ndarray) -> np.ndarray:
    """Subtract local moving mean (~0.256s), half-wave rectify, and 3-tap smooth."""
    win = 16
    if flux.size > win:
        kernel = np.ones(win, dtype=np.float64) / float(win)
        local_mean = np.convolve(flux, kernel, mode="same")
        env = np.maximum(0.0, flux - local_mean)
    else:
        env = flux.copy()
    smooth = np.array([0.25, 0.5, 0.25], dtype=np.float64)
    return np.convolve(env, smooth, mode="same")


def _oversampled_unbiased_ac(
    env: np.ndarray,
    max_valid_frames: int,
) -> tuple[np.ndarray, np.ndarray] | None:
    """Compute 4x sinc-oversampled unbiased FFT autocorrelation of an onset envelope."""
    n = env.size
    centered = env - float(np.mean(env))
    energy = float(np.dot(centered, centered))
    if not math.isfinite(energy) or energy <= 1e-12:
        return None

    fft_len = 1 << (2 * n - 1).bit_length()
    spec = np.fft.rfft(centered, n=fft_len)
    power = spec.real * spec.real + spec.imag * spec.imag
    # Halve the Nyquist bin before zero-padding to preserve exact Hermitian symmetry.
    power[-1] *= 0.5

    os_fft_len = _BPM_OVERSAMPLE * fft_len
    os_power = np.zeros(os_fft_len // 2 + 1, dtype=np.float64)
    os_power[: power.size] = power

    max_lag_idx = min(_BPM_OVERSAMPLE * (n - 1), _BPM_OVERSAMPLE * (max_valid_frames + 3))
    raw = np.fft.irfft(os_power, n=os_fft_len)[: max_lag_idx + 1]
    if not math.isfinite(float(raw[0])) or raw[0] <= 0.0:
        return None

    lags_frames = np.arange(raw.size, dtype=np.float64) / float(_BPM_OVERSAMPLE)
    denom = float(n) - lags_frames
    ac = (raw / denom) / (raw[0] / float(n))
    if not np.all(np.isfinite(ac)):
        return None
    return ac, lags_frames


def _interp_ac(ac: np.ndarray, lag_frames: float, max_valid_frames: int) -> float:
    """Evaluate 4x oversampled autocorrelation at a fractional frame lag."""
    if lag_frames <= 0.0 or lag_frames > float(max_valid_frames):
        return 0.0
    pos = lag_frames * float(_BPM_OVERSAMPLE)
    idx = int(math.floor(pos))
    if idx < 0 or idx >= ac.size - 1:
        if idx == ac.size - 1:
            return float(ac[-1])
        return 0.0
    frac = pos - float(idx)
    return float(ac[idx] * (1.0 - frac) + ac[idx + 1] * frac)


def _refine_ac_lag(
    ac: np.ndarray,
    approx_lag: float,
    min_lag: float,
    max_lag: float,
    radius_frames: float = 1.5,
) -> float:
    """Refine a candidate lag via local peak search and strictly concave parabolic fit."""
    os_f = float(_BPM_OVERSAMPLE)
    lo_frame = max(min_lag, approx_lag - radius_frames)
    hi_frame = min(max_lag, approx_lag + radius_frames)
    lo = max(1, int(math.floor(lo_frame * os_f)))
    hi = min(ac.size - 2, int(math.ceil(hi_frame * os_f)))
    if lo > hi:
        return approx_lag

    peak_idx = lo + int(np.argmax(ac[lo : hi + 1]))
    refined_idx = float(peak_idx)
    if 1 <= peak_idx < ac.size - 1:
        y0 = float(ac[peak_idx - 1])
        y1 = float(ac[peak_idx])
        y2 = float(ac[peak_idx + 1])
        denom = y0 - 2.0 * y1 + y2
        if denom < -1e-12:
            delta = 0.5 * (y0 - y2) / denom
            if abs(delta) <= 1.0:
                refined_idx += delta

    refined_lag = refined_idx / os_f
    if min_lag <= refined_lag <= max_lag:
        return refined_lag
    return approx_lag


def _weighted_median(values: np.ndarray, weights: np.ndarray) -> float:
    """Compute the weighted median of 1-D values with positive weights."""
    order = np.argsort(values)
    v_sorted = values[order]
    w_sorted = weights[order]
    cum_w = np.cumsum(w_sorted)
    half_w = 0.5 * float(cum_w[-1])
    idx = int(np.searchsorted(cum_w, half_w))
    return float(v_sorted[min(idx, v_sorted.size - 1)])


def _compute_alternation_ratio(
    env: np.ndarray,
    period_frames: float,
    fps: float,
) -> float:
    """Compute drift-resistant windowed even-vs-odd beat energy ratio r_alt in [0, 1].

    Splits the envelope into overlapping ~8s windows so slow tempo drift does not
    smear beat phase, finds the optimal phase offset per window, compares even vs
    odd beat slot energy, and returns the energy-weighted median across windows.
    """
    n = env.size
    if period_frames <= 1.0 or float(n) < 2.0 * period_frames + 1.0:
        return 1.0

    # Mild capture smoothing absorbs ~12-15ms humanized jitter without overlapping
    # adjacent subdivisions even at high tempos.
    cap_kernel = np.array([0.5, 1.0, 0.5], dtype=np.float64)
    env_cap = np.convolve(env, cap_kernel, mode="same")

    win_len = max(int(round(8.0 * fps)), int(math.ceil(4.0 * period_frames)) + 2)
    if n <= win_len:
        windows = [(0, n)]
    else:
        win_hop = max(1, win_len // 2)
        starts = list(range(0, n - win_len + 1, win_hop))
        if starts[-1] + win_len < n:
            starts.append(n - win_len)
        windows = [(s, s + win_len) for s in starts]

    n_phases = max(16, int(math.ceil(2.0 * period_frames)))
    phis = np.linspace(0.0, period_frames, n_phases, endpoint=False, dtype=np.float64)

    ratios: list[float] = []
    weights: list[float] = []

    for start, end in windows:
        w = env_cap[start:end]
        w_len = w.size
        n_pairs = int(math.floor((float(w_len) - 1.0) / (2.0 * period_frames)))
        if n_pairs < 1:
            continue

        k_even = np.arange(0, 2 * n_pairs, 2, dtype=np.float64)
        k_odd = np.arange(1, 2 * n_pairs, 2, dtype=np.float64)

        pos_even = phis[:, None] + k_even[None, :] * period_frames
        pos_odd = phis[:, None] + k_odd[None, :] * period_frames

        idx_e = np.minimum(np.floor(pos_even).astype(np.int64), w_len - 2)
        frac_e = pos_even - idx_e
        e_even = (w[idx_e] * (1.0 - frac_e) + w[idx_e + 1] * frac_e).sum(axis=1)

        idx_o = np.minimum(np.floor(pos_odd).astype(np.int64), w_len - 2)
        frac_o = pos_odd - idx_o
        e_odd = (w[idx_o] * (1.0 - frac_o) + w[idx_o + 1] * frac_o).sum(axis=1)

        totals = e_even + e_odd
        best_p = int(np.argmax(totals))
        ev = float(e_even[best_p])
        od = float(e_odd[best_p])
        peak = max(ev, od)
        if peak <= 1e-12:
            continue

        ratios.append(min(ev, od) / peak)
        weights.append(ev + od)

    if not ratios:
        return 1.0

    return _weighted_median(
        np.asarray(ratios, dtype=np.float64),
        np.asarray(weights, dtype=np.float64),
    )


def estimate_bpm(log_mel: np.ndarray) -> float | None:
    """Estimate octave-resistant tempo in BPM (60-190 range) from log-mel onset flux."""
    if log_mel.ndim != 2 or log_mel.shape[0] < 64 or log_mel.shape[1] == 0:
        return None
    if not np.all(np.isfinite(log_mel)):
        return None

    # Stage 1: Band-balanced rhythmic onset flux.
    pos_diff = np.maximum(0.0, np.diff(log_mel.astype(np.float64, copy=False), axis=0))
    if log_mel.shape[1] == N_MELS:
        flux_sub: np.ndarray | None = pos_diff[:, :5].mean(axis=1)
        flux_low = pos_diff[:, :9].mean(axis=1)
        flux_mid = pos_diff[:, 9:58].mean(axis=1)
        flux_high = pos_diff[:, 58:].mean(axis=1)
        flux_core = 0.45 * flux_low + 0.45 * flux_mid + 0.10 * flux_high
    else:
        flux_sub = None
        flux_core = pos_diff.mean(axis=1)

    if float(np.max(flux_core)) < 1e-6:
        return None

    env_core = _prepare_onset_envelope(flux_core)
    n = env_core.size
    max_valid_frames = max(1, int(0.75 * n))

    # Stage 2: 4x sinc-oversampled unbiased FFT autocorrelation.
    core_ac_result = _oversampled_unbiased_ac(env_core, max_valid_frames)
    if core_ac_result is None:
        return None
    ac_core, lags_frames = core_ac_result

    env_sub: np.ndarray | None = None
    ac_sub: np.ndarray | None = None
    if flux_sub is not None and float(np.mean(flux_sub)) > 0.15 * float(np.mean(flux_core)):
        cand_env_sub = _prepare_onset_envelope(flux_sub)
        sub_ac_result = _oversampled_unbiased_ac(cand_env_sub, max_valid_frames)
        if sub_ac_result is not None:
            env_sub = cand_env_sub
            ac_sub = sub_ac_result[0]

    # Stage 3: Continuous 0.25 BPM vectorized grid + 4/4 & 3/4 harmonic comb + broad prior.
    fps = SAMPLE_RATE / float(HOP_LENGTH)  # 62.5 frames/s
    min_lag_frames = 60.0 * fps / MAX_BPM
    max_lag_frames = 60.0 * fps / MIN_BPM

    bpms = np.arange(MIN_BPM, MAX_BPM + 0.001, 0.25, dtype=np.float64)
    lags = 60.0 * fps / bpms

    v1 = lags <= float(max_valid_frames)
    if not np.any(v1):
        return None
    v2 = (2.0 * lags) <= float(max_valid_frames)
    v3 = (3.0 * lags) <= float(max_valid_frames)
    v4 = (4.0 * lags) <= float(max_valid_frames)

    a1 = np.where(v1, np.interp(lags, lags_frames, ac_core, left=0.0, right=0.0), 0.0)
    a2 = np.where(v2, np.interp(2.0 * lags, lags_frames, ac_core, left=0.0, right=0.0), 0.0)
    a3 = np.where(v3, np.interp(3.0 * lags, lags_frames, ac_core, left=0.0, right=0.0), 0.0)
    a4 = np.where(v4, np.interp(4.0 * lags, lags_frames, ac_core, left=0.0, right=0.0), 0.0)

    a_bar = np.where(v4, np.maximum(a4, 0.85 * a3), np.where(v3, 0.85 * a3, 0.0))
    v_bar = v4 | v3
    active_weights = (
        v1.astype(np.float64)
        + 0.5 * v2.astype(np.float64)
        + 0.25 * v_bar.astype(np.float64)
    )
    harm = np.where(v1, (a1 + 0.5 * a2 + 0.25 * a_bar) / np.maximum(active_weights, 1e-12), -np.inf)
    prior = _tempo_prior(bpms)
    scores = np.where(v1, harm * prior, -np.inf)

    best_idx = int(np.argmax(scores))
    if not v1[best_idx] or not math.isfinite(float(a1[best_idx])) or float(a1[best_idx]) < 0.05:
        return None

    best_lag = _refine_ac_lag(
        ac_core,
        float(lags[best_idx]),
        min_lag=min_lag_frames,
        max_lag=min(max_lag_frames, float(max_valid_frames)),
    )

    # Stage 4: Drift-resistant windowed alternation ratio + octave disambiguation.
    halved = False
    half_lag = 2.0 * best_lag
    half_bpm = 60.0 * fps / half_lag

    # 4a) Half-tempo check (2 * best_lag).
    sub_4otf_current = False
    if ac_sub is not None and half_lag <= float(max_valid_frames):
        sub_l = _interp_ac(ac_sub, best_lag, max_valid_frames)
        sub_2l = _interp_ac(ac_sub, half_lag, max_valid_frames)
        if sub_l >= 0.65 and (sub_l / max(sub_2l, 1e-6)) >= 0.75:
            sub_4otf_current = True

    if not sub_4otf_current and half_bpm >= MIN_BPM and half_lag <= float(max_valid_frames):
        ac_l = _interp_ac(ac_core, best_lag, max_valid_frames)
        ac_2l = _interp_ac(ac_core, half_lag, max_valid_frames)
        if ac_2l >= 0.15 and ac_2l > ac_l:
            ac_ratio = ac_l / ac_2l
            r_alt_core = _compute_alternation_ratio(env_core, best_lag, fps)
            if (r_alt_core < 0.52 and ac_ratio < 0.82) or ac_ratio < 0.52:
                best_lag = _refine_ac_lag(
                    ac_core,
                    half_lag,
                    min_lag=min_lag_frames,
                    max_lag=min(max_lag_frames, float(max_valid_frames)),
                )
                halved = True

    # 4b) Double-tempo check (0.5 * best_lag, only if not halved).
    if not halved:
        dbl_lag = 0.5 * best_lag
        current_bpm = 60.0 * fps / best_lag
        double_bpm = 2.0 * current_bpm
        if double_bpm <= MAX_BPM:
            ac_l = _interp_ac(ac_core, best_lag, max_valid_frames)
            ac_half = _interp_ac(ac_core, dbl_lag, max_valid_frames)
            ratio = ac_half / max(ac_l, 1e-6)
            r_alt_dbl = _compute_alternation_ratio(env_core, dbl_lag, fps)

            sub_4otf_dbl = False
            if ac_sub is not None and env_sub is not None:
                sub_half = _interp_ac(ac_sub, dbl_lag, max_valid_frames)
                sub_l = _interp_ac(ac_sub, best_lag, max_valid_frames)
                if sub_half >= 0.70 and (sub_half / max(sub_l, 1e-6)) >= 0.80:
                    if _compute_alternation_ratio(env_sub, dbl_lag, fps) >= 0.75:
                        sub_4otf_dbl = True

            should_double = (
                (sub_4otf_dbl and ratio >= 0.72 and r_alt_dbl >= 0.45)
                or (ratio >= 1.00 and r_alt_dbl >= 0.55)
                or (ratio >= 0.90 and r_alt_dbl >= 0.75)
                or (
                    ratio >= 0.80
                    and r_alt_dbl >= 0.72
                    and float(_tempo_prior(double_bpm)) > float(_tempo_prior(current_bpm))
                )
            )
            if should_double:
                best_lag = _refine_ac_lag(
                    ac_core,
                    dbl_lag,
                    min_lag=min_lag_frames,
                    max_lag=min(max_lag_frames, float(max_valid_frames)),
                )

    if not math.isfinite(best_lag) or best_lag <= 0.0:
        return None
    bpm = 60.0 * fps / best_lag
    if not math.isfinite(bpm) or bpm < MIN_BPM or bpm > MAX_BPM:
        return None
    return round(float(bpm), 2)


def estimate_camelot_key(audio: np.ndarray) -> str | None:
    """Estimate musical key in Camelot notation ('1A'..'12B') via chromagram."""
    samples = np.asarray(audio, dtype=np.float64).ravel()
    if samples.size < CHROMA_N_FFT:
        if samples.size < MIN_AUDIO_SAMPLES:
            return None
        padded = np.pad(samples, (0, CHROMA_N_FFT - samples.size), mode="constant")
    else:
        padded = samples

    n_frames = 1 + (padded.size - CHROMA_N_FFT) // CHROMA_HOP_LENGTH
    frames = np.lib.stride_tricks.sliding_window_view(padded, CHROMA_N_FFT)[::CHROMA_HOP_LENGTH]
    frames = frames[:n_frames]

    windowed = frames * _get_chroma_hann_window()
    spec = np.fft.rfft(windowed, n=CHROMA_N_FFT, axis=-1)
    mag = np.sqrt(spec.real * spec.real + spec.imag * spec.imag)
    mean_mag = mag.mean(axis=0)

    freqs = np.fft.rfftfreq(CHROMA_N_FFT, d=1.0 / SAMPLE_RATE)
    valid = (freqs >= CHROMA_MIN_HZ) & (freqs <= CHROMA_MAX_HZ)
    v_freqs = freqs[valid]
    v_mag = mean_mag[valid]

    if float(np.sum(v_mag)) < 1e-6:
        return None

    midi = 69.0 + 12.0 * np.log2(v_freqs / 440.0)
    pitch_classes = np.round(midi).astype(np.int64) % 12
    chroma = np.bincount(pitch_classes, weights=v_mag, minlength=12).astype(np.float64)

    chroma_std = float(np.std(chroma))
    if chroma_std < 1e-9:
        return None
    chroma_norm = (chroma - float(np.mean(chroma))) / chroma_std

    best_corr = -1.0
    best_key: str | None = None

    for mode_profile, camelot_table in (
        (_KS_MAJOR, _CAMELOT_MAJOR),
        (_KS_MINOR, _CAMELOT_MINOR),
    ):
        prof_norm = (mode_profile - float(np.mean(mode_profile))) / float(np.std(mode_profile))
        for tonic in range(12):
            rotated = np.roll(prof_norm, tonic)
            corr = float(np.dot(chroma_norm, rotated)) / 12.0
            if corr > best_corr:
                best_corr = corr
                best_key = camelot_table[tonic]

    if best_corr <= 0.0:
        return None
    return best_key


def estimate_energy(audio: np.ndarray) -> float:
    """Compute normalized loudness energy in [0.0, 1.0] from RMS dBFS."""
    samples = np.asarray(audio, dtype=np.float64).ravel()
    if samples.size == 0:
        return 0.0
    rms = float(np.sqrt(np.mean(samples * samples)))
    if not math.isfinite(rms) or rms <= 1e-9:
        return 0.0
    db = 20.0 * math.log10(rms)
    # Map [-45 dBFS .. -5 dBFS] linearly into [0.0, 1.0].
    normalized = (db + 45.0) / 40.0
    return round(min(1.0, max(0.0, normalized)), 4)


def _is_http_url(source: str) -> bool:
    return source.startswith("http://") or source.startswith("https://")


def _validate_headers(headers: dict[str, Any] | None) -> dict[str, str]:
    if not headers:
        return {}
    if not isinstance(headers, dict):
        raise ValueError("headers must be a JSON object")
    cleaned: dict[str, str] = {}
    for k, v in headers.items():
        ks = str(k)
        vs = str(v)
        if "\r" in ks or "\n" in ks or "\r" in vs or "\n" in vs:
            raise ValueError("header contains invalid newline characters")
        cleaned[ks] = vs
    return cleaned


def _format_ffmpeg_headers(headers: dict[str, Any] | None) -> str | None:
    cleaned = _validate_headers(headers)
    if not cleaned:
        return None
    lines = [f"{ks}: {vs}" for ks, vs in cleaned.items()]
    return "\r\n".join(lines) + "\r\n"


def _download_http_to_tempfile(
    url: str,
    headers: dict[str, Any] | None,
    *,
    max_bytes: int = MAX_HTTP_DOWNLOAD_BYTES,
    timeout: float = HTTP_DOWNLOAD_TIMEOUT_SECONDS,
) -> str:
    clean_headers = _validate_headers(headers)
    req = urllib.request.Request(url, headers=clean_headers, method="GET")
    tmp_path: str | None = None
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            with tempfile.NamedTemporaryFile(
                dir="/tmp",
                prefix="soulbeet-sonic-",
                delete=False,
            ) as tmp:
                tmp_path = tmp.name
                total = 0
                while True:
                    chunk = resp.read(HTTP_READ_CHUNK_BYTES)
                    if not chunk:
                        break
                    total += len(chunk)
                    if total > max_bytes:
                        raise RuntimeError("http audio stream exceeded maximum allowed size")
                    tmp.write(chunk)
        if tmp_path is None:
            raise RuntimeError("failed to create temporary audio file")
        return tmp_path
    except Exception as exc:
        if tmp_path is not None:
            try:
                os.unlink(tmp_path)
            except OSError:
                pass
        if isinstance(exc, RuntimeError):
            raise
        if isinstance(exc, urllib.error.HTTPError):
            raise RuntimeError(f"http audio download failed (status {exc.code})") from exc
        raise RuntimeError("http audio download failed") from exc


def _probe_duration(local_path: str) -> float | None:
    cmd = [
        _resolve_ffprobe_bin(),
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
        local_path,
    ]
    try:
        proc = subprocess.run(
            cmd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=FFPROBE_TIMEOUT_SECONDS,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None

    if proc.returncode != 0:
        return None
    text = proc.stdout.decode("utf-8", errors="ignore").strip().splitlines()
    if not text:
        return None
    try:
        dur = float(text[0].strip())
    except ValueError:
        return None
    if not math.isfinite(dur) or dur <= 0.0:
        return None
    return dur


def compute_crop_offset(duration: float | None, crop_seconds: float = CROP_SECONDS) -> float:
    """Compute the start offset in seconds for the middle crop."""
    if duration is None or not math.isfinite(duration) or duration <= crop_seconds:
        return 0.0
    return max(0.0, (duration - crop_seconds) / 2.0)


def _run_ffmpeg_decode(local_path: str, start_offset: float) -> np.ndarray:
    cmd = [_resolve_ffmpeg_bin(), "-nostdin", "-v", "error"]
    if start_offset > 0.0:
        cmd.extend(["-ss", f"{start_offset:.3f}"])
    cmd.extend(
        [
            "-i",
            local_path,
            "-t",
            f"{CROP_SECONDS:.3f}",
            "-vn",
            "-ac",
            "1",
            "-ar",
            str(SAMPLE_RATE),
            "-f",
            "f32le",
            "pipe:1",
        ]
    )
    try:
        proc = subprocess.run(
            cmd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=FFMPEG_TIMEOUT_SECONDS,
            check=False,
        )
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError("ffmpeg decode timed out") from exc
    except OSError as exc:
        raise RuntimeError("failed to launch ffmpeg") from exc

    if proc.returncode != 0:
        raise RuntimeError(f"ffmpeg decode failed (exit {proc.returncode})")

    raw = proc.stdout
    usable = len(raw) - (len(raw) % 4)
    if usable <= 0:
        return np.empty(0, dtype=np.float32)
    return np.frombuffer(raw[:usable], dtype="<f4").copy()


def decode_audio_middle_crop(source: str, headers: dict[str, Any] | None = None) -> np.ndarray:
    """Decode up to 60 seconds from the middle of `source` as 16 kHz mono float32."""
    if not source or not isinstance(source, str):
        raise ValueError("input must be a non-empty string")
    _validate_headers(headers)
    temp_path: str | None = None
    try:
        if _is_http_url(source):
            temp_path = _download_http_to_tempfile(source, headers)
            local_source = temp_path
        else:
            if source.startswith("-"):
                raise ValueError("input path must not start with '-'")
            local_source = source

        duration = _probe_duration(local_source)
        offset = compute_crop_offset(duration)
        audio = _run_ffmpeg_decode(local_source, offset)
        if audio.size < MIN_AUDIO_SAMPLES and offset > 0.0:
            # Retry from 0.0 in case container duration metadata was inaccurate.
            audio = _run_ffmpeg_decode(local_source, 0.0)
        if audio.size < MIN_AUDIO_SAMPLES:
            raise RuntimeError("decoded audio is empty or too short")
        return audio
    finally:
        if temp_path is not None:
            try:
                os.unlink(temp_path)
            except OSError:
                pass


def extract_sparse_tags(
    probs: np.ndarray,
    top_k: int,
    pinned: set[int],
    min_prob: float = 0.01,
) -> list[list[int | float]]:
    """Select top-K tags plus pinned domain indices above min_prob.

    Sorted descending by probability with ascending index tie-breaking.
    """
    arr = np.asarray(probs, dtype=np.float64).ravel()
    eligible: list[tuple[int, float]] = []
    for idx in range(arr.size):
        p = float(arr[idx])
        if math.isfinite(p) and p >= min_prob:
            eligible.append((idx, p))

    eligible.sort(key=lambda item: (-item[1], item[0]))
    selected: dict[int, float] = dict(eligible[: max(0, top_k)])

    for idx in pinned:
        if 0 <= idx < arr.size and idx not in selected:
            p = float(arr[idx])
            if math.isfinite(p) and p >= min_prob:
                selected[idx] = p

    ordered = sorted(selected.items(), key=lambda item: (-item[1], item[0]))
    return [[int(idx), round(float(p), 4)] for idx, p in ordered]


class SonicModel:
    """Wrapper around Discogs-EffNet and optional Essentia ONNX semantic heads."""

    def __init__(self, model_path: Path | str) -> None:
        import onnxruntime as ort

        ort.set_default_logger_severity(3)

        def _make_session_options() -> Any:
            opts = ort.SessionOptions()
            opts.intra_op_num_threads = 1
            opts.inter_op_num_threads = 1
            opts.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
            return opts

        path = Path(model_path)
        if not path.is_file():
            raise FileNotFoundError(f"ONNX model not found: {path}")

        self._session = ort.InferenceSession(
            str(path),
            sess_options=_make_session_options(),
            providers=["CPUExecutionProvider"],
        )
        inputs = self._session.get_inputs()
        outputs = self._session.get_outputs()
        self.input_name = inputs[0].name
        # Prefer the explicit "embeddings" output; fall back to the 1280-dim output.
        emb_out = next((o.name for o in outputs if o.name == "embeddings"), None)
        if emb_out is None:
            emb_out = next(
                (o.name for o in outputs if o.shape and o.shape[-1] == EMBEDDING_DIM),
                outputs[-1].name,
            )
        self.output_name = emb_out

        # Detect optional 400-dim Discogs style activations output.
        act_out = next((o.name for o in outputs if o.name == "activations"), None)
        if act_out is None:
            act_out = next(
                (
                    o.name
                    for o in outputs
                    if o.name != self.output_name
                    and o.shape
                    and o.shape[-1] == DISCOGS_ACTIVATIONS_DIM
                ),
                None,
            )
        self.activations_name: str | None = act_out

        # Load any available semantic classification/regression heads from model_path.parent.
        # Missing heads are skipped gracefully so boot never fails if only EffNet is present.
        model_dir = path.parent
        self._scalar_heads: list[tuple[str, Any, str, int, bool]] = []
        for field_name, filename, positive_idx, is_regression in SCALAR_HEAD_SPECS:
            head_path = model_dir / filename
            if not head_path.is_file():
                continue
            try:
                sess = ort.InferenceSession(
                    str(head_path),
                    sess_options=_make_session_options(),
                    providers=["CPUExecutionProvider"],
                )
                head_input = sess.get_inputs()[0].name
                self._scalar_heads.append(
                    (field_name, sess, head_input, positive_idx, is_regression)
                )
            except Exception as exc:
                sys.stderr.write(f"sonic head skipped ({filename}): {exc}\n")

        self._moodtheme_head: tuple[Any, str] | None = None
        mt_path = model_dir / MOODTHEME_HEAD_FILE
        if mt_path.is_file():
            try:
                mt_sess = ort.InferenceSession(
                    str(mt_path),
                    sess_options=_make_session_options(),
                    providers=["CPUExecutionProvider"],
                )
                mt_input = mt_sess.get_inputs()[0].name
                self._moodtheme_head = (mt_sess, mt_input)
            except Exception as exc:
                sys.stderr.write(f"sonic head skipped ({MOODTHEME_HEAD_FILE}): {exc}\n")

        self.heads_loaded: int = len(self._scalar_heads) + (
            1 if self._moodtheme_head is not None else 0
        )

    @staticmethod
    def _run_head_batches(session: Any, input_name: str, raw_embs: np.ndarray) -> np.ndarray:
        """Run a classification/regression head over raw patch embeddings and average over patches."""
        chunks: list[np.ndarray] = []
        total = raw_embs.shape[0]
        for start in range(0, total, INFERENCE_BATCH_SIZE):
            batch = np.ascontiguousarray(
                raw_embs[start : start + INFERENCE_BATCH_SIZE], dtype=np.float32
            )
            out = session.run(None, {input_name: batch})[0]
            chunks.append(np.asarray(out, dtype=np.float64))
        all_out = np.concatenate(chunks, axis=0)
        return np.atleast_1d(np.mean(all_out, axis=0))

    def infer_all(self, patches: np.ndarray) -> dict[str, Any]:
        """Run EffNet once per batch, then evaluate all loaded heads on raw patch embeddings."""
        emb_chunks: list[np.ndarray] = []
        act_chunks: list[np.ndarray] = []
        output_names = [self.output_name]
        if self.activations_name is not None:
            output_names.append(self.activations_name)

        n = patches.shape[0]
        for start in range(0, n, INFERENCE_BATCH_SIZE):
            batch = np.ascontiguousarray(
                patches[start : start + INFERENCE_BATCH_SIZE], dtype=np.float32
            )
            outs = self._session.run(output_names, {self.input_name: batch})
            emb_chunks.append(np.asarray(outs[0], dtype=np.float32))
            if self.activations_name is not None and len(outs) > 1:
                act_chunks.append(np.asarray(outs[1], dtype=np.float32))

        raw_embs = np.ascontiguousarray(np.concatenate(emb_chunks, axis=0), dtype=np.float32)
        if raw_embs.ndim != 2 or raw_embs.shape[1] != EMBEDDING_DIM:
            raise RuntimeError(f"unexpected embedding shape: {raw_embs.shape}")
        if not np.all(np.isfinite(raw_embs)):
            raise RuntimeError("model produced non-finite embedding")

        mean_emb = np.mean(raw_embs.astype(np.float64), axis=0)
        if mean_emb.shape != (EMBEDDING_DIM,):
            raise RuntimeError(f"unexpected embedding shape: {mean_emb.shape}")
        if not np.all(np.isfinite(mean_emb)):
            raise RuntimeError("model produced non-finite embedding")

        embedding_norm = float(np.linalg.norm(mean_emb))
        if math.isfinite(embedding_norm) and embedding_norm > 0.0:
            unit_emb = (mean_emb / embedding_norm).astype(np.float32)
            finite_norm = embedding_norm
        else:
            unit_emb = np.zeros(EMBEDDING_DIM, dtype=np.float32)
            finite_norm = 0.0

        result: dict[str, Any] = {
            "embedding": unit_emb.tolist(),
            "embedding_norm": finite_norm,
        }

        if act_chunks:
            raw_acts = np.concatenate(act_chunks, axis=0)
            mean_acts = np.mean(raw_acts.astype(np.float64), axis=0)
            result["discogs_tags"] = extract_sparse_tags(
                mean_acts,
                top_k=16,
                pinned=DISCOGS_PINNED_INDICES,
                min_prob=0.01,
            )

        # Feed raw unnormalized patch embeddings [N_patches, 1280] to every loaded head.
        for field_name, head_sess, head_input, positive_idx, is_regression in self._scalar_heads:
            mean_out = self._run_head_batches(head_sess, head_input, raw_embs)
            idx = 0 if is_regression else positive_idx
            if idx < mean_out.size and math.isfinite(float(mean_out[idx])):
                result[field_name] = float(np.clip(mean_out[idx], 0.0, 1.0))

        if self._moodtheme_head is not None:
            mt_sess, mt_input = self._moodtheme_head
            mean_mt = self._run_head_batches(mt_sess, mt_input, raw_embs)
            result["moodtheme_tags"] = extract_sparse_tags(
                mean_mt,
                top_k=10,
                pinned=MOODTHEME_PINNED_INDICES,
                min_prob=0.01,
            )

        return result

    def infer_embedding(self, patches: np.ndarray) -> np.ndarray:
        """Run inference over (n_patches, 128, 96) patches -> L2-normalized (1280,)."""
        chunks: list[np.ndarray] = []
        n = patches.shape[0]
        for start in range(0, n, INFERENCE_BATCH_SIZE):
            batch = np.ascontiguousarray(patches[start : start + INFERENCE_BATCH_SIZE], dtype=np.float32)
            out = self._session.run([self.output_name], {self.input_name: batch})[0]
            chunks.append(np.asarray(out, dtype=np.float64))

        all_embs = np.concatenate(chunks, axis=0)
        mean_emb = np.mean(all_embs, axis=0)
        if mean_emb.shape != (EMBEDDING_DIM,):
            raise RuntimeError(f"unexpected embedding shape: {mean_emb.shape}")
        if not np.all(np.isfinite(mean_emb)):
            raise RuntimeError("model produced non-finite embedding")
        norm = float(np.linalg.norm(mean_emb))
        if norm > 0.0:
            mean_emb = mean_emb / norm
        return mean_emb


def analyze_audio(audio: np.ndarray, model: Any) -> dict[str, Any]:
    """Run full sonic analysis on a 16 kHz mono float32 waveform."""
    log_mel = compute_log_mel_spectrogram(audio)
    patches = frame_mel_patches(log_mel)
    bpm = estimate_bpm(log_mel)
    camelot_key = estimate_camelot_key(audio)
    energy = estimate_energy(audio)
    result: dict[str, Any] = {
        "ok": True,
        "bpm": bpm,
        "camelot_key": camelot_key,
        "energy": energy,
    }
    if hasattr(model, "infer_all"):
        inferred = model.infer_all(patches)
        embedding = inferred["embedding"]
        result["embedding"] = [round(float(v), 6) for v in embedding]
        if "embedding_norm" in inferred and inferred["embedding_norm"] is not None:
            result["embedding_norm"] = round(float(inferred["embedding_norm"]), 6)
        if "discogs_tags" in inferred and inferred["discogs_tags"] is not None:
            result["discogs_tags"] = inferred["discogs_tags"]
        if "moodtheme_tags" in inferred and inferred["moodtheme_tags"] is not None:
            result["moodtheme_tags"] = inferred["moodtheme_tags"]
        for field_name, _, _, _ in SCALAR_HEAD_SPECS:
            if field_name in inferred and inferred[field_name] is not None:
                result[field_name] = round(float(inferred[field_name]), 6)
    else:
        embedding = model.infer_embedding(patches)
        result["embedding"] = [round(float(v), 6) for v in embedding]
    return result


def _synthesize_self_test_audio(duration_sec: float = 5.0) -> np.ndarray:
    """Generate 5s of 16 kHz 120 BPM pulsed A-minor chord for --self-test."""
    n = int(SAMPLE_RATE * duration_sec)
    t = np.arange(n, dtype=np.float64) / float(SAMPLE_RATE)
    # A minor triad (A3=220, C4=261.63, E4=329.63) + A2 bass.
    chord = (
        0.30 * np.sin(2.0 * np.pi * 110.0 * t)
        + 0.30 * np.sin(2.0 * np.pi * 220.0 * t)
        + 0.25 * np.sin(2.0 * np.pi * 261.6256 * t)
        + 0.25 * np.sin(2.0 * np.pi * 329.6276 * t)
    )
    # 120 BPM percussive amplitude envelope (2 beats/sec).
    beat_phase = (t * 2.0) % 1.0
    env = 0.25 + 0.75 * np.exp(-beat_phase * 10.0)
    signal = (0.5 * chord * env).astype(np.float32)
    return signal


def run_self_test(model_path: Path) -> int:
    """Load the ONNX model and verify inference on synthetic audio."""
    model = SonicModel(model_path)
    audio = _synthesize_self_test_audio(5.0)
    result = analyze_audio(audio, model)
    emb = np.asarray(result["embedding"], dtype=np.float64)
    if emb.shape != (EMBEDDING_DIM,):
        raise RuntimeError(f"expected dim {EMBEDDING_DIM}, got {emb.shape}")
    if not np.all(np.isfinite(emb)):
        raise RuntimeError("embedding contains non-finite values")
    norm = float(np.linalg.norm(emb))
    if not (0.99 <= norm <= 1.01):
        raise RuntimeError(f"embedding is not unit-norm: {norm}")
    emb_norm = float(result.get("embedding_norm", 0.0))
    if not math.isfinite(emb_norm) or emb_norm <= 0.0:
        raise RuntimeError(f"embedding_norm must be positive: {emb_norm}")
    energy = float(result["energy"])
    if not (0.0 <= energy <= 1.0):
        raise RuntimeError(f"energy out of bounds: {energy}")

    summary = {
        "ok": True,
        "model": MODEL_NAME,
        "dim": EMBEDDING_DIM,
        "norm": round(norm, 6),
        "embedding_norm": round(emb_norm, 6),
        "heads_loaded": model.heads_loaded,
        "bpm": result["bpm"],
        "camelot_key": result["camelot_key"],
        "energy": energy,
    }
    sys.stdout.write(json.dumps(summary) + "\n")
    sys.stdout.flush()
    return 0


def handle_request(
    req: Any,
    model_loader: Any,
    decoder: Any = decode_audio_middle_crop,
) -> tuple[dict[str, Any], bool]:
    """Handle one decoded JSON request. Returns (response_dict, should_quit)."""
    if not isinstance(req, dict):
        return {"ok": False, "error": "request must be a JSON object"}, False

    cmd = req.get("cmd")
    if cmd == "ping":
        return {"ok": True, "model": MODEL_NAME, "dim": EMBEDDING_DIM}, False

    if cmd == "quit":
        return {"ok": True}, True

    if cmd == "analyze":
        source = req.get("input")
        headers = req.get("headers")
        if not isinstance(source, str) or not source.strip():
            return {"ok": False, "error": "missing or empty input"}, False
        try:
            audio = decoder(source, headers)
            model = model_loader()
            return analyze_audio(audio, model), False
        except Exception as exc:
            # Keep error concise and never echo the input URL or auth headers.
            msg = str(exc) or exc.__class__.__name__
            if _is_http_url(source):
                msg = msg.replace(source, "<url>")
            return {"ok": False, "error": msg[:240]}, False

    return {"ok": False, "error": f"unknown command: {cmd!r}"}, False


def serve_stdio(
    model_loader: Any,
    stdin: Any = None,
    stdout: Any = None,
    decoder: Any = decode_audio_middle_crop,
) -> int:
    """Run the JSON-lines IPC loop over stdin/stdout."""
    in_stream = sys.stdin if stdin is None else stdin
    out_stream = sys.stdout if stdout is None else stdout

    for raw_line in in_stream:
        line = raw_line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except json.JSONDecodeError:
            resp: dict[str, Any] = {"ok": False, "error": "invalid json request"}
            should_quit = False
        else:
            resp, should_quit = handle_request(req, model_loader, decoder=decoder)

        out_stream.write(json.dumps(resp, separators=(",", ":")) + "\n")
        out_stream.flush()
        if should_quit:
            break

    return 0


def _apply_low_priority() -> None:
    """Lower worker CPU priority in-process (works even in distroless images without `nice`)."""
    try:
        os.nice(15)
    except (AttributeError, OSError):
        pass


def main(argv: list[str] | None = None) -> int:
    _apply_low_priority()
    parser = argparse.ArgumentParser(description="Endless sonic analysis worker")
    parser.add_argument(
        "--model",
        type=Path,
        default=default_model_path(),
        help="Path to discogs-effnet-bsdynamic-1.onnx",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Load the model, run synthetic inference, and exit",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        try:
            return run_self_test(args.model)
        except Exception as exc:
            sys.stderr.write(f"sonic self-test failed: {exc}\n")
            sys.stderr.flush()
            return 1

    cached_model: list[SonicModel] = []

    def get_model() -> SonicModel:
        if not cached_model:
            cached_model.append(SonicModel(args.model))
        return cached_model[0]

    return serve_stdio(get_model)


if __name__ == "__main__":
    raise SystemExit(main())
