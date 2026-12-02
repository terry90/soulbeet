"""Stub metadata source returning deterministic MusicBrainz UUIDs for mbenrich tests."""

import os

from beets.autotag.hooks import AlbumInfo, TrackInfo
from beets.metadata_plugins import MetadataSourcePlugin


class MBStubPlugin(MetadataSourcePlugin):
    def album_for_id(self, album_id):
        return None

    def track_for_id(self, track_id):
        artist_id = os.environ.get("MBSTUB_ARTIST_ID", "")
        title = os.environ.get("MBSTUB_TRACK_TITLE", "Fairy Fountain")
        artist = os.environ.get("MBSTUB_TRACK_ARTIST", "Mikel")
        return TrackInfo(
            title=title,
            artist=artist,
            track_id=track_id,
            artist_id=artist_id or None,
            length=2.0,
            data_source="MusicBrainz",
        )

    def candidates(self, items, artist, album, va_likely):
        album_id = os.environ.get("MBSTUB_ALBUM_ID", "")
        rg_id = os.environ.get("MBSTUB_RG_ID", "")
        artist_id = os.environ.get("MBSTUB_ARTIST_ID", "")
        track_id = os.environ.get("MBSTUB_TRACK_ID", "")
        tracks = [
            TrackInfo(
                title=it.title,
                track_id=track_id or f"00000000-0000-4000-8000-00000000000{i}",
                artist=it.artist,
                artist_id=artist_id or None,
                length=it.length,
                index=i,
                medium=1,
                medium_index=i,
                medium_total=len(items),
                data_source="MusicBrainz",
            )
            for i, it in enumerate(items, 1)
        ]
        return [
            AlbumInfo(
                tracks,
                album=album,
                album_id=album_id,
                releasegroup_id=rg_id or None,
                artist=artist,
                artist_id=artist_id or None,
                data_source="MusicBrainz",
                mediums=1,
            )
        ]

    def item_candidates(self, item, artist, title):
        track_id = os.environ.get("MBSTUB_TRACK_ID", "")
        artist_id = os.environ.get("MBSTUB_ARTIST_ID", "")
        return [
            TrackInfo(
                title=item.title,
                artist=item.artist,
                track_id=track_id,
                artist_id=artist_id or None,
                length=item.length,
                data_source="MusicBrainz",
            )
        ]
