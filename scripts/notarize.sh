#!/bin/sh
# Explicit release step. Pass a notarytool Keychain profile, never a password.
set -eu
cd "$(dirname "$0")/.."
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ] || [ -z "$1" ]; then
  echo "Usage: $0 KEYCHAIN_PROFILE [SUBMISSION_ID]" >&2
  exit 2
fi
profile=$1
id=${2-}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' desktop/Cargo.toml)
zip="OSKV-$version-macos-arm64.zip"
mkdir -p .build
work=$(mktemp -d "$PWD/.build/notary.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
# Freeze the exact input in case a local build finishes during Apple's review.
cp "dist/local/$zip" "$work/input.zip"
app="$work/OSKV.app"
ditto -xk "$work/input.zip" "$work"
codesign --verify --deep --strict -R='identifier "live.roomkit.oskv" and anchor apple generic' "$app"
if ! codesign -dvv "$app" 2>&1 | grep -q '^Authority=Developer ID Application:'; then
  echo 'Rebuild with OSKV_SIGN_IDENTITY set to a Developer ID Application identity.' >&2
  exit 1
fi
if [ -z "$id" ]; then
  xcrun notarytool submit "$work/input.zip" --keychain-profile "$profile" --output-format json > "$work/submit.json"
  id=$(plutil -extract id raw -o - "$work/submit.json")
fi
echo "Apple submission $id"
xcrun notarytool wait "$id" --keychain-profile "$profile" --timeout 15m --output-format json > "$work/wait.json"
if [ "$(plutil -extract status raw -o - "$work/wait.json")" != Accepted ]; then
  echo 'Review the submission with xcrun notarytool log.' >&2
  exit 1
fi
xcrun notarytool log "$id" --keychain-profile "$profile" "$work/log.json"
if [ "$(plutil -extract sha256 raw -o - "$work/log.json")" != "$(shasum -a 256 "$work/input.zip" | cut -d' ' -f1)" ]; then
  echo 'The Apple submission does not match this build.' >&2
  exit 1
fi
xcrun stapler staple "$app"
ditto -c -k --keepParent --norsrc --noextattr "$app" "$work/$zip"
ditto -xk "$work/$zip" "$work/check"
fresh="$work/check/OSKV.app"
xcrun stapler validate "$fresh"
codesign --verify --deep --strict "$fresh"
spctl --assess --type execute "$fresh"
syspolicy_check distribution "$fresh"
(cd "$work" && shasum -a 256 "$zip" > "$zip.sha256")
mv "$work/$zip" "$work/$zip.sha256" dist/
echo "dist/$zip"
