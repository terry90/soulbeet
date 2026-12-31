"""The bundled mbtwopass plugin looks up few results and chooses as beets does."""

import json
import random

import pytest
from conftest import CRATE
from stand_in import album, mbid, song

FILE = {"artist": "Zzqx Artist", "title": "Wake Up"}


def ask(env, server, **settings):
    env.ask_musicbrainz(
        host=server.address, https=False, ratelimit=10000, search_limit=20, **settings
    )


def import_song(env, server, **tags):
    ask(env, server)
    env.mp3(env.src / f"{env.runs}.mp3", **{**FILE, **tags})
    run = env.driver("auto", singleton=True, sources=[env.src / f"{env.runs}.mp3"])
    assert run.code == 0, run
    return run


def chosen(env):
    return [row[3] for row in env.library()]


# Files last two seconds, and beets lets ten pass as the same length.
RESULTS = {
    "live versions": (
        [
            song(1, "Wake Up (live)", secs=9),
            song(2, "Wake Up", secs=95, comment="live, 2001-02-03"),
            song(3, "Wake Up", secs=3),
            song(4, "Wake Up", secs=4, comment="live"),
        ],
        3,
        1,
    ),
    "remasters": (
        [
            song(1, "Wake Up (2011 remaster)", secs=2),
            song(2, "Wake Up", secs=2, comment="remaster"),
            song(3, "Wake Up", secs=2),
        ],
        # Both fit alike, so the first in the answer wins as before.
        2,
        1,
    ),
    "the same name by others": (
        [
            song(1, "Wake Up", "Somebody Else"),
            song(2, "Wake Up", "Zzqx Artist & Somebody Else"),
            song(3, "Wake Up"),
        ],
        3,
        1,
    ),
    "wrong lengths": (
        [
            song(1, "Wake Up", secs=200),
            song(2, "Wake Up", secs=40),
            song(3, "Wake Up", secs=11),
        ],
        3,
        1,
    ),
    "a length that nobody entered": (
        [song(1, "Wake Up", secs=200), song(2, "Wake Up", secs=None)],
        2,
        1,
    ),
    "no result that fits exactly": (
        [song(1, "Wake Up", secs=200), song(2, "Wake Up", secs=18), song(3, "Up", secs=2)],
        2,
        3,
    ),
}


@pytest.mark.parametrize("case", RESULTS)
def test_the_nearest_result_is_looked_up_first(beets_env, stand_in, case):
    results, best, lookups = RESULTS[case]
    server = stand_in(results)
    import_song(beets_env, server)
    assert chosen(beets_env) == [mbid("d", best)]
    assert len(server.lookups) == lookups


def test_a_result_that_a_lookup_shows_to_be_another_does_not_end_it(beets_env, stand_in):
    first, second = song(1, "Wake Up"), song(2, "Wake Up", secs=11)
    server = stand_in([first, second])
    # Edited since the search index was built.
    longer = {**first, "length": 300_000}
    server.before = lambda path, _: (200, longer) if first["id"] in path else None
    import_song(beets_env, server)
    assert chosen(beets_env) == [second["id"]]
    assert server.lookups == [first["id"], second["id"]]


def test_other_names_are_searched_when_nothing_is_close(beets_env, stand_in):
    known = song(1, "Réveille-toi", secs=90)
    primary = {"name": "Wake Up", "sort-name": "Wake Up", "locale": "en", "primary": True}
    alias = song(2, "Despierta", aliases=[{**primary, "type": "Recording name"}])
    server = stand_in([known], by_alias=[known, alias])
    import_song(beets_env, server)
    assert ["alias:" in s["query"] for s in server.searches] == [False, True]
    # The one that both searches found is looked up once.
    assert server.lookups == [known["id"], alias["id"]]


def test_a_refused_search_is_not_followed_by_another(beets_env, stand_in):
    server = stand_in(refuses=lambda path, _: path == "recording")
    run = import_song(beets_env, server)
    assert "Error searching MusicBrainz: " in run.stderr
    assert not any("alias:" in search["query"] for search in server.searches)


def test_a_refused_lookup_leaves_the_song_for_later(beets_env, stand_in):
    server = stand_in(
        [song(1, "Wake Up", secs=14), song(2, "Wake Up", secs=11)],
        refuses=lambda path, _: path.endswith(mbid("d", 2)),
    )
    run = import_song(beets_env, server)
    assert "Error in 'MusicBrainz" in run.stderr, run
    assert chosen(beets_env) == []


@pytest.mark.parametrize("tags", [("", ""), ("   ", ""), ("---", "???")])
def test_a_file_without_words_in_its_tags_asks_nothing(beets_env, stand_in, tags):
    server = stand_in([song(1, "Wake Up")])
    import_song(beets_env, server, artist=tags[0], title=tags[1])
    assert server.asked == []


def of_catalog(row):
    return {**row, "soulbeet": "catalog"}


def test_a_song_of_the_catalog_needs_one_lookup(beets_env, stand_in):
    server = stand_in(
        [of_catalog(song(1, "Wake Up", secs=200)), of_catalog(song(2, "Wake Up", secs=3))]
    )
    import_song(beets_env, server)
    assert chosen(beets_env) == [mbid("d", 2)]
    assert server.lookups == [mbid("d", 2)]
    assert len(server.searches) == 1


def test_musicbrainz_is_searched_when_the_catalog_has_no_fit(beets_env, stand_in):
    server = stand_in([song(2, "Wake Up", secs=3)])
    known = {"recordings": [of_catalog(song(1, "Wake Up", secs=200))]}
    server.before = lambda path, params: (
        (200, known) if "query" in params and params.get("catalog") != "no" else None
    )
    import_song(beets_env, server)
    assert chosen(beets_env) == [mbid("d", 2)]
    assert server.lookups == [mbid("d", 2)]
    assert [s.get("catalog") for s in server.searches] == [None, "no"]


def songs(*secs):
    return [
        song(nth, f"Song Number {nth}", secs=length) for nth, length in enumerate(secs, 1)
    ]


def import_album(env, server):
    ask(env, server)
    env.album(env.src / "album")
    run = env.driver("auto")
    assert run.code == 0, run


def albums_in(env):
    return sorted(set(env.ls("$mb_albumid")))


ALBUMS = {
    "more songs": (
        [album(1, "Qzz Album", songs(2, 2, 2)), album(2, "Qzz Album", songs(2, 2))],
        2,
        1,
    ),
    "another name": (
        [
            album(1, "Qzz Album (Deluxe Edition)", songs(2, 2)),
            album(2, "Qzz Album", songs(2, 2), "Somebody Else"),
            album(3, "Qzz Album", songs(2, 2)),
        ],
        3,
        1,
    ),
    "songs of another length, which only a lookup tells": (
        [album(1, "Qzz Album", songs(200, 200)), album(2, "Qzz Album", songs(2, 3))],
        2,
        2,
    ),
    "equal editions": (
        [album(1, "Qzz Album", songs(2, 2)), album(2, "Qzz Album", songs(2, 2))],
        1,
        1,
    ),
}


@pytest.mark.parametrize("case", ALBUMS)
def test_the_nearest_album_is_looked_up_first(beets_env, stand_in, case):
    results, best, lookups = ALBUMS[case]
    server = stand_in(results)
    import_album(beets_env, server)
    assert albums_in(beets_env) == [mbid("c", best)]
    assert len(server.lookups) == lookups


def import_from_catalog(env, stand_in, settings=None, **tags):
    """Imports the first album of the small catalog, with the answer the catalog gives for it."""
    told = CRATE / "fixtures" / "beets" / "release_from_catalog.json"
    release = json.loads(told.read_text())
    ask(env, stand_in([release]), **(settings or {}))
    for nth, track in enumerate(release["media"][0]["tracks"], 1):
        env.mp3(
            env.src / "album" / f"{nth}.mp3",
            artist="Nirvana", album="Nevermind", title=track["title"], tracknumber=str(nth),
            **tags,
        )
    run = env.driver("pick", "MusicBrainz", release["id"])
    assert run.report["pick_missing"] is False, run
    return run


def test_an_album_told_from_the_catalog_is_imported(beets_env, stand_in):
    run = import_from_catalog(beets_env, stand_in)
    assert beets_env.ls("$track $title $albumartist_sort $year $albumtype") == [
        "01 Smells Like Teen Spirit Nirvana 1991 album",
        "02 Come as You Are Nirvana 1991 album",
    ], run


def test_an_album_told_from_the_catalog_is_imported_where_genres_are_wanted(
    beets_env, stand_in
):
    run = import_from_catalog(beets_env, stand_in, {"genres": True})
    assert len(beets_env.library()) == 2, run


def test_tags_that_the_catalog_does_not_know_stay(beets_env, stand_in):
    known = {"organization": "Geffen", "genre": "Grunge", "catalognumber": "DGCD-24425"}
    run = import_from_catalog(beets_env, stand_in, **known)
    assert beets_env.ls("$label $genres $catalognum") == ["Geffen Grunge DGCD-24425"] * 2, run


def made_up_results(chance):
    titles = ["Wake Up", "Wake Up", "wake up", "Wake Up (live)", "Wake Up (Remix)", "Up Up"]
    artists = ["Zzqx Artist"] * 4 + ["Somebody Else", "Zzqx Artist feat. Someone"]
    return [
        song(
            nth,
            chance.choice(titles),
            chance.choice(artists),
            chance.choice([None, 2, 4, 11, 13, 20, 60, 240]),
            chance.choice(["", "live", "remaster"]),
        )
        for nth in range(1, chance.randint(2, 9))
    ]


def test_made_up_answers_lead_to_what_beets_alone_chooses(beets_env, plain_env, stand_in):
    chance = random.Random(8)
    answers = [made_up_results(chance) for _ in range(12)]
    answers.append([song(1, "Another Song", "Somebody Else")])
    asked = []
    for env, plugins in ((beets_env, "musicbrainz mbtwopass"), (plain_env, "musicbrainz")):
        servers = [stand_in(results) for results in answers]
        choices = []
        for server in servers:
            ask(env, server)
            text = env.config.read_text()
            env.config.write_text(text.replace("musicbrainz mbtwopass nowait", plugins))
            path = env.mp3(env.src / f"{env.runs}.mp3", **FILE)
            run = env.driver("auto", singleton=True, sources=[path], duplicates="replace")
            choices.append([item["recording_mbid"] for item in run.report["items"]])
        asked.append((choices, sum(len(server.lookups) for server in servers)))
    (ours, few), (alone, all_of_them) = asked
    assert ours == alone
    assert alone[-1] == []
    assert few < all_of_them
