import os
import stat
import subprocess
import sys
from pathlib import Path

import beets
import beets.ui
import confuse.yaml_util as cyu
import pytest

CRATE = Path(__file__).resolve().parents[2]
REPO_ROOT = CRATE.parents[1]
MERGE_SRC = (CRATE / "src" / "beets" / "merge.py").read_text()


def run_merge(base: Path, overlay: Path, out: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-P", "-c", MERGE_SRC, str(base), str(overlay), str(out)],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=30,
    )


def test_overlay_merges_full_tier_config_and_passes_probe(tmp_path, run_probe):
    # Build a full-tier style base config matching Dockerfile's sed templating.
    base_template = (REPO_ROOT / "beets_config.yaml").read_text()
    full_env = (REPO_ROOT / "build" / "tiers" / "full.env").read_text()
    full_plugins = next(
        line.split("=", 1)[1].strip().strip('"')
        for line in full_env.splitlines()
        if line.startswith("BEETS_PLUGINS=")
    )
    # Use a subset of standard + bundled plugins guaranteed present in test venv.
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text(
        base_template.replace("plugins: musicbrainz", "plugins: musicbrainz info inline")
        .replace("/opt/beets-plugins", str(REPO_ROOT / "beets_plugins"))
    )
    assert "chroma" in full_plugins and "musicbrainz" in full_plugins

    overlay_cfg = tmp_path / "override.yaml"
    overlay_cfg.write_text(
        "paths:\n"
        "  default: %lower{$albumartist}/[$year] $album%aunique{}/$track $title\n"
        "match:\n"
        "  strong_rec_thresh: 0.25\n"
    )
    out_cfg = tmp_path / "merged.yaml"

    proc = run_merge(base_cfg, overlay_cfg, out_cfg)
    assert proc.returncode == 0, proc.stderr
    assert stat.S_IMODE(os.stat(out_cfg).st_mode) == 0o600

    merged = cyu.load_yaml(str(out_cfg))
    assert merged["plugins"] == "musicbrainz info inline"
    assert merged["match"]["strong_rec_thresh"] == 0.25
    assert merged["match"]["distance_weights"]["data_source"] == 0.0
    assert merged["musicbrainz"]["data_source_mismatch_penalty"] == 0.0
    assert merged["replaygain"]["backend"] == "ffmpeg"
    assert merged["replaygain"]["overwrite"] is True
    assert merged["import"]["copy"] is False
    assert merged["import"]["move"] is True
    assert merged["paths"]["default"] == (
        "%lower{$albumartist}/[$year] $album%aunique{}/$track $title"
    )
    assert list(merged["paths"].keys()) == [
        "comp:true disctotal:2..",
        "comp",
        "disctotal:2..",
        "default",
        "singleton",
    ]

    report = run_probe(out_cfg)
    assert report["fatal"] is None
    assert "musicbrainz" in report["loaded"]
    assert "info" in report["loaded"]
    assert "inline" in report["loaded"]
    assert "MusicBrainz" in report["metadata_sources"]


def test_paths_preserves_specificity_order_and_prepends_new_rules(tmp_path):
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text(
        "paths:\n"
        "  comp:true disctotal:2..: Compilations/$album/Disc $disc/$track $title\n"
        "  comp: Compilations/$album/$track $title\n"
        "  disctotal:2..: $albumartist/$album/Disc $disc/$track $title\n"
        "  default: $albumartist/$album/$track $title\n"
        "  singleton: Non-Album/$artist/$title\n"
    )
    overlay_cfg = tmp_path / "override.yaml"
    overlay_cfg.write_text(
        "paths:\n"
        "  albumtype:soundtrack: Soundtracks/$album/$track $title\n"
        "  genre:Classical: Classical/$composer/$album/$track $title\n"
        "  comp:true: Various/$album/$track $title\n"
        "  default: $albumartist/[$year] $album/$track $title\n"
    )
    out_cfg = tmp_path / "merged.yaml"

    proc = run_merge(base_cfg, overlay_cfg, out_cfg)
    assert proc.returncode == 0, proc.stderr

    merged = cyu.load_yaml(str(out_cfg))
    keys = list(merged["paths"].keys())
    assert keys == [
        "albumtype:soundtrack",
        "genre:Classical",
        "comp:true disctotal:2..",
        "comp:true",
        "disctotal:2..",
        "default",
        "singleton",
    ]
    assert merged["paths"]["comp:true"] == "Various/$album/$track $title"
    assert merged["paths"]["default"] == "$albumartist/[$year] $album/$track $title"

    # Verify beets parses the merged path formats in the expected order.
    beets.config.clear()
    try:
        beets.config.read(user=False, defaults=True)
        beets.config.set_file(str(out_cfg))
        formats = [q for q, _ in beets.ui.get_path_formats()]
    finally:
        beets.config.clear()
    assert formats.index("albumtype:soundtrack") < formats.index("comp:true disctotal:2..")
    assert formats.index("comp:true disctotal:2..") < formats.index("comp:true")


def test_commented_out_sections_preserve_base_mappings(tmp_path):
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text(
        "plugins: musicbrainz\n"
        "paths:\n"
        "  default: $albumartist/$album/$track $title\n"
        "match:\n"
        "  strong_rec_thresh: 0.10\n"
        "  distance_weights:\n"
        "    data_source: 0.0\n"
    )
    overlay_cfg = tmp_path / "override.yaml"
    overlay_cfg.write_text(
        "paths:\n"
        "  # default: $albumartist/[$year] $album/$track $title\n"
        "match:\n"
        "  strong_rec_thresh: 0.20\n"
        "  distance_weights:\n"
        "    # data_source: 0.5\n"
    )
    out_cfg = tmp_path / "merged.yaml"

    proc = run_merge(base_cfg, overlay_cfg, out_cfg)
    assert proc.returncode == 0, proc.stderr
    merged = cyu.load_yaml(str(out_cfg))
    assert merged["paths"]["default"] == "$albumartist/$album/$track $title"
    assert merged["match"]["strong_rec_thresh"] == 0.20
    assert merged["match"]["distance_weights"]["data_source"] == 0.0


def test_duplicate_path_aliases_honor_first_match_wins(tmp_path):
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text(
        "paths:\n"
        "  comp:true disctotal:2..: Compilations/$album/Disc $disc/$track $title\n"
        "  comp: Compilations/$album/$track $title\n"
        "  default: $albumartist/$album/$track $title\n"
    )
    overlay_cfg = tmp_path / "override.yaml"
    overlay_cfg.write_text(
        "paths:\n"
        "  comp:true: First/$album/$track $title\n"
        "  comp: Second/$album/$track $title\n"
    )
    out_cfg = tmp_path / "merged.yaml"

    proc = run_merge(base_cfg, overlay_cfg, out_cfg)
    assert proc.returncode == 0, proc.stderr
    merged = cyu.load_yaml(str(out_cfg))
    assert list(merged["paths"].keys()) == [
        "comp:true disctotal:2..",
        "comp:true",
        "default",
    ]
    assert merged["paths"]["comp:true"] == "First/$album/$track $title"


def test_non_mapping_paths_in_overlay_fails_cleanly(tmp_path):
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text("paths:\n  default: $albumartist/$album/$track $title\n")
    overlay_cfg = tmp_path / "override.yaml"
    overlay_cfg.write_text("paths: not-a-mapping\n")
    out_cfg = tmp_path / "merged.yaml"

    proc = run_merge(base_cfg, overlay_cfg, out_cfg)
    assert proc.returncode != 0
    assert "paths: expected a YAML mapping" in proc.stderr
    assert not out_cfg.exists()


def test_empty_and_comment_only_overlay_keeps_base_intact(tmp_path):
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text("plugins: musicbrainz\nimport:\n  copy: no\n  move: yes\n")
    overlay_cfg = tmp_path / "override.yaml"
    overlay_cfg.write_text("# comment only\n\n")
    out_cfg = tmp_path / "merged.yaml"

    proc = run_merge(base_cfg, overlay_cfg, out_cfg)
    assert proc.returncode == 0, proc.stderr
    merged = cyu.load_yaml(str(out_cfg))
    assert merged["plugins"] == "musicbrainz"
    assert merged["import"]["copy"] is False
    assert merged["import"]["move"] is True


def test_yaml_1_1_booleans_and_quoted_strings_round_trip(tmp_path):
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text("import:\n  copy: no\n  move: yes\n")
    overlay_cfg = tmp_path / "override.yaml"
    overlay_cfg.write_text(
        "import:\n"
        "  copy: on\n"
        "custom:\n"
        "  literal_yes: 'yes'\n"
        "  literal_no: 'no'\n"
        "  empty_val:\n"
    )
    out_cfg = tmp_path / "merged.yaml"

    proc = run_merge(base_cfg, overlay_cfg, out_cfg)
    assert proc.returncode == 0, proc.stderr
    merged = cyu.load_yaml(str(out_cfg))
    assert merged["import"]["copy"] is True
    assert merged["import"]["move"] is True
    assert merged["custom"]["literal_yes"] == "yes"
    assert isinstance(merged["custom"]["literal_yes"], str)
    assert merged["custom"]["literal_no"] == "no"
    assert isinstance(merged["custom"]["literal_no"], str)
    assert merged["custom"]["empty_val"] is None


def test_missing_or_invalid_overlay_fails_cleanly_without_writing_output(tmp_path):
    base_cfg = tmp_path / "base.yaml"
    base_cfg.write_text("plugins: musicbrainz\n")
    out_cfg = tmp_path / "merged.yaml"

    # Missing file
    missing = tmp_path / "does-not-exist.yaml"
    proc = run_merge(base_cfg, missing, out_cfg)
    assert proc.returncode != 0
    assert "does-not-exist.yaml" in proc.stderr
    assert not out_cfg.exists()

    # Syntax error
    bad_yaml = tmp_path / "bad.yaml"
    bad_yaml.write_text("match:\n  strong_rec_thresh: [unterminated\n")
    proc = run_merge(base_cfg, bad_yaml, out_cfg)
    assert proc.returncode != 0
    assert "bad.yaml" in proc.stderr
    assert not out_cfg.exists()

    # Top-level list instead of mapping
    not_map = tmp_path / "list.yaml"
    not_map.write_text("- musicbrainz\n- chroma\n")
    proc = run_merge(base_cfg, not_map, out_cfg)
    assert proc.returncode != 0
    assert "expected a YAML mapping at top level" in proc.stderr
    assert not out_cfg.exists()
