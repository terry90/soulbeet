#!/bin/bash
# Runs every test in a simulator, or one group of them. Run scripts/build-core.sh once before.
# usage: scripts/test.sh [all|logic|pages|sheets] [simulator name]
set -euo pipefail
group="${1:-all}"
case "$group" in
    all) groups=(logic pages sheets) ;;
    logic | pages | sheets) groups=("$group") ;;
    *) echo "usage: scripts/test.sh [all|logic|pages|sheets] [simulator name]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
destination="platform=iOS Simulator,name=${2:-iPhone 17}"
derived="${DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Soulbeet-tests}"
mkdir -p build

run() { # <log name> <xcodebuild arguments>
    local log="build/test-$1.log"
    shift
    if xcodebuild "$@" -project App/Soulbeet.xcodeproj -scheme Soulbeet \
        -destination "$destination" -derivedDataPath "$derived" > "$log" 2>&1; then
        grep 'Test run with' "$log" || true
    else
        grep -E 'error:|✘|Test run with' "$log" | sort -u | head -40 >&2
        echo "Failed. Details: $log" >&2
        return 1
    fi
}

(cd App && xcodegen -q)
run build build-for-testing
# The pages are drawn one group after the other: together they would slow down tests that watch the clock.
pages=SoulbeetTests/ScreenPictures sheets=SoulbeetTests/SheetPictures
failed=0
for name in "${groups[@]}"; do
    case "$name" in
        # Everything else, so a new test is never left out.
        logic) tests=("-skip-testing:$pages" "-skip-testing:$sheets") ;;
        pages) tests=("-only-testing:$pages") ;;
        sheets) tests=("-only-testing:$sheets") ;;
    esac
    run "$name" test-without-building "${tests[@]}" || failed=1
done
exit $failed
