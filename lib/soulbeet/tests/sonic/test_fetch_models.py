"""Unit and integration tests for build/sonic/fetch_models.py."""

from __future__ import annotations

import hashlib
import http.client
import http.server
import importlib.util
import io
import os
from pathlib import Path
import random
import threading
from typing import Any
import urllib.error
import urllib.parse

import pytest

REPO_ROOT = Path(__file__).resolve().parents[4]
FETCH_MODELS_PATH = REPO_ROOT / "build" / "sonic" / "fetch_models.py"
REAL_SHA256_PATH = REPO_ROOT / "build" / "sonic" / "model.sha256"


def _load_fetch_models_module() -> Any:
    spec = importlib.util.spec_from_file_location("sonic_fetch_models", FETCH_MODELS_PATH)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


fetch_models = _load_fetch_models_module()


class _FakeResponse:
    """Minimal context-manager HTTP response supporting chunked reads and scripted errors."""

    def __init__(
        self,
        chunks: list[bytes | Exception],
        headers: dict[str, str] | None = None,
    ) -> None:
        self._chunks = list(chunks)
        self.headers = headers if headers is not None else {}
        self.closed = False

    def read(self, _size: int = -1) -> bytes:
        if not self._chunks:
            return b""
        item = self._chunks.pop(0)
        if isinstance(item, Exception):
            raise item
        return item

    def close(self) -> None:
        self.closed = True

    def __enter__(self) -> _FakeResponse:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()


def _sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _http_error(url: str, code: int, msg: str = "err") -> urllib.error.HTTPError:
    return urllib.error.HTTPError(
        url=url,
        code=code,
        msg=msg,
        hdrs=http.client.HTTPMessage(),
        fp=io.BytesIO(b""),
    )


def test_real_model_sha256_matches_model_urls_exactly() -> None:
    checksums = fetch_models.parse_sha256_file(REAL_SHA256_PATH)
    assert len(checksums) == 12
    assert len(fetch_models.MODEL_URLS) == 12

    manifest = fetch_models.validate_manifest_coverage(checksums, fetch_models.MODEL_URLS)
    assert len(manifest) == 12

    url_filenames = [
        os.path.basename(urllib.parse.urlparse(url).path) for url in fetch_models.MODEL_URLS
    ]
    assert [name for name, _url, _digest in manifest] == url_filenames
    assert set(checksums.keys()) == set(url_filenames)
    for _name, url, digest in manifest:
        assert url.startswith("https://essentia.upf.edu/models/")
        assert len(digest) == 64


def test_manifest_coverage_rejects_missing_or_extra_entries(tmp_path: Path) -> None:
    payload = b"hello model"
    digest = _sha256_hex(payload)
    sha_file = tmp_path / "model.sha256"
    sha_file.write_text(f"# comment\n\n{digest}  model-a.onnx\n", encoding="utf-8")

    called = False

    def fail_if_called(*_args: Any, **_kwargs: Any) -> Any:
        nonlocal called
        called = True
        raise AssertionError("urlopen must not be called when manifest validation fails")

    with pytest.raises(ValueError, match="missing from sha256 manifest"):
        fetch_models.fetch_all_models(
            sha_file,
            tmp_path / "out",
            model_urls=(
                "https://example.test/models/model-a.onnx",
                "https://example.test/models/model-b.onnx",
            ),
            urlopen_fn=fail_if_called,
        )
    assert not called

    with pytest.raises(ValueError, match="extra in sha256 manifest"):
        fetch_models.validate_manifest_coverage(
            {"model-a.onnx": digest, "extra.onnx": digest},
            model_urls=("https://example.test/models/model-a.onnx",),
        )


def test_retries_transient_errors_and_succeeds_atomically(tmp_path: Path) -> None:
    url = "https://example.test/models/test.onnx"
    dest = tmp_path / "test.onnx"
    good_payload = b"valid-onnx-model-bytes" * 4096
    good_sha = _sha256_hex(good_payload)

    attempts: list[float] = []
    sleeps: list[float] = []

    outcomes: list[Any] = [
        urllib.error.URLError("temporary DNS failure"),
        _http_error(url, 503, "Service Unavailable"),
        _FakeResponse(
            [b"partial-data", http.client.IncompleteRead(b"partial-data", expected=100)],
            headers={"Content-Length": "100"},
        ),
        _FakeResponse(
            [b"wrong-content-checksum"],
            headers={"Content-Length": str(len(b"wrong-content-checksum"))},
        ),
        _FakeResponse(
            [good_payload[:1024], good_payload[1024:]],
            headers={"Content-Length": str(len(good_payload))},
        ),
    ]

    def fake_urlopen(req: Any, timeout: float) -> Any:
        assert req.full_url == url
        attempts.append(timeout)
        next_item = outcomes.pop(0)
        if isinstance(next_item, Exception):
            raise next_item
        return next_item

    downloaded = fetch_models.fetch_model(
        url,
        dest,
        good_sha,
        max_attempts=5,
        socket_timeout=15.0,
        attempt_timeout=60.0,
        base_backoff=1.0,
        jitter=0.5,
        urlopen_fn=fake_urlopen,
        sleep_fn=sleeps.append,
        rng=random.Random(0),
    )

    assert downloaded is True
    assert attempts == [15.0, 15.0, 15.0, 15.0, 15.0]
    assert len(sleeps) == 4
    # Backoff follows base * 2**(attempt-1) + [0, jitter]
    assert 1.0 <= sleeps[0] <= 1.5
    assert 2.0 <= sleeps[1] <= 2.5
    assert 4.0 <= sleeps[2] <= 4.5
    assert 8.0 <= sleeps[3] <= 8.5

    assert dest.read_bytes() == good_payload
    assert list(tmp_path.glob("*.part")) == []


@pytest.mark.parametrize("status_code", [404, 401, 403])
def test_non_retryable_http_errors_fail_fast(tmp_path: Path, status_code: int) -> None:
    url = "https://example.test/models/missing.onnx"
    dest = tmp_path / "missing.onnx"
    calls = 0
    sleeps: list[float] = []

    def fake_urlopen(_req: Any, timeout: float) -> Any:
        nonlocal calls
        calls += 1
        raise _http_error(url, status_code, "client error")

    with pytest.raises(fetch_models.NonRetryableDownloadError, match=f"HTTP {status_code}"):
        fetch_models.fetch_model(
            url,
            dest,
            _sha256_hex(b"anything"),
            max_attempts=5,
            urlopen_fn=fake_urlopen,
            sleep_fn=sleeps.append,
        )

    assert calls == 1
    assert sleeps == []
    assert not dest.exists()
    assert list(tmp_path.glob("*.part")) == []


@pytest.mark.parametrize("status_code", [408, 429, 502])
def test_retryable_http_status_codes_are_retried(tmp_path: Path, status_code: int) -> None:
    url = "https://example.test/models/retryable.onnx"
    dest = tmp_path / "retryable.onnx"
    payload = b"ok-after-retry"
    calls = 0
    sleeps: list[float] = []

    def fake_urlopen(_req: Any, timeout: float) -> Any:
        nonlocal calls
        calls += 1
        if calls == 1:
            raise _http_error(url, status_code, "transient")
        return _FakeResponse([payload], headers={"Content-Length": str(len(payload))})

    downloaded = fetch_models.fetch_model(
        url,
        dest,
        _sha256_hex(payload),
        max_attempts=3,
        urlopen_fn=fake_urlopen,
        sleep_fn=sleeps.append,
        rng=random.Random(1),
    )

    assert downloaded is True
    assert calls == 2
    assert len(sleeps) == 1
    assert dest.read_bytes() == payload
    assert list(tmp_path.glob("*.part")) == []


def test_content_length_mismatch_retries_and_cleans_part(tmp_path: Path) -> None:
    url = "https://example.test/models/truncated.onnx"
    dest = tmp_path / "truncated.onnx"
    payload = b"full-payload-bytes"
    calls = 0

    def fake_urlopen(_req: Any, timeout: float) -> Any:
        nonlocal calls
        calls += 1
        if calls == 1:
            return _FakeResponse([payload[:4]], headers={"Content-Length": str(len(payload))})
        return _FakeResponse([payload], headers={"Content-Length": str(len(payload))})

    downloaded = fetch_models.fetch_model(
        url,
        dest,
        _sha256_hex(payload),
        max_attempts=3,
        urlopen_fn=fake_urlopen,
        sleep_fn=lambda _s: None,
    )

    assert downloaded is True
    assert calls == 2
    assert dest.read_bytes() == payload
    assert list(tmp_path.glob("*.part")) == []


def test_attempt_wall_clock_timeout_catches_slow_drip_stall(tmp_path: Path) -> None:
    url = "https://example.test/models/slow.onnx"
    dest = tmp_path / "slow.onnx"
    payload = b"final-good-model"
    calls = 0
    now = [0.0]

    def fake_monotonic() -> float:
        return now[0]

    class _SlowResponse(_FakeResponse):
        def read(self, size: int = -1) -> bytes:
            now[0] += 5.0
            return super().read(size)

    def fake_urlopen(_req: Any, timeout: float) -> Any:
        nonlocal calls
        calls += 1
        if calls == 1:
            # 1 byte per 5s will exceed attempt_timeout=8.0s before finishing.
            return _SlowResponse([b"a", b"b", b"c"])
        return _FakeResponse([payload], headers={"Content-Length": str(len(payload))})

    downloaded = fetch_models.fetch_model(
        url,
        dest,
        _sha256_hex(payload),
        max_attempts=2,
        attempt_timeout=8.0,
        urlopen_fn=fake_urlopen,
        monotonic_fn=fake_monotonic,
        sleep_fn=lambda _s: None,
    )

    assert downloaded is True
    assert calls == 2
    assert dest.read_bytes() == payload
    assert list(tmp_path.glob("*.part")) == []


def test_existing_valid_file_is_skipped_and_corrupt_file_is_replaced(tmp_path: Path) -> None:
    valid_bytes = b"good-model-content"
    valid_sha = _sha256_hex(valid_bytes)
    valid_dest = tmp_path / "valid.onnx"
    valid_dest.write_bytes(valid_bytes)

    def fail_urlopen(*_args: Any, **_kwargs: Any) -> Any:
        raise AssertionError("should not download when existing file matches SHA-256")

    downloaded = fetch_models.fetch_model(
        "https://example.test/models/valid.onnx",
        valid_dest,
        valid_sha,
        urlopen_fn=fail_urlopen,
    )
    assert downloaded is False
    assert valid_dest.read_bytes() == valid_bytes

    corrupt_dest = tmp_path / "corrupt.onnx"
    corrupt_dest.write_bytes(b"corrupted-partial-garbage")
    replacement_bytes = b"clean-replacement-model"
    replacement_sha = _sha256_hex(replacement_bytes)
    calls = 0

    def replace_urlopen(_req: Any, timeout: float) -> Any:
        nonlocal calls
        calls += 1
        return _FakeResponse(
            [replacement_bytes],
            headers={"Content-Length": str(len(replacement_bytes))},
        )

    downloaded = fetch_models.fetch_model(
        "https://example.test/models/corrupt.onnx",
        corrupt_dest,
        replacement_sha,
        urlopen_fn=replace_urlopen,
        sleep_fn=lambda _s: None,
    )
    assert downloaded is True
    assert calls == 1
    assert corrupt_dest.read_bytes() == replacement_bytes
    assert list(tmp_path.glob("*.part")) == []


def test_end_to_end_local_http_server(tmp_path: Path) -> None:
    model_a = b"alpha-onnx-" * 10000
    model_b = b"beta-onnx-" * 5000
    files = {
        "/a.onnx": model_a,
        "/b.onnx": model_b,
    }
    request_counts = {"/a.onnx": 0, "/b.onnx": 0}

    class _Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            if self.path not in files:
                self.send_response(404)
                self.end_headers()
                return
            request_counts[self.path] += 1
            if self.path == "/a.onnx" and request_counts[self.path] == 1:
                self.send_response(503)
                self.end_headers()
                return
            body = files[self.path]
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, _format: str, *_args: Any) -> None:
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        sha_file = tmp_path / "model.sha256"
        sha_file.write_text(
            f"# local test manifest\n"
            f"{_sha256_hex(model_a)}  a.onnx\n"
            f"{_sha256_hex(model_b)}  b.onnx\n",
            encoding="utf-8",
        )
        out_dir = tmp_path / "models"
        urls = (
            f"http://127.0.0.1:{port}/a.onnx",
            f"http://127.0.0.1:{port}/b.onnx",
        )
        first_run = fetch_models.fetch_all_models(
            sha_file,
            out_dir,
            model_urls=urls,
            max_attempts=3,
            base_backoff=0.01,
            jitter=0.01,
        )
        assert first_run == {"a.onnx": "downloaded", "b.onnx": "downloaded"}
        assert request_counts == {"/a.onnx": 2, "/b.onnx": 1}
        assert (out_dir / "a.onnx").read_bytes() == model_a
        assert (out_dir / "b.onnx").read_bytes() == model_b
        assert list(out_dir.glob("*.part")) == []

        second_run = fetch_models.fetch_all_models(
            sha_file,
            out_dir,
            model_urls=urls,
            max_attempts=3,
        )
        assert second_run == {"a.onnx": "skipped", "b.onnx": "skipped"}
        assert request_counts == {"/a.onnx": 2, "/b.onnx": 1}
    finally:
        server.shutdown()
        server.server_close()
