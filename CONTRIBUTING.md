# Contributing to RoomKit OSKV

Read the [code of conduct](CODE_OF_CONDUCT.md). Use an issue for a reproducible bug or a proposal. Send reports about exposed data, unexpected input or bypassed approval through [private reporting](SECURITY.md).

## Development

Use an Apple silicon Mac with macOS 14 or later, Xcode Command Line Tools and rustup. The repository pins Rust for formatting and CI. The minimum Rust version is declared in [desktop/Cargo.toml](desktop/Cargo.toml).

```sh
make all
make msrv
cargo install cargo-deny --version 0.20.2 --locked
make deny
make demo
```

The default checks cover both languages with simulated input. Follow the [validation guide](docs/validation.md) for optional local speech and supervised desktop tests. Keep credentials, real screenshots, logs, microphone recordings and model files out of patches.

## Where a change belongs

- OSKV owns the interaction, task lifecycle, review policy, app settings and onboarding. Keep planner policy consistent across models.
- Add reusable model transport or voice capabilities to [RoomKit Providers](https://github.com/roomkit-live/roomkit-providers). Add reusable desktop capabilities to [RoomKit Tools](https://github.com/roomkit-live/roomkit-tools).
- Pin reviewed upstream commits with full revision IDs and update `Cargo.lock`. Keep the Core and AI revision aligned with the providers. Test from a clean checkout.
- Use English for source, tests and documentation. Put French interface text, control vocabulary and translated test cases in `desktop/i18n/`. Translate only known application strings.

## Updating local speech

Review the model license, snapshot revision and weight digest together. Update `desktop/voice/requirements.in`, then regenerate the complete Python 3.12 wheel lock on an Apple silicon Mac.

```sh
MACOSX_DEPLOYMENT_TARGET=14.0 uv pip compile desktop/voice/requirements.in \
  --no-annotate --no-header --no-config --python-version 3.12 \
  --only-binary :all: --generate-hashes --python-platform aarch64-apple-darwin \
  -o desktop/voice/requirements.txt
```

Review changes to transitive packages. Update the managed runtime directory when changing the dependency set. Test setup in a clean user profile and run the offline check a second time.

## Pull requests

Use a scoped commit subject of up to 72 characters, such as `fix(voice): wait for the decoder before recording`. Keep the diff focused. Explain how you reproduced the problem, what you verified and any change to consent or data flow. Add regression coverage and update the user documentation as needed.
