"""Unit and integration tests for the Endless sonic analysis worker."""

from __future__ import annotations

import http.server
import importlib.util
import io
import json
import math
import os
import shutil
import subprocess
import sys
import threading
import wave
from pathlib import Path
from typing import Any

import numpy as np
import pytest

REPO_ROOT = Path(__file__).resolve().parents[4]
WORKER_PATH = REPO_ROOT / "build" / "sonic" / "worker.py"


def _load_worker_module() -> Any:
    spec = importlib.util.spec_from_file_location("sonic_worker", WORKER_PATH)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


worker = _load_worker_module()


def _make_click_track(bpm: float, duration_sec: float = 12.0, sr: int = 16000) -> np.ndarray:
    """Synthesize a percussive click track at an exact BPM."""
    n = int(sr * duration_sec)
    audio = np.zeros(n, dtype=np.float32)
    step = int(round(sr * 60.0 / bpm))
    click_len = min(int(0.03 * sr), step)
    t_click = np.arange(click_len, dtype=np.float64) / float(sr)
    # Broadband damped click (low thump + upper transient) for crisp spectral flux.
    click = (
        0.5 * np.sin(2.0 * np.pi * 120.0 * t_click)
        + 0.35 * np.sin(2.0 * np.pi * 900.0 * t_click)
        + 0.25 * np.sin(2.0 * np.pi * 2400.0 * t_click)
    ) * np.exp(-t_click * 80.0)
    for start in range(0, n - click_len, step):
        audio[start : start + click_len] += click.astype(np.float32)
    return audio


def _make_harmonic_chord(freqs_hz: list[float], duration_sec: float = 4.0, sr: int = 16000) -> np.ndarray:
    """Synthesize a rich harmonic chord with fundamental + 2nd/3rd harmonics."""
    t = np.arange(int(sr * duration_sec), dtype=np.float64) / float(sr)
    sig = np.zeros_like(t)
    for f in freqs_hz:
        sig += 0.60 * np.sin(2.0 * np.pi * f * t)
        sig += 0.25 * np.sin(2.0 * np.pi * 2.0 * f * t)
        sig += 0.10 * np.sin(2.0 * np.pi * 3.0 * f * t)
    sig /= max(1.0, float(np.max(np.abs(sig))))
    return (0.45 * sig).astype(np.float32)


def _write_wav_16bit(path: Path, samples: np.ndarray, sr: int = 16000) -> None:
    clipped = np.clip(samples, -1.0, 1.0)
    pcm = (clipped * 32767.0).astype("<i2")
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sr)
        wf.writeframes(pcm.tobytes())


class _FakeSonicModel:
    """Deterministic stand-in for SonicModel that records input patch shapes."""

    def __init__(self) -> None:
        self.seen_shapes: list[tuple[int, ...]] = []

    def infer_embedding(self, patches: np.ndarray) -> np.ndarray:
        self.seen_shapes.append(tuple(patches.shape))
        assert patches.ndim == 3
        assert patches.shape[1:] == (worker.PATCH_SIZE, worker.N_MELS)
        assert patches.dtype == np.float32
        # Deterministic vector derived from patch energy, L2-normalized to unit norm.
        mean_energy = float(np.mean(patches))
        idx = np.arange(1, worker.EMBEDDING_DIM + 1, dtype=np.float64)
        vec = np.sin(idx * (0.1 + mean_energy)) + 1.0 / idx
        return vec / np.linalg.norm(vec)


# ---------------------------------------------------------------------------
# Mel-spectrogram & patch framing tests
# ---------------------------------------------------------------------------


def test_slaney_mel_filterbank_properties() -> None:
    fb = worker.build_slaney_mel_filterbank()
    assert fb.shape == (worker.N_FFT // 2 + 1, worker.N_MELS)
    assert np.all(np.isfinite(fb))
    assert np.all(fb >= 0.0)
    # Every mel band must have positive weight on at least one FFT bin.
    band_sums = fb.sum(axis=0)
    assert np.all(band_sums > 0.0)


def test_log_mel_spectrogram_values_and_silence() -> None:
    silence = np.zeros(worker.SAMPLE_RATE * 2, dtype=np.float32)
    mel_silence = worker.compute_log_mel_spectrogram(silence)
    assert mel_silence.dtype == np.float32
    assert mel_silence.ndim == 2
    assert mel_silence.shape[1] == worker.N_MELS
    assert np.allclose(mel_silence, 0.0)

    t = np.arange(worker.SAMPLE_RATE * 2, dtype=np.float32) / float(worker.SAMPLE_RATE)
    tone = (0.5 * np.sin(2.0 * np.pi * 440.0 * t)).astype(np.float32)
    mel_tone = worker.compute_log_mel_spectrogram(tone)
    assert mel_tone.shape == mel_silence.shape
    assert np.all(np.isfinite(mel_tone))
    assert np.all(mel_tone >= 0.0)
    assert float(np.max(mel_tone)) > 1.0


@pytest.mark.parametrize(
    ("seconds", "min_patches", "max_patches"),
    [
        (0.5, 1, 1),     # very short (< 128 frames): tiled to 1 patch
        (5.0, 4, 6),     # short track (< 60s)
        (60.0, 55, 65),  # exact 60s crop
    ],
)
def test_patch_framing_short_and_full_tracks(
    seconds: float, min_patches: int, max_patches: int
) -> None:
    n = int(worker.SAMPLE_RATE * seconds)
    t = np.arange(n, dtype=np.float32) / float(worker.SAMPLE_RATE)
    audio = (0.3 * np.sin(2.0 * np.pi * 440.0 * t)).astype(np.float32)

    log_mel = worker.compute_log_mel_spectrogram(audio)
    patches = worker.frame_mel_patches(log_mel)

    assert patches.dtype == np.float32
    assert patches.ndim == 3
    assert patches.shape[1:] == (worker.PATCH_SIZE, worker.N_MELS)
    assert min_patches <= patches.shape[0] <= max_patches
    assert np.all(np.isfinite(patches))


def test_crop_offset_short_exact_and_long() -> None:
    assert worker.compute_crop_offset(None) == 0.0
    assert worker.compute_crop_offset(0.0) == 0.0
    assert worker.compute_crop_offset(30.0) == 0.0
    assert worker.compute_crop_offset(60.0) == 0.0
    assert worker.compute_crop_offset(90.0) == pytest.approx(15.0)
    assert worker.compute_crop_offset(180.0) == pytest.approx(60.0)


# ---------------------------------------------------------------------------
# BPM estimation tests
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("target_bpm", [92.0, 120.0, 140.0])
def test_bpm_estimation_on_synthetic_click_tracks(target_bpm: float) -> None:
    audio = _make_click_track(target_bpm, duration_sec=12.0)
    log_mel = worker.compute_log_mel_spectrogram(audio)
    bpm = worker.estimate_bpm(log_mel)
    assert bpm is not None
    assert worker.MIN_BPM <= bpm <= worker.MAX_BPM
    assert abs(bpm - target_bpm) / target_bpm <= 0.05, f"expected ~{target_bpm}, got {bpm}"


def test_bpm_returns_none_for_silence_and_steady_sine() -> None:
    silence = np.zeros(worker.SAMPLE_RATE * 6, dtype=np.float32)
    assert worker.estimate_bpm(worker.compute_log_mel_spectrogram(silence)) is None

    t = np.arange(worker.SAMPLE_RATE * 6, dtype=np.float32) / float(worker.SAMPLE_RATE)
    steady = (0.4 * np.sin(2.0 * np.pi * 440.0 * t)).astype(np.float32)
    assert worker.estimate_bpm(worker.compute_log_mel_spectrogram(steady)) is None


# ---------------------------------------------------------------------------
# Camelot key detection tests
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("freqs", "expected_camelot"),
    [
        # A minor triad (A2, A3, C4, E4) -> 8A
        ([110.0, 220.0, 261.6256, 329.6276], "8A"),
        # C major triad (C3, C4, E4, G4) -> 8B
        ([130.8128, 261.6256, 329.6276, 391.9954], "8B"),
        # G major triad (G2, G3, B3, D4) -> 9B
        ([97.9989, 195.9977, 246.9417, 293.6648], "9B"),
        # D minor triad (D3, D4, F4, A4) -> 7A
        ([146.8324, 293.6648, 349.2282, 440.0], "7A"),
    ],
)
def test_camelot_key_detection_on_chords(freqs: list[float], expected_camelot: str) -> None:
    audio = _make_harmonic_chord(freqs, duration_sec=4.0)
    detected = worker.estimate_camelot_key(audio)
    assert detected == expected_camelot


def test_camelot_key_returns_none_for_silence() -> None:
    silence = np.zeros(worker.SAMPLE_RATE * 2, dtype=np.float32)
    assert worker.estimate_camelot_key(silence) is None


# ---------------------------------------------------------------------------
# Energy normalization tests
# ---------------------------------------------------------------------------


def test_energy_bounds_and_monotonicity() -> None:
    t = np.arange(worker.SAMPLE_RATE * 2, dtype=np.float32) / float(worker.SAMPLE_RATE)
    base = np.sin(2.0 * np.pi * 440.0 * t).astype(np.float32)

    e_silent = worker.estimate_energy(np.zeros_like(base))
    e_quiet = worker.estimate_energy(0.02 * base)
    e_mid = worker.estimate_energy(0.20 * base)
    e_loud = worker.estimate_energy(0.95 * base)

    assert e_silent == 0.0
    assert 0.0 <= e_quiet < e_mid < e_loud <= 1.0
    assert e_loud >= 0.9


# ---------------------------------------------------------------------------
# Audio decoding via ffmpeg/ffprobe
# ---------------------------------------------------------------------------


@pytest.mark.skipif(
    shutil.which("ffmpeg") is None or shutil.which("ffprobe") is None,
    reason="ffmpeg/ffprobe not installed",
)
def test_ffmpeg_decode_short_long_and_corrupt(tmp_path: Path) -> None:
    # 1) Short track (< 60s): decoded in full.
    short_wav = tmp_path / "short.wav"
    short_samples = _make_harmonic_chord([261.6256, 329.6276, 391.9954], duration_sec=4.0)
    _write_wav_16bit(short_wav, short_samples)

    decoded_short = worker.decode_audio_middle_crop(str(short_wav))
    assert abs(decoded_short.size - worker.SAMPLE_RATE * 4) < worker.SAMPLE_RATE // 4
    assert worker.estimate_camelot_key(decoded_short) == "8B"

    # 2) Long track (> 60s): 72s track where outer 6s are C major and middle 60s are A minor.
    long_wav = tmp_path / "long.wav"
    outer = _make_harmonic_chord([130.8128, 261.6256, 329.6276, 391.9954], duration_sec=6.0)
    middle = _make_harmonic_chord([110.0, 220.0, 261.6256, 329.6276], duration_sec=60.0)
    _write_wav_16bit(long_wav, np.concatenate([outer, middle, outer]))

    decoded_long = worker.decode_audio_middle_crop(str(long_wav))
    assert abs(decoded_long.size - worker.SAMPLE_RATE * 60) < worker.SAMPLE_RATE // 2
    assert worker.estimate_camelot_key(decoded_long) == "8A"

    # 3) Corrupt file raises cleanly.
    corrupt = tmp_path / "corrupt.mp3"
    corrupt.write_bytes(b"this is definitely not valid audio data")
    with pytest.raises(RuntimeError):
        worker.decode_audio_middle_crop(str(corrupt))


def test_decode_rejects_leading_dash_and_crlf_headers() -> None:
    with pytest.raises(ValueError):
        worker.decode_audio_middle_crop("-f")
    with pytest.raises(ValueError):
        worker._format_ffmpeg_headers({"X-Test": "ok\r\nInjected: bad"})


def test_http_download_uses_local_tempfile_without_leaking_credentials_into_ffmpeg_argv(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    wav_path = tmp_path / "served.wav"
    samples = _make_harmonic_chord([110.0, 220.0, 261.6256, 329.6276], duration_sec=2.0)
    _write_wav_16bit(wav_path, samples)
    wav_bytes = wav_path.read_bytes()

    received_headers: dict[str, str] = {}
    received_paths: list[str] = []

    class _Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            received_paths.append(self.path)
            received_headers["X-Remote-User"] = self.headers.get("X-Remote-User", "")
            self.send_response(200)
            self.send_header("Content-Type", "audio/wav")
            self.send_header("Content-Length", str(len(wav_bytes)))
            self.end_headers()
            self.wfile.write(wav_bytes)

        def log_message(self, format: str, *args: Any) -> None:
            return

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()

    captured_cmds: list[list[str]] = []
    seen_temp_paths: list[str] = []
    real_run = subprocess.run

    def spy_run(cmd: list[str], *args: Any, **kwargs: Any) -> Any:
        captured_cmds.append(list(cmd))
        # Record the local temp file path passed to ffprobe/ffmpeg.
        for token in cmd:
            if token.startswith("/tmp/soulbeet-sonic-"):
                seen_temp_paths.append(token)
        if shutil.which("ffmpeg") is not None and shutil.which("ffprobe") is not None:
            return real_run(cmd, *args, **kwargs)
        # Deterministic stub when system ffmpeg is unavailable.
        if "ffprobe" in cmd[0]:
            return subprocess.CompletedProcess(cmd, 0, stdout=b"2.0\n", stderr=b"")
        return subprocess.CompletedProcess(
            cmd, 0, stdout=samples.astype("<f4").tobytes(), stderr=b""
        )

    monkeypatch.setattr(worker.subprocess, "run", spy_run)

    secret_url = f"http://127.0.0.1:{port}/rest/stream?id=42&u=alice&t=SECRETTOKEN&s=SECRETSALT"
    try:
        audio = worker.decode_audio_middle_crop(
            secret_url,
            headers={"X-Remote-User": "secret-proxy-user"},
        )
    finally:
        server.shutdown()
        server.server_close()

    assert audio.size >= worker.MIN_AUDIO_SAMPLES
    assert received_headers.get("X-Remote-User") == "secret-proxy-user"
    assert received_paths and "SECRETTOKEN" in received_paths[0]
    assert len(captured_cmds) >= 2
    assert seen_temp_paths, "expected ffprobe/ffmpeg to receive a /tmp/soulbeet-sonic-* local path"

    # Credentials, HTTP URLs, and auth headers must NEVER appear in subprocess argv.
    for cmd in captured_cmds:
        joined = " ".join(cmd)
        assert "http://" not in joined
        assert "SECRETTOKEN" not in joined
        assert "SECRETSALT" not in joined
        assert "secret-proxy-user" not in joined
        assert "-headers" not in cmd

    # Temporary file must be deleted in finally.
    for temp_file in set(seen_temp_paths):
        assert not os.path.exists(temp_file)


def test_http_download_enforces_max_size_and_cleans_up_tempfile() -> None:
    payload = b"A" * 4096

    class _Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            self.send_response(200)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def log_message(self, format: str, *args: Any) -> None:
            return

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()

    before = set(Path("/tmp").glob("soulbeet-sonic-*"))
    try:
        with pytest.raises(RuntimeError, match="maximum allowed size"):
            worker._download_http_to_tempfile(
                f"http://127.0.0.1:{port}/huge",
                None,
                max_bytes=1024,
            )
    finally:
        server.shutdown()
        server.server_close()

    after = set(Path("/tmp").glob("soulbeet-sonic-*"))
    assert after == before


def test_worker_timeouts_are_strictly_bounded() -> None:
    assert worker.FFPROBE_TIMEOUT_SECONDS == 8
    assert worker.FFMPEG_TIMEOUT_SECONDS == 35
    assert worker.HTTP_DOWNLOAD_TIMEOUT_SECONDS == 15


# ---------------------------------------------------------------------------
# JSON-lines IPC protocol tests
# ---------------------------------------------------------------------------


def test_ipc_protocol_ping_analyze_error_recovery_and_quit() -> None:
    fake_model = _FakeSonicModel()
    good_audio = _make_click_track(120.0, duration_sec=10.0) + 0.35 * _make_harmonic_chord(
        [110.0, 220.0, 261.6256, 329.6276], duration_sec=10.0
    )

    def fake_decoder(source: str, headers: Any) -> np.ndarray:
        if source == "corrupt.flac":
            raise RuntimeError("ffmpeg decode failed (exit 1)")
        if source.startswith("https://example.invalid/"):
            raise RuntimeError(f"failed fetching {source}")
        return good_audio

    requests = [
        json.dumps({"cmd": "ping"}),
        "not valid json {{{",
        json.dumps({"cmd": "unknown_op"}),
        json.dumps({"cmd": "analyze", "input": "corrupt.flac"}),
        json.dumps({"cmd": "analyze", "input": "https://example.invalid/stream?t=SUPERSECRET&s=SALT"}),
        json.dumps({"cmd": "analyze", "input": "/music/track.flac"}),
        json.dumps({"cmd": "quit"}),
        json.dumps({"cmd": "ping"}),  # must NOT be processed after quit
    ]
    stdin = io.StringIO("\n".join(requests) + "\n")
    stdout = io.StringIO()

    rc = worker.serve_stdio(lambda: fake_model, stdin=stdin, stdout=stdout, decoder=fake_decoder)
    assert rc == 0

    responses = [json.loads(line) for line in stdout.getvalue().splitlines()]
    assert len(responses) == 7

    # 1) ping
    assert responses[0] == {
        "ok": True,
        "model": worker.MODEL_NAME,
        "dim": worker.EMBEDDING_DIM,
    }
    # 2) malformed json -> error, stays alive
    assert responses[1]["ok"] is False
    assert "invalid json" in responses[1]["error"]
    # 3) unknown command -> error, stays alive
    assert responses[2]["ok"] is False
    # 4) corrupt audio -> error, stays alive
    assert responses[3]["ok"] is False
    assert "decode failed" in responses[3]["error"]
    # 5) failing HTTP URL -> error, secret token redacted
    assert responses[4]["ok"] is False
    assert "SUPERSECRET" not in responses[4]["error"]
    # 6) valid analyze after errors -> succeeds cleanly
    ok_resp = responses[5]
    assert ok_resp["ok"] is True
    assert ok_resp["bpm"] is not None
    assert abs(ok_resp["bpm"] - 120.0) <= 6.0
    assert ok_resp["camelot_key"] == "8A"
    assert 0.0 <= ok_resp["energy"] <= 1.0
    emb = np.asarray(ok_resp["embedding"], dtype=np.float64)
    assert emb.shape == (worker.EMBEDDING_DIM,)
    assert np.all(np.isfinite(emb))
    assert abs(float(np.linalg.norm(emb)) - 1.0) < 1e-3
    assert len(fake_model.seen_shapes) == 1
    # 7) quit
    assert responses[6] == {"ok": True}


def test_ipc_subprocess_stdio_roundtrip(tmp_path: Path) -> None:
    """Spawn worker.py as a real subprocess and verify ping, error recovery, and quit."""
    corrupt = tmp_path / "broken.mp3"
    corrupt.write_bytes(b"corrupt")

    payload = "\n".join(
        [
            json.dumps({"cmd": "ping"}),
            json.dumps({"cmd": "analyze", "input": str(corrupt)}),
            json.dumps({"cmd": "ping"}),
            json.dumps({"cmd": "quit"}),
        ]
    ) + "\n"

    proc = subprocess.run(
        [sys.executable, str(WORKER_PATH)],
        input=payload,
        text=True,
        capture_output=True,
        timeout=20,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    lines = [json.loads(line) for line in proc.stdout.splitlines() if line.strip()]
    assert len(lines) == 4
    assert lines[0] == {"ok": True, "model": worker.MODEL_NAME, "dim": worker.EMBEDDING_DIM}
    assert lines[1]["ok"] is False
    assert lines[2] == {"ok": True, "model": worker.MODEL_NAME, "dim": worker.EMBEDDING_DIM}
    assert lines[3] == {"ok": True}


def test_real_onnx_self_test_when_model_present() -> None:
    """Run real ONNX inference when onnxruntime and model file are available locally."""
    model_env = os.environ.get("SONIC_TEST_MODEL")
    if not model_env or not Path(model_env).is_file():
        pytest.skip("SONIC_TEST_MODEL not set")
    pytest.importorskip("onnxruntime")

    rc = worker.run_self_test(Path(model_env))
    assert rc == 0
