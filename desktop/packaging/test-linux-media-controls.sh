#!/usr/bin/env bash
# Run from the repository root under xvfb-run.
set -euo pipefail

cargo build --locked -p desktop --features linux-smoke

# Give this player its own session bus and an empty profile.
target=$(cd "${CARGO_TARGET_DIR:-target}" && pwd)
export XDG_CONFIG_HOME
XDG_CONFIG_HOME=$(mktemp -d "$target/media-test.XXXXXXXX")
trap 'rm -rf "$XDG_CONFIG_HOME"' EXIT
export XDG_DATA_HOME="$XDG_CONFIG_HOME/data" XDG_CACHE_HOME="$XDG_CONFIG_HOME/cache"
export GDK_BACKEND=x11 SOULBEET_SMOKE_NO_FRAMES=1

dbus-run-session -- bash -eu -s "$target/debug/desktop" <<'TEST'
"$1" &
app=$!
trap 'kill "$app" 2>/dev/null || true; wait "$app" || true' EXIT
name=org.mpris.MediaPlayer2.org.soulbeet.Desktop
gdbus wait --session --timeout 20 "$name"
timeout 10 xdotool search --sync --onlyvisible --all --pid "$app" --name '^Soulbeet$' >/dev/null

# The D-Bus setter replies when the command is queued. Only the player can
# publish the new value back to MPRIS, even on the sign-in screen.
property() {
    gdbus call --session --timeout 3 --dest "$name" --object-path /org/mpris/MediaPlayer2 \
        --method "org.freedesktop.DBus.Properties.$1" org.mpris.MediaPlayer2.Player Volume "${@:2}"
}
for volume in 0.25 0.75; do
    property Set "<$volume>" >/dev/null
    for _ in {1..100}; do
        actual=$(property Get)
        [[ "$actual" == "(<$volume>,)" ]] && break
        sleep 0.05
    done
    if [[ "$actual" != "(<$volume>,)" ]]; then
        echo "MPRIS volume stayed at $actual instead of $volume without animation frames" >&2
        exit 1
    fi
done
TEST
