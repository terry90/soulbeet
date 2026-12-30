"""The retries of beets come without their pauses."""

from beets.plugins import BeetsPlugin
from urllib3.util.retry import Retry


class NoWaitPlugin(BeetsPlugin):
    def __init__(self):
        super().__init__()
        Retry.get_backoff_time = lambda self: 0
