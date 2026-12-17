"""Promote a complete set of smoke-tested Docker digests under the CI lock."""

import os
from pathlib import Path
import re
import subprocess

from release_version import latest_version

TIERS = ("light", "medium", "full")
ARCHES = ("amd64", "arm64")
MASTER = "refs/heads/master"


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


def promotion_commands(image, digests, names, rolling, ref, commit, remote):
    # Check freshness after the queue, including the peeled commit of an
    # annotated tag. A superseded branch must not move any of its aliases.
    current = remote.get(f"{ref}^{{}}", remote.get(ref))
    if current != commit:
        if ref.startswith("refs/tags/"):
            raise ValueError(f"Release tag {ref} has moved or been deleted")
        return []

    # A tag build may be rerun after a newer release. Only an explicit
    # manual promotion may move :latest back to an older version.
    if ref.startswith("refs/tags/"):
        _, newest = latest_version(
            name.removeprefix("refs/tags/") for name in remote if name.startswith("refs/tags/v")
        )
        if ref != f"refs/tags/{newest}":
            names = [name for name in names if name != "latest"]
            rolling = False

    # Releases still publish their version tags if master has advanced,
    # but must not roll the master-following tiers backwards.
    rolling = rolling and remote[MASTER] == commit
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
    refs = subprocess.check_output(
        ["git", "ls-remote", "origin", MASTER, ref, "refs/tags/v*"], text=True
    )
    remote = {name: sha for sha, name in (line.split() for line in refs.splitlines())}
    commands = promotion_commands(
        os.environ["IMAGE_NAME"], digests, os.environ["TAG_NAMES_CSV"].split(","),
        os.environ["ROLLING"] == "true", ref, commit, remote,
    )
    if not commands:
        print(f"::notice::Skipping superseded build of {ref} at {commit}")
    for command in commands:
        subprocess.run(command, check=True)
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"light_digest={digests['light', 'amd64']}", file=output)
