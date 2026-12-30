#!/usr/bin/env python3
"""Unpacks some tables of a MusicBrainz export while it downloads, so that the archive never takes
room on the disk. The list of checksums must carry the signature of the MetaBrainz data key.

    fetch_export.py 20261230-002619 <folder> TIMESTAMP SCHEMA_SEQUENCE mbdump/artist ...
"""

import argparse
import hashlib
import http.client
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

BASE = "https://data.metabrainz.org/pub/musicbrainz/data/fullexport"
ARCHIVE = "mbdump.tar.bz2"
# "MusicBrainz data dump signing key", D5E63B4BDCCE195642948684B8FC2375C777580F.
KEY = Path(__file__).with_name("metabrainz.asc")
# Attempts in a row that bring nothing.
TRIES = 20


def get(url, start=0):
    headers = {"User-Agent": "soulbeet-catalog-builder"}
    if start:
        headers["Range"] = f"bytes={start}-"
    return urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60)


def may_pass(error):
    if isinstance(error, urllib.error.HTTPError):
        return error.code in (408, 429) or error.code >= 500
    return True


def chunks(url, pause):
    """The bytes of a file, asked for again from where a cut connection stopped."""
    got, total, tries, told = 0, None, 0, 0
    while total is None or got < total:
        try:
            with get(url, got) as response:
                if got and response.status != 206:
                    sys.exit("The server does not resume downloads.")
                if total is None:
                    total = int(response.headers["Content-Length"])
                while chunk := response.read(1 << 20):
                    got += len(chunk)
                    tries = 0
                    if got - told >= 500_000_000:
                        told = got
                        print(f"{got / 1e9:.1f} of {total / 1e9:.1f} GB", file=sys.stderr)
                    yield chunk
            if got < total:
                raise OSError("the connection closed early")
        except (OSError, http.client.HTTPException) as error:
            tries += 1
            if tries >= TRIES or not may_pass(error):
                raise
            print(f"at {got} bytes: {error}, trying again", file=sys.stderr)
            time.sleep(pause * tries)


def small(url, pause):
    return b"".join(chunks(url, pause))


def signed_checksum(folder, key, pause):
    """The SHA-256 of the archive, from a list that MetaBrainz signed."""
    sums = small(f"{folder}/SHA256SUMS", pause)
    with tempfile.TemporaryDirectory() as work:
        work = Path(work)
        (work / "sums").write_bytes(sums)
        (work / "sums.asc").write_bytes(small(f"{folder}/SHA256SUMS.asc", pause))
        gpg = ["gpg", "--homedir", str(work), "--batch", "--quiet"]
        subprocess.run(gpg + ["--dearmor", "--output", work / "key.gpg", key], check=True)
        subprocess.run(
            ["gpgv", "--keyring", work / "key.gpg", work / "sums.asc", work / "sums"], check=True
        )
    for line in sums.decode().splitlines():
        checksum, _, name = line.partition(" ")
        if name.lstrip("*") == ARCHIVE:
            return checksum
    sys.exit(f"The signed list does not name {ARCHIVE}.")


def unpack(url, checksum, folder, members, pause):
    tar = subprocess.Popen(
        ["tar", "-xj", "--no-same-owner", "-C", folder, "-f", "-", *members],
        stdin=subprocess.PIPE,
    )
    seen = hashlib.sha256()
    reads = True
    for chunk in chunks(url, pause):
        seen.update(chunk)
        if reads:
            try:
                tar.stdin.write(chunk)
            except BrokenPipeError:
                # It may stop at the end of the archive, before the last bytes of the file.
                reads = False
                if tar.wait():
                    break
    try:
        tar.stdin.close()
    except BrokenPipeError:
        pass
    if tar.wait():
        sys.exit("The archive could not be unpacked.")
    if seen.hexdigest() != checksum:
        sys.exit("The archive is not the one that was signed.")


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("name", help="the export, like 20261230-002619")
    args.add_argument("folder", type=Path)
    args.add_argument("members", nargs="+")
    args.add_argument("--base", default=BASE)
    args.add_argument("--key", type=Path, default=KEY)
    args.add_argument("--pause", type=float, default=10)
    args = args.parse_args()
    if not re.fullmatch(r"[0-9]{8}-[0-9]{6}", args.name):
        sys.exit(f"{args.name!r} is not the name of an export.")

    url = f"{args.base}/{args.name}"
    checksum = signed_checksum(url, args.key, args.pause)
    args.folder.mkdir(parents=True, exist_ok=True)
    unpack(f"{url}/{ARCHIVE}", checksum, args.folder, args.members, args.pause)

    # The signature does not cover the folder the list came from.
    day = (args.folder / "TIMESTAMP").read_text().split()[0]
    if day.replace("-", "") != args.name[:8]:
        sys.exit(f"The export {args.name} was asked for and one of {day} came.")


if __name__ == "__main__":
    main()
