# Release checklist

Publishing is a manual maintainer operation. The CI workflow checks an ad hoc local bundle and never uploads a release.

1. Review changes, public RoomKit revision pins, Python hashes and the model revision. Update the version in `desktop/Cargo.toml`, refresh the lockfile and move the relevant changes out of Unreleased in [the changelog](CHANGELOG.md).
2. Verify a clean checkout of the intended commit. Run `make all`, `make deny` and the [supervised checks](docs/validation.md). Verify both languages and a clean first launch with no voice runtime.
3. Choose a new positive build number and a Developer ID Application identity listed by `security find-identity -vp codesigning`. Keep signing credentials and the notarytool profile outside Git.

```sh
export OSKV_BUILD_NUMBER='<build number>'
export OSKV_SIGN_IDENTITY='<Developer ID Application identity>'
./scripts/bundle.sh
```

4. Inspect the ZIP and SHA-256 file under `dist/local/`. Check the version, signature, entitlements, permission messages and bundled notices. Confirm the archive excludes keys, user data, recordings and weights.
5. When ready to submit to Apple, use a configured notarytool Keychain profile. To resume a pending submission, pass its ID as a second argument with the same local ZIP.

```sh
./scripts/notarize.sh '<keychain profile>'
```

6. Check the stapled archive and checksum under `dist/`. Test the exact artifact on another Mac. Create a version tag on the reviewed commit and attach the stapled ZIP and matching checksum to a GitHub release. Include prerequisites, model access requirements, data flow and known issues.
