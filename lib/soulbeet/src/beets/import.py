# Runs one beets import: beets' own CLI (beets.ui.main) with the import
# session swapped for one that records or steers the choice step.
#
#   python -P -c <this file> REPORT DUPLICATES CHOICE -- <beet args>
#
# DUPLICATES is one of
#   as-configured      beets handles duplicates as its config says
#   report-removals    where the config says remove, beets keeps the library's
#                      earlier copy and the report names the removal it wanted
#   skip               beets skips a task whose music the library already has,
#                      whatever its config says
#   replace            beets keeps every earlier copy and the report names each
#                      as a removal it wanted, whatever its config says
#   keep-no-remove     beets keeps every earlier copy and refuses any file deletion
#   replace-same-path  beets keeps files on disk and refuses file deletion, then
#                      removes prior DB rows sharing the exact imported path
#                      (and any prior albums left empty) only after a match succeeds
#
# CHOICE is one of
#   auto            decide as `beet import -q` does, recording each task's candidates
#   asis            import with the files' own tags (-A); refused when one lacks them
#   pick SOURCE ID  apply what SOURCE returns for ID (-S ID), whatever its distance
#
# auto takes --asked-for=ID, the recording or release the files were downloaded
# for (look_up_first).
#
# --musicbrainz=HOST:PORT names the service of Soulbeet that answers for
# musicbrainz.org. It is not asked when the beets config sets musicbrainz.host.
#
# REPORT gets {"tasks": [...], "pick_missing": bool, "refused": str or null,
# "duplicates": [...], "items": [...]}, also when beets fails. Tasks are
# recorded in auto mode only, each with its files' own tags. "duplicates" holds
# each duplicate decision beets logs as replace, keep or skip, with the library
# files it is about (a skip with the library items); in a report-removals run a
# removal beets wanted, and in a replace run every duplicate, is a
# "removal_wanted" entry with the library items it would have deleted and,
# once the task's files are in place, the id and path of each item it
# imported. "items" holds each file beets imported, as it
# stored it. stdout carries nothing but beets' own output.
#
# Every file beets writes in the run gets only the tags that have a value
# (KnownTags).
import json
import os
import re
import shutil
import stat
import sys
import tempfile
import time
import unicodedata
from urllib.parse import urlsplit

import beets


def import_hook():
    """Whether this beets has what import.py hooks into: an import session
    built from a module global it can replace (beets 2.6), and an id on every
    match (2.8). probe.py and import.py each hold this function, and a test
    keeps the two equal."""
    from beets.autotag.hooks import AlbumInfo, TrackInfo
    from beets.ui.commands import import_
    from beets.ui.commands.import_.session import TerminalImportSession

    return (
        import_.TerminalImportSession is TerminalImportSession
        and "TerminalImportSession" in import_.import_files.__code__.co_names
        # Looked up in the package itself, where import.py swaps it.
        and import_.import_files.__globals__ is vars(import_)
        and all(
            isinstance(getattr(info, "id", None), property)
            for info in (AlbumInfo, TrackInfo)
        )
    )


try:
    hooked = import_hook()
except (ImportError, AttributeError):
    hooked = False
if not hooked:
    print(
        "error: soulbeet cannot hook into this beets version's import"
        f" (found {beets.__version__}); it supports beets 2.8 to 2.11",
        file=sys.stderr,
    )
    sys.exit(1)

import beets.ui
import requests
from beets import config, util
from beets.autotag.hooks import AlbumMatch
from beets.autotag.match import Recommendation, _recommendation
from beets.dbcore import types
from beets.dbcore.query import NoneQuery
from beets.importer import Action
from beets.importer.tasks import ImportTask, ImportTaskFactory, SingletonImportTask
from beets.plugins import BeetsPlugin
from beets.ui.commands import import_ as import_cmd
from mediafile import MP4TupleStorageStyle

DUPLICATES = (
    "as-configured",
    "report-removals",
    "skip",
    "replace",
    "keep-no-remove",
    "replace-same-path",
)
PLACEMENTS = ("default", "copy", "move", "in-place")

USAGE = (
    f"usage: import.py REPORT ({' | '.join(DUPLICATES)})"
    " (auto | asis | register | pick SOURCE ID)"
    f" [--placement=({' | '.join(PLACEMENTS)})] [--dry-run] [--files-only]"
    " [--asked-for=ID] [--musicbrainz=HOST:PORT] -- BEET_ARGS"
)

report = {
    "tasks": [],
    "pick_missing": False,
    "refused": None,
    "duplicates": [],
    "items": [],
    "imported_source_paths": [],
    "skipped_source_paths": [],
}

# The run log statuses of a duplicate decision the report names, as it names
# them.
DUPLICATE_ACTIONS = {
    "duplicate-replace": "replaced",
    "duplicate-keep": "kept",
    "duplicate-skip": "skipped",
}


def path_text(path):
    """A path as report text. The report is read as strict UTF-8, so bytes
    that do not decode become U+FFFD."""
    return os.fsencode(path).decode("utf-8", "replace")


def item_record(item, match=None):
    """A library item as the report names it. `match` is the match beets
    applied to its task (task.match, importer/tasks.py:167 in 2.11, :165 in
    2.8), None when it applied none; it is measured as a candidate's
    per_mille is."""
    return {
        "path": path_text(item.path),
        "recording_mbid": item.mb_trackid or None,
        "artist": item.artist,
        "title": item.title,
        "beets_id": item.id,
        "release_mbid": item.mb_albumid or None,
        "album": item.album,
        "match_per_mille": None if match is None else per_mille(match),
    }


def _norm_meta(value):
    return " ".join(unicodedata.normalize("NFC", value or "").casefold().split())


def _matching_album_items(task, lib):
    """Include album tracks missed by beets' singleton-only duplicate query.
    A recording can belong to several releases, so never ignore a conflicting
    album or recording ID even when artist, title and track number match."""
    info = task.chosen_info()
    task_path = task.item.path
    wanted_mbid = (
        info.get("mb_trackid") or info.get("track_id")
        or getattr(task.item, "mb_trackid", None) or ""
    ).strip()
    release = (info.get("mb_albumid") or getattr(task.item, "mb_albumid", None) or "").strip()
    artist_k = _norm_meta(info.get("artist") or task.item.artist)
    title_k = _norm_meta(info.get("title") or task.item.title)
    album_k = _norm_meta(info.get("album") or task.item.album)

    matches = []
    for existing in lib.items():
        if existing.album_id is None or existing.path == task_path:
            continue
        existing_album = _norm_meta(existing.album)
        if album_k and existing_album and album_k != existing_album:
            continue
        existing_release = (getattr(existing, "mb_albumid", None) or "").strip()
        if release and existing_release and release != existing_release:
            continue
        existing_mbid = (existing.mb_trackid or "").strip()
        if wanted_mbid and existing_mbid:
            if existing_mbid == wanted_mbid:
                matches.append(existing)
            continue
        if (
            artist_k and title_k
            and _norm_meta(existing.artist) == artist_k
            and _norm_meta(existing.title) == title_k
        ):
            matches.append(existing)
    return matches


def remember_duplicates(cls, items_of):
    """Keeps, on each task, the library items its duplicate check found and
    their files. beets checks before it decides (importer/stages.py
    _resolve_duplicates) and a skipped task cannot be asked again:
    chosen_info() refuses a task whose choice is SKIP (importer/tasks.py:233-244,
    689-699)."""
    find = cls.find_duplicates

    def find_duplicates(self, lib):
        found = list(find(self, lib))
        if cls is SingletonImportTask:
            seen_ids = {i.id for i in found}
            for item in _matching_album_items(self, lib):
                if item.id not in seen_ids:
                    found.append(item)
                    seen_ids.add(item.id)
        self.soulbeet_found = list(items_of(found))
        self.soulbeet_existing = [path_text(i.path) for i in self.soulbeet_found]
        return found

    cls.find_duplicates = find_duplicates


remember_duplicates(ImportTask, lambda albums: [i for a in albums for i in a.items()])
remember_duplicates(SingletonImportTask, lambda items: items)


# The runs that must not delete library files, as refuse_removal names them.
KEEPS_LIBRARY = {
    "report-removals": "reports removals",
    "skip": "skips duplicates",
    "replace": "reports removals",
    "keep-no-remove": "keeps existing files without removing duplicates",
    "replace-same-path": "replaces duplicate DB rows at the same path without deleting files",
}


def refuse_removal(task, lib):
    raise beets.ui.UserError(
        "soulbeet: beets was about to delete library files in a run that"
        f" {KEEPS_LIBRARY[Reporting.duplicates]}"
    )


def _matching_singletons(lib, imported_items, already_paths):
    """Finds existing singleton items (`album_id IS NULL`) inside `lib.directory`
    that correspond to any track in `imported_items`, returning
    `(existing_singleton, matching_imported_item)` pairs."""
    imported_ids = {i.id for i in imported_items}
    imported_paths = {i.path for i in imported_items}
    by_mbid = {}
    by_artist_title = {}
    for imp in imported_items:
        imp_mbid = (imp.mb_trackid or "").strip()
        if imp_mbid:
            by_mbid.setdefault(imp_mbid, imp)
        artist_k = _norm_meta(imp.artist)
        title_k = _norm_meta(imp.title)
        if artist_k and title_k:
            by_artist_title.setdefault((artist_k, title_k), []).append(imp)

    matches = []
    for existing in lib.items(NoneQuery("album_id")):
        if existing.id in imported_ids or existing.path in imported_paths:
            continue
        if existing.path in already_paths:
            continue
        if lib.directory not in util.ancestry(existing.path):
            continue

        existing_mbid = (existing.mb_trackid or "").strip()
        matched = None
        if existing_mbid and existing_mbid in by_mbid:
            matched = by_mbid[existing_mbid]
        else:
            artist_k = _norm_meta(existing.artist)
            title_k = _norm_meta(existing.title)
            candidates = by_artist_title.get((artist_k, title_k), ())
            existing_album = _norm_meta(existing.album)
            for imp in candidates:
                imp_mbid = (imp.mb_trackid or "").strip()
                imp_album = _norm_meta(imp.album)
                if (
                    existing_mbid
                    and imp_mbid
                    and existing_mbid != imp_mbid
                    and not (
                        existing_album and imp_album and existing_album == imp_album
                    )
                ):
                    continue
                if not existing_album or not imp_album or existing_album == imp_album:
                    matched = imp
                    break
        if matched is not None:
            matches.append((existing, matched))
    return matches


def _task_source_paths(task):
    cached = getattr(task, "soulbeet_source_paths", None)
    if cached:
        return list(cached)
    old_paths = getattr(task, "old_paths", None)
    if old_paths:
        return [path_text(p) for p in old_paths]
    items = getattr(task, "items", None)
    if items:
        paths = [path_text(i.path) for i in items if getattr(i, "path", None)]
        if paths:
            return paths
    return []


def _dedupe_same_path_items(lib, imported_items):
    """Removes prior DB-only item rows that share the exact same path as newly
    imported items (leaving audio files on disk untouched), then removes any
    prior album rows that become empty as a result."""
    imported_ids = {
        i.id for i in imported_items if getattr(i, "id", None) is not None
    }
    imported_paths = {
        util.normpath(i.path) for i in imported_items if getattr(i, "path", None)
    }
    if not imported_ids or not imported_paths:
        return
    prior_album_ids = set()
    for existing in list(lib.items()):
        if existing.id in imported_ids:
            continue
        existing_path = getattr(existing, "path", None)
        if not existing_path:
            continue
        if util.normpath(existing_path) not in imported_paths:
            continue
        if existing.album_id is not None:
            prior_album_ids.add(existing.album_id)
        existing.remove(delete=False, with_album=False)
    for album_id in prior_album_ids:
        album = lib.get_album(album_id)
        if album is not None and len(list(album.items())) == 0:
            album.remove(delete=False, with_items=False)


class Recorder(BeetsPlugin):
    """Records each item beets imported once its file is in place:
    import_task_files is sent after the move and the store
    (importer/tasks.py:468-514), for non-skipped tasks only (stages.py:276-307).
    A task's wanted removal gets the ids and paths of those items here, so a
    task whose files never reached the library keeps none."""

    def __init__(self):
        super().__init__("soulbeet")
        self._tasks = []
        self.register_listener("import_task_start", self.task_started)
        self.register_listener("import_task_files", self.imported)

    def task_started(self, session, task):
        items = getattr(task, "items", None)
        if not items:
            return
        paths = [path_text(i.path) for i in items if getattr(i, "path", None)]
        if paths:
            task.soulbeet_source_paths = paths
            task.soulbeet_sources_by_item = {
                id(i): path_text(i.path) for i in items if getattr(i, "path", None)
            }
            self._tasks.append(task)

    def imported(self, session, task):
        items = task.imported_items()
        if (
            isinstance(session, Reporting)
            and session.duplicates == "replace-same-path"
            and not session.dry_run
            and items
        ):
            _dedupe_same_path_items(session.lib, items)
        report["items"].extend(item_record(i, task.match) for i in items)
        # AlbumMatch may reorder the items and leave some unmatched. Record
        # only the imported items, in exactly the order used in report["items"].
        # As-is imports can bypass import_task_start. beets captures old_paths
        # from imported_items() immediately before moving their files.
        originals = getattr(task, "soulbeet_sources_by_item", {})
        if all(id(i) in originals for i in items):
            src_paths = [originals[id(i)] for i in items]
        else:
            src_paths = [path_text(p) for p in getattr(task, "old_paths", ())]
        report["imported_source_paths"].extend(src_paths)
        imported = set(src_paths)
        report["skipped_source_paths"].extend(
            p for p in getattr(task, "soulbeet_source_paths", ()) if p not in imported
        )
        task.soulbeet_imported = True
        removal = getattr(task, "soulbeet_removal", None)
        if removal is not None:
            removal["imported"] = [{"id": i.id, "path": path_text(i.path)} for i in items]

        # beets' ImportTask.find_duplicates only queries lib.albums(), missing
        # existing singleton tracks (album_id IS NULL) for the same recordings.
        if task.is_album and items and isinstance(session, Reporting):
            already_paths = {i.path for i in getattr(task, "soulbeet_found", ())}
            matches = _matching_singletons(session.lib, items, already_paths)
            if matches:
                if session.kept_for_removal:
                    for existing_item, imported_item in matches:
                        report["duplicates"].append(
                            {
                                "action": "removal_wanted",
                                "existing": [item_record(existing_item)],
                                "imported": [
                                    {
                                        "id": imported_item.id,
                                        "path": path_text(imported_item.path),
                                    }
                                ],
                            }
                        )
                elif (
                    session.duplicates == "as-configured"
                    and config["import"]["duplicate_action"].as_str() == "remove"
                ):
                    removed_paths = []
                    for existing_item, _ in matches:
                        existing_item.remove()
                        if session.lib.directory in util.ancestry(existing_item.path):
                            util.remove(existing_item.path)
                            util.prune_dirs(
                                os.path.dirname(existing_item.path),
                                session.lib.directory,
                                clutter=config["clutter"].as_str_seq(),
                            )
                        removed_paths.append(path_text(existing_item.path))
                    if removed_paths:
                        report["duplicates"].append(
                            {"action": "replaced", "existing": removed_paths}
                        )


RECORDER = Recorder()


_STORE_PAIR = MP4TupleStorageStyle.store


def _store_pair(self, mutagen_file, value):
    if any(value):
        _STORE_PAIR(self, mutagen_file, value)
    elif self.key in mutagen_file:
        del mutagen_file[self.key]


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
    """Defense-in-depth guard on every file write beets attempts.

    - In RegisterSession, any write event is refused so register-in-place can
      never mutate hardlinked or shared files on disk.
    - Symlinks are always refused so tag writes can never follow a symlink out
      of the library or bypass copy-on-write isolation.
    - In all other import/rematch modes, any file with st_nlink > 1 is
      atomically CoW-detached before beets opens it for writing (on `write`
      and on `import_task_files` before ScrubPlugin / ReplayGainPlugin /
      EmbedArtPlugin run).
    """

    register_mode = False

    def __init__(self):
        super().__init__("soulbeet")
        self.register_listener("write", self.before_write)
        self.register_listener("import_task_files", self.before_plugin_files)

    def _ensure_private_regular_file(self, target):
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

    def before_write(self, item, path=None, tags=None):
        target = path if path is not None else getattr(item, "path", None)
        if self.register_mode:
            raise beets.ui.UserError(
                "soulbeet: refusing file write during register mode for"
                f" {path_text(target or b'')}"
            )
        self._ensure_private_regular_file(target)

    def before_plugin_files(self, session, task):
        if self.register_mode:
            return
        for item in task.imported_items():
            target = getattr(item, "path", None)
            self._ensure_private_regular_file(target)


HardlinkWriteGuard()


def _has_symlink_component(path, root=None):
    """True when `path` itself is a symlink, or when `root` or any intermediate
    path component between `root` and `path` is a symlink."""
    if path is None:
        return False
    p_bytes = os.fsencode(path)
    if os.path.islink(p_bytes):
        return True
    if root is None:
        return False
    r_bytes = os.fsencode(root)
    if os.path.islink(r_bytes):
        return True
    try:
        rel = os.path.relpath(p_bytes, r_bytes)
    except ValueError:
        return False
    sep = os.sep.encode()
    if rel == b"." or rel == b".." or rel.startswith(b".." + sep):
        return False
    cur = r_bytes
    for part in rel.split(sep):
        if not part or part == b".":
            continue
        cur = os.path.join(cur, part)
        if os.path.islink(cur):
            return True
    return False


_ORIG_FACTORY_PATHS = ImportTaskFactory.paths
_ORIG_FACTORY_READ_ITEM = ImportTaskFactory.read_item


def _check_manifest_file(path):
    if not os.path.isfile(path) or os.path.realpath(path) != os.path.abspath(path):
        raise beets.ui.UserError(
            f"soulbeet: file changed before import: {path_text(path)}"
        )


def _guarded_factory_paths(self):
    toppath = getattr(self, "toppath", None)
    if toppath is not None and os.path.islink(os.fsencode(toppath)):
        raise beets.ui.UserError(
            f"soulbeet: refusing to import symlinked path: {path_text(toppath)}"
        )
    if getattr(self.session, "files_only", False):
        # Keep all discs together, without asking beets to walk the folder.
        files = getattr(self.session, "soulbeet_album_files", None) or [toppath]
        for path in files:
            _check_manifest_file(path)
        yield [toppath], files
        return
    for dirs, paths in _ORIG_FACTORY_PATHS(self):
        for d in dirs:
            if _has_symlink_component(d, toppath):
                raise beets.ui.UserError(
                    f"soulbeet: refusing to import through symlinked directory: {path_text(d)}"
                )
        for p in paths:
            if _has_symlink_component(p, toppath):
                raise beets.ui.UserError(
                    f"soulbeet: refusing to import symlinked file: {path_text(p)}"
                )
        yield dirs, paths


def _guarded_factory_read_item(self, path):
    if getattr(self.session, "files_only", False):
        _check_manifest_file(path)
    toppath = getattr(self, "toppath", None)
    if _has_symlink_component(path, toppath):
        raise beets.ui.UserError(
            f"soulbeet: refusing to import symlinked file: {path_text(path)}"
        )
    return _ORIG_FACTORY_READ_ITEM(self, path)


ImportTaskFactory.paths = _guarded_factory_paths
ImportTaskFactory.read_item = _guarded_factory_read_item


class KnownTags(BeetsPlugin):
    """Leaves out of each file beets writes the tags it has no value for.

    beets holds a field without a value as its type's null: "" for text, []
    for lists, 0 for numbers whose type has no separate None (dbcore/types.py).
    Item.write hands mediafile every media field (library/models.py:915-930
    in 2.11, :970-985 in 2.8), and mediafile writes a null as a tag: an empty
    one, or "0000" for a year of 0 (mediafile/fields.py _set_date_tuple). It
    deletes a tag whose value is None instead, the file's old one included
    (MediaFile.update), so a value beets stores as it stores the null goes as
    None. That takes in [""], which a list type stores as "", like [], and
    the "" a file's empty initial key reads as, though MusicalKey's null is
    None (dbcore/types.py MusicalKey).

    Item.write sends the write event before it opens the file, for each write
    in the run, the plugins' own (scrub, embedart, replaygain...) included.
    It is registered here rather than listed in a config's plugins, so it
    runs whatever config BEETS_CONFIG names.

    A boolean's null is False, which is a value: comp stays. A NullFloat
    field such as rg_track_gain is None when unknown, so its 0.0 stays. A
    month or day of 0 was already left out of the date, and a year of 0 now
    leaves the whole date out. A field without a type (types.DEFAULT, null
    None) is written as beets writes it.

    MP4 keeps track and disc numbers as pairs (trkn, disk), and mediafile
    deletes the total by setting it to 0 (MP4TupleStorageStyle.delete), which
    stores a pair of zeros when the number is gone too. It reads a 0 there as
    unset (MP4TupleStorageStyle.get), so such a pair is deleted instead."""

    def __init__(self):
        super().__init__("soulbeet")
        self.register_listener("write", self.leave_out_nulls)
        MP4TupleStorageStyle.store = _store_pair

    def leave_out_nulls(self, item, tags):
        for key, value in tags.items():
            kind = item._type(key)
            if value is None or isinstance(kind.null, bool):
                continue
            # A String whose null is None (MusicalKey) still reads "" from a file.
            if kind.to_sql(value) == kind.to_sql(kind.null) or (
                isinstance(kind, types.String) and value == ""
            ):
                tags[key] = None


KnownTags()


def penalty_name(key):
    # The penalty names beets prints with a match (Distance.generic_penalty_keys).
    return key.replace("album_", "").replace("track_", "").replace("_", " ")


def per_mille(match):
    """How close `match` is to the files, in thousandths."""
    return round((1 - float(match.distance)) * 1000)


def describe(match):
    info, dist = match.info, match.distance
    out = {
        "data_source": info.data_source,
        # Some sources (deezer, tidal) give numeric ids.
        "id": str(info.id),
        "artist": info.artist or "",
        "year": info.get("year") or None,
        "country": info.get("country") or None,
        "per_mille": per_mille(match),
        # Distance.keys() is ordered by weighted penalty, largest first.
        "differs": list(dict.fromkeys(penalty_name(k) for k in dist.keys())),
    }
    if isinstance(match, AlbumMatch):
        out.update(
            album=info.album or "",
            disambig=info.get("albumdisambig") or None,
            track_count=len(info.tracks),
            matched=len(match.mapping),
            extra_items=len(match.extra_items),
        )
    else:
        out.update(
            title=info.title or "",
            album=info.album or None,
            disambig=info.get("trackdisambig") or None,
            length=round(info.length) if info.length else None,
        )
    return out


Session = import_cmd.TerminalImportSession


def _apply_placement(placement):
    """Applies a placement override onto config['import'] before beets copies
    it into session.config. beets' `import` subcommand has no `-M`/`--nomove`
    option and gives move/link/hardlink/reflink precedence over copy, so
    explicitly setting all five flags (plus `delete`) here is the only way to
    guarantee the requested file placement regardless of beets_config.yaml."""
    if placement == "copy":
        config["import"]["copy"] = True
        config["import"]["move"] = False
        config["import"]["link"] = False
        config["import"]["hardlink"] = False
        config["import"]["reflink"] = False
        config["import"]["delete"] = False
    elif placement == "move":
        config["import"]["move"] = True
        config["import"]["copy"] = False
        config["import"]["link"] = False
        config["import"]["hardlink"] = False
        config["import"]["reflink"] = False
    elif placement == "in-place":
        config["import"]["move"] = False
        config["import"]["copy"] = False
        config["import"]["link"] = False
        config["import"]["hardlink"] = False
        config["import"]["reflink"] = False
        config["import"]["delete"] = False


# All that one run may spend on answers that are not there yet, within the time
# a whole run has (RunLimits in runner.rs).
MOST_WAITING_SECS = 15 * 60


def has_own_musicbrainz():
    """Whether a config file sets musicbrainz.host. beets adds its default
    from no file."""
    host = config["musicbrainz"]["host"]
    return any(source.filename for _, source in host.resolve())


def ask_soulbeet(address):
    """Sends each request to read from musicbrainz.org to Soulbeet, which waits
    while MusicBrainz refuses. The rest, and all once Soulbeet is gone, goes
    out as beets sends it."""
    send = requests.Session.request
    # Without the proxies of the environment.
    local = requests.Session()
    local.trust_env = False
    waited = 0

    def ask(path, params):
        nonlocal waited
        while True:
            started = time.monotonic()
            answer = send(
                local, "GET", f"http://{address}{path}", params=params, timeout=(5, 60)
            )
            if answer.status_code != 202:
                return answer
            # The runner ends an import that says nothing for too long.
            print("" if waited else "soulbeet: MusicBrainz is busy, still asking",
                  file=sys.stderr, flush=True)
            waited += time.monotonic() - started
            if waited > MOST_WAITING_SECS:
                answer.status_code = 503
                return answer

    def request(self, method, url, params=None, **kwargs):
        asked = urlsplit(url)
        if (
            method.upper() != "GET"
            or asked.hostname != "musicbrainz.org"
            or not asked.path.startswith("/ws/2/")
            or asked.query
            or kwargs.get("auth")
            or self.auth
        ):
            return send(self, method, url, params=params, **kwargs)
        try:
            answer = ask(asked.path, params)
        except (requests.ConnectionError, requests.Timeout):
            return send(self, method, url, params=params, **kwargs)
        if answer.status_code == 503:
            # As beets words it when its own tries end.
            raise requests.exceptions.RetryError(
                "MusicBrainz is busy: too many 503 error responses"
            )
        answer.url = url
        return answer

    requests.Session.request = request


class Reporting(Session):
    """Reports each duplicate decision as beets logs it, with the library
    files its duplicate check found. When it reports removals and beets is
    configured to remove, beets keeps the earlier copy instead, and each keep
    is reported as the removal beets wanted. When it replaces, beets keeps
    every duplicate's earlier copy and reports it as a wanted removal, and
    when it skips, beets skips every duplicate, whatever its config says."""

    deciding = None
    # The DUPLICATES argument.
    duplicates = "as-configured"
    placement = "default"
    dry_run = False
    files_only = False
    # Where Soulbeet answers for MusicBrainz.
    musicbrainz = None
    # Whether this run turned the configured action into keep, so each keep
    # is a wanted removal.
    kept_for_removal = False

    def _apply_driver_config(self):
        # Existing-library imports supply an explicit file list for one
        # album. The normal factory makes one separate album per file.
        if self.files_only and not getattr(self, "soulbeet_album_files", None):
            for path in self.paths:
                _check_manifest_file(path)
            if self.paths and not config["import"]["singletons"].get(bool):
                self.soulbeet_album_files = list(self.paths)
                self.paths = [os.path.commonpath([os.path.dirname(p) for p in self.paths])]
        if self.dry_run:
            _apply_placement("in-place")
            config["import"]["write"] = False
        elif self.placement != "default":
            _apply_placement(self.placement)
        if self.musicbrainz and not has_own_musicbrainz():
            ask_soulbeet(self.musicbrainz)

    def _record_task(self, task, choice=None):
        source_paths = [
            path_text(i.path) for i in task.items if getattr(i, "path", None)
        ]
        if source_paths and not getattr(task, "soulbeet_source_paths", None):
            task.soulbeet_source_paths = source_paths
        if choice is Action.SKIP and source_paths:
            report["skipped_source_paths"].extend(source_paths)
        report["tasks"].append(
            {
                "paths": [path_text(p) for p in task.paths],
                "source_paths": source_paths,
                "album": task.is_album,
                "skipped": choice is Action.SKIP,
                # A candidate without an id or a source cannot be picked.
                "candidates": [
                    describe(m)
                    for m in task.candidates
                    if m.info.id is not None and m.info.data_source
                ],
                # As read from the files: a match is applied in a later stage.
                # Both task classes hold their items (importer/tasks.py:131
                # and :684 in 2.11, :129 and :663 in 2.8).
                "files": [
                    {
                        "path": path_text(i.path),
                        "artist": i.artist,
                        "title": i.title,
                        "album": i.album,
                        "track": i.track or None,
                        "length_secs": round(i.length) if i.length else None,
                    }
                    for i in task.items
                ],
            }
        )

    def run(self):
        ignore_partial_files()
        self._apply_driver_config()
        if self.duplicates in KEEPS_LIBRARY:
            # A plugin can set remove again once the run has begun (the
            # import_begin event comes after this), so beets stops before it
            # deletes anything (importer/stages.py:283, its only caller).
            ImportTask.remove_duplicates = refuse_removal
            SingletonImportTask.remove_duplicates = refuse_removal
        if self.duplicates == "skip":
            # beets reads it for each task (importer/stages.py _resolve_duplicates).
            config["import"]["duplicate_action"] = "skip"
        elif self.duplicates in ("keep-no-remove", "replace-same-path"):
            config["import"]["duplicate_action"] = "keep"
        elif self.duplicates == "replace":
            config["import"]["duplicate_action"] = "keep"
            self.kept_for_removal = True
        elif (
            self.duplicates == "report-removals"
            and config["import"]["duplicate_action"].as_str() == "remove"
        ):
            config["import"]["duplicate_action"] = "keep"
            self.kept_for_removal = True
        super().run()

    def want_removal(self, task):
        """Records the removal beets would have made for `task`: its found
        items inside the library folder, the only ones beets' remove deletes
        (importer/tasks.py:281 in 2.11, :275 in 2.8)."""
        existing = [
            item_record(i)
            for i in task.soulbeet_found
            if self.lib.directory in util.ancestry(i.path)
        ]
        if not existing:
            return
        task.soulbeet_removal = {
            "action": "removal_wanted",
            "existing": existing,
            "imported": [],
        }
        report["duplicates"].append(task.soulbeet_removal)

    def log_choice(self, task, duplicate=False):
        if not duplicate:
            return super().log_choice(task, duplicate)
        if (
            isinstance(task, SingletonImportTask)
            and self.duplicates not in ("replace", "keep-no-remove", "replace-same-path")
            and (task.should_remove_duplicates or self.kept_for_removal)
            and any(
                getattr(i, "album_id", None) is not None
                for i in getattr(task, "soulbeet_found", ())
            )
        ):
            # Protect existing album tracks from being deleted or demoted into
            # detached singletons by a routine singleton import.
            task.should_remove_duplicates = False
            task.set_choice(Action.SKIP)
        self.deciding = task
        try:
            super().log_choice(task, duplicate)
        finally:
            self.deciding = None

    def tag_log(self, status, paths):
        if (
            self.deciding is not None
            and status == "duplicate-keep"
            and self.kept_for_removal
        ):
            self.want_removal(self.deciding)
        elif self.deciding is not None and status == "duplicate-skip":
            report["duplicates"].append(
                {
                    "action": DUPLICATE_ACTIONS[status],
                    "existing": [item_record(i) for i in self.deciding.soulbeet_found],
                }
            )
            report["skipped_source_paths"].extend(_task_source_paths(self.deciding))
        elif (
            self.deciding is not None
            and status == "duplicate-keep"
            and self.duplicates == "replace-same-path"
        ):
            task_paths = {
                util.normpath(i.path)
                for i in getattr(self.deciding, "items", ())
                if getattr(i, "path", None)
            }
            other_existing = [
                path_text(i.path)
                for i in getattr(self.deciding, "soulbeet_found", ())
                if getattr(i, "path", None) and util.normpath(i.path) not in task_paths
            ]
            if other_existing:
                report["duplicates"].append(
                    {
                        "action": DUPLICATE_ACTIONS[status],
                        "existing": other_existing,
                    }
                )
        elif self.deciding is not None and status in DUPLICATE_ACTIONS:
            report["duplicates"].append(
                {
                    "action": DUPLICATE_ACTIONS[status],
                    "existing": self.deciding.soulbeet_existing,
                }
            )
        super().tag_log(status, paths)


def versions(title):
    """What a title says in brackets or after a dash, such as "live". A guest
    and a remaster make no other recording."""
    parts = re.findall(r"[(\[]([^)\]]*)[)\]]|\s-\s(.+)$", (title or "").casefold())
    words = {" ".join(re.findall(r"\w+", "".join(part))) for part in parts}
    return {w for w in words if not re.match(r"(feat|ft|featuring|with)\b|.*remaster|$", w)}


def is_same_version(match):
    """Whether each file names the version of the song it is matched with.
    beets hardly counts a word in brackets, so a live take is close to the
    studio one."""
    if isinstance(match, AlbumMatch):
        pairs = match.mapping.items()
    else:
        pairs = [(match.item, match.info)]
    return all(versions(item.title) == versions(info.title) for item, info in pairs)


def is_taken(matches):
    """Whether the first match is applied without asking."""
    is_strong = _recommendation(matches) == Recommendation.strong
    return is_strong and is_same_version(matches[0])


def look_up_first(cls, asked_for):
    """Makes each task of `cls` look up the id `asked_for` before it searches.
    The answer is taken only when beets itself recommends it strongly, or a
    wrong file would get the tags of what was asked for. Else the search
    decides alone, and the answer is one more candidate to pick by hand."""
    look_up = cls.lookup_candidates

    def lookup_candidates(self, search_ids):
        look_up(self, [asked_for])
        asked = self.candidates
        if is_taken(asked):
            return
        look_up(self, search_ids)
        # A strong match is applied as the first candidate.
        if self.rec == Recommendation.strong:
            # The lookup may have been refused, while the search tells of the same id.
            same = [m for m in self.candidates if m.info.identifier[1] == asked_for]
            if is_taken(same):
                others = [m for m in self.candidates if m is not same[0]]
                self.candidates = [same[0], *others]
            return
        found = {match.info.identifier for match in self.candidates}
        missing = [m for m in asked if m.info.identifier not in found]
        self.candidates = sorted(
            [*self.candidates, *missing], key=lambda match: match.distance
        )

    cls.lookup_candidates = lookup_candidates


class AutoSession(Reporting):
    def choose_match(self, task):
        choice = super().choose_match(task)
        effective = Action.SKIP if self.dry_run else choice
        self._record_task(task, effective)
        return effective

    def choose_item(self, task):
        choice = super().choose_item(task)
        effective = Action.SKIP if self.dry_run else choice
        self._record_task(task, effective)
        return effective


class PickSession(Reporting):
    """Makes the picked candidate the only, strong one, so beets' own quiet
    path applies it with its usual output, events and duplicate handling."""

    source = None
    wanted = None

    def _pin(self, task):
        found = [m for m in task.candidates if m.info.data_source == self.source]
        # Not matched by id: a merged MusicBrainz id comes back as its new id.
        if len(found) != 1:
            report["pick_missing"] = True
            print(
                f"soulbeet: {self.source} has no single match for {self.wanted}"
                f" ({len(found)} found)",
                file=sys.stderr,
            )
            report["skipped_source_paths"].extend(_task_source_paths(task))
            return False
        task.candidates = found
        task.rec = Recommendation.strong
        return True

    def choose_match(self, task):
        if not self._pin(task):
            return Action.SKIP
        if self.dry_run:
            self._record_task(task, Action.SKIP)
            return Action.SKIP
        return super().choose_match(task)

    def choose_item(self, task):
        if not self._pin(task):
            return Action.SKIP
        if self.dry_run:
            self._record_task(task, Action.SKIP)
            return Action.SKIP
        return super().choose_item(task)


# What a download client writes while a file downloads, next to where it lands:
# AirDC++ names it <name>.dctmp. Such a file is never imported.
PARTIAL_FILES = ["*.dctmp"]


def ignore_partial_files():
    """Adds PARTIAL_FILES to the file names beets' importer leaves out."""
    ignored = config["ignore"].as_str_seq()
    missing = [p for p in PARTIAL_FILES if p not in ignored]
    if missing:
        config["ignore"] = [*ignored, *missing]


def source_items(session, toppath):
    """The items beets imports from one source, read by beets' own task
    factory, so archives, flat, ignore and extension fixes apply as in the
    import itself."""
    factory = ImportTaskFactory(toppath, session)
    archive = None
    if factory.is_archive:
        archive = factory.unarchive()
        if archive is None:
            # beets imports nothing from an archive it cannot extract.
            return
    try:
        for _dirs, paths in factory.paths():
            for path in paths:
                item = factory.read_item(path)
                if item is not None:
                    yield item
    finally:
        if archive is not None:
            archive.cleanup()


def missing_tags(item, singleton):
    if singleton:
        tags = {"artist": item.artist, "title": item.title}
    else:
        tags = {
            "album": item.album,
            "artist": item.albumartist or item.artist,
            "title": item.title,
        }
    return [name for name, value in tags.items() if not value.strip()]


def untagged_refusal(session):
    """Why an as-is import of the session's sources is refused, or None.

    beets files untagged music under empty names, and with duplicate_action
    remove a second untagged import deletes the first one."""
    singleton = session.config["singletons"].get(bool)
    lacking = [
        path_text(os.path.basename(item.path))
        for toppath in session.paths
        for item in source_items(session, toppath)
        if missing_tags(item, singleton)
    ]
    if not lacking:
        return None
    need = "artist and title" if singleton else "album, artist and title"
    files = "1 file lacks" if len(lacking) == 1 else f"{len(lacking)} files lack"
    shown = ", ".join(lacking[:3])
    if len(lacking) > 3:
        shown += f" and {len(lacking) - 3} more"
    return f"Import as-is needs {need} tags, and {files} them: {shown}"


class AsIsSession(Reporting):
    def run(self):
        ignore_partial_files()
        self._apply_driver_config()
        # The task factory reads the session config, which run() sets only
        # after it opens the run log.
        self.set_config(config["import"])
        refused = untagged_refusal(self)
        if refused is not None:
            report["refused"] = refused
            print(f"soulbeet: {refused}", file=sys.stderr)
            return
        if self.dry_run:
            return
        super().run()


class RegisterSession(Reporting):
    """Registers files already in a library folder into its beets DB without
    moving, copying, writing tags, running user plugins, or refusing files
    with partial tags."""

    def run(self):
        config["plugins"] = []
        config["import"]["write"] = False
        _apply_placement("in-place")
        super().run()


def parse(argv):
    """(report path, session class, beet args) from the command line."""
    if "--" not in argv[2:]:
        sys.exit(USAGE)
    sep = argv.index("--", 2)
    report_path, duplicates = argv[0], argv[1]
    raw_choice, beet_args = argv[2:sep], argv[sep + 1 :]
    if duplicates not in DUPLICATES:
        sys.exit(USAGE)
    placement = "default"
    dry_run = False
    asked_for = None
    choice = []
    for token in raw_choice:
        if token.startswith("--placement="):
            value = token.split("=", 1)[1]
            if value not in PLACEMENTS:
                sys.exit(USAGE)
            placement = value
        elif token == "--dry-run":
            dry_run = True
        elif token == "--files-only":
            Reporting.files_only = True
        elif token.startswith("--asked-for="):
            asked_for = token.split("=", 1)[1]
        elif token.startswith("--musicbrainz="):
            Reporting.musicbrainz = token.split("=", 1)[1]
        else:
            choice.append(token)
    Reporting.duplicates = duplicates
    Reporting.placement = placement
    Reporting.dry_run = dry_run
    if choice == ["auto"]:
        if asked_for:
            look_up_first(ImportTask, asked_for)
            look_up_first(SingletonImportTask, asked_for)
        return report_path, AutoSession, beet_args
    if choice == ["asis"]:
        return report_path, AsIsSession, [*beet_args, "-A"]
    if choice == ["register"]:
        HardlinkWriteGuard.register_mode = True
        config["plugins"] = []
        # `-p ""` is a global beet option (before `import`) that disables all
        # configured plugins so replaygain/scrub/embedart/zero/lastgenre/lyrics
        # never load or touch hardlinked files during registration.
        idx = beet_args.index("import") + 1 if "import" in beet_args else len(beet_args)
        reg_args = [*beet_args[:idx], "-A", "-C", "-W", *beet_args[idx:]]
        return report_path, RegisterSession, ["-p", "", *reg_args]
    if len(choice) == 3 and choice[0] == "pick":
        PickSession.source, PickSession.wanted = choice[1], choice[2]
        return report_path, PickSession, [*beet_args, "-S", choice[2]]
    sys.exit(USAGE)


report_path, session, beet_args = parse(sys.argv[1:])
import_cmd.TerminalImportSession = session
try:
    beets.ui.main(beet_args)
finally:
    for task in RECORDER._tasks:
        if getattr(task, "skip", False) and not getattr(task, "soulbeet_imported", False):
            report["skipped_source_paths"].extend(_task_source_paths(task))
    imported_seen = list(dict.fromkeys(report["imported_source_paths"]))
    imported_set = set(imported_seen)
    skipped_seen = [
        p
        for p in dict.fromkeys(report["skipped_source_paths"])
        if p not in imported_set
    ]
    report["imported_source_paths"] = imported_seen
    report["skipped_source_paths"] = skipped_seen
    # A lone surrogate in a plugin's text would make the report invalid UTF-8,
    # so it is written as "?".
    with open(report_path, "w", encoding="utf-8", errors="replace") as f:
        json.dump(report, f, ensure_ascii=False)
