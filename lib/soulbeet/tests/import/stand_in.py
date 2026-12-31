"""A MusicBrainz on this machine that answers from made-up songs and albums."""

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

def mbid(kind, number):
    return f"{kind}0000000-0000-4000-8000-{number:012d}"


def credit(name):
    artist = {"id": mbid("a", len(name)), "name": name, "sort-name": name, "aliases": []}
    return [{"name": name, "joinphrase": "", "artist": artist}]


def song(number, title, artist="Zzqx Artist", secs=2, comment="", **more):
    """A recording as a lookup tells it."""
    return {
        "id": mbid("d", number),
        "title": title,
        "length": None if secs is None else secs * 1000,
        "disambiguation": comment,
        "video": False,
        "isrcs": [],
        "aliases": [],
        "artist-credit": credit(artist),
        "releases": [],
        **more,
    }


def album(number, title, songs, artist="Zzqx Artist", **more):
    """A release with one disc as a lookup tells it."""
    tracks = [
        {
            "id": mbid("e", 100 * number + position),
            "number": str(position),
            "position": position,
            "title": of["title"],
            "length": of["length"],
            "artist-credit": of["artist-credit"],
            "recording": of,
        }
        for position, of in enumerate(songs, 1)
    ]
    disc = {
        "position": 1,
        "format": "CD",
        "title": "",
        "track-count": len(tracks),
        "tracks": tracks,
    }
    return {
        "id": mbid("c", number),
        "title": title,
        "artist-credit": credit(artist),
        "disambiguation": "",
        "status": "Official",
        "date": "2001-02-03",
        "country": "FR",
        "barcode": None,
        "asin": None,
        "text-representation": {"language": None, "script": None},
        "release-group": {
            "id": mbid("b", number),
            "title": title,
            "disambiguation": "",
            "first-release-date": "2001-02-03",
            "primary-type": "Album",
            "secondary-types": [],
            "aliases": [],
        },
        "label-info": [],
        "aliases": [],
        "genres": [],
        "tags": [],
        "media": [disc],
        "track-count": len(tracks),
        **more,
    }


def in_search(entity, row):
    """What a search tells of it, which is less."""
    if entity == "recording":
        keys = ("id", "title", "length", "disambiguation", "artist-credit", "soulbeet")
    else:
        keys = ("id", "title", "artist-credit", "disambiguation", "status", "date")
        keys += ("country", "track-count", "soulbeet")
    return {key: row[key] for key in keys if row.get(key) is not None}


class StandIn:
    """Finds `found` in this order, and `by_alias` when asked for other names.
    `refuses(path, params)` says which requests get a 503. `before(path, params)`
    may return (status, body) in place of the answer."""

    def __init__(self, found=(), by_alias=None, refuses=lambda path, params: False,
                 before=lambda path, params: None):
        self.found = list(found)
        self.by_alias = self.found if by_alias is None else list(by_alias)
        self.refuses = refuses
        self.before = before
        # (path below /ws/2/, params) of each request.
        self.asked = []
        parent = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self):
                parts = urlsplit(self.path)
                params = {k: v[0] for k, v in parse_qs(parts.query).items()}
                path = parts.path.removeprefix("/ws/2/")
                parent.asked.append((path, params))
                status, body = parent.answer(path, params)
                body = json.dumps(body).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_CONNECT(self):
                parent.asked.append((self.path, {}))
                self.send_error(502)

            def log_message(self, *args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.address = f"127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def answer(self, path, params):
        if self.refuses(path, params):
            return 503, {"error": "The MusicBrainz web server is currently busy."}
        instead = self.before(path, params)
        if instead is not None:
            return instead
        entity, _, wanted = path.partition("/")
        known = [*self.found, *self.by_alias]
        kind = {"recording": "d", "release": "c"}[entity]
        if wanted:
            row = next((r for r in known if r["id"] == wanted), None)
            return (200, row) if row else (404, {"error": "Not Found"})
        rows = self.by_alias if "alias:" in params["query"] else self.found
        rows = [in_search(entity, r) for r in rows if r["id"].startswith(kind)]
        return 200, {"count": len(rows), "offset": 0, f"{entity}s": rows}

    @property
    def lookups(self):
        """The ids that were looked up."""
        return [path.split("/")[1] for path, _ in self.asked if "/" in path]

    @property
    def searches(self):
        return [params for path, params in self.asked if "/" not in path]

    def close(self):
        self.server.shutdown()
        self.server.server_close()
