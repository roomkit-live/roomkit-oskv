#!/bin/bash
# The maintainer signs on macOS. A push of the annotated tag publishes the draft.
set -euo pipefail
cd "$(dirname "$0")/.."
die() { echo "$*" >&2; exit 1; }
[[ $# == 2 ]] || die "Usage: $0 prepare|tag|publish vX.Y.Z"
mode=$1
tag=$2
[[ $tag =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || die "Expected vX.Y.Z"
version=${tag#v}
[[ $(sed -n 's/^version = "\(.*\)"/\1/p' desktop/Cargo.toml) == "$version" ]] || die "Cargo version mismatch"
repo=roomkit-live/roomkit-oskv
sha=$(git rev-parse HEAD)
zip="OSKV-$version-macos-arm64.zip"
# CI builds the others from the same commit, with scripts/package.sh.
files=("$zip" "OSKV-$version-linux-x86_64.deb" "OSKV-$version-linux-x86_64.tar.gz" "OSKV-$version-windows-x86_64.zip")
build="$PWD/.build/releases/$sha"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

awk -v v="$version" '/^## / {show = ($2 == v); next} show {print}' CHANGELOG.md > "$work/notes"
grep -q '[^[:space:]]' "$work/notes" || die "Missing changelog entry for $version"

case "$mode" in
  prepare|tag)
    [[ -z $(git status --porcelain) ]] || die "Use a clean checkout"
    [[ $(gh repo view --json nameWithOwner --jq .nameWithOwner) == "$repo" ]] || die "Unexpected repository"
    [[ $(git ls-remote origin refs/heads/main | cut -f1) == "$sha" ]] || die "Push this commit to main first"
    remote_tag=$(git ls-remote origin "refs/tags/$tag")
    [[ -z $(git tag -l "$tag") && -z $remote_tag ]] || die "Tag already exists"
    ;;
  publish)
    [[ ${GITHUB_REPOSITORY:-} == "$repo" && ${GITHUB_REF:-} == "refs/tags/$tag" ]] || die "Expected a release tag"
    git merge-base --is-ancestor "$sha" origin/main || die "Commit not on main"
    [[ $(git rev-parse "$tag^{commit}") == "$sha" ]] || die "Tag target mismatch"
    ;;
  *) die "Use prepare, tag or publish" ;;
esac

if [[ $mode == prepare ]]; then
  : "${OSKV_SIGN_IDENTITY:?Set a Developer ID Application identity}"
  : "${APPLE_NOTARY_PROFILE:?Set a notarytool Keychain profile name}"
  mkdir -p "$build"
  if [[ -z ${OSKV_SUBMISSION_ID:-} ]]; then
    git archive "$sha" | tar -x -C "$build"
    # The archive has no Git metadata, so name the tagged revision here.
    OSKV_BUILD="${sha:0:12}" PATH="$PWD/.build/tools/bin:$PATH" "$build/scripts/bundle.sh"
  fi
  "$build/scripts/notarize.sh" "$APPLE_NOTARY_PROFILE" "${OSKV_SUBMISSION_ID:-}"
  echo "Review $build/dist/$zip before running $0 tag $tag"
  exit 0
fi

ci=$(gh run list -R "$repo" --workflow ci.yml --branch main --event push --commit "$sha" \
  --status success --limit 1 --json databaseId --jq '.[0].databaseId // empty')
[[ -n $ci ]] || die "Wait for main CI to pass on $sha"
latest=$(gh release list -R "$repo" --exclude-drafts --exclude-pre-releases --limit 1 --json tagName --jq '.[0].tagName // empty')
if [[ -n $latest ]]; then
  jq -en --arg old "${latest#v}" --arg new "$version" \
    'def semver: split(".") | map(tonumber); ($old | semver) < ($new | semver)' >/dev/null || die "Version must increase"
fi

if [[ $mode == tag ]]; then
  cp "$build/dist/$zip" "$build/dist/$zip.sha256" "$work/"
  gh run download "$ci" -R "$repo" --dir "$work" --name packages-linux
  gh run download "$ci" -R "$repo" --dir "$work" --name packages-windows
else
  # Only download the expected assets from the draft for this commit.
  gh release view "$tag" -R "$repo" --json isDraft,isPrerelease,targetCommitish,assets |
    jq -e --arg sha "$sha" '
      .isDraft and (.isPrerelease | not) and .targetCommitish == $sha and
      ([.assets[].name] | sort) == ([$ARGS.positional[] | ., . + ".sha256"] | sort)' \
      --args "${files[@]}" >/dev/null || die "Unexpected draft or assets"
  gh release download "$tag" -R "$repo" --dir "$work"
fi

uploads=()
for file in "${files[@]}"; do
  uploads+=("$work/$file" "$work/$file.sha256")
  (cd "$work" && shasum -a 256 "$file" | tee -a digests | diff -u "$file.sha256" -) || die "Checksum mismatch"
done
sed 's/^/SHA256: /' "$work/digests" > "$work/message"
if [[ $mode == publish ]]; then
  git for-each-ref --format='%(contents)' "refs/tags/$tag" | grep '^SHA256: ' | diff -u "$work/message" - ||
    die "Tag checksum mismatch"
fi
ditto -xk "$work/$zip" "$work/check"
app="$work/check/OSKV.app"
[[ $(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist") == "$version" ]] || die "App version mismatch"
codesign --verify --deep --strict -R='identifier "live.roomkit.oskv" and anchor apple generic and certificate leaf[subject.OU] = "4Q3K8AL9QC"' "$app"
xcrun stapler validate "$app"
spctl --assess --type execute "$app"

if [[ $mode == tag ]]; then
  gh release create "$tag" -R "$repo" --draft --target "$sha" --title "OSKV $version" \
    --notes-file "$work/notes" "${uploads[@]}"
  git tag -a "$tag" "$sha" -m "OSKV $version" -m "$(cat "$work/message")"
  git push origin "refs/tags/$tag"
else
  echo >> "$work/notes"
  gh api --method POST "repos/$repo/releases/generate-notes" -f tag_name="$tag" \
    -f target_commitish="$sha" --jq '.body' >> "$work/notes"
  printf '\n[Changelog](https://github.com/%s/blob/%s/CHANGELOG.md)\n' "$repo" "$tag" >> "$work/notes"
  gh release edit "$tag" -R "$repo" --verify-tag --draft=false --latest --title "OSKV $version" --notes-file "$work/notes"
fi
