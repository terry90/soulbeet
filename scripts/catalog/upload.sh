#!/usr/bin/env bash
# upload.sh <folder>
# Publishes a signed catalog to the GitHub release named catalog. A server never finds a signed
# manifest there whose parts are missing. The parts of the catalog before stay, for servers that are
# downloading it.
set -euo pipefail

cd "$1"
new=$(jq -r .generation manifest.json)

if ! gh release view catalog >/dev/null 2>&1; then
  gh release create catalog --latest=false --title 'Music catalog' \
    --notes 'The music catalog that Soulbeet servers download. It is replaced, not versioned.'
fi

assets() {
  gh release view catalog --json assets --jq '.assets[].name'
}
# Kept in a variable: a failed listing must end the run, and grep -q can cut a pipe short.
before=$(assets)

published=
if grep -qx manifest.json <<<"$before"; then
  current=$(mktemp)
  trap 'rm -f "$current"' EXIT
  gh release download catalog --pattern manifest.json --output - >"$current"
  published=$(jq -r .generation "$current")
  if [ "$published" = "$new" ]; then
    cmp -s "$current" manifest.json || {
      echo "Another catalog is already published as $new. Build again." >&2
      exit 1
    }
    if grep -qx manifest.json.sig <<<"$before"; then
      echo "$new is already published."
      exit 0
    fi
  elif [ "$(printf '%s\n%s\n' "$published" "$new" | sort -V | tail -n1)" = "$published" ]; then
    echo "The published catalog $published is newer than $new." >&2
    exit 1
  fi
fi

mapfile -t parts < <(jq -r '.parts[].name' manifest.json)
gh release upload catalog "${parts[@]}" --clobber

# Without its signature a server takes nothing, so the two are never seen out of step.
if grep -qx manifest.json.sig <<<"$before"; then
  gh release delete-asset catalog manifest.json.sig --yes
fi
gh release upload catalog manifest.json --clobber
gh release upload catalog manifest.json.sig --clobber

# Without knowing which catalog was published before, nothing is removed.
if [ -n "$published" ] && [ "$published" != "$new" ]; then
  after=$(assets)
  grep -E '^catalog-[0-9]{8}-[0-9]{6}-[0-9]+-[0-9]{4,}\.zst$' <<<"$after" |
    while read -r name; do
      generation=${name#catalog-}
      generation=${generation%-*}
      if [ "$generation" != "$new" ] && [ "$generation" != "$published" ]; then
        gh release delete-asset catalog "$name" --yes </dev/null
      fi
    done
fi
