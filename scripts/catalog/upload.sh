#!/usr/bin/env bash
# upload.sh <folder>
# Publishes a signed manifest, and the parts of what is new in it, to the GitHub release of its
# layout. That is a full catalog, or additions to the published one, which then stays as it is. A
# server never finds a signed manifest there whose parts are missing. The parts of the catalog and
# of the additions before stay, for servers that are downloading them.
set -euo pipefail

cd "$1"
of_additions='.additions.generation // ""'
new=$(jq -r .generation manifest.json)
new_additions=$(jq -r "$of_additions" manifest.json)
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

refuse() {
  echo "$1" >&2
  exit 1
}

# Ends the run when a manifest of the release lists something else under a new name.
refuse_another() {
  [ "$(jq -r .generation "$work/$1")" != "$new" ] ||
    same "$1" 'del(.issue, .withdrawn, .additions)' ||
    refuse "Another catalog is already published as $new. Build again."
  [ -z "$new_additions" ] || [ "$(jq -r "$of_additions" "$work/$1")" != "$new_additions" ] ||
    same "$1" .additions ||
    refuse "Other additions are already published as $new_additions. Build again."
}

# is_newer <name> <name>
is_newer() {
  [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -n1)" = "$1" ]
}

# Reads what is published now, and ends the run when `manifest.json` must not replace it.
look() {
  # Kept in a variable: a failed listing must end the run, and grep -q can cut a pipe short.
  before=$(assets)
  published='' published_additions=''
  signed=manifest.json
  if ! has manifest.json || ! has manifest.json.sig; then
    # An earlier run was cut off. No server took what it left, and what it replaced still counts.
    signed=manifest-before.json
    if has manifest.json; then
      fetch manifest.json
      refuse_another manifest.json
    fi
  fi
  if has "$signed" && has "$signed.sig"; then
    fetch "$signed"
    published=$(jq -r .generation "$work/$signed")
    published_additions=$(jq -r "$of_additions" "$work/$signed")
  fi
  [ -z "$new_additions" ] || [ "$published" = "$new" ] ||
    refuse "The full catalog $new of these additions is not published any more. Build again."
  [ -n "$published" ] || return 0
  if [ "$signed" = manifest.json ] && same "$signed" 'del(.issue)'; then
    echo "$new${new_additions:+ with $new_additions} is already published."
    exit 0
  fi
  refuse_another "$signed"
  # Both can have been built from one export. A name that is withdrawn has to mean one of them.
  [ "$new" != "$published_additions" ] ||
    refuse "Additions are already published as $new. Build again."
  ! is_newer "$published" "$new" || refuse "The published catalog $published is newer than $new."
  if [ "$published" = "$new" ] && is_newer "$published_additions" "$new_additions"; then
    refuse "The published additions $published_additions are newer than ${new_additions:-none}."
  fi
  if [ "$(jq .issue "$work/$signed")" -ge "$(jq .issue manifest.json)" ]; then
    refuse 'A manifest was published meanwhile. Run this job again.'
  fi
}

look
parts=()
if [ "$published" != "$new" ]; then
  mapfile -t parts < <(jq -r '.parts[].name' manifest.json)
elif [ "$published_additions" != "$new_additions" ]; then
  mapfile -t parts < <(jq -r '.additions.parts[].name' manifest.json)
fi
if ((${#parts[@]})); then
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
if [ -n "$published" ] && ((${#parts[@]})); then
  after=$(assets)
  # keep <kind> <generation>...: deletes the parts of every other one of that kind.
  keep() {
    local kind=$1 generation name
    shift
    while read -r name; do
      generation=${name#"$kind"-}
      generation=${generation%-*}
      printf '%s\n' "$@" | grep -xF -e "$generation" >/dev/null ||
        gh release delete-asset "$release" "$name" --yes </dev/null
    done < <(grep -E "^$kind-[0-9]{8}-[0-9]{6}-[0-9]+-[0-9]{4,}\.zst\$" <<<"$after")
  }
  [ "$published" = "$new" ] || keep catalog "$new" "$published"
  keep additions "$new_additions" "$published_additions"
fi
