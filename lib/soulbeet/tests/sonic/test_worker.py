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


# ---------------------------------------------------------------------------
# Sonic v2: semantic heads, sparse tags, raw embedding pipeline, IPC roundtrip
# ---------------------------------------------------------------------------


def test_scalar_head_specs_class_indices_and_regression_flags() -> None:
    specs_by_field = {
        field: (filename, pos_idx, is_reg)
        for field, filename, pos_idx, is_reg in worker.SCALAR_HEAD_SPECS
    }
    assert len(worker.SCALAR_HEAD_SPECS) == 10
    assert len(specs_by_field) == 10

    # Forward binary heads (positive class at index 0).
    for field, expected_file in (
        ("p_instrumental", "voice_instrumental-discogs-effnet-1.onnx"),
        ("p_danceable", "danceability-discogs-effnet-1.onnx"),
        ("p_acoustic", "mood_acoustic-discogs-effnet-1.onnx"),
        ("p_aggressive", "mood_aggressive-discogs-effnet-1.onnx"),
        ("p_happy", "mood_happy-discogs-effnet-1.onnx"),
    ):
        filename, pos_idx, is_reg = specs_by_field[field]
        assert filename == expected_file
        assert pos_idx == 0
        assert is_reg is False

    # Reversed binary heads ([non_X, X] -> positive class at index 1).
    for field, expected_file in (
        ("p_relaxed", "mood_relaxed-discogs-effnet-1.onnx"),
        ("p_sad", "mood_sad-discogs-effnet-1.onnx"),
        ("p_party", "mood_party-discogs-effnet-1.onnx"),
    ):
        filename, pos_idx, is_reg = specs_by_field[field]
        assert filename == expected_file
        assert pos_idx == 1
        assert is_reg is False

    # Regression heads (single scalar output clamped to [0, 1]).
    for field, expected_file in (
        ("p_engagement", "engagement_regression-discogs-effnet-1.onnx"),
        ("p_approachability", "approachability_regression-discogs-effnet-1.onnx"),
    ):
        filename, pos_idx, is_reg = specs_by_field[field]
        assert filename == expected_file
        assert pos_idx == 0
        assert is_reg is True

    assert worker.MOODTHEME_HEAD_FILE == "mtg_jamendo_moodtheme-discogs-effnet-1.onnx"


def test_extract_sparse_tags_topk_pinned_threshold_and_tiebreak() -> None:
    probs = np.zeros(20, dtype=np.float64)
    # Four top candidates with an exact tie between indices 5 and 2.
    probs[9] = 0.80
    probs[5] = 0.50
    probs[2] = 0.50
    probs[11] = 0.25
    probs[4] = 0.15
    # Pinned index ranked below top-3, still above min_prob -> must be retained.
    probs[17] = 0.03
    # Pinned index below min_prob -> must be excluded.
    probs[18] = 0.005
    # Non-pinned index below min_prob -> must be excluded.
    probs[19] = 0.009
    # Exact threshold boundary -> must be included if pinned or top-K.
    probs[16] = 0.01

    tags = worker.extract_sparse_tags(probs, top_k=3, pinned={16, 17, 18}, min_prob=0.01)

    # Top-3 are [9 (0.80), 2 (0.50), 5 (0.50)] with index asc tie-break (2 before 5).
    # Indices 11 (0.25) and 4 (0.15) are outside top-3 and not pinned.
    # Pinned 17 (0.03) and 16 (0.01) are retained; pinned 18 (0.005) is filtered out.
    assert tags == [
        [9, 0.8],
        [2, 0.5],
        [5, 0.5],
        [17, 0.03],
        [16, 0.01],
    ]
    for entry in tags:
        assert isinstance(entry[0], int)
        assert isinstance(entry[1], float)


class _FakeOrtNode:
    def __init__(self, name: str, shape: list[Any]) -> None:
        self.name = name
        self.shape = shape


def _install_fake_onnxruntime(
    monkeypatch: pytest.MonkeyPatch,
    *,
    raw_embs_full: np.ndarray,
    raw_acts_full: np.ndarray,
    scalar_outputs: dict[str, np.ndarray],
    moodtheme_output: np.ndarray | None = None,
) -> dict[str, Any]:
    """Install a fake onnxruntime module in sys.modules and return a call recorder."""
    import types

    recorded: dict[str, Any] = {
        "effnet_calls": [],
        "head_inputs": {},
        "session_options": {},
    }

    class _FakeSessionOptions:
        def __init__(self) -> None:
            self.intra_op_num_threads = 0
            self.inter_op_num_threads = 0
            self.graph_optimization_level = None

    class _FakeGraphOpt:
        ORT_ENABLE_ALL = 99

    class _FakeInferenceSession:
        def __init__(
            self,
            model_path: str,
            sess_options: Any = None,
            providers: list[str] | None = None,
        ) -> None:
            self.model_name = Path(model_path).name
            self.providers = providers
            recorded["session_options"][self.model_name] = (
                sess_options.intra_op_num_threads,
                sess_options.inter_op_num_threads,
            )
            self._offset = 0

        def get_inputs(self) -> list[_FakeOrtNode]:
            if self.model_name == worker.MODEL_FILENAME:
                return [_FakeOrtNode("melspectrogram", ["batch", 128, 96])]
            return [_FakeOrtNode("model/Placeholder", ["batch", 1280])]

        def get_outputs(self) -> list[_FakeOrtNode]:
            if self.model_name == worker.MODEL_FILENAME:
                return [
                    _FakeOrtNode("activations", ["batch", 400]),
                    _FakeOrtNode("embeddings", ["batch", 1280]),
                ]
            return [_FakeOrtNode("model/output", ["batch", 2])]

        def run(
            self,
            output_names: list[str] | None,
            feed_dict: dict[str, np.ndarray],
        ) -> list[np.ndarray]:
            inp = next(iter(feed_dict.values()))
            batch_len = inp.shape[0]
            if self.model_name == worker.MODEL_FILENAME:
                recorded["effnet_calls"].append((list(output_names or []), tuple(inp.shape)))
                start = self._offset
                end = start + batch_len
                self._offset = end
                out_map = {
                    "embeddings": raw_embs_full[start:end],
                    "activations": raw_acts_full[start:end],
                }
                assert output_names is not None
                return [out_map[name] for name in output_names]

            recorded["head_inputs"].setdefault(self.model_name, []).append(inp.copy())
            if self.model_name == worker.MOODTHEME_HEAD_FILE:
                assert moodtheme_output is not None
                return [np.repeat(moodtheme_output[np.newaxis, :], batch_len, axis=0)]

            out_vec = scalar_outputs[self.model_name]
            return [np.repeat(out_vec[np.newaxis, :], batch_len, axis=0)]

    fake_ort = types.ModuleType("onnxruntime")
    fake_ort.set_default_logger_severity = lambda _lvl: None  # type: ignore[attr-defined]
    fake_ort.SessionOptions = _FakeSessionOptions  # type: ignore[attr-defined]
    fake_ort.GraphOptimizationLevel = _FakeGraphOpt  # type: ignore[attr-defined]
    fake_ort.InferenceSession = _FakeInferenceSession  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "onnxruntime", fake_ort)
    return recorded


def test_sonic_model_feeds_raw_unnormalized_patches_and_handles_reversed_heads(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Touch base model + all 11 head files in tmp_path.
    base_model = tmp_path / worker.MODEL_FILENAME
    base_model.write_bytes(b"fake-effnet")
    for _, filename, _, _ in worker.SCALAR_HEAD_SPECS:
        (tmp_path / filename).write_bytes(b"fake-head")
    (tmp_path / worker.MOODTHEME_HEAD_FILE).write_bytes(b"fake-moodtheme")

    # 40 patches (> INFERENCE_BATCH_SIZE=32) to exercise multi-batch concatenation.
    n_patches = 40
    rng = np.random.default_rng(12345)
    # Distinct raw unnormalized patch embeddings with norm >> 1.0 (not unit-norm, not averaged).
    raw_embs = (rng.standard_normal((n_patches, worker.EMBEDDING_DIM)) + 1.5).astype(np.float32)
    per_patch_norms = np.linalg.norm(raw_embs, axis=1)
    assert np.all(per_patch_norms > 20.0)
    expected_mean = np.mean(raw_embs.astype(np.float64), axis=0)
    expected_norm = float(np.linalg.norm(expected_mean))
    expected_unit = (expected_mean / expected_norm).astype(np.float32)

    # Discogs-400 activations: 18 strong tags + pinned index 265 ranked below top-16.
    acts_row = np.zeros(400, dtype=np.float32)
    for rank, idx in enumerate(range(50, 68)):
        acts_row[idx] = 0.90 - 0.03 * rank
    acts_row[265] = 0.04  # pinned Discogs index, ranked 19th
    raw_acts = np.repeat(acts_row[np.newaxis, :], n_patches, axis=0)

    # MoodTheme 56-class outputs: 12 strong tags + pinned index 21 ranked below top-10.
    mt_row = np.zeros(56, dtype=np.float32)
    for rank, idx in enumerate(range(0, 12)):
        mt_row[idx] = 0.85 - 0.05 * rank
    mt_row[21] = 0.035  # pinned MoodTheme index, ranked 13th

    scalar_outputs: dict[str, np.ndarray] = {
        # Forward binary heads (pos_idx=0 -> read index 0)
        "voice_instrumental-discogs-effnet-1.onnx": np.array([0.81, 0.19], dtype=np.float32),
        "danceability-discogs-effnet-1.onnx": np.array([0.74, 0.26], dtype=np.float32),
        "mood_acoustic-discogs-effnet-1.onnx": np.array([0.62, 0.38], dtype=np.float32),
        "mood_aggressive-discogs-effnet-1.onnx": np.array([0.11, 0.89], dtype=np.float32),
        "mood_happy-discogs-effnet-1.onnx": np.array([0.55, 0.45], dtype=np.float32),
        # Reversed binary heads (pos_idx=1 -> read index 1, NOT index 0)
        "mood_relaxed-discogs-effnet-1.onnx": np.array([0.12, 0.88], dtype=np.float32),
        "mood_sad-discogs-effnet-1.onnx": np.array([0.23, 0.77], dtype=np.float32),
        "mood_party-discogs-effnet-1.onnx": np.array([0.09, 0.91], dtype=np.float32),
        # Regression heads (clamped to [0, 1])
        "engagement_regression-discogs-effnet-1.onnx": np.array([1.25], dtype=np.float32),
        "approachability_regression-discogs-effnet-1.onnx": np.array([-0.15], dtype=np.float32),
    }

    recorded = _install_fake_onnxruntime(
        monkeypatch,
        raw_embs_full=raw_embs,
        raw_acts_full=raw_acts,
        scalar_outputs=scalar_outputs,
        moodtheme_output=mt_row,
    )

    model = worker.SonicModel(base_model)
    assert model.output_name == "embeddings"
    assert model.activations_name == "activations"
    assert model.heads_loaded == 11
    for threads in recorded["session_options"].values():
        assert threads == (1, 1)

    patches = np.zeros((n_patches, worker.PATCH_SIZE, worker.N_MELS), dtype=np.float32)
    out = model.infer_all(patches)

    # (a) EffNet runs once per batch (2 batches for 40 patches) requesting both outputs.
    assert recorded["effnet_calls"] == [
        (["embeddings", "activations"], (32, worker.PATCH_SIZE, worker.N_MELS)),
        (["embeddings", "activations"], (8, worker.PATCH_SIZE, worker.N_MELS)),
    ]

    # (b) Every loaded head received the exact raw unnormalized [N_patches, 1280] tensor.
    expected_head_files = {fn for _, fn, _, _ in worker.SCALAR_HEAD_SPECS} | {
        worker.MOODTHEME_HEAD_FILE
    }
    assert set(recorded["head_inputs"].keys()) == expected_head_files
    for head_file, batches in recorded["head_inputs"].items():
        concat = np.concatenate(batches, axis=0)
        assert concat.shape == (n_patches, worker.EMBEDDING_DIM), head_file
        assert concat.dtype == np.float32
        assert np.array_equal(concat, raw_embs), f"{head_file} did not receive raw unnormalized patches"
        assert float(np.linalg.norm(concat[0])) != pytest.approx(1.0, abs=1e-2)

    # (c) embedding_norm == ||mean(raw_embs)||_2 and embedding is unit-normalized.
    assert out["embedding_norm"] == pytest.approx(expected_norm, rel=1e-6)
    emb = np.asarray(out["embedding"], dtype=np.float32)
    assert np.allclose(emb, expected_unit, atol=1e-6)
    assert float(np.linalg.norm(emb)) == pytest.approx(1.0, abs=1e-5)

    # (d) Forward vs reversed binary heads and regression clamping.
    assert out["p_instrumental"] == pytest.approx(0.81, abs=1e-5)
    assert out["p_danceable"] == pytest.approx(0.74, abs=1e-5)
    assert out["p_acoustic"] == pytest.approx(0.62, abs=1e-5)
    assert out["p_aggressive"] == pytest.approx(0.11, abs=1e-5)
    assert out["p_happy"] == pytest.approx(0.55, abs=1e-5)
    assert out["p_relaxed"] == pytest.approx(0.88, abs=1e-5)
    assert out["p_sad"] == pytest.approx(0.77, abs=1e-5)
    assert out["p_party"] == pytest.approx(0.91, abs=1e-5)
    assert out["p_engagement"] == pytest.approx(1.0, abs=1e-6)
    assert out["p_approachability"] == pytest.approx(0.0, abs=1e-6)

    # Discogs-400 top-16 + pinned 265; MoodTheme top-10 + pinned 21.
    discogs_indices = [pair[0] for pair in out["discogs_tags"]]
    assert 265 in discogs_indices
    assert len(discogs_indices) == 17  # top 16 + pinned 265
    mt_indices = [pair[0] for pair in out["moodtheme_tags"]]
    assert 21 in mt_indices
    assert len(mt_indices) == 11  # top 10 + pinned 21


def test_sonic_model_gracefully_skips_missing_heads(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Only EffNet + 2 scalar heads present; the other 9 heads are missing.
    base_model = tmp_path / worker.MODEL_FILENAME
    base_model.write_bytes(b"fake-effnet")
    (tmp_path / "mood_relaxed-discogs-effnet-1.onnx").write_bytes(b"fake-relaxed")
    (tmp_path / "engagement_regression-discogs-effnet-1.onnx").write_bytes(b"fake-eng")

    n_patches = 4
    raw_embs = np.full((n_patches, worker.EMBEDDING_DIM), 0.25, dtype=np.float32)
    raw_acts = np.zeros((n_patches, 400), dtype=np.float32)
    raw_acts[:, 15] = 0.42

    _install_fake_onnxruntime(
        monkeypatch,
        raw_embs_full=raw_embs,
        raw_acts_full=raw_acts,
        scalar_outputs={
            "mood_relaxed-discogs-effnet-1.onnx": np.array([0.30, 0.70], dtype=np.float32),
            "engagement_regression-discogs-effnet-1.onnx": np.array([0.64], dtype=np.float32),
        },
    )

    model = worker.SonicModel(base_model)
    assert model.heads_loaded == 2

    patches = np.zeros((n_patches, worker.PATCH_SIZE, worker.N_MELS), dtype=np.float32)
    out = model.infer_all(patches)
    assert out["p_relaxed"] == pytest.approx(0.70, abs=1e-5)
    assert out["p_engagement"] == pytest.approx(0.64, abs=1e-5)
    assert "p_instrumental" not in out
    assert "moodtheme_tags" not in out
    assert out["discogs_tags"] == [[15, 0.42]]


def test_ipc_json_roundtrip_and_self_test_with_v2_fields(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    base_model = tmp_path / worker.MODEL_FILENAME
    base_model.write_bytes(b"fake-effnet")
    for _, filename, _, _ in worker.SCALAR_HEAD_SPECS:
        (tmp_path / filename).write_bytes(b"fake-head")
    (tmp_path / worker.MOODTHEME_HEAD_FILE).write_bytes(b"fake-moodtheme")

    audio = worker._synthesize_self_test_audio(5.0)
    n_patches = worker.frame_mel_patches(worker.compute_log_mel_spectrogram(audio)).shape[0]
    rng = np.random.default_rng(7)
    raw_embs = (rng.standard_normal((n_patches, worker.EMBEDDING_DIM)) + 2.0).astype(np.float32)
    raw_acts = np.zeros((n_patches, 400), dtype=np.float32)
    raw_acts[:, 15] = 0.75
    raw_acts[:, 27] = 0.33
    mt_row = np.zeros(56, dtype=np.float32)
    mt_row[6] = 0.61
    mt_row[24] = 0.22

    scalar_outputs = {
        fn: (np.array([0.58], dtype=np.float32) if is_reg else np.array([0.4, 0.6], dtype=np.float32))
        for _, fn, _, is_reg in worker.SCALAR_HEAD_SPECS
    }

    _install_fake_onnxruntime(
        monkeypatch,
        raw_embs_full=raw_embs,
        raw_acts_full=raw_acts,
        scalar_outputs=scalar_outputs,
        moodtheme_output=mt_row,
    )

    # 1) IPC JSON-lines roundtrip via analyze_audio + serve_stdio.
    model = worker.SonicModel(base_model)
    stdin = io.StringIO(
        json.dumps({"cmd": "analyze", "input": "/music/v2.flac"}) + "\n"
        + json.dumps({"cmd": "quit"}) + "\n"
    )
    stdout = io.StringIO()
    rc = worker.serve_stdio(
        lambda: model,
        stdin=stdin,
        stdout=stdout,
        decoder=lambda _src, _hdrs: audio,
    )
    assert rc == 0

    lines = [json.loads(line) for line in stdout.getvalue().splitlines()]
    assert len(lines) == 2
    resp = lines[0]
    assert resp["ok"] is True
    assert resp["embedding_norm"] > 0.0
    assert resp["discogs_tags"] == [[15, 0.75], [27, 0.33]]
    assert resp["moodtheme_tags"] == [[6, 0.61], [24, 0.22]]
    for field_name, _, pos_idx, is_reg in worker.SCALAR_HEAD_SPECS:
        expected = 0.58 if is_reg else (0.6 if pos_idx == 1 else 0.4)
        assert resp[field_name] == pytest.approx(expected, abs=1e-5)

    # 2) run_self_test validates embedding_norm > 0 and reports heads_loaded.
    _install_fake_onnxruntime(
        monkeypatch,
        raw_embs_full=raw_embs,
        raw_acts_full=raw_acts,
        scalar_outputs=scalar_outputs,
        moodtheme_output=mt_row,
    )
    assert worker.run_self_test(base_model) == 0
    summary = json.loads(capsys.readouterr().out.strip())
    assert summary["ok"] is True
    assert summary["heads_loaded"] == 11
    assert summary["embedding_norm"] > 0.0


def test_infer_all_guards_non_finite_embedding_norm(tmp_path: Path, monkeypatch) -> None:
    base_model = tmp_path / worker.MODEL_FILENAME
    base_model.write_bytes(b"fake")
    raw_embs = np.full((2, worker.EMBEDDING_DIM), 1.0, dtype=np.float32)
    raw_acts = np.zeros((2, 400), dtype=np.float32)
    _install_fake_onnxruntime(
        monkeypatch,
        raw_embs_full=raw_embs,
        raw_acts_full=raw_acts,
        scalar_outputs={},
        moodtheme_output=np.zeros(56, dtype=np.float32),
    )
    model = worker.SonicModel(base_model)
    monkeypatch.setattr(worker.np.linalg, "norm", lambda _x: float("inf"))
    patches = np.zeros((2, worker.PATCH_SIZE, worker.N_MELS), dtype=np.float32)
    out = model.infer_all(patches)
    assert out["embedding_norm"] == 0.0
    assert out["embedding"] == [0.0] * worker.EMBEDDING_DIM
    json.dumps(out, allow_nan=False)
