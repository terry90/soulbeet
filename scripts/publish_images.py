"""Promote a complete set of smoke-tested Docker digests under the CI lock."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

from release_version import latest_version, version_code

TIERS = ("light", "medium", "full")
ARCHES = ("amd64", "arm64")
MASTER = "refs/heads/master"
NOT_FOUND_MARKERS = ("not found", "manifest unknown", "no such manifest")


def read_digests(directory, commit):
    # Validate the entire matrix before changing even one registry tag.
    digests = {}
    for tier in TIERS:
        for arch in ARCHES:
            path = directory / f"{tier}-{arch}"
            sha, digest = path.read_text().split()
            if sha != commit or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
                raise ValueError(f"Invalid digest or revision in {path.name}")
            digests[tier, arch] = digest
    return digests


def published_code(image):
    """Read the actual :latest version while holding the promotion lock."""
    result = subprocess.run(
        ["docker", "buildx", "imagetools", "inspect", f"{image}:latest",
         "--format", "{{json .Image}}"],
        capture_output=True, text=True,
    )
    if result.returncode != 0:
        stderr_lower = (result.stderr or "").lower()
        if any(marker in stderr_lower for marker in NOT_FOUND_MARKERS):
            return 0
        raise subprocess.CalledProcessError(
            result.returncode, result.args,
            output=result.stdout, stderr=result.stderr,
        )
    data = json.loads(result.stdout)
    if not isinstance(data, dict):
        raise ValueError(f"Unexpected :latest image metadata: {data!r}")
    # Buildx returns one config for single-platform images, or a platform map.
    configs = [data] if "config" in data else list(data.values())
    if not configs:
        raise ValueError("Missing :latest image config")
    versions = set()
    for config in configs:
        inner = config.get("config") if isinstance(config, dict) else None
        labels = inner.get("Labels") if isinstance(inner, dict) else None
        version = labels.get("org.opencontainers.image.version") if isinstance(labels, dict) else None
        if not isinstance(version, str) or not version:
            raise ValueError("Missing org.opencontainers.image.version label on :latest")
        versions.add(version)
    if len(versions) != 1:
        raise ValueError(f"Inconsistent :latest versions: {versions}")
    version, = versions
    # metadata-action uses bare semver on tag pushes and v-prefixed raw
    # names on dispatch. Historical releases also used dotted prereleases.
    code, _ = latest_version(["v" + version.removeprefix("v")])
    if not code:
        raise ValueError(f"Unknown :latest version: {version}")
    return code


def ls_remote_command(ref):
    """Build a narrowed git ls-remote command for freshness checks."""
    targets = [MASTER, ref, f"{ref}^{{}}"] if ref.startswith("refs/tags/") else [MASTER, ref]
    return ["git", "ls-remote", "origin", *targets]


def run_with_retry(command, attempts=3, base_delay=2.0, sleep=None):
    """Run a registry command with bounded retries for transient failures."""
    if attempts < 1:
        raise ValueError("attempts must be at least 1")
    sleeper = time.sleep if sleep is None else sleep
    for attempt in range(1, attempts + 1):
        try:
            return subprocess.run(command, check=True)
        except subprocess.CalledProcessError:
            if attempt == attempts:
                raise
            delay = base_delay * attempt
            print(
                f"Command failed (attempt {attempt}/{attempts}); retrying in {delay:g}s",
                file=sys.stderr,
            )
            sleeper(delay)


def promotion_commands(image, digests, names, rolling, ref, commit, remote):
    # Check freshness after the queue, including the peeled commit of an
    # annotated tag. A superseded branch must not move any of its aliases.
    current = remote.get(f"{ref}^{{}}", remote.get(ref))
    if current != commit:
        if ref.startswith("refs/tags/"):
            raise ValueError(f"Release tag {ref} has moved or been deleted")
        return []

    # Git tags can be deleted or point to unpromoted builds. Check the
    # current :latest image under the promotion lock before moving it.
    if ref.startswith("refs/tags/") and "latest" in names:
        candidate = version_code(ref.removeprefix("refs/tags/"))
        if published_code(image) > candidate:
            names = [name for name in names if name != "latest"]
            rolling = False

    # Releases still publish their version tags if master has advanced,
    # but must not roll the master-following tiers backwards.
    rolling = rolling and remote.get(MASTER) == commit
    commands = []
    for tier in TIERS:
        tags = [f"{name}-{tier}" for name in names]
        if rolling:
            tags.append(tier)
        sources = []
        for arch in ARCHES:
            source = f"{image}@{digests[tier, arch]}"
            sources.append(source)
            args = ["docker", "buildx", "imagetools", "create", "--prefer-index=false"]
            for tag in tags:
                args.extend(["-t", f"{image}:{tag}-{arch}"])
            commands.append([*args, source])

        # Produce the bare aliases and light tier in the same operation.
        # Neither the aliases nor the multi-arch indices read mutable tags.
        if tier == "light":
            tags.extend(names)
        args = ["docker", "buildx", "imagetools", "create"]
        for tag in tags:
            args.extend(["-t", f"{image}:{tag}"])
        commands.append([*args, *sources])
    return commands


if __name__ == "__main__":
    commit = os.environ["COMMIT"]
    digests = read_digests(Path(os.environ["DIGEST_DIR"]), commit)
    ref = os.environ["TARGET_REF"]
    if not ref.startswith("refs/"):
        ref = MASTER if ref == "master" else f"refs/tags/{ref}"
    refs = subprocess.check_output(ls_remote_command(ref), text=True)
    remote = {name: sha for sha, name in (line.split() for line in refs.splitlines())}
    commands = promotion_commands(
        os.environ["IMAGE_NAME"], digests, os.environ["TAG_NAMES_CSV"].split(","),
        os.environ["ROLLING"] == "true", ref, commit, remote,
    )
    if not commands:
        print(f"::notice::Skipping superseded build of {ref} at {commit}")
    for command in commands:
        run_with_retry(command)
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"light_digest={digests['light', 'amd64']}", file=output)
