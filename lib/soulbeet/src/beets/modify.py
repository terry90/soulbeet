# Runs `beet modify` with Soulbeet's HardlinkWriteGuard and KnownTags plugins
# active before beets.ui.main() loads any user plugins or writes audio files.
#
#   python -P -c <this file> <beet global args> modify ...
#
# HardlinkWriteGuard refuses symbolic links and atomically CoW-detaches any
# hardlinked regular file (st_nlink > 1) right before beets opens it for
# writing, so in-place tag edits never mutate another user's shared copy.
# KnownTags omits empty/null tags (such as year 0 -> "0000") on write.
import os
import shutil
import stat
import sys
import tempfile

import beets.ui
from beets.dbcore import types
from beets.plugins import BeetsPlugin
from mediafile import MP4TupleStorageStyle


def path_text(path):
    return os.fsencode(path).decode("utf-8", "replace")


def cow_break_hardlink(target, st):
    """Atomically replaces a hardlinked regular file with a private copy
    (copy to sibling temp file, preserve mode & mtime, fsync, os.replace)
    so tag writes never mutate another user's hardlinked copy."""
    target_bytes = os.fsencode(target)
    parent = os.path.dirname(target_bytes) or b"."
    fd, tmp_path = tempfile.mkstemp(prefix=b".soulbeet-cow-", suffix=b".tmp", dir=parent)
    try:
        with os.fdopen(fd, "wb") as dst:
            with open(target_bytes, "rb") as src:
                shutil.copyfileobj(src, dst, length=1024 * 1024)
            dst.flush()
            os.fsync(dst.fileno())
        try:
            os.chmod(tmp_path, stat.S_IMODE(st.st_mode))
        except OSError:
            pass
        try:
            os.utime(tmp_path, ns=(st.st_atime_ns, st.st_mtime_ns))
        except OSError:
            pass
        os.replace(tmp_path, target_bytes)
    except BaseException:
        try:
            os.unlink(tmp_path)
        except OSError:
            pass
        raise


class HardlinkWriteGuard(BeetsPlugin):
    """Refuses symlinks and CoW-breaks st_nlink > 1 before beets writes tags."""

    def __init__(self):
        super().__init__("soulbeet")
        self.register_listener("write", self.before_write)

    def before_write(self, item, path=None, tags=None):
        target = path if path is not None else getattr(item, "path", None)
        if target is None:
            return
        try:
            st = os.lstat(target)
        except OSError:
            return
        if stat.S_ISLNK(st.st_mode):
            raise beets.ui.UserError(
                f"refusing to write tags through symlink: {path_text(target)}"
            )
        if not stat.S_ISREG(st.st_mode) or st.st_nlink <= 1:
            return
        cow_break_hardlink(target, st)


_STORE_PAIR = MP4TupleStorageStyle.store


def _store_pair(self, mutagen_file, value):
    if any(value):
        _STORE_PAIR(self, mutagen_file, value)
    elif self.key in mutagen_file:
        del mutagen_file[self.key]


class KnownTags(BeetsPlugin):
    """Leaves out of each file beets writes the tags it has no value for."""

    def __init__(self):
        super().__init__("soulbeet")
        self.register_listener("write", self.leave_out_nulls)
        MP4TupleStorageStyle.store = _store_pair

    def leave_out_nulls(self, item, tags):
        for key, value in tags.items():
            kind = item._type(key)
            if value is None or isinstance(kind.null, bool):
                continue
            if kind.to_sql(value) == kind.to_sql(kind.null) or (
                isinstance(kind, types.String) and value == ""
            ):
                tags[key] = None


HardlinkWriteGuard()
KnownTags()

beets.ui.main(sys.argv[1:])
