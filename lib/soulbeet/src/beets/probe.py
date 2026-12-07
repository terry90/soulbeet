# Loads a beets config the way `beet -c CFG` does (beets.ui._setup: _configure,
# then load_plugins) and prints one JSON line describing the result.
#
# Run as `python -P -c <this file> CFG`, with the same env and cwd as beet.
# Output keys: fatal, loaded, plugin_errors, metadata_sources,
# data_source_penalty_sources, user_config_path, pluginpath, autotag,
# import_hook.
import json
import logging
import optparse
import os
import shutil
import sys
import time
from pathlib import Path

PLUGIN_ERROR_PREFIX = "** error loading plugin "
# soulbeet caps output lines at 8 KiB; the report must fit in one.
MAX_LINE = 8000
FATAL_CAP = 2000

# Plugins prompt on stdout (discogs OAuth), and a plugin's child process writes
# to fd 1, so fd 1 goes to stderr for the whole load and the report gets a
# private copy of the real stdout.
report_out = os.fdopen(os.dup(1), "w")
os.dup2(2, 1)
sys.stdout = sys.stderr

_START = time.monotonic()


def progress(stage):
    """Emit a timestamped stderr breadcrumb so a timeout shows where it stalled."""
    try:
        sys.stderr.write(f"[probe {time.monotonic() - _START:5.1f}s] {stage}\n")
        sys.stderr.flush()
    except BaseException:
        pass


def describe(exc):
    text = str(exc)
    return f"{type(exc).__name__}: {text}" if text else type(exc).__name__


def plugin_name_from_exc(exc):
    """Best-effort plugin name from a traceback rooted in beetsplug.<name>."""
    tb = exc.__traceback__
    found = None
    while tb is not None:
        mod = tb.tb_frame.f_globals.get("__name__", "")
        if mod.startswith("beetsplug."):
            found = mod.split(".", 2)[1]
        tb = tb.tb_next
    return found


def record_plugin_error(name, exc_or_text):
    error = exc_or_text if isinstance(exc_or_text, str) else describe(exc_or_text)
    if not any(e["plugin"] == name and e["error"] == error for e in plugin_errors):
        plugin_errors.append({"plugin": name, "error": error})


plugin_errors = []


class PluginErrorCapture(logging.Handler):
    def emit(self, record):
        try:
            message = record.getMessage()
            if not message.startswith(PLUGIN_ERROR_PREFIX):
                return
            exc = record.exc_info[1] if record.exc_info else None
            if exc is None:
                error = "unknown error"
            else:
                # PluginImportError wraps the real import failure.
                if type(exc).__name__ == "PluginImportError" and exc.__cause__:
                    exc = exc.__cause__
                error = describe(exc)
            plugin_errors.append(
                {"plugin": message[len(PLUGIN_ERROR_PREFIX):], "error": error}
            )
        except Exception:
            # An exception here would escape load_plugins.
            pass


report = {
    "fatal": None,
    "loaded": [],
    "plugin_errors": plugin_errors,
    "metadata_sources": [],
    "data_source_penalty_sources": [],
    "user_config_path": None,
    "pluginpath": [],
    "autotag": True,
    "import_hook": False,
}

try:
    progress("importing beets")
    import confuse

    try:
        import beets.ui as ui
        from beets import config, metadata_plugins, plugins

        logging.getLogger("beets").addHandler(PluginErrorCapture())
        progress(f"configuring {sys.argv[1]}")
        ui._configure(optparse.Values({"config": sys.argv[1]}))
        try:
            configured = list(config["plugins"].as_str_seq())
        except BaseException:
            configured = []
        progress(
            f"loading {len(configured)} plugins: {', '.join(configured) or 'none'}"
        )
        plugins.load_plugins()
    except confuse.ConfigError as exc:
        report["fatal"] = f"configuration error: {exc}"
except BaseException as exc:
    report["fatal"] = describe(exc)

# Each field is read on its own: after a fatal error some can still be known,
# and the base config path matters most when the base config is what failed.
try:
    report["user_config_path"] = config.user_config_path()
except BaseException:
    pass

loaded_plugins = []
if "plugins" in locals():
    progress("initializing plugins")
    try:
        loaded_plugins = list(plugins.find_plugins())
    except BaseException as exc:
        # On beets versions where find_plugins() lazily instantiates _classes,
        # instantiate each plugin individually so one crashing __init__ is
        # captured with its real plugin name and exception instead of hiding
        # healthy metadata sources like musicbrainz.
        classes = getattr(plugins, "_classes", None)
        if classes:
            instances = getattr(plugins, "_instances", None)
            for cls in list(classes):
                try:
                    existing = (
                        instances.get(cls) if isinstance(instances, dict) else None
                    )
                    if existing is not None:
                        loaded_plugins.append(existing)
                    else:
                        inst = cls()
                        if isinstance(instances, dict):
                            instances[cls] = inst
                        loaded_plugins.append(inst)
                except BaseException as init_exc:
                    raw_name = getattr(cls, "name", None)
                    name = (
                        (raw_name if isinstance(raw_name, str) and raw_name else None)
                        or plugin_name_from_exc(init_exc)
                        or getattr(cls, "__name__", "unknown")
                    )
                    record_plugin_error(name, init_exc)
        else:
            name = plugin_name_from_exc(exc) or "unknown"
            record_plugin_error(name, exc)
            if report["fatal"] is None:
                report["fatal"] = f"plugin initialization failed ({name}): {describe(exc)}"

    report["loaded"] = [p.name for p in loaded_plugins]

    progress("checking metadata sources")
    source_plugins = []
    try:
        if "metadata_plugins" in locals():
            source_plugins = list(metadata_plugins.find_metadata_source_plugins())
            report["metadata_sources"] = [p.data_source for p in source_plugins]
        else:
            source_plugins = [p for p in loaded_plugins if hasattr(p, "data_source")]
            report["metadata_sources"] = [p.data_source for p in source_plugins]
    except BaseException as exc:
        name = plugin_name_from_exc(exc)
        if name:
            record_plugin_error(name, exc)
        # Fall back to already-instantiated plugins so a failing source plugin
        # does not blank out healthy metadata sources.
        sources = []
        source_plugins = []
        for p in loaded_plugins:
            if not hasattr(p, "data_source"):
                continue
            try:
                sources.append(p.data_source)
                source_plugins.append(p)
            except BaseException as src_exc:
                record_plugin_error(getattr(p, "name", "unknown"), src_exc)
        report["metadata_sources"] = sources

    # Detect beets 2.11+ data_source mismatch penalties when more than one
    # MetadataSourcePlugin is loaded (for example chroma + musicbrainz).
    if report["fatal"] is None and len(source_plugins) > 1:
        try:
            ds_weight = float(
                config["match"]["distance_weights"]["data_source"].as_number()
            )
        except confuse.NotFoundError:
            ds_weight = 0.0
        except confuse.ConfigError as exc:
            report["fatal"] = f"configuration error: {exc}"
            ds_weight = 0.0
        except BaseException:
            ds_weight = 0.0
        if ds_weight > 0.0:
            penalized = []
            for p in source_plugins:
                try:
                    src = p.data_source
                except BaseException:
                    continue
                if not src or src == "Acoustid":
                    continue
                try:
                    if hasattr(p, "data_source_mismatch_penalty"):
                        penalty = float(p.data_source_mismatch_penalty)
                    elif "metadata_plugins" in locals() and hasattr(
                        metadata_plugins, "get_penalty"
                    ):
                        penalty = float(metadata_plugins.get_penalty(src))
                    else:
                        penalty = 0.5
                except BaseException:
                    penalty = 0.5
                if penalty > 0.0 and src not in penalized:
                    penalized.append(src)
            report["data_source_penalty_sources"] = penalized

# Validate replaygain backend binary availability when replaygain loaded.
if report["fatal"] is None and "replaygain" in report["loaded"]:
    try:
        rg_backend = config["replaygain"]["backend"].as_str()
    except BaseException:
        rg_backend = None
    if rg_backend in ("ffmpeg", "bs1770gain") and shutil.which(rg_backend) is None:
        if not any(e["plugin"] == "replaygain" for e in plugin_errors):
            record_plugin_error(
                "replaygain",
                f"replaygain backend '{rg_backend}' requires the '{rg_backend}' binary on PATH, which was not found",
            )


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
    report["import_hook"] = import_hook()
except BaseException:
    pass


def read_field(key, read):
    """Stores read() in the report. A failure is fatal only when nothing
    failed before it, so the first cause stays the reported one."""
    try:
        report[key] = read()
    except BaseException as exc:
        if report["fatal"] is None:
            report["fatal"] = (
                f"configuration error: {exc}"
                if isinstance(exc, confuse.ConfigError)
                else describe(exc)
            )


# Resolved the way beets resolves them, against the cwd. Read even after a
# fatal error, so soulbeet notices when a pluginpath dir changes.
read_field(
    "pluginpath",
    lambda: [
        str(Path(p).expanduser().absolute())
        for p in config["pluginpath"].as_str_seq(split=False)
    ],
)
if report["fatal"] is None:
    read_field("autotag", lambda: config["import"]["autotag"].get(bool))


def encode(cap):
    shown = dict(report)
    if shown["fatal"] is not None:
        shown["fatal"] = shown["fatal"][:FATAL_CAP]
    shown["plugin_errors"] = [
        {"plugin": e["plugin"], "error": e["error"][:cap]} for e in plugin_errors
    ]
    return json.dumps(shown)


for cap in (500, 200, 80, 0):
    line = encode(cap)
    if len(line) <= MAX_LINE:
        break

report_out.write(line + "\n")
report_out.flush()
