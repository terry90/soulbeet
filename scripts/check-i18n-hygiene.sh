#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "[1/4] Validating localization catalogs, plurals, budgets, and formatters (soulbeet-i18n)..."
cargo test -p soulbeet-i18n --locked

echo "[2/4] Verifying Android strings.xml and locales_config.xml parity (i18n-sync --check)..."
cargo run -p i18n-sync --locked -- --check

echo "[3/4] Checking locale manifest hygiene and typography rules..."
python3 - <<'PY'
import json
from pathlib import Path
import sys

root = Path(".")
locales_dir = root / "locales"
manifest = json.loads((locales_dir / "locales.json").read_text(encoding="utf-8"))
declared = {entry["code"] for entry in manifest["locales"]}

errors: list[str] = []

for entry in sorted(locales_dir.iterdir()):
    if entry.is_dir() and entry.name != "_meta" and entry.name not in declared:
        errors.append(f"Directory '{entry}' exists under locales/ but is not declared in locales/locales.json")

for path in sorted(locales_dir.rglob("*.json")):
    text = path.read_text(encoding="utf-8")
    if "\u2014" in text:
        errors.append(f"{path}: contains forbidden em dash (U+2014); use commas, colons, or parentheses instead")

doc_path = root / "docs/localization.md"
if doc_path.is_file():
    if "\u2014" in doc_path.read_text(encoding="utf-8"):
        errors.append(f"{doc_path}: contains forbidden em dash (U+2014)")

if errors:
    for err in errors:
        print(f"ERROR: {err}", file=sys.stderr)
    sys.exit(1)

print(f"Locale hygiene OK ({len(declared)} locales declared: {', '.join(sorted(declared))}).")
PY

echo "[4/4] Validating Play Store release notes tooling..."
python3 scripts/prepare_play_whatsnew.py --check-source
python3 scripts/test_release.py

echo "All localization hygiene checks passed."
