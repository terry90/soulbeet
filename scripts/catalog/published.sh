#!/usr/bin/env bash
# published.sh <release> <folder> [<public keys>]
# Puts the manifest that servers have from the release, with its signature, into <folder>, and
# nothing when there is none. With keys, only one that was signed with one of them.
set -euo pipefail

release=$1 folder=$2 keys=${3:-}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if ! assets=$(gh release view "$release" --json assets --jq '.assets[].name' 2>"$work/error"); then
  grep -qxF 'release not found' "$work/error" && exit 0
  cat "$work/error" >&2
  exit 1
fi
# upload.sh leaves the second one for when it was cut off between a manifest and its signature.
for from in manifest.json manifest-before.json; do
  [ "$(grep -cxF -e "$from" -e "$from.sig" <<<"$assets")" = 2 ] || continue
  gh release download "$release" --pattern "$from" --output - >"$work/manifest.json"
  gh release download "$release" --pattern "$from.sig" --output - >"$work/manifest.json.sig"
  if [ -z "$keys" ] || bash "$(dirname "$0")/verify.sh" "$work/manifest.json" "$keys"; then
    mv "$work/manifest.json" "$work/manifest.json.sig" "$folder"
    break
  fi
done
