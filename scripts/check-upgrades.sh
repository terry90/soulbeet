#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

# Compare with the last release even when testing a new tag itself.
release=$(git describe --tags --match 'v[0-9]*' --abbrev=0 HEAD^)
# A preview APK can already have applied a new migration before the branch merges.
git log --no-merges --no-renames --diff-filter=A --format= --name-only \
    "$release..HEAD" -- 'api/migrations/*.sql' 'lib/client-core/migrations/*.sql' |
    sort -u | while IFS= read -r path; do
        [[ -n $path ]] || continue
        first=$(git log --no-merges --no-renames --diff-filter=A --format=%H --reverse \
            "$release..HEAD" -- "$path" | sed -n '1p')
        if ! git show "$first:$path" | cmp -s - "$path"; then
            echo "Restore $path from $first and append a new migration." >&2
            exit 1
        fi
    done
scratch=${TMPDIR:-"$HOME/.cache/ai-scratch/soulful"}
mkdir -p "$scratch"
work=$(mktemp -d "$scratch/upgrade.XXXXXXXX")
trap 'rm -rf "$work"' EXIT

check_upgrade() {
    local ref="$1" commit dir original path version last added
    commit=$(git rev-parse --verify --end-of-options "$ref^{commit}")
    echo "Checking upgrade from $ref ($commit)"
    export SOULBEET_UPGRADE_FROM="$work/$commit"
    mkdir -p "$SOULBEET_UPGRADE_FROM"
    git archive "$commit" api/migrations lib/client-core/migrations | tar -x -C "$SOULBEET_UPGRADE_FROM"
    for dir in api/migrations lib/client-core/migrations; do
        for original in "$SOULBEET_UPGRADE_FROM/$dir/"*.sql; do
            path=${original#"$SOULBEET_UPGRADE_FROM/"}
            if ! cmp -s "$original" "$path"; then
                echo "Restore $path from $ref and append a new migration." >&2
                exit 1
            fi
        done
        last=""
        added=false
        for path in "$dir/"*.sql; do
            version=${path##*/}
            version=${version%%_*}
            if [[ ! $version =~ ^[0-9]{14}$ || ! $version > $last ]]; then
                echo "Invalid or duplicate migration version in $path" >&2
                exit 1
            fi
            if [[ ! -f "$SOULBEET_UPGRADE_FROM/$path" ]]; then
                added=true
            elif $added; then
                echo "New migrations must follow every migration in $ref ($path)." >&2
                exit 1
            fi
            last=$version
        done
    done
    cargo test --locked -p api -p client-core --features api/server,dioxus/server \
        --lib upgrade_from_previous_build -- --ignored
}

check_upgrade "$release"
if [[ -n ${1:-} && ${1:-} != "$(git rev-parse "$release^{commit}")" ]]; then
    check_upgrade "$1"
fi
