#!/bin/sh
# Package the Rust desktop only. Never upload or publish from a local build.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -sm)" = 'Darwin arm64' ] || { echo "Build on an Apple Silicon Mac." >&2; exit 1; }
case "$*" in
  ""|--local) ;;
  *) echo "Usage: $0 [--local]" >&2; exit 2 ;;
esac
export OSKV_BUILD_NUMBER=${OSKV_BUILD_NUMBER:-47}
case "$OSKV_BUILD_NUMBER" in
  0*|*[!0-9]*) echo "Use a positive decimal OSKV_BUILD_NUMBER." >&2; exit 2 ;;
esac
# Name the source revision in local telemetry. Changes to tracked files add -dirty.
if [ -z "${OSKV_BUILD-}" ] && OSKV_BUILD=$(git rev-parse --short=12 HEAD 2>/dev/null); then
  git diff --quiet HEAD -- 2>/dev/null || OSKV_BUILD="$OSKV_BUILD-dirty"
fi
export OSKV_BUILD="${OSKV_BUILD-}"
if [ "$#" -eq 0 ] && [ "${OSKV_SIGN_IDENTITY:--}" = - ]; then
  echo "Set OSKV_SIGN_IDENTITY for distribution or use --local." >&2
  exit 2
fi
root=$PWD
mkdir -p .build dist/local
work=$(mktemp -d "$root/.build/macos.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
export CARGO_TARGET_DIR="$root/target"
export MACOSX_DEPLOYMENT_TARGET=14.0
version=$(sed -n 's/^version = "\(.*\)"/\1/p' desktop/Cargo.toml)
name="OSKV-$version-macos-arm64"
app="$work/OSKV.app"
resources="$app/Contents/Resources"
mkdir -p "$resources" "$app/Contents/MacOS" "$work/OSKV.iconset"
if [ "$#" -eq 0 ]; then
  # Stripping symbols leaves source locations in Rust panic messages, and in
  # the C libraries.
  export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"
  trim="-ffile-prefix-map=$HOME=~"
  export CFLAGS="${CFLAGS-} $trim" CXXFLAGS="${CXXFLAGS-} $trim"
fi
cargo build --manifest-path desktop/Cargo.toml --release --locked --bin oskv --example icon
"$CARGO_TARGET_DIR/release/examples/icon" "$work/OSKV.iconset"
iconutil -c icns "$work/OSKV.iconset" -o "$resources/OSKV.icns"
cp "$CARGO_TARGET_DIR/release/oskv" "$app/Contents/MacOS/OSKV"
if [ "$#" -eq 0 ] && LC_ALL=C grep -aFq "$HOME/" "$app/Contents/MacOS/OSKV"; then
  echo 'Local home directory in release executable' >&2
  exit 1
fi
cp -R desktop/i18n/*.lproj "$resources/"
cp LICENSE desktop/assets/OFL.txt "$resources/"
cp desktop/assets/providers/SOURCES.txt "$resources/ProviderMarks.txt"
sed -e "s/@VERSION@/${version%%-*}/" -e "s/@BUILD@/$OSKV_BUILD_NUMBER/" desktop/macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
licenses=$(command -v cargo-about || true)
if [ -z "$licenses" ]; then
  licenses="$root/.build/tools/bin/cargo-about"
  [ -x "$licenses" ] || cargo install cargo-about --features cli --version 0.9.3 --root "$root/.build/tools" --locked
fi
cargo fetch --locked
"$licenses" generate --manifest-path desktop/Cargo.toml --config desktop/about.toml --frozen \
  desktop/licenses.hbs -o "$resources/ThirdParty.html"
if grep -q '/Users/' "$resources/ThirdParty.html"; then echo 'Local path in notices' >&2; exit 1; fi
identity=${OSKV_SIGN_IDENTITY:-}
timestamp=--timestamp
if [ "${1-}" = --local ]; then
  timestamp=--timestamp=none
  if [ -z "$identity" ]; then
    identity=$(security find-identity -vp codesigning | awk '/Developer ID Application:/ {print $2; exit}')
  fi
fi
identity=${identity:--}
if [ "$identity" = '-' ]; then
  codesign --force -s - "$app"
else
  codesign --force "$timestamp" --options runtime --entitlements desktop/macos/entitlements.plist -s "$identity" "$app"
fi
codesign --verify --deep --strict --verbose=2 "$app"
"$app/Contents/MacOS/OSKV" --version
if [ "${1-}" = --local ]; then
  dest=dist/local/OSKV.app
  backup=$(mktemp -d "$root/.build/previous.XXXXXXXX")
  if [ -d "$dest" ]; then mv "$dest" "$backup/OSKV.app"; fi
  if ! mv "$app" "$dest"; then
    if [ -d "$backup/OSKV.app" ]; then mv "$backup/OSKV.app" "$dest"; fi
    exit 1
  fi
  rmdir "$backup" 2>/dev/null || true
  echo "Run with ./oskv debug"
  exit 0
fi
ditto -c -k --keepParent --norsrc --noextattr "$app" "$work/$name.zip"
mv "$work/$name.zip" "dist/local/$name.zip"
(cd dist/local && shasum -a 256 "$name.zip" > "$name.zip.sha256")
echo "dist/local/$name.zip"
