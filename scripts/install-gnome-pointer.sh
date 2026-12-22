#!/bin/sh
# Install only for the current user. Leave global GNOME preferences untouched.
set -eu
cd "$(dirname "$0")/.."
uuid=oskv-pointer@roomkit.live
bin=${1:-target/release/oskv}
if [ ! -x "$bin" ] || [ ! -f "$bin" ]; then
    echo 'Build OSKV first or pass the path to the executable.' >&2
    exit 1
fi
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cp -R "desktop/gnome/$uuid" "$tmp/$uuid"
realpath -e -- "$bin" > "$tmp/$uuid/oskv-path"
gnome-extensions pack --extra-source=oskv-path --out-dir="$tmp" "$tmp/$uuid"
gnome-extensions install --force "$tmp/$uuid.shell-extension.zip"
echo 'Enable OSKV Pointer in Extensions. If it is missing, sign out and back in first.'
echo 'After an update, turn it off and on again.'
