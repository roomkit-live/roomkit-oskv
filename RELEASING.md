# Releasing OSKV

A release offers a Mac app, a package and an archive for Linux and a ZIP for Windows. Signing and notarization happen on the maintainer's Apple silicon Mac. CI builds the Linux and Windows downloads from the same commit with `scripts/package.sh`. They are not signed. A push of an annotated `vX.Y.Z` tag triggers [Release](.github/workflows/release.yml). The workflow verifies the prepared draft and publishes it with the version's changelog entry and GitHub-generated notes. No Apple credentials go to GitHub.

## Prepare the commit

1. Review RoomKit pins, Python hashes and the model revision. Update `desktop/Cargo.toml`, refresh `Cargo.lock` and increment the build number in `scripts/bundle.sh`.
2. Keep `## Unreleased` and move the changes into a `## X.Y.Z - YYYY-MM-DD` section in [CHANGELOG.md](CHANGELOG.md). Include installation, model requirements, data flow and known limitations. Use absolute links for GitHub Releases.
3. Run `make all`, `make deny` and the [supervised checks](docs/validation.md). Check both languages and a clean first launch without voice support. Push the reviewed commit to `main`.

## Sign and submit to Apple

Use a clean checkout at the tip of `origin/main`, Xcode, Rust, jq and the GitHub CLI authenticated for this repository. Select a Developer ID Application identity from `security find-identity -vp codesigning` and an existing notarytool Keychain profile. Keep credentials outside Git.

```sh
export OSKV_SIGN_IDENTITY='<Developer ID Application identity>'
export APPLE_NOTARY_PROFILE='<Keychain profile name>'
./scripts/release.sh prepare v0.3.0
```

This builds from the committed files under `.build/releases/<commit>/`, submits the signed ZIP to Apple and staples the ticket. To resume a pending submission with the same input, run `OSKV_SUBMISSION_ID='<id>' ./scripts/release.sh prepare v0.3.0`.

Inspect the printed ZIP and adjacent SHA-256 file. Check the version, signature, entitlements, permission messages and notices. Confirm the archive excludes keys, user data, recordings and weights. Test the exact archive on another Mac.

## Try the Linux and Windows downloads

Once CI passes for that commit, download what its `package` jobs built and follow [the checks of the downloads](docs/validation.md#linux-and-windows-downloads).

```sh
gh run list --workflow ci.yml --branch main --event push --commit "$(git rev-parse HEAD)"
gh run download '<run id>' --name packages-linux --name packages-windows
```

GitHub deletes them after 90 days. `release.sh tag` takes these same files.

## Publish

After CI passes and the downloads are checked, run the following with the same version.

```sh
./scripts/release.sh tag v0.3.0
```

This verifies the Mac ZIP, takes the other downloads from CI and uploads them all with their checksums to a draft, then creates and pushes a tag containing the SHA-256 of each file. The tag workflow checks the commit, CI, draft assets, checksums, app version, signing team, notarization and Gatekeeper before publishing. A bare tag without a matching draft will fail.

Check the [workflow](https://github.com/roomkit-live/roomkit-oskv/actions/workflows/release.yml) and [latest release](https://github.com/roomkit-live/roomkit-oskv/releases/latest). Download the assets and run `shasum -a 256 -c OSKV-0.3.0-*.sha256` in the download directory, adjusting the version as needed.

If a push fails after local tag creation, inspect the draft and `git show v0.3.0` before retrying `git push origin refs/tags/v0.3.0`. For a transient workflow failure, rerun the failed job on GitHub. Never move a published tag or replace a published binary. Use a new version for corrections.
