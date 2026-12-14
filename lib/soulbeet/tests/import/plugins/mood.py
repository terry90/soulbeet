"""A media field of a plugin's own, typed as text: SOULBEET_MOOD, read from and
written to files like the fields beets ships.

Uses a custom tag name rather than MOOD so it does not collide with mediafile's
built-in mood field (added in mediafile 0.18.0)."""

from beets.dbcore import types
from beets.plugins import BeetsPlugin
from mediafile import MediaField, MP3DescStorageStyle, MP4StorageStyle, StorageStyle


class MoodPlugin(BeetsPlugin):
    item_types = {"soulbeet_mood": types.STRING}

    def __init__(self):
        super().__init__()
        self.add_media_field(
            "soulbeet_mood",
            MediaField(
                MP3DescStorageStyle("SOULBEET_MOOD"),
                MP4StorageStyle("----:com.apple.iTunes:SOULBEET_MOOD"),
                StorageStyle("SOULBEET_MOOD"),
            ),
        )
