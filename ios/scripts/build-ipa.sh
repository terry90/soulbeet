#!/bin/bash
# Builds the unsigned app file for sideloading. The sideloading tool signs it.
# usage: scripts/build-ipa.sh <build-number>
set -euo pipefail
build="${1:-}"
[[ "$build" =~ ^[1-9][0-9]*$ ]] || { echo "usage: scripts/build-ipa.sh <build-number>" >&2; exit 2; }
cd "$(dirname "$0")/.."

(cd App && xcodegen -q)
mkdir -p build
# Outside this folder: if it is ever in iCloud, macOS can remove build files and break builds.
derived="$HOME/Library/Developer/Xcode/DerivedData/Soulbeet-ipa"
echo "Building build $build. Details: build/build-ipa.log"
xcodebuild build -project App/Soulbeet.xcodeproj -scheme Soulbeet -configuration Release \
  -destination 'generic/platform=iOS' -derivedDataPath "$derived" \
  CODE_SIGNING_ALLOWED=NO CURRENT_PROJECT_VERSION="$build" > build/build-ipa.log 2>&1 \
  || { grep 'error:' build/build-ipa.log | sort -u >&2; exit 1; }

app="$derived/Build/Products/Release-iphoneos/Soulbeet.app"
plutil -lint "$app/PrivacyInfo.xcprivacy"
version="$(plutil -extract CFBundleShortVersionString raw "$app/Info.plist")"
ipa="$PWD/build/Soulbeet-$version-$build.ipa"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/Payload"
ditto --norsrc --noextattr "$app" "$stage/Payload/Soulbeet.app"
rm -f "$ipa"
(cd "$stage" && zip -qry -X "$ipa" Payload)
echo "Done: ${ipa#"$PWD"/}"
