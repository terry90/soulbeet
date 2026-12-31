"""Tests for the bundled mbenrich beets plugin (MusicBrainz genres + singleton CAA art)."""

from __future__ import annotations

import importlib.util
import json
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse

import mediafile
import requests
import yaml

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
REPO_PLUGINS = REPO / "beets_plugins"

# Valid minimal 1x1 JPEG and 1x1 PNG payloads.
MINIMAL_JPEG = (
    b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00"
    b"\xff\xdb\x00C\x00\x08\x06\x06\x07\x06\x05\x08\x07\x07\x07\t\t\x08\n\x0c"
    b"\x14\r\x0c\x0b\x0b\x0c\x19\x12\x13\x0f\x14\x1d\x1a\x1f\x1e\x1d\x1a\x1c"
    b"\x1c $.' \",#\x1c\x1c(7),01444\x1f'9=82<.342\xff\xc0\x00\x0b\x08\x00"
    b"\x01\x00\x01\x01\x01\x11\x00\xff\xc4\x00\x1f\x00\x00\x01\x05\x01\x01"
    b"\x01\x01\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x01\x02\x03\x04\x05"
    b"\x06\x07\x08\t\n\x0b\xff\xda\x00\x08\x01\x01\x00\x00?\x00\xfb\xd3\xff\xd9"
)
MINIMAL_PNG = (
    b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01"
    b"\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc\xf8\xcf\xc0"
    b"\x00\x00\x03\x01\x01\x00\x18\xdd\x8d\xb0\x00\x00\x00\x00IEND\xaeB`\x82"
)

REC_ID = "7da4cadc-1ad4-4cc2-a1ed-6a4c96a915cd"
REL_ID = "4c721004-db78-42f6-a130-d47d08b0b7c6"
RG_ID = "55dcb9ca-e140-4dd9-8693-6915c41a6a59"
ARTIST_ID = "a2a3f751-3b7e-4c4b-9e5a-111111111111"


def _load_mbenrich_module():
    spec = importlib.util.spec_from_file_location(
        "mbenrich_under_test", REPO_PLUGINS / "mbenrich.py"
    )
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class _StubServer:
    def __init__(self, routes: dict[str, tuple[int, str, bytes]]):
        self.routes = routes
        self.requests: list[str] = []
        parent = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                path = urlparse(self.path).path
                parent.requests.append(path)
                entry = parent.routes.get(path)
                if entry is None:
                    self.send_response(404)
                    self.end_headers()
                    return
                status, ctype, body = entry
                self.send_response(status)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, format, *args):
                pass

        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    @property
    def host(self) -> str:
        return f"127.0.0.1:{self.port}"

    @property
    def caa_url(self) -> str:
        return f"http://127.0.0.1:{self.port}/caa"

    def close(self) -> None:
        self.httpd.shutdown()
        self.httpd.server_close()


def _json_route(payload: dict) -> tuple[int, str, bytes]:
    return (200, "application/json", json.dumps(payload).encode("utf-8"))


def _configure_mbenrich(
    beets_env,
    server: _StubServer,
    plugins=("mbstub", "mbenrich"),
    mbenrich_cfg: dict | None = None,
) -> None:
    cfg = yaml.safe_load(beets_env.config.read_text())
    cfg["plugins"] = " ".join(plugins)
    cfg["pluginpath"] = [str(REPO_PLUGINS), str(HERE / "plugins")]
    cfg["musicbrainz"] = {
        "host": server.host,
        "https": False,
        "ratelimit": 1000,
        "ratelimit_interval": 1,
    }
    cfg["mbenrich"] = {
        "caa_url": server.caa_url,
        **(mbenrich_cfg or {}),
    }
    beets_env.config.write_text(yaml.safe_dump(cfg))


# --- Pure unit tests ---


def test_extract_genres_merges_ranks_filters_and_formats():
    mod = _load_mbenrich_module()
    genres = mod._extract_genres(
        [
            {"name": "hip hop", "count": 1},
            {"name": "zero-vote", "count": 0},
            {"name": "negative", "count": -2},
        ],
        [
            {"name": "hip hop", "count": 1},
            {"name": "r&b", "count": 2},
            {"name": "post-punk", "count": 1},
            {"name": "drum and bass", "count": 1},
            {"name": "ambient", "count": 1},
        ],
        limit=4,
        title_case=True,
    )
    assert genres == ["Hip Hop", "R&B", "Ambient", "Drum And Bass"]


def test_pick_best_release_prefers_matching_official_album():
    mod = _load_mbenrich_module()
    releases = [
        {
            "id": "11111111-1111-4111-8111-111111111111",
            "title": "Greatest Hits",
            "status": "Official",
            "date": "2010",
            "release-group": {
                "id": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                "primary-type": "Album",
                "secondary-types": ["Compilation"],
            },
        },
        {
            "id": REL_ID,
            "title": "Zelda & Chill",
            "status": "Official",
            "date": "2018-09-14",
            "release-group": {
                "id": RG_ID,
                "primary-type": "Album",
                "secondary-types": ["Remix"],
            },
        },
        {
            "id": "22222222-2222-4222-8222-222222222222",
            "title": "Other Bootleg",
            "status": "Bootleg",
            "date": "2017",
            "release-group": {
                "id": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                "primary-type": "Album",
                "secondary-types": [],
            },
        },
    ]
    assert mod._pick_best_release(releases, wanted_album="zelda & chill") == (
        REL_ID,
        RG_ID,
    )
    assert mod._pick_best_release(
        releases, wanted_release_id="11111111-1111-4111-8111-111111111111"
    ) == (
        "11111111-1111-4111-8111-111111111111",
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
    )


def test_valid_mbid_rejects_non_uuids():
    mod = _load_mbenrich_module()
    assert mod._valid_mbid(REC_ID.upper()) == REC_ID
    assert mod._valid_mbid("123456") == ""
    assert mod._valid_mbid("../etc/passwd") == ""
    assert mod._valid_mbid(None) == ""


# --- End-to-end beets import tests via Soulbeet's real import.py driver ---


def test_singleton_import_populates_genres_and_embeds_caa_art(beets_env):
    """Mirrors issue #199: singleton with empty recording genres gets release-group
    genres and Cover Art Archive art without modifying the source file."""
    routes = {
        f"/ws/2/recording/{REC_ID}": _json_route(
            {
                "id": REC_ID,
                "title": "Fairy Fountain",
                "genres": [],
                "artist-credit": [{"artist": {"id": ARTIST_ID, "name": "Mikel"}}],
                "releases": [
                    {
                        "id": REL_ID,
                        "title": "Zelda & Chill",
                        "status": "Official",
                        "date": "2018-09-14",
                        "release-group": {
                            "id": RG_ID,
                            "primary-type": "Album",
                            "secondary-types": ["Remix"],
                        },
                    }
                ],
            }
        ),
        f"/ws/2/release/{REL_ID}": _json_route(
            {
                "id": REL_ID,
                "genres": [{"name": "hip hop", "count": 1}],
                "release-group": {
                    "id": RG_ID,
                    "genres": [
                        {"name": "ambient", "count": 1},
                        {"name": "bitpop", "count": 1},
                        {"name": "chillwave", "count": 1},
                        {"name": "downtempo", "count": 1},
                        {"name": "hip hop", "count": 1},
                    ],
                },
            }
        ),
        f"/caa/release/{REL_ID}/front-500": (200, "image/jpeg", MINIMAL_JPEG),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server, plugins=("mbstub", "mbenrich", "scrub"))
        src = beets_env.mp3(
            beets_env.src / "Fairy Fountain.mp3",
            artist="Mikel",
            title="Fairy Fountain",
            album="Zelda & Chill",
        )
        run = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID, "MBSTUB_ARTIST_ID": ARTIST_ID},
        )
        assert run.code == 0, run
        assert len(beets_env.music_files()) == 1

        dest = beets_env.music / beets_env.music_files()[0]
        mf_dest = mediafile.MediaFile(dest)
        assert mf_dest.genres == ["Hip Hop", "Ambient", "Bitpop", "Chillwave"]
        assert len(mf_dest.images) == 1
        assert mf_dest.images[0].data == MINIMAL_JPEG

        # Library DB must match written genres.
        assert beets_env.ls("$genres") == ["Hip Hop; Ambient; Bitpop; Chillwave"]

        # CopyOnly safety: source file in download dir was never modified.
        mf_src = mediafile.MediaFile(src)
        assert not mf_src.genres
        assert not mf_src.images
    finally:
        server.close()


def test_singleton_falls_back_to_artist_genres_and_release_group_art(beets_env):
    routes = {
        f"/ws/2/recording/{REC_ID}": _json_route(
            {
                "id": REC_ID,
                "genres": [],
                "artist-credit": [{"artist": {"id": ARTIST_ID}}],
                "releases": [
                    {
                        "id": REL_ID,
                        "title": "Zelda & Chill",
                        "status": "Official",
                        "release-group": {"id": RG_ID, "primary-type": "Album"},
                    }
                ],
            }
        ),
        f"/ws/2/release/{REL_ID}": _json_route(
            {"id": REL_ID, "genres": [], "release-group": {"id": RG_ID, "genres": []}}
        ),
        f"/ws/2/release-group/{RG_ID}": _json_route({"id": RG_ID, "genres": []}),
        f"/ws/2/artist/{ARTIST_ID}": _json_route(
            {"id": ARTIST_ID, "genres": [{"name": "lo-fi", "count": 5}]}
        ),
        # Release CAA endpoints 404; release-group front-500 succeeds with PNG.
        f"/caa/release-group/{RG_ID}/front-500": (200, "image/png", MINIMAL_PNG),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server)
        src = beets_env.mp3(
            beets_env.src / "Fairy Fountain.mp3",
            artist="Mikel",
            title="Fairy Fountain",
        )
        run = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID, "MBSTUB_ARTIST_ID": ARTIST_ID},
        )
        assert run.code == 0, run
        dest = beets_env.music / beets_env.music_files()[0]
        mf = mediafile.MediaFile(dest)
        assert mf.genres == ["Lo-Fi"]
        assert len(mf.images) == 1
        assert mf.images[0].data == MINIMAL_PNG
    finally:
        server.close()


def test_singleton_preserves_existing_art_and_genres(beets_env):
    server = _StubServer({})
    try:
        _configure_mbenrich(beets_env, server)
        src = beets_env.mp3(
            beets_env.src / "Already Tagged.mp3",
            artist="Mikel",
            title="Fairy Fountain",
            genre="Custom Genre",
        )
        mf = mediafile.MediaFile(src)
        mf.images = [mediafile.Image(data=MINIMAL_PNG)]
        mf.save()

        run = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID, "MBSTUB_ARTIST_ID": ARTIST_ID},
        )
        assert run.code == 0, run
        dest = beets_env.music / beets_env.music_files()[0]
        mf_dest = mediafile.MediaFile(dest)
        assert mf_dest.genres == ["Custom Genre"]
        assert len(mf_dest.images) == 1
        assert mf_dest.images[0].data == MINIMAL_PNG
        # Zero network requests made when both genres and art already exist.
        assert server.requests == []
    finally:
        server.close()


def test_album_import_writes_genres_to_db_and_every_track_on_disk(beets_env):
    routes = {
        f"/ws/2/release/{REL_ID}": _json_route(
            {
                "id": REL_ID,
                "genres": [],
                "release-group": {
                    "id": RG_ID,
                    "genres": [
                        {"name": "synthwave", "count": 3},
                        {"name": "electronic", "count": 2},
                    ],
                },
            }
        ),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server)
        beets_env.album(beets_env.src, n=2)
        run = beets_env.driver(
            "auto",
            "--placement=copy",
            singleton=False,
            env={
                "MBSTUB_ALBUM_ID": REL_ID,
                "MBSTUB_RG_ID": RG_ID,
                "MBSTUB_ARTIST_ID": ARTIST_ID,
            },
        )
        assert run.code == 0, run
        files = beets_env.music_files()
        assert len(files) == 2
        for rel in files:
            mf = mediafile.MediaFile(beets_env.music / rel)
            assert mf.genres == ["Synthwave", "Electronic"]
        assert beets_env.ls("$genres") == [
            "Synthwave; Electronic",
            "Synthwave; Electronic",
        ]
    finally:
        server.close()


def test_asis_import_skips_enrichment_and_makes_no_requests(beets_env):
    server = _StubServer({})
    try:
        _configure_mbenrich(beets_env, server)
        src = beets_env.mp3(
            beets_env.src / "AsIs.mp3",
            artist="Mikel",
            title="Fairy Fountain",
        )
        run = beets_env.driver(
            "asis",
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID},
        )
        assert run.code == 0, run
        assert server.requests == []
    finally:
        server.close()


def test_upstream_errors_never_fail_the_import(beets_env):
    routes = {
        f"/ws/2/recording/{REC_ID}": (500, "text/plain", b"boom"),
        f"/caa/release/{REL_ID}/front-500": (500, "text/plain", b"boom"),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server)
        src = beets_env.mp3(
            beets_env.src / "Resilient.mp3",
            artist="Mikel",
            title="Fairy Fountain",
        )
        run = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID},
        )
        assert run.code == 0, run
        assert len(beets_env.music_files()) == 1
    finally:
        server.close()


def test_singleton_flac_pick_session_enriches_genres_and_art(beets_env):
    """Mirrors user verifying a match on an untagged FLAC singleton via PickSession."""
    routes = {
        f"/ws/2/recording/{REC_ID}": _json_route(
            {
                "id": REC_ID,
                "genres": [{"name": "électro", "count": 2}],
                "artist-credit": [{"artist": {"id": ARTIST_ID}}],
                "releases": [
                    {
                        "id": REL_ID,
                        "title": "Zelda & Chill",
                        "status": "Official",
                        "release-group": {"id": RG_ID, "primary-type": "Album"},
                    }
                ],
            }
        ),
        f"/caa/release/{REL_ID}/front-500": (200, "image/jpeg", MINIMAL_JPEG),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server, plugins=("mbstub", "mbenrich", "scrub"))
        src = beets_env.audio(beets_env.src / "untagged.flac")
        run = beets_env.driver(
            "pick",
            "MusicBrainz",
            REC_ID,
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={
                "MBSTUB_TRACK_ID": REC_ID,
                "MBSTUB_ARTIST_ID": ARTIST_ID,
                "MBSTUB_TRACK_TITLE": "Fairy Fountain",
                "MBSTUB_TRACK_ARTIST": "Mikel",
            },
        )
        assert run.code == 0, run
        dest = beets_env.music / beets_env.music_files()[0]
        mf = mediafile.MediaFile(dest)
        assert mf.genres == ["Électro"]
        assert len(mf.images) == 1
        assert mf.images[0].data == MINIMAL_JPEG
    finally:
        server.close()


def test_album_preserves_existing_per_track_genre_and_skips_redundant_rg_fetch(
    beets_env,
):
    routes = {
        f"/ws/2/release/{REL_ID}": _json_route(
            {
                "id": REL_ID,
                "genres": [],
                "release-group": {"id": RG_ID, "genres": []},
            }
        ),
        f"/ws/2/artist/{ARTIST_ID}": _json_route(
            {"id": ARTIST_ID, "genres": [{"name": "synthwave", "count": 4}]}
        ),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server)
        tracks = beets_env.album(beets_env.src, n=2)
        # Tag track 2 (not track 1, which beets uses to seed album.genres) so
        # album.genres starts empty and mbenrich runs while preserving track 2.
        mf1 = mediafile.MediaFile(tracks[1])
        mf1.genres = ["Preexisting Track Genre"]
        mf1.save()

        run = beets_env.driver(
            "auto",
            "--placement=copy",
            singleton=False,
            env={
                "MBSTUB_ALBUM_ID": REL_ID,
                "MBSTUB_RG_ID": RG_ID,
                "MBSTUB_ARTIST_ID": ARTIST_ID,
            },
        )
        assert run.code == 0, run
        genres_by_title = {}
        for rel in beets_env.music_files():
            mf = mediafile.MediaFile(beets_env.music / rel)
            genres_by_title[mf.title] = mf.genres
        assert genres_by_title == {
            "Song Number 1": ["Synthwave"],
            "Song Number 2": ["Preexisting Track Genre"],
        }
        # Because release response already included release-group.genres: [],
        # mbenrich must NOT make a redundant /ws/2/release-group/{RG_ID} call.
        assert f"/ws/2/release/{REL_ID}" in server.requests
        assert f"/ws/2/artist/{ARTIST_ID}" in server.requests
        assert f"/ws/2/release-group/{RG_ID}" not in server.requests
    finally:
        server.close()


def test_musicbrainz_is_asked_encrypted_and_a_mirror_as_it_was_set(monkeypatch):
    asked = []

    def send(adapter, request, **kwargs):
        asked.append(request.url.split("/ws/2/")[0])
        raise requests.ConnectionError("no network here")

    monkeypatch.setattr(requests.adapters.HTTPAdapter, "send", send)
    monkeypatch.setattr(time, "sleep", lambda seconds: None)
    mod = _load_mbenrich_module()
    mod.config["musicbrainz"]["https"] = False
    for host, base in [
        ("musicbrainz.org", "https://musicbrainz.org"),
        ("http://musicbrainz.org", "https://musicbrainz.org"),
        ("beta.musicbrainz.org", "https://beta.musicbrainz.org"),
        ("mirror.invalid:5000", "http://mirror.invalid:5000"),
        ("https://mirror.invalid", "https://mirror.invalid"),
        ("notmusicbrainz.org", "http://notmusicbrainz.org"),
    ]:
        mod.config["musicbrainz"]["host"] = host
        asked.clear()
        assert mod.MBEnrichPlugin()._mb_get("artist", ARTIST_ID, "genres") is None
        assert set(asked) == {base}, host


def test_transient_500_is_not_poisoned_and_oversized_or_invalid_caa_is_skipped():
    mod = _load_mbenrich_module()
    calls = {"mb": 0}

    class DynamicHandler(BaseHTTPRequestHandler):
        def do_GET(self):
            path = urlparse(self.path).path
            if path == f"/ws/2/artist/{ARTIST_ID}":
                calls["mb"] += 1
                if calls["mb"] == 1:
                    self.send_response(500)
                    self.end_headers()
                    return
                body = json.dumps(
                    {"id": ARTIST_ID, "genres": [{"name": "jazz", "count": 3}]}
                ).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            if path == f"/caa/release/{REL_ID}/front-500":
                body = b"<html>not an image</html>"
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            if path == f"/caa/release/{REL_ID}/front":
                body = MINIMAL_JPEG + b"\x00" * 500
                self.send_response(200)
                self.send_header("Content-Type", "image/jpeg")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            self.send_response(404)
            self.end_headers()

        def log_message(self, format, *args):
            pass

    httpd = ThreadingHTTPServer(("127.0.0.1", 0), DynamicHandler)
    port = httpd.server_address[1]
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        mod.config["musicbrainz"]["host"] = f"127.0.0.1:{port}"
        mod.config["musicbrainz"]["https"] = False
        mod.config["musicbrainz"]["ratelimit"] = 1000
        mod.config["musicbrainz"]["ratelimit_interval"] = 1
        plugin = mod.MBEnrichPlugin()
        plugin.config["caa_url"] = f"http://127.0.0.1:{port}/caa"
        plugin.config["max_art_bytes"] = 200

        # First call hits transient 500 -> returns None, NOT cached.
        assert plugin._mb_get("artist", ARTIST_ID, "genres") is None
        # Second call succeeds because the 500 did not poison _mb_cache.
        res = plugin._mb_get("artist", ARTIST_ID, "genres")
        assert res is not None and res["genres"][0]["name"] == "jazz"
        assert calls["mb"] == 2

        # HTML payload at front-500 rejected, oversized JPEG at front rejected.
        assert plugin._fetch_caa_art(REL_ID, "") is None
    finally:
        httpd.shutdown()
        httpd.server_close()


def test_rematch_in_place_enriches_already_indexed_singleton_without_duplicates(
    beets_env,
):
    """Re-running beets in place on an already-indexed singleton preserves its path and
    `added` timestamp, avoids duplicate DB rows, and fills missing genres + CAA cover art."""
    # Step 1: Index the track cleanly without genres or cover art (simulating an older library).
    track = beets_env.mp3(
        beets_env.music / "Artist" / "Track.mp3",
        artist="Zzqx Artist",
        albumartist="Zzqx Artist",
        album="Qzz Album",
        title="Song Number 1",
    )
    beets_env.configure(plugins=())
    first = beets_env.driver(
        "asis",
        "--placement=in-place",
        sources=(track,),
        singleton=True,
        duplicates="keep-no-remove",
    )
    assert first.code == 0, first
    added_before = beets_env.ls("$added")
    assert len(added_before) == 1
    mf_before = mediafile.MediaFile(track)
    assert not mf_before.genres
    assert not mf_before.images

    # Step 2: Re-run beets in place with mbenrich enabled (EnrichInPlace).
    server = _StubServer(
        {
            f"/ws/2/recording/{REC_ID}": _json_route(
                {
                    "id": REC_ID,
                    "genres": [{"name": "ambient", "count": 4}],
                    "releases": [
                        {
                            "id": REL_ID,
                            "title": "Qzz Album",
                            "status": "Official",
                            "date": "2020-01-01",
                            "release-group": {
                                "id": RG_ID,
                                "primary-type": "Album",
                                "secondary-types": [],
                            },
                        }
                    ],
                }
            ),
            f"/caa/release/{REL_ID}/front-500": (200, "image/jpeg", MINIMAL_JPEG),
        }
    )
    try:
        _configure_mbenrich(beets_env, server)
        second = beets_env.driver(
            "auto",
            "--placement=in-place",
            sources=(track,),
            singleton=True,
            duplicates="keep-no-remove",
            env={
                "MBSTUB_TRACK_ID": REC_ID,
                "MBSTUB_ALBUM_ID": REL_ID,
                "MBSTUB_RG_ID": RG_ID,
                "MBSTUB_ARTIST_ID": ARTIST_ID,
            },
        )
        assert second.code == 0, second
        # Path untouched, zero duplicate rows, `added` timestamp preserved.
        assert track.exists()
        assert beets_env.music_files() == ["Artist/Track.mp3"]
        added_after = beets_env.ls("$added")
        assert added_after == added_before
        assert beets_env.ls("$genres") == ["Ambient"]

        mf_after = mediafile.MediaFile(track)
        assert mf_after.genres == ["Ambient"]
        assert mf_after.images and mf_after.images[0].data == MINIMAL_JPEG
    finally:
        server.close()


def test_album_art_fallback_embeds_existing_cover_and_caa_on_rematch(beets_env):
    """When re-importing an album whose tracks lack embedded art, mbenrich embeds the
    existing album artpath if present, or falls back to CAA when artpath is absent."""
    album_dir = beets_env.music / "Zzqx Artist" / "Qzz Album"
    tracks = beets_env.album(album_dir, n=2)
    cover = album_dir / "cover.jpg"
    cover.write_bytes(MINIMAL_JPEG)

    # First import with only fetchart (no embedart): album gets cover.jpg as artpath,
    # while track files have NO embedded art.
    beets_env.configure(plugins=("fetchart",))
    first = beets_env.driver(
        "asis",
        "--placement=in-place",
        sources=(album_dir,),
        duplicates="keep-no-remove",
    )
    assert first.code == 0, first
    for t in tracks:
        assert not mediafile.MediaFile(t).images

    # Re-import in place with fetchart + embedart + mbenrich: cover.jpg already exists at
    # artdest so fetchart/embedart skip embedding, and mbenrich fills the gap from artpath
    # without hitting CAA.
    server = _StubServer(
        {
            f"/ws/2/release/{REL_ID}": _json_route(
                {
                    "id": REL_ID,
                    "genres": [{"name": "electronic", "count": 5}],
                    "release-group": {"id": RG_ID, "genres": []},
                }
            ),
            f"/caa/release/{REL_ID}/front-500": (200, "image/png", MINIMAL_PNG),
        }
    )
    try:
        _configure_mbenrich(
            beets_env,
            server,
            plugins=("mbstub", "fetchart", "embedart", "mbenrich"),
        )
        second = beets_env.driver(
            "auto",
            "--placement=in-place",
            sources=(album_dir,),
            duplicates="keep-no-remove",
            env={
                "MBSTUB_TRACK_ID": REC_ID,
                "MBSTUB_ALBUM_ID": REL_ID,
                "MBSTUB_RG_ID": RG_ID,
                "MBSTUB_ARTIST_ID": ARTIST_ID,
            },
        )
        assert second.code == 0, second
        # Both tracks got genres + embedded cover.jpg, and CAA was NOT requested.
        for t in tracks:
            mf = mediafile.MediaFile(t)
            assert mf.genres == ["Electronic"]
            assert mf.images and mf.images[0].data == MINIMAL_JPEG
        assert not any(r.startswith("/caa/") for r in server.requests)
    finally:
        server.close()

    # Now test CAA fallback when no cover.jpg exists and fetchart is disabled.
    album2_dir = beets_env.music / "Zzqx Artist" / "Qzz Album CAA"
    tracks2 = beets_env.album(album2_dir, n=2)
    server2 = _StubServer(
        {
            f"/ws/2/release/{REL_ID}": _json_route(
                {
                    "id": REL_ID,
                    "genres": [{"name": "ambient", "count": 3}],
                    "release-group": {"id": RG_ID, "genres": []},
                }
            ),
            f"/caa/release/{REL_ID}/front-500": (200, "image/png", MINIMAL_PNG),
        }
    )
    try:
        _configure_mbenrich(beets_env, server2, plugins=("mbstub", "mbenrich"))
        third = beets_env.driver(
            "auto",
            "--placement=in-place",
            sources=(album2_dir,),
            duplicates="keep-no-remove",
            env={
                "MBSTUB_TRACK_ID": REC_ID,
                "MBSTUB_ALBUM_ID": REL_ID,
                "MBSTUB_RG_ID": RG_ID,
                "MBSTUB_ARTIST_ID": ARTIST_ID,
            },
        )
        assert third.code == 0, third
        for t in tracks2:
            mf = mediafile.MediaFile(t)
            assert mf.genres == ["Ambient"]
            assert mf.images and mf.images[0].data == MINIMAL_PNG
        assert f"/caa/release/{REL_ID}/front-500" in server2.requests
    finally:
        server2.close()


def test_extract_genres_community_tag_fallback_filters_noise():
    mod = _load_mbenrich_module()
    tags = mod._extract_genres(
        [
            {"name": "2018", "count": 50},
            {"name": "1990s", "count": 40},
            {"name": "seen live", "count": 30},
            {"name": "favorite", "count": 20},
            {"name": "vinyl", "count": 15},
            {"name": "---", "count": 25},
            {"name": "10/10", "count": 18},
            {"name": "lo-fi hip hop", "count": 5},
            {"name": "video game music", "count": 3},
            {"name": "a", "count": 99},
        ],
        limit=4,
        title_case=True,
        filter_community=True,
    )
    assert tags == ["Lo-Fi Hip Hop", "Video Game Music"]


def test_singleton_falls_back_to_community_tags_and_secondary_release_art(beets_env):
    """When the primary release has no official genres and 404s on CAA, mbenrich
    falls back to a secondary release for CAA art and to community tags for genres."""
    primary_rel = "11111111-1111-4111-8111-111111111111"
    primary_rg = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    secondary_rel = REL_ID
    secondary_rg = RG_ID

    routes = {
        f"/ws/2/recording/{REC_ID}": _json_route(
            {
                "id": REC_ID,
                "title": "Fairy Fountain",
                "genres": [],
                "tags": [],
                "artist-credit": [{"artist": {"id": ARTIST_ID, "name": "Mikel"}}],
                "releases": [
                    {
                        "id": primary_rel,
                        "title": "Zelda & Chill",
                        "status": "Official",
                        "date": "2018-09-14",
                        "release-group": {
                            "id": primary_rg,
                            "primary-type": "Album",
                        },
                    },
                    {
                        "id": secondary_rel,
                        "title": "Zelda & Chill (Deluxe)",
                        "status": "Official",
                        "date": "2019-01-01",
                        "release-group": {
                            "id": secondary_rg,
                            "primary-type": "Album",
                        },
                    },
                ],
            }
        ),
        f"/ws/2/release/{primary_rel}": _json_route(
            {
                "id": primary_rel,
                "genres": [],
                "tags": [{"name": "seen live", "count": 10}, {"name": "lo-fi", "count": 4}],
                "release-group": {"id": primary_rg, "genres": [], "tags": []},
            }
        ),
        f"/ws/2/release/{secondary_rel}": _json_route(
            {
                "id": secondary_rel,
                "genres": [],
                "tags": [{"name": "chillhop", "count": 2}],
                "release-group": {"id": secondary_rg, "genres": [], "tags": []},
            }
        ),
        f"/ws/2/artist/{ARTIST_ID}": _json_route(
            {"id": ARTIST_ID, "genres": [], "tags": []}
        ),
        # Primary release and its RG 404 on CAA; secondary release succeeds.
        f"/caa/release/{secondary_rel}/front-500": (200, "image/jpeg", MINIMAL_JPEG),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server, plugins=("mbstub", "mbenrich"))
        src = beets_env.mp3(
            beets_env.src / "Fairy Fountain.mp3",
            artist="Mikel",
            title="Fairy Fountain",
            album="Zelda & Chill",
        )
        run = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID, "MBSTUB_ARTIST_ID": ARTIST_ID},
        )
        assert run.code == 0, run
        dest = beets_env.music / beets_env.music_files()[0]
        mf = mediafile.MediaFile(dest)
        assert mf.genres == ["Lo-Fi"]
        assert len(mf.images) == 1
        assert mf.images[0].data == MINIMAL_JPEG
    finally:
        server.close()


def test_mbtwopass_skips_empty_untagged_musicbrainz_query():
    spec = importlib.util.spec_from_file_location(
        "mbtwopass_under_test", REPO_PLUGINS / "mbtwopass.py"
    )
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)

    calls = []
    orig = mod._ORIGINAL_CANDIDATES
    try:
        mod._ORIGINAL_CANDIDATES = lambda *args, **kwargs: (calls.append(args) or [])
        dummy_self = type("DummyMB", (), {})()
        assert mod._item_candidates(dummy_self, object(), "", "") == []
        assert mod._item_candidates(dummy_self, object(), "   ", None) == []
        assert mod._item_candidates(dummy_self, object(), "---", "???") == []
        assert calls == []
    finally:
        mod._ORIGINAL_CANDIDATES = orig


def test_official_artist_genre_wins_over_community_tags_and_fallback_tags_can_be_disabled(
    beets_env,
):
    routes = {
        f"/ws/2/recording/{REC_ID}": _json_route(
            {
                "id": REC_ID,
                "title": "Fairy Fountain",
                "genres": [],
                "tags": [{"name": "chillhop", "count": 9}],
                "artist-credit": [{"artist": {"id": ARTIST_ID, "name": "Mikel"}}],
                "releases": [],
            }
        ),
        f"/ws/2/artist/{ARTIST_ID}": _json_route(
            {
                "id": ARTIST_ID,
                "genres": [{"name": "electronic", "count": 2}],
                "tags": [{"name": "video game music", "count": 12}],
            }
        ),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server, plugins=("mbstub", "mbenrich"))
        src = beets_env.mp3(
            beets_env.src / "OfficialWins.mp3",
            artist="Mikel",
            title="Fairy Fountain",
            album="Zelda & Chill",
        )
        run = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(src,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID, "MBSTUB_ARTIST_ID": ARTIST_ID},
        )
        assert run.code == 0, run
        dest = beets_env.music / beets_env.music_files()[0]
        assert mediafile.MediaFile(dest).genres == ["Electronic"]
    finally:
        server.close()

    # With fallback_tags disabled and no official genres anywhere, genres stay empty.
    routes2 = {
        f"/ws/2/recording/{REC_ID}": _json_route(
            {
                "id": REC_ID,
                "title": "Fairy Fountain",
                "genres": [],
                "tags": [{"name": "chillhop", "count": 9}],
                "artist-credit": [{"artist": {"id": ARTIST_ID, "name": "Mikel"}}],
                "releases": [],
            }
        ),
        f"/ws/2/artist/{ARTIST_ID}": _json_route(
            {"id": ARTIST_ID, "genres": [], "tags": [{"name": "lo-fi", "count": 5}]}
        ),
    }
    server2 = _StubServer(routes2)
    try:
        _configure_mbenrich(
            beets_env,
            server2,
            plugins=("mbstub", "mbenrich"),
            mbenrich_cfg={"fallback_tags": False},
        )
        src2 = beets_env.mp3(
            beets_env.src / "NoFallback.mp3",
            artist="Mikel",
            title="No Fallback",
            album="Zelda & Chill",
        )
        run2 = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(src2,),
            singleton=True,
            env={"MBSTUB_TRACK_ID": REC_ID, "MBSTUB_ARTIST_ID": ARTIST_ID},
        )
        assert run2.code == 0, run2
        all_files = sorted(beets_env.music_files())
        target = next(p for p in all_files if "No Fallback" in p)
        assert not mediafile.MediaFile(beets_env.music / target).genres
    finally:
        server2.close()


def test_album_falls_back_to_community_tags_when_official_genres_absent(beets_env):
    routes = {
        f"/ws/2/release/{REL_ID}": _json_route(
            {
                "id": REL_ID,
                "genres": [],
                "tags": [{"name": "10/10", "count": 9}, {"name": "synthwave", "count": 4}],
                "release-group": {"id": RG_ID, "genres": [], "tags": []},
            }
        ),
        f"/ws/2/artist/{ARTIST_ID}": _json_route(
            {"id": ARTIST_ID, "genres": [], "tags": []}
        ),
    }
    server = _StubServer(routes)
    try:
        _configure_mbenrich(beets_env, server, plugins=("mbstub", "mbenrich"))
        album_dir = beets_env.src / "TagAlbum"
        album_dir.mkdir()
        beets_env.mp3(
            album_dir / "01.mp3",
            artist="Mikel",
            title="Track One",
            album="Tag Album",
            tracknumber="1",
        )
        run = beets_env.driver(
            "auto",
            "--placement=copy",
            sources=(album_dir,),
            env={
                "MBSTUB_TRACK_ID": REC_ID,
                "MBSTUB_ALBUM_ID": REL_ID,
                "MBSTUB_RG_ID": RG_ID,
                "MBSTUB_ARTIST_ID": ARTIST_ID,
            },
        )
        assert run.code == 0, run
        dest = beets_env.music / beets_env.music_files()[0]
        assert mediafile.MediaFile(dest).genres == ["Synthwave"]
    finally:
        server.close()
