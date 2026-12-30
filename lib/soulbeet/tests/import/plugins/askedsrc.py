"""A MusicBrainz stand-in that knows one recording and one release by id, and
appends each question it is asked to the file ASKEDSRC_LOG.

ASKEDSRC_KNOWS describes them as JSON: "title", "artist" and "length" of the
songs, one title per song. ASKEDSRC_REFUSES=1 refuses each lookup by id.
A search finds a recording or release of its own that fits the files exactly
when ASKEDSRC_FINDS=1, else one that does not fit. With ASKEDSRC_FINDS_ASKED
set to an id it finds the recording of that id as well, longer than
the file by the length it is known with."""

import json
import os

from beets.autotag.hooks import AlbumInfo, TrackInfo
from beets.metadata_plugins import MetadataSourcePlugin

SOURCE = "MusicBrainz"


def _asked(question):
    with open(os.environ["ASKEDSRC_LOG"], "a", encoding="utf-8") as log:
        log.write(f"{question}\n")


def _songs(prefix, titles, artist, length):
    return [
        TrackInfo(
            title=title,
            artist=artist,
            track_id=f"{prefix}-{i}",
            length=length,
            index=i,
            medium=1,
            medium_index=i,
            medium_total=len(titles),
            data_source=SOURCE,
        )
        for i, title in enumerate(titles, 1)
    ]


def _album(album_id, title, artist, songs):
    return AlbumInfo(
        songs,
        album=title,
        album_id=album_id,
        artist=artist,
        data_source=SOURCE,
        mediums=1,
    )


class AskedSrcPlugin(MetadataSourcePlugin):
    def _known(self, question):
        _asked(question)
        if os.environ.get("ASKEDSRC_REFUSES"):
            raise RuntimeError("too many 503 error responses")
        return json.loads(os.environ["ASKEDSRC_KNOWS"])

    def track_for_id(self, track_id):
        known = self._known(f"track {track_id}")
        [song] = _songs("asked", known["titles"][:1], known["artist"], known["length"])
        song.track_id = track_id
        return song

    def album_for_id(self, album_id):
        known = self._known(f"album {album_id}")
        songs = _songs("asked", known["titles"], known["artist"], known["length"])
        return _album(album_id, known["album"], known["artist"], songs)

    def item_candidates(self, item, artist, title):
        _asked("search track")
        if os.environ.get("ASKEDSRC_FINDS"):
            found = _songs("found", [item.title], item.artist, item.length)
            asked = os.environ.get("ASKEDSRC_FINDS_ASKED")
            if asked:
                known = json.loads(os.environ["ASKEDSRC_KNOWS"])
                length = item.length + known["length"]
                [song] = _songs("asked", known["titles"], known["artist"], length)
                song.track_id = asked
                found.append(song)
            return found
        return _songs("found", ["Something Else"], "Somebody Else", item.length + 90)

    def candidates(self, items, artist, album, va_likely):
        _asked("search album")
        if os.environ.get("ASKEDSRC_FINDS"):
            songs = _songs("found", [i.title for i in items], artist, items[0].length)
            return [_album("found", album, artist, songs)]
        songs = _songs("found", ["Something Else"], "Somebody Else", 90)
        return [_album("found", "Other Album", "Somebody Else", songs)]
