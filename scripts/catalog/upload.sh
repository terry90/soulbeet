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

# Compares the published manifest with the new one, after a jq filter.
same() {
  [ "$(jq -cS "$1" "$work/manifest.json")" = "$(jq -cS "$1" manifest.json)" ]
}

# Reads what is published now, and ends the run when `manifest.json` must not replace it.
look() {
  # Kept in a variable: a failed listing must end the run, and grep -q can cut a pipe short.
  before=$(assets)
  published=
  grep -qx manifest.json <<<"$before" || return 0
  gh release download "$release" --pattern manifest.json --output - >"$work/manifest.json"
  published=$(jq -r .generation "$work/manifest.json")
  if grep -qx manifest.json.sig <<<"$before" && same 'del(.issue)'; then
    echo "$new is already published."
    exit 0
  fi
  if [ "$published" = "$new" ]; then
    same 'del(.issue, .withdrawn)' || {
      echo "Another catalog is already published as $new. Build again." >&2
      exit 1
    }
  elif [ "$(printf '%s\n%s\n' "$published" "$new" | sort -V | tail -n1)" = "$published" ]; then
    echo "The published catalog $published is newer than $new." >&2
    exit 1
  fi
  # One without its signature is what an earlier run left.
  if grep -qx manifest.json.sig <<<"$before" &&
    [ "$(jq .issue "$work/manifest.json")" -ge "$(jq .issue manifest.json)" ]; then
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

if grep -qx manifest.json.sig <<<"$before"; then
  # stamp.sh goes on from these when the run ends before the new signature is there.
  cp "$work/manifest.json" "$work/manifest-before.json"
  gh release download "$release" --pattern manifest.json.sig --output - \
    >"$work/manifest-before.json.sig"
  if grep -qx manifest-before.json.sig <<<"$before"; then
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
