#!/bin/bash
# Build what Linux and Windows users download, in dist/. Windows runs it in Git
# Bash. The Mac has scripts/bundle.sh. Never upload or publish from here.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
version=$(sed -n 's/^version = "\(.*\)"/\1/p' desktop/Cargo.toml)
flags=()
cmake=()
home=$HOME
case "$(uname -s) $(uname -m)" in
  "Linux x86_64")
    system=linux triple=x86_64-unknown-linux-gnu exe=oskv
    trim="-ffile-prefix-map=$HOME=~"
    ;;
  MINGW*" x86_64")
    system=windows triple=x86_64-pc-windows-msvc exe=oskv.exe
    home=$(cygpath -w "$HOME")
    trim="-d1trimfile:$home\\"
    # No Visual C++ runtime to install first.
    flags+=(-Ctarget-feature=+crt-static)
    cmake+=(-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded)
    export AWS_LC_SYS_PREBUILT_NASM=1
    ;;
  *) echo "Package on x86-64 Linux or Windows." >&2; exit 1 ;;
esac
name="OSKV-$version-$system-x86_64"
mkdir -p .build dist
work=$(mktemp -d "$root/.build/package.XXXXXXXX")
trap 'rm -rf "$work"' EXIT

# Name the source revision in local telemetry. Changes to tracked files add -dirty.
if [[ -z ${OSKV_BUILD-} ]] && OSKV_BUILD=$(git rev-parse --short=12 HEAD 2>/dev/null); then
  git diff --quiet HEAD -- 2>/dev/null || OSKV_BUILD="$OSKV_BUILD-dirty"
fi
export OSKV_BUILD=${OSKV_BUILD-}
# The speech engine otherwise targets the processor of the build machine.
# `supported_processor` in speech_setup/transcribe.rs checks for these.
export OSKV_PACKAGE=1
cmake+=(-DGGML_NATIVE=OFF -DGGML_{SSE42,AVX,AVX2,BMI2,FMA,F16C}=ON)
export TRANSCRIBE_CMAKE_ARGS="${cmake[*]}"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$root/target/package}
# Error messages keep the source paths of dependencies.
export CFLAGS="${CFLAGS-} $trim" CXXFLAGS="${CXXFLAGS-} $trim"
flags+=("--remap-path-prefix=$home=~")
CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\x1f'; echo "${flags[*]}")
export CARGO_ENCODED_RUSTFLAGS
cargo build --manifest-path desktop/Cargo.toml --release --locked --bin oskv --target "$triple"
bin="$CARGO_TARGET_DIR/$triple/release/$exe"

folder="$work/$name"
mkdir "$folder"
cp "$bin" "$folder/$exe"
[[ $system == windows ]] || strip "$folder/$exe"
cp LICENSE desktop/assets/OFL.txt "$folder/"
cp desktop/assets/providers/SOURCES.txt "$folder/ProviderMarks.txt"
licenses=$(command -v cargo-about || true)
if [[ -z $licenses ]]; then
  licenses="$root/.build/tools/bin/cargo-about"
  [[ -x $licenses || -x $licenses.exe ]] || env -u CARGO_ENCODED_RUSTFLAGS -u CARGO_TARGET_DIR \
    cargo install cargo-about --features cli --version 0.9.3 --root "$root/.build/tools" --locked
fi
cargo fetch --locked
"$licenses" generate --manifest-path desktop/Cargo.toml --config desktop/about.toml --target "$triple" --frozen \
  desktop/licenses.hbs -o "$folder/ThirdParty.html"

# What must not leave this machine, and what the user would have to install.
if LC_ALL=C grep -aFq "$home" "$folder/$exe" "$folder/ThirdParty.html"; then
  echo 'Local home directory in the package' >&2; exit 1
fi
if [[ $system == windows ]] && LC_ALL=C grep -aEiq '(vcruntime|msvcp|vcomp)[0-9_]+\.dll' "$folder/$exe"; then
  echo 'The executable needs the Visual C++ runtime' >&2; exit 1
fi
[[ $("$folder/$exe" --version) == "OSKV $version · "* ]] || { echo 'Unexpected version' >&2; exit 1; }

files=()
if [[ $system == windows ]]; then
  files+=("$name.zip")
  (cd "$work" && "$(cygpath "$SYSTEMROOT")/System32/tar.exe" -a -cf "$name.zip" "$name")
else
  files+=("$name.tar.gz" "$name.deb")
  tar -C "$work" --owner=0 --group=0 -czf "$work/$name.tar.gz" "$name"
  deb="$work/deb"
  id=live.roomkit.oskv
  extension=oskv-pointer@roomkit.live
  install -Dm755 "$folder/$exe" "$deb/usr/bin/oskv"
  install -Dm644 "desktop/linux/$id.desktop" "$deb/usr/share/applications/$id.desktop"
  install -Dm644 desktop/assets/oskv.png "$deb/usr/share/icons/hicolor/256x256/apps/$id.png"
  install -Dm644 -t "$deb/usr/share/doc/oskv" "$folder"/{OFL.txt,ProviderMarks.txt,ThirdParty.html}
  install -Dm644 LICENSE "$deb/usr/share/doc/oskv/copyright"
  # GNOME lists it, and loads it only once the user turns it on.
  install -Dm644 -t "$deb/usr/share/gnome-shell/extensions/$extension" "desktop/gnome/$extension"/*
  echo /usr/bin/oskv > "$deb/usr/share/gnome-shell/extensions/$extension/oskv-path"
  mkdir -p "$work/shlibs/debian" "$deb/DEBIAN"
  printf 'Source: oskv\n\nPackage: oskv\nArchitecture: amd64\n' > "$work/shlibs/debian/control"
  linked=$(cd "$work/shlibs" && dpkg-shlibdeps -O "$deb/usr/bin/oskv" | sed -n 's/^shlibs:Depends=//p')
  [[ -n $linked ]] || { echo 'No library dependencies found' >&2; exit 1; }
  cat > "$deb/DEBIAN/control" <<CONTROL
Package: oskv
Version: $version
Architecture: amd64
Maintainer: RoomKit <https://github.com/roomkit-live/roomkit-oskv/issues>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: $linked, libegl1, libwayland-client0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0
Recommends: pipewire, xdg-desktop-portal, xwayland, gnome-keyring | org.freedesktop.secrets
Section: utils
Priority: optional
Homepage: https://www.roomkit.live/oskv/
Description: Control your desktop by text or voice
 OSKV reads the screen and uses the mouse and keyboard to do what you ask, with
 the model provider that you choose. You review each gesture by default.
CONTROL
  dpkg-deb --root-owner-group --build "$deb" "$work/$name.deb" > /dev/null
fi
for file in "${files[@]}"; do
  (cd "$work" && sha256sum "$file" | sed 's/ \*/  /' > "$file.sha256")
  mv "$work/$file" "$work/$file.sha256" dist/
  echo "dist/$file"
done
