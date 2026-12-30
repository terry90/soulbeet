import ast
import json
import os
import zipfile
from pathlib import Path

import pytest
import yaml

SRC = Path(__file__).resolve().parents[2] / "src" / "beets"
DRIVER_SRC = (SRC / "import.py").read_text()
PROBE_SRC = (SRC / "probe.py").read_text()
FAKE_BEETS = SRC.parents[1] / "tests" / "fakebeets"

WEAK = {"FAKESRC_MODE": "weak"}


def normalized(run, env):
    root = str(env.root)
    return (
        run.stdout.replace(root, "ROOT"),
        [line.replace(root, "ROOT") for line in run.runlog_lines],
    )


def one_track(env):
    return env.mp3(env.src / "one.mp3", artist="Zzqx Artist", title="Song Number 1")


@pytest.mark.parametrize("singleton", [False, True], ids=["album", "singleton"])
@pytest.mark.parametrize("mode", ["strong", "weak"])
def test_auto_decides_like_plain_beet(beets_env, plain_env, mode, singleton):
    env = {"FAKESRC_MODE": mode}
    for setup in (beets_env, plain_env):
        setup.album(setup.src)
    ours = beets_env.driver("auto", singleton=singleton, env=env)
    theirs = plain_env.plain(singleton=singleton, env=env)

    assert ours.code == theirs.code == 0, (ours, theirs)
    assert normalized(ours, beets_env) == normalized(theirs, plain_env)
    assert beets_env.music_files() == plain_env.music_files()
    assert beets_env.files_under(beets_env.src) == plain_env.files_under(
        plain_env.src
    )
    if mode == "weak":
        assert beets_env.music_files() == []
    else:
        assert len(beets_env.music_files()) == 2


def test_auto_records_a_skipped_album(beets_env):
    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", env=WEAK)

    assert run.runlog_lines == [f"skip {beets_env.src}"], run
    [task] = run.report["tasks"]
    assert task["paths"] == [str(beets_env.src)]
    assert task["album"] is True
    assert [c["id"] for c in task["candidates"]] == [
        "fake-a-w0",
        "fake-a-w1",
        "fake-a-w2",
    ]
    assert task["candidates"][0] == {
        "data_source": "FakeSrc",
        "id": "fake-a-w0",
        "artist": "Some Other Artist",
        "album": "Other Album 0",
        "year": None,
        "country": None,
        "disambig": None,
        "per_mille": 370,
        # Largest weighted penalty first.
        "differs": ["tracks", "artist", "album"],
        "track_count": 2,
        "matched": 2,
        "extra_items": 0,
    }
    assert run.report["pick_missing"] is False
    assert run.report["refused"] is None


def test_auto_records_a_skipped_track(beets_env):
    track = one_track(beets_env)
    run = beets_env.driver("auto", singleton=True, env=WEAK)

    assert run.runlog_lines == [f"skip {track}"], run
    [task] = run.report["tasks"]
    assert task["paths"] == [str(track)]
    assert task["album"] is False
    # In beets' order, best first.
    assert [c["id"] for c in task["candidates"]] == [
        "fake-t-w1",
        "fake-t-w0",
        "fake-t-w2",
    ]
    assert task["candidates"][0] == {
        "data_source": "FakeSrc",
        "id": "fake-t-w1",
        "artist": "Some Other Artist",
        "title": "Totally Different 1",
        "album": None,
        "year": None,
        "country": None,
        "disambig": None,
        "per_mille": 215,
        "differs": ["title", "length", "artist"],
        "length": 202,
    }
    assert run.report["pick_missing"] is False
    assert run.report["refused"] is None


def test_auto_records_an_applied_match(beets_env):
    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})

    assert "Match (100.0%)" in run.stdout, run
    [task] = run.report["tasks"]
    [candidate] = task["candidates"]
    assert candidate["id"] == "fake-a-1"
    assert candidate["per_mille"] == 1000
    assert candidate["differs"] == []
    assert len(beets_env.music_files()) == 2


@pytest.mark.parametrize("choice", ["auto", "asis"])
def test_a_file_a_download_client_is_still_writing_is_never_imported(beets_env, choice):
    beets_env.album(beets_env.src)
    # AirDC++ writes a file as <name>.dctmp next to where it lands, tags and all.
    partial = beets_env.mp3(
        beets_env.src / "03 - Song Number 3.mp3",
        artist="Zzqx Artist",
        albumartist="Zzqx Artist",
        album="Qzz Album",
        title="Song Number 3",
        tracknumber="3/3",
    )
    partial.rename(partial.with_name(partial.name + ".dctmp"))
    run = beets_env.driver(choice, env={"FAKESRC_MODE": "strong"})

    assert run.code == 0, run
    assert len(beets_env.music_files()) == 2, run
    assert not any("Song Number 3" in f for f in beets_env.music_files())


def test_a_replaced_duplicate_is_reported_with_the_file_it_replaced(beets_env):
    beets_env.album(beets_env.src)
    first = beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    assert first.report["duplicates"] == []
    old = sorted(str(beets_env.music / f) for f in beets_env.music_files())

    beets_env.album(beets_env.src)
    second = beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})

    [dup] = second.report["duplicates"]
    assert (dup["action"], sorted(dup["existing"])) == ("replaced", old), second
    assert any(line.startswith("duplicate-replace ") for line in second.runlog_lines)


def test_replaced_singletons_are_reported_with_the_tracks_they_replaced(beets_env):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", singleton=True, env={"FAKESRC_MODE": "strong"})
    old = sorted(str(beets_env.music / f) for f in beets_env.music_files())

    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", singleton=True, env={"FAKESRC_MODE": "strong"})

    assert [d["action"] for d in run.report["duplicates"]] == ["replaced", "replaced"], run
    assert [len(d["existing"]) for d in run.report["duplicates"]] == [1, 1]
    assert sorted(p for d in run.report["duplicates"] for p in d["existing"]) == old


def test_a_path_query_finds_the_one_file_at_that_path(beets_env):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    first = beets_env.music / beets_env.library()[0][4]

    def ids(path):
        rows = beets_env.ls("@@sb@@$id", f"path:{path}")
        return [row for row in rows if row.startswith("@@sb@@")]

    assert len(ids(first)) == 1
    assert len(ids(first.parent)) == 2


REPORTED_STATUS = {
    "duplicate-replace": "replaced",
    "duplicate-keep": "kept",
    "duplicate-skip": "skipped",
}


def import_twice(beets_env, duplicate_action):
    """The second import of one album under `duplicate_action`."""
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg["import"]["duplicate_action"] = duplicate_action
    beets_env.config.write_text(yaml.safe_dump(cfg))
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    beets_env.album(beets_env.src)
    return beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})


@pytest.mark.parametrize(
    "action,statuses,reported",
    [("skip", ["duplicate-skip"], ["skipped"]), ("keep", ["duplicate-keep"], ["kept"])],
)
def test_a_duplicate_decision_is_reported_as_beets_logged_it(
    beets_env, action, statuses, reported
):
    run = import_twice(beets_env, action)

    assert [line.split(" ", 1)[0] for line in run.runlog_lines] == statuses, run
    assert [d["action"] for d in run.report["duplicates"]] == reported, run


# How many times merge logs duplicate-keep depends on beets: 2.11 logs it twice
# and ends in a skip (fixture dup_merge/runlog.txt), 2.8 finds no duplicate of
# the merged task and imports it after one.
def test_a_merge_is_reported_as_the_keep_beets_logs(beets_env):
    run = import_twice(beets_env, "merge")

    statuses = [line.split(" ", 1)[0] for line in run.runlog_lines]
    assert statuses, run
    assert statuses[0] == "duplicate-keep", run
    actions = [d["action"] for d in run.report["duplicates"]]
    assert actions == [REPORTED_STATUS[s] for s in statuses if s in REPORTED_STATUS]
    assert set(actions) == {"kept"}, run


def test_a_skipped_duplicate_names_the_library_files_it_kept(beets_env):
    run = import_twice(beets_env, "skip")

    [dup] = run.report["duplicates"]
    assert dup["action"] == "skipped", run
    assert sorted(i["path"] for i in dup["existing"]) == sorted(
        str(beets_env.music / f) for f in beets_env.music_files()
    )
    assert run.report["items"] == []


def test_a_skip_run_leaves_the_library_alone_and_names_what_it_has(beets_env):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})  # the shipped duplicate_action: remove
    before = beets_env.ls("$id\t$path")

    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", duplicates="skip", env={"FAKESRC_MODE": "strong"})

    assert run.code == 0, run
    assert beets_env.ls("$id\t$path") == before
    [dup] = run.report["duplicates"]
    assert dup["action"] == "skipped", run
    assert sorted(f'{i["beets_id"]}\t{i["path"]}' for i in dup["existing"]) == sorted(before)
    assert all(i["match_per_mille"] is None for i in dup["existing"])
    assert run.report["items"] == []


def test_a_wanted_removal_is_reported_and_the_earlier_copy_kept(beets_env):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    old = sorted(str(beets_env.music / f) for f in beets_env.music_files())

    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", duplicates="report-removals", env={"FAKESRC_MODE": "strong"})

    [wanted] = run.report["duplicates"]
    assert wanted["action"] == "removal_wanted", run
    assert sorted(i["path"] for i in wanted["existing"]) == old
    assert all(i["artist"] and i["title"] and i["album"] for i in wanted["existing"])
    assert len(wanted["imported"]) == 2
    assert sorted(i["path"] for i in wanted["imported"]) == sorted(
        i["path"] for i in run.report["items"]
    )
    assert all(Path(p).exists() for p in old)
    assert len(beets_env.music_files()) == 4
    assert [line.split(" ", 1)[0] for line in run.runlog_lines] == ["duplicate-keep"]


def test_no_ids_are_reported_for_a_task_whose_files_did_not_reach_the_library(beets_env):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    old = sorted(str(beets_env.music / f) for f in beets_env.music_files())
    # The second album's folder (%aunique{}) would be made in the artist folder.
    artist = Path(old[0]).parent.parent
    beets_env.album(beets_env.src)
    artist.chmod(0o555)
    try:
        run = beets_env.driver("auto", duplicates="report-removals", env={"FAKESRC_MODE": "strong"})
    finally:
        artist.chmod(0o755)
    assert run.code != 0, run
    [wanted] = run.report["duplicates"]
    assert (wanted["action"], wanted["imported"]) == ("removal_wanted", []), run
    assert all(Path(p).exists() for p in old)


def test_library_items_outside_the_library_folder_are_not_reported_for_removal(beets_env):
    # Imported in place, so the earlier items lie outside the library folder, where beets'
    # remove would only drop them from its database (importer/tasks.py:281 in 2.11, :275 in 2.8).
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg["import"].update(copy=False, move=False)
    beets_env.config.write_text(yaml.safe_dump(cfg))
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    cfg["import"]["move"] = True
    beets_env.config.write_text(yaml.safe_dump(cfg))
    second = beets_env.root / "src2"
    beets_env.album(second)
    run = beets_env.driver("auto", sources=[second], duplicates="report-removals", env={"FAKESRC_MODE": "strong"})
    assert run.code == 0, run
    assert run.report["duplicates"] == [], run
    assert [line.split(" ", 1)[0] for line in run.runlog_lines] == ["duplicate-keep"]


@pytest.mark.parametrize("action", ["skip", "keep", "remove", "merge"])
@pytest.mark.parametrize("singleton", [False, True], ids=["album", "singleton"])
def test_a_replace_run_reports_every_duplicate_and_keeps_the_earlier_copy(
    beets_env, singleton, action
):
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg["import"]["duplicate_action"] = action
    beets_env.config.write_text(yaml.safe_dump(cfg))
    beets_env.album(beets_env.src)
    beets_env.driver("auto", singleton=singleton, env={"FAKESRC_MODE": "strong"})
    old = sorted(str(beets_env.music / f) for f in beets_env.music_files())

    beets_env.album(beets_env.src)
    run = beets_env.driver(
        "auto", singleton=singleton, duplicates="replace", env={"FAKESRC_MODE": "strong"}
    )

    wanted = run.report["duplicates"]
    assert [d["action"] for d in wanted] == ["removal_wanted"] * (2 if singleton else 1), run
    assert sum(len(d["imported"]) for d in wanted) == 2, run
    assert sorted(i["path"] for d in wanted for i in d["existing"]) == old
    assert all(Path(p).exists() for p in old)
    assert len(beets_env.music_files()) == 4


@pytest.mark.parametrize("action,reported", [("skip", ["skipped"]), ("keep", ["kept"])])
def test_reporting_removals_leaves_other_duplicate_actions_alone(beets_env, action, reported):
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg["import"]["duplicate_action"] = action
    beets_env.config.write_text(yaml.safe_dump(cfg))
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", duplicates="report-removals", env={"FAKESRC_MODE": "strong"})
    assert [d["action"] for d in run.report["duplicates"]] == reported, run


def test_moving_the_new_items_after_the_earlier_ones_are_gone_gives_them_their_paths(beets_env):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", duplicates="report-removals", env={"FAKESRC_MODE": "strong"})
    [wanted] = run.report["duplicates"]
    assert sorted(i["path"] for i in wanted["imported"]) != sorted(
        i["path"] for i in wanted["existing"]
    ), run
    for item in wanted["existing"]:
        os.remove(item["path"])
        beets_env.beet("remove", "-f", f"path:{item['path']}")
    ids = [i["id"] for i in wanted["imported"]]
    query = [part for i in ids for part in (f"id:{i}", ",")][:-1]
    beets_env.beet("move", *query)
    assert sorted(str(beets_env.music / f) for f in beets_env.music_files()) == sorted(
        i["path"] for i in wanted["existing"]
    )


# Sets duplicate_action back to remove once the run has begun, as a user's own
# plugin in /data/beets-plugins could.
RESET_TO_REMOVE = """
from beets import config
from beets.plugins import BeetsPlugin


class ResetDuplicates(BeetsPlugin):
    def __init__(self):
        super().__init__()
        self.register_listener("import_begin", self.reset)

    def reset(self, session):
        config["import"]["duplicate_action"] = "remove"
"""


@pytest.mark.parametrize(
    "duplicates, run_kind",
    [
        ("report-removals", "reports removals"),
        ("skip", "skips duplicates"),
        ("replace", "reports removals"),
    ],
)
@pytest.mark.parametrize("singleton", [False, True], ids=["album", "singleton"])
def test_beets_stops_before_deleting_in_a_run_that_keeps_the_library(
    beets_env, tmp_path, singleton, duplicates, run_kind
):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", singleton=singleton, env={"FAKESRC_MODE": "strong"})
    old = sorted(str(beets_env.music / f) for f in beets_env.music_files())
    before = beets_env.ls("$id\t$path")
    plugins = tmp_path / "user-plugins"
    plugins.mkdir()
    (plugins / "resetduplicates.py").write_text(RESET_TO_REMOVE)
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg["plugins"] += " resetduplicates"
    cfg["pluginpath"].append(str(plugins))
    beets_env.config.write_text(yaml.safe_dump(cfg))

    beets_env.album(beets_env.src)
    run = beets_env.driver(
        "auto",
        singleton=singleton,
        duplicates=duplicates,
        env={"FAKESRC_MODE": "strong"},
    )

    assert run.code != 0, run
    assert (
        f"soulbeet: beets was about to delete library files in a run that {run_kind}"
        in run.stderr
    ), run
    assert len(old) == 2
    assert all(Path(p).exists() for p in old)
    # beets stored the new items before it went to remove the earlier ones
    # (importer/stages.py _apply_choice, then manipulate_files), so only the
    # earlier ones are checked.
    assert set(before) <= set(beets_env.ls("$id\t$path"))


@pytest.mark.parametrize("singleton", [False, True], ids=["album", "singleton"])
def test_imported_items_are_reported_as_beets_stored_them(beets_env, singleton):
    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", singleton=singleton, env={"FAKESRC_MODE": "strong"})

    assert run.code == 0, run
    reported = sorted(
        (i["path"], i["recording_mbid"], i["artist"], i["title"], i["album"])
        for i in run.report["items"]
    )
    stored = sorted(
        (str(beets_env.music / path), trackid or None, artist, title, album)
        for title, artist, album, trackid, path in beets_env.library()
    )
    assert reported == stored
    assert len(reported) == 2


@pytest.mark.parametrize("singleton", [False, True], ids=["album", "singleton"])
def test_each_imported_item_names_its_id_release_album_and_match(beets_env, singleton):
    beets_env.album(beets_env.src)
    run = beets_env.driver("auto", singleton=singleton, env={"FAKESRC_MODE": "strong"})
    assert run.code == 0, run
    stored = sorted(beets_env.ls("$id\t$mb_albumid\t$album\t$path"))
    reported = sorted(f'{i["beets_id"]}\t{i["release_mbid"] or ""}\t{i["album"]}\t{i["path"]}'
                      for i in run.report["items"])
    assert reported == stored
    assert all(0 <= i["match_per_mille"] <= 1000 for i in run.report["items"])


def test_an_as_is_item_has_no_match(beets_env):
    one_track(beets_env)
    run = beets_env.driver("asis", singleton=True)
    assert [i["match_per_mille"] for i in run.report["items"]] == [None]


def test_an_automatic_run_records_each_files_own_tags(beets_env):
    one_track(beets_env)
    run = beets_env.driver("auto", singleton=True, env={"FAKESRC_MODE": "weak"})
    [task] = run.report["tasks"]
    assert task["files"] == [{"path": str(beets_env.src / "one.mp3"), "artist": "Zzqx Artist",
                              "title": "Song Number 1", "album": "", "track": None,
                              "length_secs": 2}]


def test_an_as_is_import_reports_its_items_without_a_recording(beets_env):
    one_track(beets_env)
    run = beets_env.driver("asis", singleton=True)

    assert run.code == 0, run
    [beets_id] = beets_env.ls("$id")
    assert run.report["items"] == [{
        "path": str(beets_env.music / "Zzqx Artist/Song Number 1.mp3"),
        "recording_mbid": None,
        "artist": "Zzqx Artist",
        "title": "Song Number 1",
        "beets_id": int(beets_id),
        "release_mbid": None,
        "album": "",
        "match_per_mille": None,
    }]


ASKED = "c0ffee00-0000-4000-8000-000000000001"


def asked_for(env, titles, finds=False, refuses=False, length=2, artist="Zzqx Artist"):
    """The environment of a source that knows ASKED as these songs, and what it
    was asked so far."""
    env.configure(plugins=("askedsrc",))
    knows = {"titles": titles, "artist": artist, "album": "Qzz Album", "length": length}
    log = env.root / "asked.txt"
    env_vars = {"ASKEDSRC_LOG": str(log), "ASKEDSRC_KNOWS": json.dumps(knows)}
    if finds:
        env_vars["ASKEDSRC_FINDS"] = "1"
    if refuses:
        env_vars["ASKEDSRC_REFUSES"] = "1"
    return env_vars, lambda: log.read_text().splitlines()


def test_the_recording_that_was_asked_for_is_taken_without_a_search(beets_env):
    one_track(beets_env)
    env, asked = asked_for(beets_env, ["Song Number 1"])
    run = beets_env.driver("auto", f"--asked-for={ASKED}", singleton=True, env=env)

    assert asked() == [f"track {ASKED}"], run
    assert [item["recording_mbid"] for item in run.report["items"]] == [ASKED]


def test_the_release_that_was_asked_for_is_taken_without_a_search(beets_env):
    beets_env.album(beets_env.src)
    env, asked = asked_for(beets_env, ["Song Number 1", "Song Number 2"])
    run = beets_env.driver("auto", f"--asked-for={ASKED}", env=env)

    assert asked() == [f"album {ASKED}"], run
    assert [item["release_mbid"] for item in run.report["items"]] == [ASKED] * 2


@pytest.mark.parametrize(
    "known",
    [
        {"titles": ["Another Song"]},
        {"titles": ["Song Number 1"], "artist": "Someone Different"},
        {"titles": ["Song Number 1"], "length": 200},
    ],
)
def test_a_wrong_file_never_gets_the_tags_of_what_was_asked_for(beets_env, known):
    track = one_track(beets_env)
    env, asked = asked_for(beets_env, **known)
    run = beets_env.driver("auto", f"--asked-for={ASKED}", singleton=True, env=env)

    assert asked() == [f"track {ASKED}", "search track"], run
    assert run.runlog_lines == [f"skip {track}"]
    # Its listener can still pick it.
    [task] = run.report["tasks"]
    assert {c["id"] for c in task["candidates"]} == {ASKED, "found-1"}
    distances = [c["per_mille"] for c in task["candidates"]]
    assert distances == sorted(distances, reverse=True)


def test_a_wrong_file_gets_what_the_search_finds_for_it(beets_env):
    one_track(beets_env)
    env, asked = asked_for(beets_env, ["Another Song"], finds=True)
    run = beets_env.driver("auto", f"--asked-for={ASKED}", singleton=True, env=env)

    assert asked() == [f"track {ASKED}", "search track"], run
    assert [item["recording_mbid"] for item in run.report["items"]] == ["found-1"]


@pytest.mark.parametrize(
    "title", ["A Long Way To The Harbor (Live)", "A Long Way To The Harbor - Live"]
)
@pytest.mark.parametrize("singleton", [True, False], ids=["singleton", "album"])
def test_another_version_of_a_song_is_searched_for_however_close_it_is(
    beets_env, title, singleton
):
    # beets forgives a word in brackets.
    beets_env.mp3(
        beets_env.src / "01.mp3", artist="Zzqx Artist", album="Qzz Album", title=title
    )
    env, asked = asked_for(beets_env, ["A Long Way To The Harbor"], finds=True)
    run = beets_env.driver("auto", f"--asked-for={ASKED}", singleton=singleton, env=env)

    kind = "track" if singleton else "album"
    assert asked() == [f"{kind} {ASKED}", f"search {kind}"], run
    assert [item["recording_mbid"] for item in run.report["items"]] == ["found-1"]


@pytest.mark.parametrize("title", ["Song Number 1 (feat. Somebody)", "Song Number 1 [2011 Remaster]"])
def test_a_guest_or_a_remaster_in_the_title_is_no_other_version(beets_env, title):
    beets_env.mp3(beets_env.src / "one.mp3", artist="Zzqx Artist", title=title)
    env, asked = asked_for(beets_env, ["Song Number 1"])
    run = beets_env.driver("auto", f"--asked-for={ASKED}", singleton=True, env=env)

    assert asked() == [f"track {ASKED}"], run


def test_an_album_that_misses_a_song_of_the_release_is_searched_for(beets_env):
    beets_env.album(beets_env.src)
    env, asked = asked_for(beets_env, [f"Song Number {i}" for i in (1, 2, 3)])
    run = beets_env.driver("auto", f"--asked-for={ASKED}", env=env)

    assert asked() == [f"album {ASKED}", "search album"], run
    assert run.report["items"] == []


def test_a_refused_lookup_of_what_was_asked_for_still_searches_and_is_logged(beets_env):
    one_track(beets_env)
    env, asked = asked_for(beets_env, ["Song Number 1"], refuses=True)
    run = beets_env.driver("auto", f"--asked-for={ASKED}", singleton=True, env=env)

    assert asked() == [f"track {ASKED}", "search track"], run
    assert "too many 503 error responses" in run.stderr
    assert run.report["items"] == []


@pytest.mark.parametrize(
    ("longer", "title", "taken"),
    [
        (12, "Song Number 1", ASKED),
        (200, "Song Number 1", "found-1"),
        (12, "Song Number 1 (Live)", "found-1"),
    ],
)
def test_a_search_that_finds_what_was_asked_for_goes_with_it_if_it_fits(
    beets_env, longer, title, taken
):
    one_track(beets_env)
    env, asked = asked_for(beets_env, [title], refuses=True, finds=True, length=longer)
    env["ASKEDSRC_FINDS_ASKED"] = ASKED
    run = beets_env.driver("auto", f"--asked-for={ASKED}", singleton=True, env=env)

    assert asked() == [f"track {ASKED}", "search track"], run
    assert [item["recording_mbid"] for item in run.report["items"]] == [taken], run


def test_pick_applies_a_weak_track_and_tags_it(beets_env):
    track = one_track(beets_env)
    skipped = beets_env.driver("auto", singleton=True, env=WEAK)
    assert skipped.runlog_lines == [f"skip {track}"]

    run = beets_env.driver(
        "pick", "FakeSrc", "fake-t-w1", sources=[track], singleton=True, env=WEAK
    )

    assert run.code == 0, run
    assert run.runlog_lines == []
    assert "Match (" in run.stdout
    [beets_id] = beets_env.ls("$id")
    # The applied match, as beets printed it. The lookup by id names no
    # length, so it is not the search's candidate of the same id.
    match_per_mille = 301
    assert f"Match ({match_per_mille / 10:.1f}%)" in run.stdout
    assert run.report == {
        "tasks": [],
        "pick_missing": False,
        "refused": None,
        "duplicates": [],
        "items": [
            {
                "path": str(beets_env.music / "Some Other Artist/Totally Different 1.mp3"),
                "recording_mbid": "fake-t-w1",
                "artist": "Some Other Artist",
                "title": "Totally Different 1",
                "beets_id": int(beets_id),
                "release_mbid": None,
                "album": "",
                "match_per_mille": match_per_mille,
            }
        ],
        "imported_source_paths": [str(track)],
        "skipped_source_paths": [],
    }
    assert not track.exists()
    assert beets_env.music_files() == ["Some Other Artist/Totally Different 1.mp3"]
    assert beets_env.library() == [
        (
            "Totally Different 1",
            "Some Other Artist",
            "",
            "fake-t-w1",
            "Some Other Artist/Totally Different 1.mp3",
        )
    ]
    tags = beets_env.tags(
        beets_env.music / "Some Other Artist/Totally Different 1.mp3"
    )
    assert tags["title"] == "Totally Different 1"
    assert tags["artist"] == "Some Other Artist"


def test_pick_applies_a_weak_album_and_tags_it(beets_env):
    beets_env.album(beets_env.src)
    skipped = beets_env.driver("auto", env=WEAK)
    assert skipped.runlog_lines == [f"skip {beets_env.src}"]

    run = beets_env.driver("pick", "FakeSrc", "fake-a-w2", env=WEAK)

    assert run.code == 0, run
    assert run.runlog_lines == []
    assert run.report["pick_missing"] is False
    assert beets_env.music_files() == [
        "Some Other Artist/Other Album 2/01 Totally Different 1.mp3",
        "Some Other Artist/Other Album 2/02 Totally Different 2.mp3",
    ]
    tags = beets_env.tags(
        beets_env.music / "Some Other Artist/Other Album 2/02 Totally Different 2.mp3"
    )
    assert tags["album"] == "Other Album 2"
    assert tags["title"] == "Totally Different 2"
    assert beets_env.files_under(beets_env.src) == []


def part_of_an_album(env, here, total):
    """The first `here` tracks of an album of `total`, tagged as its release is."""
    env.configure(plugins=("longrelease",))
    config = yaml.safe_load(env.config.read_text())
    # As shipped: one source that finds everything is not marked down.
    config["match"]["distance_weights"] = {"data_source": 0.0}
    env.config.write_text(yaml.safe_dump(config))
    for track in env.album(env.src, total)[here:]:
        track.unlink()
    return {"LONGRELEASE_TRACKS": str(total)}


@pytest.mark.parametrize("here, total", [(2, 3), (4, 5), (11, 12)])
def test_a_part_of_an_album_waits_for_the_listener(beets_env, here, total):
    env = part_of_an_album(beets_env, here, total)
    run = beets_env.driver("auto", env=env)

    assert beets_env.music_files() == [], run
    [task] = run.report["tasks"]
    [found] = task["candidates"]
    assert found["differs"] == ["missing tracks"]
    assert (found["matched"], found["track_count"]) == (here, total)


def test_a_part_of_an_album_goes_where_the_listener_says(beets_env):
    env = part_of_an_album(beets_env, 2, 3)
    run = beets_env.driver("pick", "LongRelease", "long-a-1", env=env)

    assert run.code == 0, run
    assert beets_env.music_files() == [
        "Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
        "Zzqx Artist/Qzz Album/02 Song Number 2.mp3",
    ]
    assert beets_env.files_under(beets_env.src) == []
    assert run.report["pick_missing"] is False


def test_pick_of_a_shorter_release_leaves_the_extra_file(beets_env):
    beets_env.album(beets_env.src, n=3)

    run = beets_env.driver("pick", "FakeSrc", "fake-a-w2", env=WEAK)

    assert run.code == 0, run
    # The classifier counts the files left behind from these two lines.
    lines = run.stdout.splitlines()
    assert f"{beets_env.src} (3 items)" in lines
    assert "Unmatched tracks (1):" in lines
    assert len(beets_env.music_files()) == 2
    assert beets_env.files_under(beets_env.src) == ["03 - Song Number 3.mp3"]


@pytest.mark.parametrize(
    "singleton, wanted",
    [(True, "fake-t-w9"), (False, "fake-a-w9")],
    ids=["singleton", "album"],
)
def test_pick_of_an_unknown_id_moves_nothing(beets_env, singleton, wanted):
    if singleton:
        source = one_track(beets_env)
    else:
        beets_env.album(beets_env.src)
        source = beets_env.src
    before = beets_env.files_under(beets_env.src)

    run = beets_env.driver(
        "pick", "FakeSrc", wanted, sources=[source], singleton=singleton, env=WEAK
    )

    assert run.code == 0, run
    assert run.report["pick_missing"] is True
    expected = f"soulbeet: FakeSrc has no single match for {wanted} (0 found)"
    assert expected in run.stderr
    assert run.runlog_lines == [f"skip {source}"]
    assert beets_env.files_under(beets_env.src) == before
    assert beets_env.music_files() == []


# What each source's lookup of the id names, read from the library row.
PICKED = {
    "singleton": ("fake-t-w0", 0, {"FakeSrc": "Totally Different 0",
                                   "OtherSrc": "Other Source Song 1"}),
    "album": ("fake-a-w0", 2, {"FakeSrc": "Other Album 0",
                               "OtherSrc": "Other Source Album"}),
}


@pytest.mark.parametrize("source", ["FakeSrc", "OtherSrc"])
@pytest.mark.parametrize("mode", ["singleton", "album"])
def test_pick_keeps_only_the_named_source(beets_env, mode, source):
    wanted, column, names = PICKED[mode]
    beets_env.configure(plugins=("fakesrc", "othersrc"))
    singleton = mode == "singleton"
    if singleton:
        one_track(beets_env)
    else:
        beets_env.album(beets_env.src)

    run = beets_env.driver("pick", source, wanted, singleton=singleton, env=WEAK)

    assert run.code == 0, run
    assert run.report["pick_missing"] is False
    rows = beets_env.library()
    assert len(rows) == (1 if singleton else 2)
    assert {row[column] for row in rows} == {names[source]}


@pytest.mark.parametrize("singleton", [False, True], ids=["album", "singleton"])
def test_asis_imports_with_the_files_own_tags(beets_env, singleton):
    if singleton:
        sources = [one_track(beets_env)]
        expected = ["Zzqx Artist/Song Number 1.mp3"]
    else:
        beets_env.album(beets_env.src)
        sources = [beets_env.src]
        expected = [
            "Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
            "Zzqx Artist/Qzz Album/02 Song Number 2.mp3",
        ]
    src_files = sorted(str(p) for p in beets_env.src.iterdir())
    first = Path(src_files[0])
    tags_before = beets_env.tags(first)

    # Any lookup would log an error, so a clean run shows none was made.
    run = beets_env.driver(
        "asis", sources=sources, singleton=singleton, env={"FAKESRC_MODE": "error"}
    )

    assert run.code == 0, run
    assert "Error in 'FakeSrc" not in run.stderr
    assert {k: v for k, v in run.report.items() if k != "items"} == {
        "tasks": [],
        "pick_missing": False,
        "refused": None,
        "duplicates": [],
        "imported_source_paths": src_files,
        "skipped_source_paths": [],
    }
    assert run.runlog_lines == []
    assert run.stdout == ""
    assert beets_env.music_files() == expected
    assert beets_env.tags(beets_env.music / expected[0]) == tags_before
    assert all(trackid == "" for _, _, _, trackid, _ in beets_env.library())


def test_asis_refuses_an_untagged_track(beets_env):
    track = beets_env.mp3(beets_env.src / "one.mp3", title="Only A Title")

    run = beets_env.driver("asis", sources=[track], singleton=True)

    assert run.code == 0, run
    assert run.report["refused"] == (
        "Import as-is needs artist and title tags, and 1 file lacks them: one.mp3"
    )
    assert track.exists()
    assert beets_env.music_files() == []
    assert run.runlog_lines == []


def test_asis_refuses_an_album_when_any_file_lacks_tags(beets_env):
    beets_env.album(beets_env.src)
    beets_env.mp3(beets_env.src / "03 - bare.mp3", artist="Zzqx Artist", title="Bare")
    for i in range(4, 8):
        beets_env.mp3(beets_env.src / f"0{i}.mp3")
    (beets_env.src / "cover.jpg").write_bytes(b"not audio")
    before = beets_env.files_under(beets_env.src)

    run = beets_env.driver("asis")

    assert run.code == 0, run
    assert run.report["refused"] == (
        "Import as-is needs album, artist and title tags, and 5 files lack them:"
        " 03 - bare.mp3, 04.mp3, 05.mp3 and 2 more"
    )
    assert beets_env.files_under(beets_env.src) == before
    assert beets_env.music_files() == []


def test_asis_reads_inside_an_archive(beets_env, tmp_path):
    staged = tmp_path / "staged"
    beets_env.album(staged)
    beets_env.mp3(staged / "03.mp3")
    archive = beets_env.src / "album.zip"
    with zipfile.ZipFile(archive, "w") as z:
        for f in sorted(staged.iterdir()):
            z.write(f, f.name)
    extract_to = tmp_path / "extract"
    extract_to.mkdir()

    run = beets_env.driver(
        "asis", sources=[archive], env={"TMPDIR": str(extract_to)}
    )

    assert run.code == 0, run
    assert run.report["refused"] == (
        "Import as-is needs album, artist and title tags, and 1 file lacks them:"
        " 03.mp3"
    )
    assert beets_env.files_under(beets_env.src) == ["album.zip"]
    assert beets_env.music_files() == []
    # The check's extraction is removed again.
    assert list(extract_to.iterdir()) == []


def test_asis_imports_a_tagged_archive(beets_env, tmp_path):
    staged = tmp_path / "staged"
    beets_env.album(staged)
    archive = beets_env.src / "album.zip"
    with zipfile.ZipFile(archive, "w") as z:
        for f in sorted(staged.iterdir()):
            z.write(f, f.name)

    run = beets_env.driver("asis", sources=[archive], env={"FAKESRC_MODE": "error"})

    assert run.code == 0, run
    assert run.report["refused"] is None
    assert beets_env.music_files() == [
        "Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
        "Zzqx Artist/Qzz Album/02 Song Number 2.mp3",
    ]


# A Latin-1 name, which is not valid UTF-8.
LATIN1_NAME = os.fsdecode(b"caf\xe9.mp3")


def test_auto_reports_a_non_utf8_path_as_text(beets_env):
    track = beets_env.mp3(
        beets_env.src / LATIN1_NAME, artist="Zzqx Artist", title="Song Number 1"
    )

    run = beets_env.driver("auto", singleton=True, env=WEAK)

    assert run.code == 0, run
    [task] = run.report["tasks"]
    assert task["paths"] == [str(track.parent / "caf\ufffd.mp3")]


def test_asis_refusal_names_a_non_utf8_file_as_text(beets_env):
    beets_env.mp3(beets_env.src / LATIN1_NAME, title="Only A Title")

    run = beets_env.driver("asis", singleton=True)

    assert run.code == 0, run
    assert run.report["refused"] == (
        "Import as-is needs artist and title tags, and 1 file lacks them:"
        " caf\ufffd.mp3"
    )


def test_a_lone_surrogate_from_a_source_is_written_as_utf8(beets_env):
    beets_env.configure(plugins=("fakesrc", "othersrc"))
    one_track(beets_env)

    run = beets_env.driver(
        "auto", singleton=True, env={**WEAK, "OTHERSRC_ARTIST": LATIN1_NAME}
    )

    assert run.code == 0, run
    [task] = run.report["tasks"]
    [other] = [c for c in task["candidates"] if c["data_source"] == "OtherSrc"]
    assert other["artist"] == "caf?.mp3"


def test_candidates_are_reported_with_a_text_id_and_a_source(beets_env):
    beets_env.configure(plugins=("fakesrc", "othersrc"))
    one_track(beets_env)

    run = beets_env.driver(
        "auto", singleton=True, env={**WEAK, "OTHERSRC_ODD_IDS": "1"}
    )

    assert run.code == 0, run
    [task] = run.report["tasks"]
    # The numeric id comes back as text. The ones without an id or a data
    # source are left out, so every candidate has both.
    assert all(c["data_source"] and c["id"] for c in task["candidates"])
    others = [c["id"] for c in task["candidates"] if c["data_source"] == "OtherSrc"]
    assert others == ["3135556"]


def test_the_report_is_written_when_beets_crashes(beets_env):
    beets_env.album(beets_env.src)

    run = beets_env.driver(
        "auto", env={"FAKESRC_MODE": "strong", "FAKESRC_CRASH": "1"}
    )

    assert run.code == 1, run
    assert "simulated crash in import stage" in run.stderr
    [task] = run.report["tasks"]
    assert task["candidates"][0]["id"] == "fake-a-1"


def test_the_probe_holds_the_same_hook_check():
    def hook(src):
        [fn] = [
            node
            for node in ast.parse(src).body
            if isinstance(node, ast.FunctionDef) and node.name == "import_hook"
        ]
        return ast.get_source_segment(src, fn)

    assert hook(DRIVER_SRC) == hook(PROBE_SRC)


# Layouts of beets that the hook check must refuse: 1.6 has no swappable
# import session, 2.6 and 2.7 have one but no id on a match, and "moved"
# re-exports an import_files that would not see the swapped session.
@pytest.mark.parametrize(
    "layout, version", [("1.6", "1.6.0"), ("2.6", "2.6.0"), ("moved", "2.99.0")]
)
def test_beets_without_the_hook_is_refused(beets_env, layout, version):
    one_track(beets_env)

    run = beets_env.driver("auto", env={"PYTHONPATH": str(FAKE_BEETS / layout)})

    assert run.code == 1, run
    assert run.stderr == (
        "error: soulbeet cannot hook into this beets version's import"
        f" (found {version}); it supports beets 2.8 to 2.11\n"
    )
    assert run.report is None
    assert beets_env.files_under(beets_env.src) == ["one.mp3"]


def test_album_import_reports_existing_matching_singleton_for_removal(beets_env):
    one_track(beets_env)
    first = beets_env.driver("auto", singleton=True, env={"FAKESRC_MODE": "strong"})
    assert first.code == 0, first
    [singleton_rel] = beets_env.music_files()
    singleton_abs = str(beets_env.music / singleton_rel)

    beets_env.album(beets_env.src)
    run = beets_env.driver(
        "auto", duplicates="report-removals", env={"FAKESRC_MODE": "strong"}
    )

    assert run.code == 0, run
    assert len(run.report["items"]) == 2
    [wanted] = run.report["duplicates"]
    assert wanted["action"] == "removal_wanted", run
    assert [i["path"] for i in wanted["existing"]] == [singleton_abs]
    assert len(wanted["imported"]) == 1
    assert wanted["imported"][0]["path"].endswith("01 Song Number 1.mp3")
    # report-removals keeps the earlier file for Soulbeet's guarded cleanup.
    assert Path(singleton_abs).exists()


def test_album_import_as_configured_removes_existing_matching_singleton(beets_env):
    one_track(beets_env)
    beets_env.driver("auto", singleton=True, env={"FAKESRC_MODE": "strong"})
    [singleton_rel] = beets_env.music_files()
    singleton_abs = str(beets_env.music / singleton_rel)

    beets_env.album(beets_env.src)
    run = beets_env.driver(
        "auto", duplicates="as-configured", env={"FAKESRC_MODE": "strong"}
    )

    assert run.code == 0, run
    assert not Path(singleton_abs).exists()
    assert beets_env.music_files() == [
        "Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
        "Zzqx Artist/Qzz Album/02 Song Number 2.mp3",
    ]
    assert run.report["duplicates"] == [
        {"action": "replaced", "existing": [singleton_abs]}
    ]


@pytest.mark.parametrize("duplicates", ["report-removals", "as-configured"])
def test_singleton_import_protects_existing_album_track_in_routine_runs(
    beets_env, duplicates
):
    beets_env.album(beets_env.src)
    first = beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})
    assert first.code == 0, first
    album_files = beets_env.music_files()
    assert len(album_files) == 2

    track = one_track(beets_env)
    run = beets_env.driver(
        "auto",
        sources=[track],
        singleton=True,
        duplicates=duplicates,
        env={"FAKESRC_MODE": "strong"},
    )

    assert run.code == 0, run
    assert run.report["items"] == []
    [dup] = run.report["duplicates"]
    assert dup["action"] == "skipped", run
    assert any(
        i["path"].endswith("01 Song Number 1.mp3") for i in dup["existing"]
    )
    assert [line.split(" ", 1)[0] for line in run.runlog_lines] == ["duplicate-skip"]
    assert beets_env.music_files() == album_files
    # Both tracks still belong to the album (non-empty album_id).
    assert all(row != "" for row in beets_env.ls("$album_id"))


def test_singleton_import_with_explicit_replace_still_reports_album_track_removal(
    beets_env,
):
    beets_env.album(beets_env.src)
    beets_env.driver("auto", env={"FAKESRC_MODE": "strong"})

    track = one_track(beets_env)
    run = beets_env.driver(
        "auto",
        sources=[track],
        singleton=True,
        duplicates="replace",
        env={"FAKESRC_MODE": "strong"},
    )

    assert run.code == 0, run
    [wanted] = run.report["duplicates"]
    assert wanted["action"] == "removal_wanted", run
    assert any(
        i["path"].endswith("01 Song Number 1.mp3") for i in wanted["existing"]
    )
    assert len(wanted["imported"]) == 1


def test_shipped_singleton_path_template_handles_missing_album_and_albumartist(
    beets_env,
):
    shipped = yaml.safe_load((SRC.parents[3] / "beets_config.yaml").read_text())
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg["paths"]["singleton"] = shipped["paths"]["singleton"]
    beets_env.config.write_text(yaml.safe_dump(cfg))

    one_track(beets_env)
    run = beets_env.driver("asis", singleton=True)

    assert run.code == 0, run
    assert beets_env.music_files() == ["Zzqx Artist/Non-Album/Song Number 1.mp3"]


def test_auto_records_per_task_skipped_flag_in_multi_task_run(beets_env):
    a1 = beets_env.src / "a1"
    a2 = beets_env.src / "a2"
    beets_env.album(a1)
    for i in (1, 2):
        beets_env.mp3(
            a2 / f"0{i} - Weak Track {i}.mp3",
            artist="Weakband Artist",
            albumartist="Weakband Artist",
            album="Weak Album",
            title=f"Weak Track {i}",
            tracknumber=f"{i}/2",
        )

    a1_files = sorted(str(p) for p in a1.iterdir())
    a2_files = sorted(str(p) for p in a2.iterdir())
    run = beets_env.driver(
        "auto", sources=[a1, a2], env={"FAKESRC_MODE": "strong"}
    )

    assert run.code == 0, run
    assert len(run.report["tasks"]) == 2
    by_path = {t["paths"][0]: t for t in run.report["tasks"]}
    assert by_path[str(a1)]["skipped"] is False
    assert by_path[str(a2)]["skipped"] is True
    assert len(run.report["items"]) == 2
    assert sorted(run.report["imported_source_paths"]) == a1_files
    assert sorted(run.report["skipped_source_paths"]) == a2_files
    assert sorted(by_path[str(a1)]["source_paths"]) == a1_files
    assert sorted(by_path[str(a2)]["source_paths"]) == a2_files


def test_singleton_upgrade_does_not_target_the_same_recording_on_another_album(
    beets_env,
):
    from mediafile import MediaFile

    def track(path, album):
        song = beets_env.mp3(
            path,
            artist="Zzqx Artist",
            albumartist="Zzqx Artist",
            album=album,
            title="Same Song",
            tracknumber="1/1",
        )
        tags = MediaFile(song)
        tags.mb_trackid = "11111111-1111-1111-1111-111111111111"
        tags.save()
        return song

    for album in ("Original", "Anthology"):
        folder = beets_env.src / album
        track(folder / "01 - Same Song.mp3", album)
        first = beets_env.driver("asis", sources=[folder])
        assert first.code == 0, first

    incoming = track(beets_env.src / "new.mp3", "Original")
    run = beets_env.driver(
        "asis", sources=[incoming], singleton=True, duplicates="replace"
    )
    assert run.code == 0, run
    [wanted] = run.report["duplicates"]
    assert wanted["action"] == "removal_wanted"
    assert [item["album"] for item in wanted["existing"]] == ["Original"]


def test_distinct_non_empty_mb_trackids_do_not_false_match_across_album_and_singleton(
    beets_env,
):
    from mediafile import MediaFile

    # 1. Existing album track has mb_trackid = mbid-studio (album "Studio LP").
    album_dir = beets_env.src / "studio"
    album_track = beets_env.mp3(
        album_dir / "01 - Same Song.mp3",
        artist="Zzqx Artist",
        albumartist="Zzqx Artist",
        album="Studio LP",
        title="Same Song",
        tracknumber="1/1",
    )
    mf = MediaFile(album_track)
    mf.mb_trackid = "11111111-1111-1111-1111-111111111111"
    mf.save()
    first = beets_env.driver("asis", sources=[album_dir])
    assert first.code == 0, first

    # 2. Incoming singleton has same artist+title, empty album, DIFFERENT mb_trackid (live recording).
    live_singleton = beets_env.mp3(
        beets_env.src / "live.mp3",
        artist="Zzqx Artist",
        title="Same Song",
    )
    mf = MediaFile(live_singleton)
    mf.mb_trackid = "22222222-2222-2222-2222-222222222222"
    mf.save()
    second = beets_env.driver(
        "asis", sources=[live_singleton], singleton=True, duplicates="replace"
    )
    assert second.code == 0, second
    assert second.report["duplicates"] == [], second
    assert len(second.report["items"]) == 1

    # 3. Incoming album has same artist+title on a different album with a third mb_trackid:
    # must NOT report the live singleton as a duplicate removal_wanted.
    acoustic_dir = beets_env.src / "acoustic"
    acoustic_track = beets_env.mp3(
        acoustic_dir / "01 - Same Song.mp3",
        artist="Zzqx Artist",
        albumartist="Zzqx Artist",
        album="Acoustic EP",
        title="Same Song",
        tracknumber="1/1",
    )
    mf = MediaFile(acoustic_track)
    mf.mb_trackid = "33333333-3333-3333-3333-333333333333"
    mf.save()
    third = beets_env.driver(
        "asis", sources=[acoustic_dir], duplicates="report-removals"
    )
    assert third.code == 0, third
    assert third.report["duplicates"] == [], third
    assert len(third.report["items"]) == 1


def _set_import_cfg(beets_env, **updates):
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg.setdefault("import", {}).update(updates)
    beets_env.config.write_text(yaml.safe_dump(cfg))


def test_explicit_album_manifest_groups_discs_and_ignores_neighbors(beets_env):
    from mutagen.easyid3 import EasyID3

    first, second = beets_env.album(beets_env.src)
    disc = beets_env.src / "CD2"
    disc.mkdir()
    second = second.rename(disc / second.name)
    # Matching can change titles and track order. Leave an independent
    # marker on each actual file to check the source/destination pair.
    for source in (first, second):
        tags = EasyID3(source)
        tags["copyright"] = source.name
        tags.save()
    hidden = beets_env.mp3(beets_env.src / ".backup" / "old.mp3")
    late = beets_env.mp3(beets_env.src / "new.mp3")

    run = beets_env.driver(
        "auto", "--placement=move", "--files-only",
        sources=[second, first], env={"FAKESRC_MODE": "strong"},
    )

    assert run.code == 0, run
    assert len(run.report["tasks"]) == 1
    assert len(run.report["items"]) == 2
    for source, item in zip(run.report["imported_source_paths"], run.report["items"], strict=True):
        assert beets_env.tags(item["path"])["copyright"] == Path(source).name
    assert sorted(run.report["imported_source_paths"]) == sorted(map(str, (first, second)))
    assert not first.exists() and not second.exists()
    assert hidden.exists() and late.exists()


@pytest.mark.parametrize("singleton", [False, True])
def test_explicit_file_replaced_by_directory_is_refused(beets_env, singleton):
    substituted = beets_env.src / "one.mp3"
    originals = beets_env.album(substituted)

    run = beets_env.driver(
        "auto", "--placement=copy", "--files-only", sources=[substituted],
        singleton=singleton, env={"FAKESRC_MODE": "strong"},
    )

    assert run.code != 0, run
    assert not beets_env.music_files()
    assert all(f.exists() for f in originals)


def test_placement_copy_overrides_config_move_and_preserves_sources(beets_env):
    _set_import_cfg(beets_env, move=True, copy=False, delete=True)
    beets_env.album(beets_env.src)

    run = beets_env.driver(
        "auto", "--placement=copy", env={"FAKESRC_MODE": "strong"}
    )

    assert run.code == 0, run
    assert len(beets_env.music_files()) == 2
    assert len(beets_env.files_under(beets_env.src)) == 2


def test_placement_move_overrides_config_copy(beets_env):
    _set_import_cfg(beets_env, move=False, copy=True)
    beets_env.album(beets_env.src)

    run = beets_env.driver(
        "auto", "--placement=move", env={"FAKESRC_MODE": "strong"}
    )

    assert run.code == 0, run
    assert len(beets_env.music_files()) == 2
    assert beets_env.files_under(beets_env.src) == []


def test_placement_in_place_leaves_files_in_place_even_when_config_moves(beets_env):
    _set_import_cfg(beets_env, move=True, copy=False)
    existing_dir = beets_env.music / "Custom Folder"
    track = beets_env.mp3(
        existing_dir / "custom_name.mp3",
        artist="Zzqx Artist",
        title="Song Number 1",
    )

    run = beets_env.driver(
        "auto",
        "--placement=in-place",
        sources=[track],
        singleton=True,
        duplicates="keep-no-remove",
        env={"FAKESRC_MODE": "strong"},
    )

    assert run.code == 0, run
    assert track.exists()
    assert beets_env.music_files() == ["Custom Folder/custom_name.mp3"]
    assert [row[4] for row in beets_env.library()] == ["Custom Folder/custom_name.mp3"]


def test_register_mode_registers_in_place_without_moving_or_writing_tags(beets_env):
    _set_import_cfg(beets_env, move=True, copy=False)
    existing_dir = beets_env.music / "Legacy Album"
    track = beets_env.mp3(
        existing_dir / "raw_track.mp3",
        artist="Zzqx Artist",
        title="Raw Title",
    )
    before_bytes = track.read_bytes()

    run = beets_env.driver(
        "register",
        sources=[track],
        singleton=True,
        duplicates="keep-no-remove",
    )

    assert run.code == 0, run
    assert track.exists()
    assert track.read_bytes() == before_bytes
    assert beets_env.music_files() == ["Legacy Album/raw_track.mp3"]
    assert [row[4] for row in beets_env.library()] == ["Legacy Album/raw_track.mp3"]


def test_dry_run_returns_candidates_without_modifying_disk_or_db(beets_env):
    _set_import_cfg(beets_env, move=True, copy=False)
    existing_dir = beets_env.music / "Retag Target"
    track = beets_env.mp3(
        existing_dir / "track.mp3",
        artist="Zzqx Artist",
        title="Song Number 1",
    )
    before_bytes = track.read_bytes()

    run = beets_env.driver(
        "auto",
        "--placement=in-place",
        "--dry-run",
        sources=[track],
        singleton=True,
        duplicates="keep-no-remove",
        env={"FAKESRC_MODE": "strong"},
    )

    assert run.code == 0, run
    assert track.exists()
    assert track.read_bytes() == before_bytes
    assert beets_env.library() == []
    assert len(run.report["tasks"]) == 1
    assert run.report["tasks"][0]["skipped"] is True
    assert len(run.report["tasks"][0]["candidates"]) >= 1
