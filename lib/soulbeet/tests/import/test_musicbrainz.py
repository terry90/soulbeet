"""An import asks Soulbeet in place of musicbrainz.org."""

import pytest
from stand_in import song

WAKE_UP = song(1, "Wake Up")

@pytest.fixture
def beets_env(beets_env):
    beets_env.ask_musicbrainz()
    beets_env.mp3(beets_env.src / "a.mp3", artist="Zzqx Artist", title="Wake Up")
    return beets_env


def imported(env, soulbeet, outside):
    """An import that reaches nothing but `outside` when it leaves this machine."""
    proxy = {"https_proxy": f"http://{outside.address}"}
    # Set by the shell of whoever runs the tests.
    proxy |= {"no_proxy": "", "NO_PROXY": "", "HTTPS_PROXY": proxy["https_proxy"]}
    return env.driver(
        "auto", f"--musicbrainz={soulbeet}", singleton=True, env=proxy
    )


def test_soulbeet_is_asked_in_place_of_musicbrainz(beets_env, stand_in):
    soulbeet, outside = stand_in([WAKE_UP]), stand_in()
    run = imported(beets_env, soulbeet.address, outside)
    assert [row[3] for row in beets_env.library()] == [WAKE_UP["id"]], run
    assert soulbeet.lookups == [WAKE_UP["id"]]
    assert soulbeet.searches[0]["query"] == "artist:(zzqx artist) recording:(wake up)"
    assert soulbeet.asked[-1][1]["inc"].startswith("artists+")
    assert outside.asked == []


def test_an_import_waits_for_an_answer_and_says_so(beets_env, stand_in):
    waits = iter([True, True, False, True, False])
    later = (202, {"error": "still asked"})
    soulbeet = stand_in(
        [WAKE_UP], before=lambda *_: later if next(waits, False) else None
    )
    outside = stand_in()
    run = imported(beets_env, soulbeet.address, outside)
    assert [row[3] for row in beets_env.library()] == [WAKE_UP["id"]], run
    assert len(soulbeet.asked) == 5
    assert run.stderr.count("MusicBrainz is busy, still asking") == 1
    assert outside.asked == []


def test_a_search_refused_to_the_end_is_a_failed_lookup(beets_env, stand_in):
    soulbeet, outside = stand_in(refuses=lambda *_: True), stand_in()
    run = imported(beets_env, soulbeet.address, outside)
    assert beets_env.library() == [], run
    line = "Error searching MusicBrainz: MusicBrainz is busy: too many 503 error responses"
    assert line in run.stderr
    # Neither beets nor the plugin tries again, as Soulbeet did.
    assert len(soulbeet.asked) == 1
    assert outside.asked == []


def test_beets_asks_musicbrainz_itself_once_soulbeet_is_gone(beets_env, stand_in):
    gone, outside = stand_in(), stand_in()
    gone.close()
    imported(beets_env, gone.address, outside)
    assert ("musicbrainz.org:443", {}) in outside.asked


@pytest.mark.parametrize("host", ["own", "musicbrainz.org"])
def test_a_host_in_the_beets_config_is_kept(beets_env, stand_in, host):
    soulbeet, outside, own = stand_in(), stand_in(), stand_in([WAKE_UP])
    address = own.address if host == "own" else host
    beets_env.ask_musicbrainz(host=address, https=False, ratelimit=1000)
    imported(beets_env, soulbeet.address, outside)
    assert soulbeet.asked == []
    if host == "own":
        assert own.lookups == [WAKE_UP["id"]]
        assert outside.asked == []
    else:
        assert ("musicbrainz.org:443", {}) in outside.asked


def test_what_is_picked_is_asked_of_soulbeet_too(beets_env, stand_in):
    soulbeet, outside = stand_in([WAKE_UP]), stand_in()
    proxy = {"https_proxy": f"http://{outside.address}"}
    run = beets_env.driver(
        "pick", "MusicBrainz", WAKE_UP["id"], f"--musicbrainz={soulbeet.address}",
        singleton=True, env=proxy,
    )
    assert [row[3] for row in beets_env.library()] == [WAKE_UP["id"]], run
    assert soulbeet.lookups == [WAKE_UP["id"]]
    assert outside.asked == []
