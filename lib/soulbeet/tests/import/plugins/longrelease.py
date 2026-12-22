"""A metadata source that knows one release, with every track of it."""

import os

from beets.autotag.hooks import AlbumInfo, TrackInfo
from beets.metadata_plugins import MetadataSourcePlugin


class LongReleasePlugin(MetadataSourcePlugin):
    def album_for_id(self, album_id):
        total = int(os.environ["LONGRELEASE_TRACKS"])
        tracks = [
            TrackInfo(
                title=f"Song Number {i}",
                track_id=f"long-t-{i}",
                artist="Zzqx Artist",
                length=2.0,
                index=i,
                medium=1,
                medium_index=i,
                medium_total=total,
                data_source="LongRelease",
            )
            for i in range(1, total + 1)
        ]
        return AlbumInfo(
            tracks,
            album="Qzz Album",
            album_id="long-a-1",
            artist="Zzqx Artist",
            artist_id="long-ar-1",
            data_source="LongRelease",
            mediums=1,
        )

    def track_for_id(self, track_id):
        return None

    def candidates(self, items, artist, album, va_likely):
        return [self.album_for_id("long-a-1")]

    def item_candidates(self, item, artist, title):
        return []
