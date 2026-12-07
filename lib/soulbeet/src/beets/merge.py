# Merges a base beets YAML config with an overlay YAML file using beets' own
# confuse YAML 1.1 loader/dumper and writes the effective config atomically.
#
#   python -P -c <this file> BASE_YAML OVERLAY_YAML OUTPUT_YAML
#
# Semantics:
# - Both files are parsed with confuse.yaml_util.load_yaml so YAML 1.1 booleans
#   (yes/no/on/off), bare '%' path templates, and OrderedDict key order match
#   beets itself.
# - Empty / comment-only files are treated as empty mappings.
# - Nested mappings are merged recursively. Commented-out mapping sections
#   (which YAML parses as `null`) preserve the base mapping instead of wiping
#   it out. Scalars, lists (including plugins: and pluginpath:), and null values
#   for non-mapping keys replace the base value.
# - Inside the top-level `paths:` mapping, keys that override an existing base
#   key (including beets' comp <-> comp:true and singleton <-> singleton:true
#   aliases) are updated in place so broad base rules never jump ahead of more
#   specific base rules (such as `comp:true disctotal:2..`). New path rules from
#   the overlay are prepended in their declared order ahead of the base rules.
# - The merged file is written atomically with mode 0600 so secrets in the
#   overlay (API tokens, keys) are never world-readable in /tmp.
import os
import sys
import tempfile
from collections import OrderedDict


# Matches beets.ui.PF_KEY_QUERIES so overriding `comp:true` updates `comp` in place.
_PATH_ALIASES = {
    "comp": "comp:true",
    "singleton": "singleton:true",
}


def _canonical_path_key(key):
    return _PATH_ALIASES.get(key, key)


def _merge_paths(base_paths, overlay_paths):
    # Preserve beets' first-match-wins precedence when an overlay declares both
    # an alias and its canonical form (e.g. `comp:true:` and `comp:`).
    canonical_to_overlay = OrderedDict()
    for key, value in overlay_paths.items():
        canon = _canonical_path_key(key)
        if canon not in canonical_to_overlay:
            canonical_to_overlay[canon] = (key, value)

    matched_canonicals = set()
    existing = OrderedDict()
    for key, value in base_paths.items():
        canon = _canonical_path_key(key)
        if canon in canonical_to_overlay:
            matched_canonicals.add(canon)
            ov_key, ov_val = canonical_to_overlay[canon]
            existing[ov_key] = ov_val
        else:
            existing[key] = value

    new_rules = OrderedDict()
    for canon, (ov_key, ov_val) in canonical_to_overlay.items():
        if canon not in matched_canonicals:
            new_rules[ov_key] = ov_val

    merged = OrderedDict()
    merged.update(new_rules)
    merged.update(existing)
    return merged


def _deep_merge(base, overlay):
    merged = OrderedDict(base)
    for key, value in overlay.items():
        if key in merged and isinstance(merged[key], dict):
            if value is None:
                continue
            if isinstance(value, dict):
                merged[key] = _deep_merge(merged[key], value)
                continue
        merged[key] = value
    return merged


def merge_configs(base, overlay):
    merged = OrderedDict(base)
    for key, value in overlay.items():
        if key == "paths":
            if value is None:
                continue
            if not isinstance(value, dict):
                raise ValueError(
                    f"paths: expected a YAML mapping, got {type(value).__name__}"
                )
            if isinstance(merged.get(key), dict):
                merged[key] = _merge_paths(merged[key], value)
            else:
                merged[key] = OrderedDict(value)
        elif key in merged and isinstance(merged[key], dict):
            if value is None:
                continue
            if isinstance(value, dict):
                merged[key] = _deep_merge(merged[key], value)
            else:
                merged[key] = value
        else:
            merged[key] = value
    return merged


def _load_mapping(path, load_yaml):
    data = load_yaml(path)
    if data is None:
        return OrderedDict()
    if not isinstance(data, dict):
        raise ValueError(
            f"{path}: expected a YAML mapping at top level, got {type(data).__name__}"
        )
    return data


def _write_atomic(output_path, text):
    out_dir = os.path.dirname(os.path.abspath(output_path)) or "."
    os.makedirs(out_dir, exist_ok=True)
    fd, tmp_path = tempfile.mkstemp(
        prefix=".soulbeet-beets-overlay-", suffix=".tmp", dir=out_dir
    )
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            os.fchmod(handle.fileno(), 0o600)
            handle.write(text)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_path, output_path)
    except BaseException:
        try:
            os.unlink(tmp_path)
        except OSError:
            pass
        raise


def main(argv):
    if len(argv) != 3:
        sys.stderr.write("usage: merge.py BASE_YAML OVERLAY_YAML OUTPUT_YAML\n")
        return 2
    base_path, overlay_path, output_path = argv
    try:
        import yaml
        from confuse import ConfigError
        from confuse.yaml_util import Dumper, load_yaml
    except BaseException as exc:
        sys.stderr.write(f"Could not import confuse/PyYAML: {type(exc).__name__}: {exc}\n")
        return 1

    try:
        base = _load_mapping(base_path, load_yaml)
        overlay = _load_mapping(overlay_path, load_yaml)
        merged = merge_configs(base, overlay)
        rendered = yaml.dump(
            merged,
            Dumper=Dumper,
            allow_unicode=True,
            sort_keys=False,
            width=1000,
        )
        _write_atomic(output_path, rendered)
    except ConfigError as exc:
        sys.stderr.write(f"configuration error: {exc}\n")
        return 1
    except BaseException as exc:
        text = str(exc)
        msg = f"{type(exc).__name__}: {text}" if text else type(exc).__name__
        sys.stderr.write(f"{msg}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
