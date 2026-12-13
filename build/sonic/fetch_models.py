#!/usr/bin/env python3
"""Resilient ONNX model downloader for the sonic-builder Docker stage.

Downloads the 12 MTG-UPF Essentia Discogs-EffNet ONNX models using Python 3.11
stdlib only, with per-read socket timeouts, per-attempt wall-clock deadlines,
exponential backoff with jitter, Content-Length and incremental SHA-256
verification, and atomic file placement.
"""

from __future__ import annotations

import argparse
from collections.abc import Callable, Mapping, Sequence
import hashlib
import http.client
import math
import os
from pathlib import Path
import random
import sys
import time
from typing import Any
import urllib.error
import urllib.parse
import urllib.request

BASE_URL = "https://essentia.upf.edu/models"

MODEL_URLS: tuple[str, ...] = (
    f"{BASE_URL}/feature-extractors/discogs-effnet/discogs-effnet-bsdynamic-1.onnx",
    f"{BASE_URL}/classification-heads/voice_instrumental/voice_instrumental-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/danceability/danceability-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/mood_acoustic/mood_acoustic-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/mood_aggressive/mood_aggressive-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/mood_relaxed/mood_relaxed-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/mood_happy/mood_happy-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/mood_sad/mood_sad-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/mood_party/mood_party-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/engagement/engagement_regression-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/approachability/approachability_regression-discogs-effnet-1.onnx",
    f"{BASE_URL}/classification-heads/mtg_jamendo_moodtheme/mtg_jamendo_moodtheme-discogs-effnet-1.onnx",
)

CHUNK_SIZE = 64 * 1024
DEFAULT_MAX_ATTEMPTS = 5
DEFAULT_SOCKET_TIMEOUT = 30.0
DEFAULT_ATTEMPT_TIMEOUT = 180.0
DEFAULT_BASE_BACKOFF = 1.0
DEFAULT_JITTER = 0.5
RETRYABLE_HTTP_CODES = frozenset({408, 429})
HEX_CHARS = frozenset("0123456789abcdefABCDEF")
USER_AGENT = "soulbeet-model-fetcher/1.0"


class DownloadError(RuntimeError):
    """Base error for model download failures."""


class RetryableDownloadError(DownloadError):
    """Transient download or integrity error that can be retried."""


class SizeMismatchError(RetryableDownloadError):
    """Downloaded byte count did not match Content-Length."""


class ChecksumMismatchError(RetryableDownloadError):
    """Downloaded SHA-256 digest did not match the manifest."""


class NonRetryableDownloadError(DownloadError):
    """Permanent download error that should fail fast without retrying."""


def is_retryable_http_status(status: int) -> bool:
    """Return True for transient HTTP status codes (408, 429, 5xx)."""
    return status in RETRYABLE_HTTP_CODES or 500 <= status < 600


def _url_filename(url: str) -> str:
    path = urllib.parse.urlparse(url).path
    name = os.path.basename(path)
    if not name or name in (".", ".."):
        raise ValueError(f"cannot determine filename from URL: {url!r}")
    return name


def parse_sha256_file(path: Path) -> dict[str, str]:
    """Parse `<sha256>  <filename>` entries, ignoring blank lines and `#` comments."""
    checksums: dict[str, str] = {}
    text = path.read_text(encoding="utf-8")
    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split(None, 1)
        if len(parts) != 2:
            raise ValueError(f"{path}:{line_no}: malformed sha256 line: {raw_line!r}")
        digest, raw_name = parts
        filename = raw_name.strip()
        if filename.startswith("*"):
            filename = filename[1:]
        if len(digest) != 64 or not all(ch in HEX_CHARS for ch in digest):
            raise ValueError(f"{path}:{line_no}: invalid sha256 digest: {digest!r}")
        if not filename or "/" in filename or "\\" in filename or filename in (".", ".."):
            raise ValueError(f"{path}:{line_no}: invalid model filename: {filename!r}")
        if filename in checksums:
            raise ValueError(f"{path}:{line_no}: duplicate entry for {filename!r}")
        checksums[filename] = digest.lower()
    return checksums


def validate_manifest_coverage(
    expected_checksums: Mapping[str, str],
    model_urls: Sequence[str] = MODEL_URLS,
) -> list[tuple[str, str, str]]:
    """Assert exact 1:1 filename coverage between model_urls and expected_checksums."""
    url_by_name: dict[str, str] = {}
    ordered_names: list[str] = []
    for url in model_urls:
        name = _url_filename(url)
        if name in url_by_name:
            raise ValueError(f"duplicate filename in model URLs: {name!r}")
        url_by_name[name] = url
        ordered_names.append(name)

    url_names = set(url_by_name.keys())
    sha_names = set(expected_checksums.keys())
    missing_from_sha = sorted(url_names - sha_names)
    extra_in_sha = sorted(sha_names - url_names)
    if missing_from_sha or extra_in_sha:
        details: list[str] = []
        if missing_from_sha:
            details.append(f"missing from sha256 manifest: {missing_from_sha}")
        if extra_in_sha:
            details.append(f"extra in sha256 manifest: {extra_in_sha}")
        raise ValueError("model manifest mismatch: " + "; ".join(details))

    return [(name, url_by_name[name], expected_checksums[name]) for name in ordered_names]


def compute_file_sha256(path: Path, chunk_size: int = CHUNK_SIZE) -> str:
    """Compute the lowercase hex SHA-256 digest of a file."""
    hasher = hashlib.sha256()
    with open(path, "rb") as fh:
        while True:
            chunk = fh.read(chunk_size)
            if not chunk:
                break
            hasher.update(chunk)
    return hasher.hexdigest().lower()


def _parse_content_length(headers: Any, url: str) -> int | None:
    if headers is None:
        return None
    raw_len = headers.get("Content-Length")
    if raw_len is None and isinstance(headers, Mapping):
        for key, value in headers.items():
            if str(key).lower() == "content-length":
                raw_len = value
                break
    if raw_len is None:
        return None
    try:
        expected_size = int(str(raw_len).strip())
    except ValueError as exc:
        raise SizeMismatchError(
            f"invalid Content-Length header {raw_len!r} for {url}"
        ) from exc
    if expected_size < 0:
        raise SizeMismatchError(
            f"negative Content-Length header {expected_size} for {url}"
        )
    return expected_size


def download_once(
    url: str,
    dest_path: Path,
    expected_sha256: str,
    *,
    socket_timeout: float = DEFAULT_SOCKET_TIMEOUT,
    attempt_timeout: float = DEFAULT_ATTEMPT_TIMEOUT,
    urlopen_fn: Callable[..., Any] = urllib.request.urlopen,
    monotonic_fn: Callable[[], float] = time.monotonic,
    chunk_size: int = CHUNK_SIZE,
) -> int:
    """Stream one download attempt to `<dest>.part`, verify size and SHA-256, and replace atomically."""
    part_path = dest_path.with_name(f"{dest_path.name}.part")
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": USER_AGENT,
            "Accept-Encoding": "identity",
        },
    )
    deadline = monotonic_fn() + attempt_timeout
    req_timeout = min(socket_timeout, attempt_timeout)

    try:
        with urlopen_fn(req, timeout=req_timeout) as resp:
            expected_size = _parse_content_length(getattr(resp, "headers", None), url)
            hasher = hashlib.sha256()
            bytes_written = 0

            with open(part_path, "wb") as out_fh:
                while True:
                    if monotonic_fn() > deadline:
                        raise TimeoutError(
                            f"attempt deadline ({attempt_timeout}s) exceeded while reading {dest_path.name}"
                        )
                    chunk = resp.read(chunk_size)
                    if monotonic_fn() > deadline:
                        raise TimeoutError(
                            f"attempt deadline ({attempt_timeout}s) exceeded while reading {dest_path.name}"
                        )
                    if not chunk:
                        break
                    out_fh.write(chunk)
                    hasher.update(chunk)
                    bytes_written += len(chunk)

        if expected_size is not None and bytes_written != expected_size:
            raise SizeMismatchError(
                f"Content-Length mismatch for {dest_path.name}: "
                f"expected {expected_size} bytes, got {bytes_written}"
            )

        actual_sha256 = hasher.hexdigest().lower()
        if actual_sha256 != expected_sha256.lower():
            raise ChecksumMismatchError(
                f"SHA-256 mismatch for {dest_path.name}: "
                f"expected {expected_sha256.lower()}, got {actual_sha256}"
            )

        os.replace(part_path, dest_path)
        return bytes_written
    except BaseException:
        try:
            part_path.unlink()
        except FileNotFoundError:
            pass
        raise


def fetch_model(
    url: str,
    dest_path: Path,
    expected_sha256: str,
    *,
    max_attempts: int = DEFAULT_MAX_ATTEMPTS,
    socket_timeout: float = DEFAULT_SOCKET_TIMEOUT,
    attempt_timeout: float = DEFAULT_ATTEMPT_TIMEOUT,
    base_backoff: float = DEFAULT_BASE_BACKOFF,
    jitter: float = DEFAULT_JITTER,
    urlopen_fn: Callable[..., Any] = urllib.request.urlopen,
    sleep_fn: Callable[[float], None] = time.sleep,
    monotonic_fn: Callable[[], float] = time.monotonic,
    rng: random.Random | None = None,
    chunk_size: int = CHUNK_SIZE,
) -> bool:
    """Download a single model with retries. Returns True if downloaded, False if skipped."""
    if max_attempts < 1:
        raise ValueError(f"max_attempts must be >= 1, got {max_attempts}")

    if dest_path.is_file():
        existing_digest = compute_file_sha256(dest_path, chunk_size=chunk_size)
        if existing_digest == expected_sha256.lower():
            print(f"[fetch_models] skip (valid): {dest_path.name}", flush=True)
            return False
        print(
            f"[fetch_models] existing file checksum mismatch, re-downloading: {dest_path.name}",
            file=sys.stderr,
            flush=True,
        )

    rand = rng if rng is not None else random.Random()
    last_exc: Exception | None = None

    for attempt in range(1, max_attempts + 1):
        try:
            size = download_once(
                url,
                dest_path,
                expected_sha256,
                socket_timeout=socket_timeout,
                attempt_timeout=attempt_timeout,
                urlopen_fn=urlopen_fn,
                monotonic_fn=monotonic_fn,
                chunk_size=chunk_size,
            )
            print(
                f"[fetch_models] ok ({size} bytes, attempt {attempt}/{max_attempts}): {dest_path.name}",
                flush=True,
            )
            return True
        except urllib.error.HTTPError as exc:
            try:
                exc.close()
            except Exception:
                pass
            if not is_retryable_http_status(exc.code):
                raise NonRetryableDownloadError(
                    f"non-retryable HTTP {exc.code} for {dest_path.name} ({url})"
                ) from exc
            last_exc = exc
        except (
            urllib.error.URLError,
            TimeoutError,
            OSError,
            http.client.HTTPException,
            RetryableDownloadError,
        ) as exc:
            last_exc = exc

        if attempt < max_attempts:
            delay = base_backoff * (2 ** (attempt - 1)) + rand.uniform(0.0, jitter)
            print(
                f"[fetch_models] retry {attempt}/{max_attempts} for {dest_path.name} "
                f"in {delay:.2f}s after error: {last_exc}",
                file=sys.stderr,
                flush=True,
            )
            sleep_fn(delay)

    raise DownloadError(
        f"failed to download {dest_path.name} from {url} after {max_attempts} attempts: {last_exc}"
    ) from last_exc


def fetch_all_models(
    sha256_file: Path,
    output_dir: Path,
    *,
    model_urls: Sequence[str] = MODEL_URLS,
    max_attempts: int = DEFAULT_MAX_ATTEMPTS,
    socket_timeout: float = DEFAULT_SOCKET_TIMEOUT,
    attempt_timeout: float = DEFAULT_ATTEMPT_TIMEOUT,
    base_backoff: float = DEFAULT_BASE_BACKOFF,
    jitter: float = DEFAULT_JITTER,
    urlopen_fn: Callable[..., Any] = urllib.request.urlopen,
    sleep_fn: Callable[[float], None] = time.sleep,
    monotonic_fn: Callable[[], float] = time.monotonic,
    rng: random.Random | None = None,
    chunk_size: int = CHUNK_SIZE,
) -> dict[str, str]:
    """Verify manifest coverage and fetch all models into output_dir."""
    expected_checksums = parse_sha256_file(sha256_file)
    manifest = validate_manifest_coverage(expected_checksums, model_urls=model_urls)
    output_dir.mkdir(parents=True, exist_ok=True)

    results: dict[str, str] = {}
    for filename, url, expected_sha256 in manifest:
        downloaded = fetch_model(
            url,
            output_dir / filename,
            expected_sha256,
            max_attempts=max_attempts,
            socket_timeout=socket_timeout,
            attempt_timeout=attempt_timeout,
            base_backoff=base_backoff,
            jitter=jitter,
            urlopen_fn=urlopen_fn,
            sleep_fn=sleep_fn,
            monotonic_fn=monotonic_fn,
            rng=rng,
            chunk_size=chunk_size,
        )
        results[filename] = "downloaded" if downloaded else "skipped"
    return results


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Download and verify Essentia Discogs-EffNet ONNX models."
    )
    parser.add_argument(
        "--sha256-file",
        required=True,
        type=Path,
        help="Path to the model.sha256 checksum manifest.",
    )
    parser.add_argument(
        "--output-dir",
        required=True,
        type=Path,
        help="Destination directory for downloaded ONNX model files.",
    )
    parser.add_argument(
        "--max-attempts",
        type=int,
        default=DEFAULT_MAX_ATTEMPTS,
        help=f"Maximum download attempts per model (default: {DEFAULT_MAX_ATTEMPTS}).",
    )
    parser.add_argument(
        "--socket-timeout",
        type=float,
        default=DEFAULT_SOCKET_TIMEOUT,
        help=f"Per-read socket timeout in seconds (default: {DEFAULT_SOCKET_TIMEOUT}).",
    )
    parser.add_argument(
        "--attempt-timeout",
        type=float,
        default=DEFAULT_ATTEMPT_TIMEOUT,
        help=f"Per-attempt wall-clock deadline in seconds (default: {DEFAULT_ATTEMPT_TIMEOUT}).",
    )
    args = parser.parse_args(argv)
    if args.max_attempts < 1:
        parser.error("--max-attempts must be >= 1")
    if not (math.isfinite(args.socket_timeout) and args.socket_timeout > 0):
        parser.error("--socket-timeout must be a finite number > 0")
    if not (math.isfinite(args.attempt_timeout) and args.attempt_timeout > 0):
        parser.error("--attempt-timeout must be a finite number > 0")
    return args


def main(argv: Sequence[str] | None = None) -> int:
    args = parse_args(argv)
    try:
        fetch_all_models(
            sha256_file=args.sha256_file,
            output_dir=args.output_dir,
            max_attempts=args.max_attempts,
            socket_timeout=args.socket_timeout,
            attempt_timeout=args.attempt_timeout,
        )
    except Exception as exc:
        print(f"[fetch_models] ERROR: {exc}", file=sys.stderr, flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
