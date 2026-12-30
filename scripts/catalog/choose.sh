#!/usr/bin/env bash
# choose.sh <full, additions or nothing> <export> <published manifest>
# Prints which catalog to build from the export, and its name. Without a choice that is a full one
# every three months, or when none is published or the published one was withdrawn, and otherwise
# the albums that are newer than it.
# With PUBLISH=false, an export older than what is published is fine for a full one.
set -euo pipefail

kind=$1 name=$2 manifest=$3
month=${MONTH:-$(date -u +%m)}

fail() {
  echo "$1" >&2
  exit 1
}

[[ $name =~ ^[0-9]{8}-[0-9]{6}$ ]] || fail "$name is not an export."
full='' additions='' base=''
if [ -e "$manifest" ]; then
  full=$(jq -r .generation "$manifest")
  additions=$(jq -r 'if .additions then .additions.generation else "" end' "$manifest")
  # bash would run a command in a number.
  for published in "$full" ${additions:+"$additions"}; do
    [[ $published =~ ^[0-9]{8}-[0-9]{6}-[0-9]{1,9}$ ]] ||
      fail 'The published manifest names no catalog.'
  done
  # Nothing is added to a full catalog that was withdrawn.
  base=$(jq -r '.generation | select(IN($listed[]) | not)' \
    --argjson listed "$(jq '.withdrawn // []' "$manifest")" "$manifest")
fi

if [ -z "$kind" ]; then
  case $month in
    01 | 04 | 07 | 10) kind=full ;;
    *) kind=additions ;;
  esac
  [ -n "$base" ] || kind=full
fi
case $kind in
  full) ;;
  additions)
    [ -n "$base" ] || fail 'No full catalog is published that newer albums could be added to.'
    [[ $name > ${full%-*} ]] || fail "$name has no newer albums than the full catalog $full."
    ;;
  *) fail "$kind is not a kind of catalog." ;;
esac

# Another build of a published export needs a higher number.
number=1
for published in "$full" "$additions"; do
  if [[ $published == "$name"-* ]]; then
    number=$((10#${published##*-} >= number ? 10#${published##*-} + 1 : number))
  fi
done
newest=$full
[ "$kind" = full ] || newest=${additions:-$full}
if [ "${PUBLISH:-true}" = true ] && [[ ${newest%-*} > $name ]]; then
  fail "The published catalog $newest is newer than $name."
fi
echo "kind=$kind"
echo "generation=$name-$number"
