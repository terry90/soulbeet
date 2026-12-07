import json
import os
import shlex
import subprocess
import sys
from pathlib import Path

import pytest
import yaml

# Defined here, not imported from conftest: with tests/import in the same run,
# that module name is ambiguous.
HERE = Path(__file__).resolve().parent
CONFIGS = HERE / "configs"
REPO = HERE.parents[3]
REPO_PLUGINS = REPO / "beets_plugins"
FAKE_BEETS = HERE.parent / "fakebeets"


def errors_by_plugin(report):
    return {e["plugin"]: e["error"] for e in report["plugin_errors"]}


def tier_plugins(tier):
    env = (REPO / "build" / "tiers" / f"{tier}.env").read_text()
    for line in env.splitlines():
        if line.startswith("BEETS_PLUGINS="):
            return shlex.split(line.split("=", 1)[1])[0]
    raise AssertionError(f"no BEETS_PLUGINS in {tier}.env")


def test_shipped_config_is_clean(run_probe, tmp_path):
    cfg = yaml.safe_load((REPO / "beets_config.yaml").read_text())
    # Same templating as the Dockerfile does for the light tier.
    cfg["plugins"] = tier_plugins("light")
    cfg["pluginpath"] = [str(REPO_PLUGINS)]
    path = tmp_path / "shipped.yaml"
    path.write_text(yaml.safe_dump(cfg))

    report = run_probe(path)
    assert report["fatal"] is None
    assert "musicbrainz" in report["loaded"]
    assert "mbtwopass" in report["loaded"]
    assert report["plugin_errors"] == []
    assert "MusicBrainz" in report["metadata_sources"]
    assert report["data_source_penalty_sources"] == []
    assert report["pluginpath"] == [str(REPO_PLUGINS)]
    assert report["autotag"] is True
    assert report["import_hook"] is True
    assert report["user_config_path"] == str(run_probe.beetsdir / "config.yaml")


def test_empty_config_keeps_beets_default_plugins(run_probe):
    report = run_probe(CONFIGS / "empty.yaml")
    assert report["fatal"] is None
    assert report["metadata_sources"] == ["MusicBrainz"]


def test_missing_config_is_fatal(run_probe, tmp_path):
    report = run_probe(tmp_path / "missing.yaml")
    assert report["fatal"].startswith("configuration error:")


def test_user90_config_has_no_usable_source(run_probe):
    report = run_probe(CONFIGS / "user90.yaml")
    assert report["fatal"] is None
    # chroma loads, but it looks up through MusicBrainz, which is not loaded.
    assert report["metadata_sources"] == ["Acoustid"]
    assert "not recognized" in errors_by_plugin(report)["fetchart"]


def test_musicbrainz_with_mbpseudo_is_fatal(run_probe):
    report = run_probe(CONFIGS / "mbpseudo.yaml")
    assert report["fatal"] is not None


@pytest.mark.skipif(os.geteuid() == 0, reason="root reads files regardless of mode")
def test_unreadable_base_config_is_fatal(run_probe):
    base = run_probe.beetsdir / "config.yaml"
    base.write_text("plugins: musicbrainz\n")
    base.chmod(0)
    try:
        report = run_probe(CONFIGS / "base_ok.yaml")
    finally:
        base.chmod(0o644)
    assert report["fatal"] is not None


def test_mbtwopass_without_pluginpath_fails_to_load(run_probe):
    report = run_probe(CONFIGS / "mbtwopass.yaml")
    assert "No module named" in errors_by_plugin(report)["mbtwopass"]


def test_mbtwopass_with_pluginpath_loads(run_probe, tmp_path):
    path = tmp_path / "mbtwopass.yaml"
    path.write_text(
        (CONFIGS / "mbtwopass.yaml").read_text()
        + yaml.safe_dump({"pluginpath": [str(REPO_PLUGINS)]})
    )
    report = run_probe(path)
    assert report["fatal"] is None
    assert report["plugin_errors"] == []
    assert "mbtwopass" in report["loaded"]


def test_mbenrich_without_pluginpath_fails_to_load(run_probe, tmp_path):
    path = tmp_path / "mbenrich.yaml"
    path.write_text(yaml.safe_dump({"plugins": "musicbrainz mbenrich"}))
    report = run_probe(path)
    assert "No module named" in errors_by_plugin(report)["mbenrich"]


def test_mbenrich_with_pluginpath_loads(run_probe, tmp_path):
    path = tmp_path / "mbenrich.yaml"
    path.write_text(
        yaml.safe_dump(
            {
                "plugins": "musicbrainz mbenrich",
                "pluginpath": [str(REPO_PLUGINS)],
            }
        )
    )
    report = run_probe(path)
    assert report["fatal"] is None
    assert report["plugin_errors"] == []
    assert "mbenrich" in report["loaded"]


def test_full_tier_enables_mbenrich_between_embedart_and_lastgenre():
    plugins = tier_plugins("full").split()
    assert "mbenrich" in plugins
    assert "embedart" in plugins
    assert "lastgenre" in plugins
    assert plugins.index("embedart") < plugins.index("mbenrich")
    assert plugins.index("mbenrich") < plugins.index("lastgenre")


def test_chroma_alone_reports_only_acoustid(run_probe):
    report = run_probe(CONFIGS / "chroma.yaml")
    assert report["metadata_sources"] == ["Acoustid"]


def test_discogs_without_token_still_gives_one_json_line(run_probe):
    report = run_probe(
        CONFIGS / "discogs.yaml", env={"HTTPS_PROXY": "http://127.0.0.1:9"}
    )
    assert "discogs" in errors_by_plugin(report)


def test_a_plugin_prompting_on_stdout_does_not_corrupt_the_report(run_probe, tmp_path):
    path = tmp_path / "noisy.yaml"
    path.write_text(
        yaml.safe_dump(
            {"plugins": ["musicbrainz", "noisy"], "pluginpath": [str(HERE / "plugins")]}
        )
    )
    report = run_probe(path)
    assert report["fatal"] is None
    assert "stdin stream ended" in errors_by_plugin(report)["noisy"]


def test_autotag_off_is_reported(run_probe):
    report = run_probe(CONFIGS / "autotag_off.yaml")
    assert report["autotag"] is False


def test_pluginpath_is_reported_after_a_fatal_error(run_probe, tmp_path):
    path = tmp_path / "fatal_with_pluginpath.yaml"
    path.write_text(
        (CONFIGS / "mbpseudo.yaml").read_text()
        + yaml.safe_dump({"pluginpath": [str(REPO_PLUGINS)]})
    )
    report = run_probe(path)
    assert report["fatal"] is not None
    assert report["pluginpath"] == [str(REPO_PLUGINS)]


def test_a_bad_value_read_after_load_is_a_configuration_error(run_probe, tmp_path):
    path = tmp_path / "bad_autotag.yaml"
    path.write_text(yaml.safe_dump({"plugins": "musicbrainz", "import": {"autotag": [1, 2]}}))
    report = run_probe(path)
    assert report["fatal"].startswith("configuration error:"), report["fatal"]


def test_import_hook_is_reported_after_a_fatal_error(run_probe, tmp_path):
    report = run_probe(tmp_path / "missing.yaml")
    assert report["fatal"] is not None
    assert report["import_hook"] is True


@pytest.mark.parametrize("layout", ["1.6", "2.6", "moved"])
def test_beets_without_the_hook_has_no_import_hook(run_probe, layout):
    report = run_probe(CONFIGS / "empty.yaml", env={"PYTHONPATH": str(FAKE_BEETS / layout)})
    assert report["import_hook"] is False


def test_plugin_init_error_is_captured_with_real_plugin_name(run_probe, tmp_path):
    plugins_dir = tmp_path / "plugins"
    plugins_dir.mkdir()
    (plugins_dir / "crashinit.py").write_text(
        "from beets.plugins import BeetsPlugin\n"
        "class CrashInitPlugin(BeetsPlugin):\n"
        "    def __init__(self):\n"
        "        super().__init__()\n"
        "        raise RuntimeError('boom during init')\n"
    )
    cfg = tmp_path / "crashinit.yaml"
    cfg.write_text(
        yaml.safe_dump(
            {
                "plugins": ["musicbrainz", "crashinit"],
                "pluginpath": [str(plugins_dir)],
            }
        )
    )
    report = run_probe(cfg)
    assert report["fatal"] is None
    assert "MusicBrainz" in report["metadata_sources"]
    assert "boom during init" in errors_by_plugin(report)["crashinit"]


def test_replaygain_ffmpeg_missing_reports_plugin_error(run_probe, tmp_path):
    cfg = tmp_path / "rg.yaml"
    cfg.write_text(
        yaml.safe_dump(
            {
                "plugins": ["musicbrainz", "replaygain"],
                "replaygain": {"backend": "ffmpeg"},
            }
        )
    )
    report = run_probe(cfg, env={"PATH": ""})
    assert report["fatal"] is None
    assert "MusicBrainz" in report["metadata_sources"]
    assert "ffmpeg" in errors_by_plugin(report)["replaygain"].lower()


def test_non_plugin_names_like_imagemagick_and_pillow_report_plugin_errors(
    run_probe, tmp_path
):
    cfg = tmp_path / "nonplugins.yaml"
    cfg.write_text(
        yaml.safe_dump({"plugins": ["musicbrainz", "imagemagick", "pillow"]})
    )
    report = run_probe(cfg)
    assert report["fatal"] is None
    assert "MusicBrainz" in report["metadata_sources"]
    errs = errors_by_plugin(report)
    assert "imagemagick" in errs
    assert "pillow" in errs


def test_probe_reuses_instances_and_ignores_non_string_cls_name(run_probe, tmp_path):
    plugins_dir = tmp_path / "plugins"
    plugins_dir.mkdir()
    counter_file = tmp_path / "init_count.txt"
    (plugins_dir / "countok.py").write_text(
        "from pathlib import Path\n"
        "from beets.plugins import BeetsPlugin\n"
        "class CountOkPlugin(BeetsPlugin):\n"
        "    def __init__(self):\n"
        "        super().__init__()\n"
        f"        p = Path({str(counter_file)!r})\n"
        "        n = int(p.read_text()) if p.exists() else 0\n"
        "        p.write_text(str(n + 1))\n"
    )
    (plugins_dir / "badnamecrash.py").write_text(
        "from beets.plugins import BeetsPlugin\n"
        "class BadNameCrashPlugin(BeetsPlugin):\n"
        "    name = property(lambda self: 'badnamecrash')\n"
        "    def __init__(self):\n"
        "        raise RuntimeError('non-string name descriptor crash')\n"
    )
    cfg = tmp_path / "reuse.yaml"
    cfg.write_text(
        yaml.safe_dump(
            {
                "plugins": ["musicbrainz", "countok", "badnamecrash"],
                "pluginpath": [str(plugins_dir)],
            }
        )
    )
    report = run_probe(cfg)
    assert report["fatal"] is None
    assert "MusicBrainz" in report["metadata_sources"]
    assert "countok" in report["loaded"]
    # CountOkPlugin must only be instantiated once (reused from plugins._instances).
    assert counter_file.read_text() == "1"
    errs = errors_by_plugin(report)
    assert "badnamecrash" in errs
    assert "non-string name descriptor crash" in errs["badnamecrash"]


def test_shipped_config_medium_tier_has_no_data_source_penalty(run_probe, tmp_path):
    cfg = yaml.safe_load((REPO / "beets_config.yaml").read_text())
    cfg["plugins"] = tier_plugins("medium")
    cfg["pluginpath"] = [str(REPO_PLUGINS)]
    path = tmp_path / "shipped-medium.yaml"
    path.write_text(yaml.safe_dump(cfg))

    report = run_probe(path)
    assert report["fatal"] is None
    assert report["plugin_errors"] == []
    assert set(report["metadata_sources"]) == {"Acoustid", "MusicBrainz"}
    assert report["data_source_penalty_sources"] == []


def test_custom_config_chroma_and_musicbrainz_flags_data_source_penalty(
    run_probe, tmp_path
):
    cfg = tmp_path / "custom-medium.yaml"
    cfg.write_text(yaml.safe_dump({"plugins": "chroma musicbrainz"}))

    report = run_probe(cfg)
    assert report["fatal"] is None
    assert set(report["metadata_sources"]) == {"Acoustid", "MusicBrainz"}
    assert report["data_source_penalty_sources"] == ["MusicBrainz"]


def test_custom_config_zeroing_weight_or_penalty_clears_data_source_warning(
    run_probe, tmp_path
):
    weight_zero = tmp_path / "weight-zero.yaml"
    weight_zero.write_text(
        yaml.safe_dump(
            {
                "plugins": "chroma musicbrainz",
                "match": {"distance_weights": {"data_source": 0.0}},
            }
        )
    )
    report_w = run_probe(weight_zero)
    assert report_w["fatal"] is None
    assert report_w["data_source_penalty_sources"] == []

    penalty_zero = tmp_path / "penalty-zero.yaml"
    penalty_zero.write_text(
        yaml.safe_dump(
            {
                "plugins": "chroma musicbrainz",
                "musicbrainz": {"data_source_mismatch_penalty": 0.0},
            }
        )
    )
    report_p = run_probe(penalty_zero)
    assert report_p["fatal"] is None
    assert report_p["data_source_penalty_sources"] == []


def test_invalid_data_source_weight_type_is_fatal(run_probe, tmp_path):
    bad_weight = tmp_path / "bad-weight.yaml"
    bad_weight.write_text(
        yaml.safe_dump(
            {
                "plugins": "chroma musicbrainz",
                "match": {"distance_weights": {"data_source": "0.0"}},
            }
        )
    )
    report = run_probe(bad_weight)
    assert report["fatal"] is not None
    assert report["fatal"].startswith("configuration error:"), report["fatal"]


def test_shipped_config_medium_tier_scores_clean_album_and_singleton_as_strong(
    tmp_path,
):
    """Regression test for beets 2.11+ data_source mismatch penalty when chroma
    and musicbrainz are both enabled."""
    measure_script = """
import json, optparse, sys
import beets.ui as ui
from beets import metadata_plugins, plugins
from beets.autotag.distance import distance as album_distance, track_distance
from beets.autotag.hooks import AlbumInfo, AlbumMatch, TrackInfo, TrackMatch
from beets.autotag.match import _recommendation
from beets.library import Item

ui._configure(optparse.Values({"config": sys.argv[1]}))
plugins.load_plugins()

tracks = [
    TrackInfo(
        title=f"Track {i}",
        track_id=f"rec-{i}",
        artist="Test Artist",
        length=200.0,
        index=i,
        medium=1,
        medium_index=i,
        data_source="MusicBrainz",
    )
    for i in range(1, 4)
]
album_info = AlbumInfo(
    tracks=tracks,
    album="Test Album",
    album_id="rel-1",
    artist="Test Artist",
    artist_id="art-1",
    data_source="MusicBrainz",
    mediums=1,
)
items = [
    Item(
        artist="Test Artist",
        albumartist="Test Artist",
        album="Test Album",
        title=f"Track {i}",
        track=i,
        tracktotal=3,
        disc=1,
        disctotal=1,
        length=200.0,
    )
    for i in range(1, 4)
]
pairs = list(zip(items, tracks))
a_dist = album_distance(items, album_info, pairs)
a_rec = _recommendation([AlbumMatch(a_dist, album_info, dict(pairs), [], [])])

t_dist = track_distance(items[0], tracks[0], incl_artist=True)
t_rec = _recommendation([TrackMatch(t_dist, tracks[0], items[0])])

mb = next(
    p
    for p in metadata_plugins.find_metadata_source_plugins()
    if p.data_source == "MusicBrainz"
)
print(
    json.dumps(
        {
            "sources": [
                p.data_source for p in metadata_plugins.find_metadata_source_plugins()
            ],
            "album_dist": float(a_dist),
            "album_ds_penalty": (
                float(a_dist["data_source"]) if "data_source" in a_dist._penalties else 0.0
            ),
            "album_keys": list(a_dist.keys()),
            "album_rec": a_rec.name,
            "track_dist": float(t_dist),
            "track_ds_penalty": (
                float(t_dist["data_source"]) if "data_source" in t_dist._penalties else 0.0
            ),
            "track_keys": list(t_dist.keys()),
            "track_rec": t_rec.name,
            "mb_search_limit": mb.config["search_limit"].get(int),
        }
    )
)
"""

    def measure(cfg_path):
        home = tmp_path / f"home-{cfg_path.stem}"
        beetsdir = tmp_path / f"beetsdir-{cfg_path.stem}"
        home.mkdir()
        beetsdir.mkdir()
        env = dict(os.environ)
        env.update(
            HOME=str(home),
            BEETSDIR=str(beetsdir),
            NO_COLOR="1",
            HTTP_PROXY="http://127.0.0.1:9",
            HTTPS_PROXY="http://127.0.0.1:9",
        )
        out = subprocess.check_output(
            [sys.executable, "-P", "-c", measure_script, str(cfg_path)],
            env=env,
            cwd=tmp_path,
            text=True,
            timeout=60,
        )
        return json.loads(out.strip().splitlines()[-1])

    # Without the fix, chroma + musicbrainz pushes a clean album above 0.10.
    unfixed = tmp_path / "unfixed.yaml"
    unfixed.write_text(
        yaml.safe_dump(
            {"plugins": "chroma musicbrainz", "match": {"strong_rec_thresh": 0.10}}
        )
    )
    before = measure(unfixed)
    assert set(before["sources"]) == {"Acoustid", "MusicBrainz"}
    assert before["album_dist"] > 0.10
    assert "data_source" in before["album_keys"]
    assert before["album_rec"] != "strong"
    assert before["track_ds_penalty"] > 0.0

    # With shipped beets_config.yaml + medium tier plugins, penalty is 0.0 and both are strong.
    shipped = yaml.safe_load((REPO / "beets_config.yaml").read_text())
    shipped["plugins"] = tier_plugins("medium")
    shipped["pluginpath"] = [str(REPO_PLUGINS)]
    fixed = tmp_path / "fixed.yaml"
    fixed.write_text(yaml.safe_dump(shipped))
    after = measure(fixed)
    assert set(after["sources"]) == {"Acoustid", "MusicBrainz"}
    assert after["album_ds_penalty"] == 0.0
    assert "data_source" not in after["album_keys"]
    assert after["album_dist"] < 0.10
    assert after["album_rec"] == "strong"
    assert after["track_ds_penalty"] == 0.0
    assert "data_source" not in after["track_keys"]
    assert after["track_dist"] < 0.10
    assert after["track_rec"] == "strong"
    assert after["mb_search_limit"] == 20
