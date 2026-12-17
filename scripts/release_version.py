"""Validate release tags before publishing any artifacts."""

import argparse
import json
import re
import subprocess

# The last two digits are ordered by channel. 01 is already taken by a
# historical build. Preserve the codes used by existing installations.
CHANNELS = {"alpha": (2, 30), "beta": (33, 32), "rc": (66, 32)}
TAG = re.compile(
    r"v(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]?)\.(0|[1-9][0-9]?)"
    r"(?:-(alpha|beta|rc)-(0|[1-9][0-9]?))?"
)


def version_code(tag):
    match = TAG.fullmatch(tag)
    if not match:
        raise ValueError(
            f"Invalid release tag {tag!r}. Expected vMAJOR.MINOR.PATCH with "
            "minor and patch in 0..99 and optional -alpha-N, -beta-N or -rc-N."
        )
    major, minor, patch, channel, number = match.groups()
    suffix = 99
    if channel:
        base, limit = CHANNELS[channel]
        if int(number) > limit:
            raise ValueError(f"{tag}: {channel} number must be in 0..{limit}")
        suffix = base + int(number)
    code = int(major) * 1_000_000 + int(minor) * 10_000 + int(patch) * 100 + suffix
    if code > 2_100_000_000:
        raise ValueError(f"{tag}: versionCode exceeds the Google Play limit")
    return code


def latest_version(tags):
    latest = (0, "")
    for tag in tags:
        # Historical tags such as v0.8.0-rc.1 count toward the floor but
        # only the hyphen form is allowed for new releases.
        normalized = re.sub(r"-(alpha|beta|rc)\.", r"-\1-", tag)
        try:
            latest = max(latest, (version_code(normalized), tag))
        except ValueError:
            # A rejected direct tag push should not block future releases.
            continue
    return latest


def next_code(tag, previous):
    code = version_code(tag)
    floor, older = latest_version(previous)
    if code <= floor:
        raise ValueError(f"{tag} ({code}) must be newer than {older} ({floor})")
    return code


def check_workspace_version(tag):
    """Direct tags skip bump_version.sh, so verify what Cargo will embed."""
    manifest = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"],
        text=True,
    ))
    mismatches = [
        f"{package['name']} {package['version']}"
        for package in manifest["packages"]
        if package["version"] != tag.removeprefix("v")
    ]
    if mismatches:
        raise ValueError(f"{tag} does not match the tagged workspace: {', '.join(mismatches)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("--after", help="Current workspace tag before a manual bump")
    parser.add_argument("--pushed", action="store_true", help="Tag is already in this checkout")
    args = parser.parse_args()
    tags = set(subprocess.check_output(["git", "tag", "--list", "v*"], text=True).splitlines())
    if args.pushed:
        tags.discard(args.tag)
    if args.after:
        tags.add(args.after)
    try:
        code = next_code(args.tag, tags)
        if args.pushed:
            check_workspace_version(args.tag)
        print(code)
    except ValueError as exc:
        parser.error(str(exc))
