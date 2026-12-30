#!/usr/bin/env bash
# stamp.sh <folder> <withdrawn> <public keys>
# Readies <folder>/manifest.json for its signature: it gets the list of withdrawn catalogs and a
# number above that of the published one. Without a manifest there, the published one is taken, so
# that a withdrawal needs no new catalog: that of the layout $LAYOUT, or of the one in this tree.
set -euo pipefail

here=$(dirname "$0")
manifest=$1/manifest.json keys=$3
name='[0-9]{8}-[0-9]{6}-[0-9]+'
withdrawn=$(sed -E '/^(#|$)/d' "$2" | jq -Rn --arg name "^$name\$" \
  '[inputs | if test($name) then . else error("\(.) is not a catalog") end] | unique')

if [ -e "$manifest" ]; then
  release=catalog-$(jq -r .schema "$manifest")
elif [ -n "${LAYOUT:-}" ]; then
  [[ $LAYOUT =~ ^[0-9]+$ ]] || {
    echo "$LAYOUT is not a layout." >&2
    exit 1
  }
  release=catalog-$LAYOUT
else
  release=$(bash "$here/release.sh")
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
bash "$here/published.sh" "$release" "$work" "$keys"
published=
[ ! -e "$work/manifest.json" ] || published=$work/manifest.json

if [ ! -e "$manifest" ]; then
  [ -n "$published" ] || {
    echo "There is no signed manifest in $release to change." >&2
    exit 1
  }
  cp "$published" "$manifest"
elif jq -e --argjson withdrawn "$withdrawn" \
  '[.generation, .additions.generation] | any(. as $new | $withdrawn | index($new) != null)' \
  "$manifest" >/dev/null; then
  echo 'This catalog is withdrawn. Build another one.' >&2
  exit 1
fi

last=0
[ -z "$published" ] || last=$(jq '.issue' "$published")
now=$(date +%s)
issue=$((now > last ? now : last + 1))
jq --argjson issue "$issue" --argjson withdrawn "$withdrawn" \
  '.issue = $issue | .withdrawn = $withdrawn' "$manifest" >"$work/stamped"
mv "$work/stamped" "$manifest"
