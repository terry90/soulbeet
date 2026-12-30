#!/usr/bin/env bash
# upload.sh <folder>
# Publishes a signed manifest, and the parts of its catalog when they are new, to the GitHub release
# of its layout. A server never finds a signed manifest there whose parts are missing. The parts of
# the catalog before stay, for servers that are downloading it.
set -euo pipefail

cd "$1"
new=$(jq -r .generation manifest.json)
release=catalog-$(jq -r .schema manifest.json)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if ! gh release view "$release" >/dev/null 2>&1; then
  gh release create "$release" --latest=false --title "Music catalog (layout ${release#catalog-})" \
    --notes 'The music catalog that Soulbeet servers download. It is replaced, not versioned.'
fi

assets() {
  gh release view "$release" --json assets --jq '.assets[].name'
}

has() {
  grep -qxF -e "$1" <<<"$before"
}

fetch() {
  gh release download "$release" --pattern "$1" --output - >"$work/$1"
}

# same <file> <jq filter>: compares a manifest of the release with the new one, after the filter.
same() {
  [ "$(jq -cS "$2" "$work/$1")" = "$(jq -cS "$2" manifest.json)" ]
}

# Ends the run when a manifest of the release lists another catalog under the new name.
refuse_another() {
  [ "$(jq -r .generation "$work/$1")" != "$new" ] || same "$1" 'del(.issue, .withdrawn)' || {
    echo "Another catalog is already published as $new. Build again." >&2
    exit 1
  }
}

# Reads what is published now, and ends the run when `manifest.json` must not replace it.
look() {
  # Kept in a variable: a failed listing must end the run, and grep -q can cut a pipe short.
  before=$(assets)
  published=
  signed=manifest.json
  if ! has manifest.json || ! has manifest.json.sig; then
    # An earlier run was cut off. No server took what it left, and what it replaced still counts.
    signed=manifest-before.json
    if has manifest.json; then
      fetch manifest.json
      refuse_another manifest.json
    fi
  fi
  has "$signed" && has "$signed.sig" || return 0
  fetch "$signed"
  published=$(jq -r .generation "$work/$signed")
  if [ "$signed" = manifest.json ] && same "$signed" 'del(.issue)'; then
    echo "$new is already published."
    exit 0
  fi
  refuse_another "$signed"
  if [ "$published" != "$new" ] &&
    [ "$(printf '%s\n%s\n' "$published" "$new" | sort -V | tail -n1)" = "$published" ]; then
    echo "The published catalog $published is newer than $new." >&2
    exit 1
  fi
  if [ "$(jq .issue "$work/$signed")" -ge "$(jq .issue manifest.json)" ]; then
    echo 'A manifest was published meanwhile. Run this job again.' >&2
    exit 1
  fi
}

look
if [ "$published" != "$new" ]; then
  mapfile -t parts < <(jq -r '.parts[].name' manifest.json)
  gh release upload "$release" "${parts[@]}" --clobber
  # That took minutes.
  look
fi

if [ -n "$published" ] && [ "$signed" = manifest.json ]; then
  # stamp.sh goes on from these when the run ends before the new signature is there.
  cp "$work/manifest.json" "$work/manifest-before.json"
  gh release download "$release" --pattern manifest.json.sig --output - \
    >"$work/manifest-before.json.sig"
  if has manifest-before.json.sig; then
    gh release delete-asset "$release" manifest-before.json.sig --yes
  fi
  gh release upload "$release" "$work/manifest-before.json" --clobber
  gh release upload "$release" "$work/manifest-before.json.sig" --clobber
  # Without its signature a server takes nothing, so the two are never seen out of step.
  gh release delete-asset "$release" manifest.json.sig --yes
fi
gh release upload "$release" manifest.json --clobber
gh release upload "$release" manifest.json.sig --clobber

# Without knowing which catalog was published before, nothing is removed.
if [ -n "$published" ] && [ "$published" != "$new" ]; then
  after=$(assets)
  grep -E '^catalog-[0-9]{8}-[0-9]{6}-[0-9]+-[0-9]{4,}\.zst$' <<<"$after" |
    while read -r name; do
      generation=${name#catalog-}
      generation=${generation%-*}
      if [ "$generation" != "$new" ] && [ "$generation" != "$published" ]; then
        gh release delete-asset "$release" "$name" --yes </dev/null
      fi
    done
fi
