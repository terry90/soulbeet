#!/usr/bin/env python3
"""Prepare Google Play Store multi-locale release notes (whatsnew-*).

Generates `whatsnew-en-US` from CHANGELOG.md and copies any optional
version-scoped translated `whatsnew-<locale>` files from
`.github/play-whatsnew/<core-version>/` or `.github/play-whatsnew/<tag>/`.

Version scoping ensures stale translations from an earlier release are never
accidentally uploaded for a newer version. When no translated file is present
for a locale, Google Play automatically falls back to `en-US`.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

# Google Play Console locale tags corresponding to Soulbeet's launch locales.
PLAY_LOCALE_MAP: dict[str, str] = {
    "en": "en-US",
    "fr": "fr-FR",
    "de": "de-DE",
    "es": "es-ES",
    "ru": "ru-RU",
}

DEFAULT_PLAY_LOCALE = "en-US"
PLAY_MAX_CHARS = 500
PLAY_SAFE_LIMIT = 495
WHATSNEW_FILENAME_RE = re.compile(r"^whatsnew-([a-z]{2,3}(?:-[A-Za-z0-9]{2,4})?)$")


def core_version_from_tag(tag: str) -> str:
    """Return the X.Y.Z core version portion of a release tag."""
    return tag.lstrip("v").split("+")[0].split("-")[0]


def truncate_play_notes(notes: str, limit: int = PLAY_SAFE_LIMIT) -> str:
    """Truncate Play Store release notes cleanly within the character budget."""
    text = notes.strip()
    if len(text) <= limit:
        return text
    cut = text[: limit - 3]
    if " " in cut:
        cut = cut.rsplit(" ", 1)[0]
    return cut.rstrip(" ,;:-") + "..."


def _extract_section_lines(section_body: list[str]) -> list[str]:
    out: list[str] = []
    for raw in section_body:
        s = raw.strip()
        if not s or s.startswith("["):
            continue
        s = re.sub(r"^###\s+", "", s)
        s = s.replace("**", "").replace("`", "")
        out.append(s)
    return out


def extract_changelog_notes(changelog_path: Path, tag: str) -> str:
    """Extract and format English release notes for `tag` from CHANGELOG.md."""
    core = core_version_from_tag(tag)
    chosen: list[str] = []
    try:
        text = changelog_path.read_text(encoding="utf-8")
        sections = re.split(r"(?m)^## ", text)[1:]
        parsed: list[tuple[str, list[str]]] = []
        for sec in sections:
            sec_lines = sec.splitlines()
            heading = sec_lines[0].strip() if sec_lines else ""
            items = _extract_section_lines(sec_lines[1:])
            parsed.append((heading, items))
        # Prefer the section matching the tag's core version (e.g. "1.0.0 - ...").
        for heading, items in parsed:
            if core and heading.startswith(f"{core} ") and items:
                chosen = items
                break
        # Fall back to the first non-empty section (skipping an empty Unreleased header).
        if not chosen:
            for _heading, items in parsed:
                if items:
                    chosen = items
                    break
    except OSError:
        pass

    notes = "\n".join(chosen).strip() or f"Soulbeet {tag}".strip()
    return truncate_play_notes(notes)


def _collect_override_dirs(source_dir: Path, tag: str) -> list[Path]:
    """Return candidate version-scoped override directories in ascending precedence."""
    dirs: list[Path] = []
    core = core_version_from_tag(tag)
    if core:
        core_dir = source_dir / core
        if core_dir.is_dir():
            dirs.append(core_dir)
    clean_tag = tag.strip()
    if clean_tag and clean_tag != core:
        tag_dir = source_dir / clean_tag
        if tag_dir.is_dir():
            dirs.append(tag_dir)
    return dirs


def prepare_whatsnew(
    *,
    tag: str,
    out_dir: Path,
    changelog_path: Path = Path("CHANGELOG.md"),
    source_dir: Path = Path(".github/play-whatsnew"),
    strict: bool = False,
) -> dict[str, Path]:
    """Generate `whatsnew-*` files in `out_dir` and return `{locale: path}`."""
    out_dir.mkdir(parents=True, exist_ok=True)
    # Remove any stale whatsnew-* files from previous runs in the output directory.
    for existing in out_dir.glob("whatsnew-*"):
        if existing.is_file():
            existing.unlink()

    notes_by_locale: dict[str, str] = {
        DEFAULT_PLAY_LOCALE: extract_changelog_notes(changelog_path, tag),
    }

    for candidate_dir in _collect_override_dirs(source_dir, tag):
        for path in sorted(candidate_dir.iterdir()):
            if not path.is_file():
                continue
            match = WHATSNEW_FILENAME_RE.match(path.name)
            if not match:
                if strict:
                    raise ValueError(
                        f"Invalid Play Store release notes filename: {path}"
                    )
                continue
            locale = match.group(1)
            raw = path.read_text(encoding="utf-8").strip()
            if not raw:
                continue
            if len(raw) > PLAY_MAX_CHARS:
                if strict:
                    raise ValueError(
                        f"{path} exceeds Google Play's {PLAY_MAX_CHARS}-character limit ({len(raw)} chars)"
                    )
                print(
                    f"Warning: {path} exceeds {PLAY_MAX_CHARS} chars ({len(raw)}); truncating.",
                    file=sys.stderr,
                )
                raw = truncate_play_notes(raw)
            notes_by_locale[locale] = raw

    written: dict[str, Path] = {}
    for locale, text in sorted(notes_by_locale.items()):
        dest = out_dir / f"whatsnew-{locale}"
        dest.write_text(text + "\n", encoding="utf-8")
        written[locale] = dest

    return written


def validate_source_dir(source_dir: Path) -> list[str]:
    """Validate any checked-in Play Store release note overrides under `source_dir`."""
    errors: list[str] = []
    if not source_dir.is_dir():
        return errors

    for entry in sorted(source_dir.rglob("*")):
        if not entry.is_file() or entry.name.startswith(".") or entry.name == "README.md":
            continue
        if not WHATSNEW_FILENAME_RE.match(entry.name):
            errors.append(
                f"{entry}: expected filename matching whatsnew-<BCP47> (e.g. whatsnew-fr-FR)"
            )
            continue
        text = entry.read_text(encoding="utf-8").strip()
        if not text:
            errors.append(f"{entry}: release notes file is empty")
            continue
        if len(text) > PLAY_MAX_CHARS:
            errors.append(
                f"{entry}: exceeds Google Play's {PLAY_MAX_CHARS}-character limit ({len(text)} chars)"
            )
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Prepare Google Play Store multi-locale whatsnew-* files."
    )
    parser.add_argument(
        "--tag",
        default="",
        help="Release tag (e.g. v1.1.0 or v1.1.0-beta-0).",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path("play-whatsnew"),
        help="Output directory passed to r0adkll/upload-google-play whatsNewDirectory.",
    )
    parser.add_argument(
        "--changelog",
        type=Path,
        default=Path("CHANGELOG.md"),
        help="Path to CHANGELOG.md.",
    )
    parser.add_argument(
        "--source-dir",
        type=Path,
        default=Path(".github/play-whatsnew"),
        help="Optional directory holding version-scoped whatsnew-<locale> translations.",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="Fail instead of warning/truncating on invalid override filenames or >500-char notes.",
    )
    parser.add_argument(
        "--check-source",
        action="store_true",
        help="Validate all checked-in files under --source-dir and exit without writing output.",
    )
    args = parser.parse_args(argv)

    if args.check_source:
        errors = validate_source_dir(args.source_dir)
        if errors:
            for err in errors:
                print(f"ERROR: {err}", file=sys.stderr)
            return 1
        return 0

    written = prepare_whatsnew(
        tag=args.tag,
        out_dir=args.out_dir,
        changelog_path=args.changelog,
        source_dir=args.source_dir,
        strict=args.strict,
    )
    for locale, path in written.items():
        content = path.read_text(encoding="utf-8").strip()
        print(f"=== {path} ({locale}, {len(content)} chars) ===")
        print(content)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
