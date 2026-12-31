"""MusicBrainz search with few requests, in two passes for a single track.

beets looks up every result of a search, 20 requests or more for one song.
What a search answers says already how close each result is, so this plugin
looks up the nearest first and stops at one that fits exactly. A song or an
album without such a result gets all of them, as beets does it.

beets also sends `alias: <title>` alongside `recording: <title>` when it
searches for a single track. That term does not narrow the search, it adds
tokens to it, and MusicBrainz scores a recording higher the more often it
repeats them. A short, common title loses to a long repetitive one: searching
for Kowloon's "Wake Up" returns "Up Up Up Up Up Up" ahead of the exact
recording, which is then far enough away that a quiet import skips the file
with no explanation.

Dropping the alias term outright would cost the case it exists for, recordings
whose canonical MusicBrainz title differs from the file's. So this plugin
searches without it first and only falls back to the alias query when nothing
came back close enough to import. The common case gets an undiluted query, and
the alternate-title case still gets its second chance.

Soulbeet may answer a search from its music catalog, and marks each result of
it. Only those that fit exactly are looked up. Without one, MusicBrainz is
searched.

The beets methods this depends on are patched defensively: if a future beets
renames or reshapes them, the plugin logs and stays out of the way rather than
breaking every import.
"""

from beets import config
from beets.plugins import BeetsPlugin

try:
    from beets.autotag.distance import distance, track_distance
    from beets.autotag.hooks import AlbumInfo, TrackInfo
    from beets.autotag.match import assign_items
    from beetsplug.musicbrainz import MusicBrainzPlugin

    _ORIGINAL_FILTERS = MusicBrainzPlugin.get_search_query_with_filters
    _ORIGINAL_RESPONSE = MusicBrainzPlugin.get_search_response
    _IS_KNOWN_BEETS = all(
        callable(getattr(MusicBrainzPlugin, name, None))
        for name in (
            "_get_candidates",
            "album_for_id",
            "candidates",
            "item_candidates",
            "track_for_id",
        )
    )
except (ImportError, AttributeError):  # pragma: no cover - beets internals moved
    _IS_KNOWN_BEETS = False

# How many results of the music catalog are looked up before MusicBrainz is
# searched. They fit by title, artist and length, so the first nearly always does.
MOST_FROM_CATALOG = 3


def _strong_threshold():
    """The distance at or below which beets imports without asking."""
    return config["match"]["strong_rec_thresh"].as_number()


def _filters_without_alias(self, query_type, *args, **kwargs):
    """Drop the alias term from track searches unless the fallback asked for it."""
    query, filters = _ORIGINAL_FILTERS(self, query_type, *args, **kwargs)
    if query_type == "track" and not getattr(self, "_mbtwopass_alias", False):
        filters = {k: v for k, v in filters.items() if k != "alias"}
    return query, filters


def _search_response(self, params):
    """Remember a failed search, which beets logs and takes for an empty one."""
    self._mbtwopass_failed = True
    if getattr(self, "_mbtwopass_past_catalog", False):
        entity = "release" if params.query_type == "album" else "recording"
        found = self.mb_api.search(
            entity, dict(params.filters), limit=params.limit, catalog="no"
        )
    else:
        found = _ORIGINAL_RESPONSE(self, params)
    self._mbtwopass_failed = False
    return found


def _has_search_tokens(value):
    return any(ch.isalnum() for ch in (value or ""))


def _get(row, key):
    """A field of a search result, which beets 2.11 spells with underscores."""
    return row.get(key, row.get(key.replace("-", "_")))


def _artist(row):
    credits = _get(row, "artist-credit") or []
    return "".join(
        ((c.get("artist") or {}).get("name") or c.get("name") or "")
        + (c.get("joinphrase") or "")
        for c in credits
    )


def _is_exact(dist):
    # Every MusicBrainz result has the same penalty for its source.
    return all(key == "data_source" for key, _ in dist.items())


class _Track:
    """What a search for one track compares its results with."""

    def __init__(self, item):
        self.item = item

    def distance(self, info):
        return track_distance(self.item, info, incl_artist=True)

    def expected(self, row):
        """The distance as far as the search result tells."""
        length = row.get("length")
        info = TrackInfo(
            title=row.get("title"),
            track_id=row.get("id"),
            artist=_artist(row),
            length=length / 1000 if length else None,
            data_source="MusicBrainz",
        )
        return self.distance(info)


class _Album:
    """The same for an album. The search does not name its tracks, only how
    many there are."""

    def __init__(self, items):
        self.items = list(items)

    def distance(self, info):
        # beets takes no album without tracks.
        pairs = assign_items(self.items, info.tracks)[0] if info.tracks else []
        return distance(self.items, info, pairs)

    def expected(self, row):
        tracks = [
            TrackInfo(title=i.title, artist=i.artist, length=i.length, index=i.track)
            for i in self.items
        ]
        count = _get(row, "track-count") or len(tracks)
        tracks = tracks[:count]
        pairs = list(zip(self.items, tracks))
        tracks += [TrackInfo(title="") for _ in range(count - len(tracks))]
        media = row.get("media") or [{}]
        year = (row.get("date") or "")[:4]
        artist = _artist(row)
        info = AlbumInfo(
            tracks,
            album=row.get("title"),
            album_id=row.get("id"),
            artist=artist,
            va=artist.lower() == "various artists",
            media=media[0].get("format"),
            year=int(year) if year.isdigit() else None,
            country=row.get("country"),
            albumdisambig=row.get("disambiguation"),
            data_source="MusicBrainz",
        )
        return distance(self.items, info, pairs)


def _look_up(rows, wanted, look_up, seen):
    """What the lookups found, in the order of the search, and whether one
    fits exactly. The nearest is looked up first, and nothing after one that
    fits."""
    rows = [row for row in rows if row["id"] not in seen]
    expected = [wanted.expected(row) for row in rows]
    # Of equals the first stays first, as beets chooses among them.
    order = sorted(range(len(rows)), key=lambda nth: expected[nth].distance)
    is_from_catalog = any(row.get("soulbeet") for row in rows)
    if is_from_catalog:
        order = [nth for nth in order if _is_exact(expected[nth])][:MOST_FROM_CATALOG]
    found = {}
    for nth in order:
        info = look_up(rows[nth]["id"])
        seen.add(rows[nth]["id"])
        if info is None:
            continue
        found[nth] = info
        if _is_exact(wanted.distance(info)):
            return [found[nth] for nth in sorted(found)], True
    return [found[nth] for nth in sorted(found)], False


def _search(self, wanted, look_up, query, seen):
    """One search with its lookups, past the music catalog if nothing in that
    fits."""
    rows = self._get_candidates(*query)
    found, fits = _look_up(rows, wanted, look_up, seen)
    if fits or not any(row.get("soulbeet") for row in rows):
        return found
    self._mbtwopass_past_catalog = True
    try:
        rows = self._get_candidates(*query)
    finally:
        self._mbtwopass_past_catalog = False
    return _look_up(rows, wanted, look_up, seen)[0] + found


def _candidates(self, items, artist, album, va_likely):
    query = ("album", items, artist, album, va_likely)
    return _search(self, _Album(items), self.album_for_id, query, set())


def _item_candidates(self, item, artist, title):
    """Search without the alias term, then with it if nothing was close enough."""
    # Untagged or punctuation-only files produce an empty MusicBrainz Lucene
    # query, which returns HTTP 400 and triggers LookupFailed, hiding
    # AcoustID/chroma candidates in the match picker.
    if not _has_search_tokens(artist) and not _has_search_tokens(title):
        return []

    wanted = _Track(item)
    query = ("track", [item], artist, title, False)
    seen = set()
    candidates = _search(self, wanted, self.track_for_id, query, seen)

    threshold = _strong_threshold()
    is_strong = any(wanted.distance(c).distance <= threshold for c in candidates)
    if is_strong or self._mbtwopass_failed:
        return candidates

    self._mbtwopass_alias = True
    try:
        extra = _search(self, wanted, self.track_for_id, query, seen)
    finally:
        self._mbtwopass_alias = False

    if extra:
        self._log.debug(
            "alias fallback added {} candidate(s) for {} - {}",
            len(extra),
            artist,
            title,
        )
    return candidates + extra


class MBTwoPassPlugin(BeetsPlugin):
    def __init__(self):
        super().__init__()

        if not _IS_KNOWN_BEETS:
            self._log.warning(
                "beets internals moved, leaving the MusicBrainz search alone"
            )
            return

        MusicBrainzPlugin.get_search_query_with_filters = _filters_without_alias
        MusicBrainzPlugin.get_search_response = _search_response
        MusicBrainzPlugin.candidates = _candidates
        MusicBrainzPlugin.item_candidates = _item_candidates
