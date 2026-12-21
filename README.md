# RoomKit OSKV

[![CI](https://github.com/roomkit-live/roomkit-oskv/actions/workflows/ci.yml/badge.svg)](https://github.com/roomkit-live/roomkit-oskv/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![MSRV: 1.98](https://img.shields.io/badge/MSRV-1.98-orange.svg)](desktop/Cargo.toml)

OSKV is a desktop assistant for Apple silicon Macs. Type or speak a request, watch the pointer and review proposed actions next to their targets. You can interrupt a task or correct it while it runs. The interface supports English and French.

Choose OpenAI or **Uzu with Qwen4** under **Settings → Providers and keys → Planning model**. The Uzu option is available in this source branch. The 0.1.0 download uses OpenAI.

**Before using live control**, move private information off your main display. The planner sees screen images, requests, recent context and custom instructions. OpenAI receives this data in cloud mode. Uzu processes it on this Mac. Voice recognition runs locally. Transcripts can reach the selected planner before you finish speaking. The assistant can use your real mouse and keyboard. Review is enabled by default.

## Install OSKV

Download the signed and notarized `macos-arm64.zip` from the [latest release](https://github.com/roomkit-live/roomkit-oskv/releases/latest). Unzip it and move **OSKV.app** to Applications. Requires macOS 14 or later on Apple silicon.

In OSKV, choose **Settings → About → View releases** to check for updates. For notifications, select **Watch → Custom → Releases** on the [GitHub repository](https://github.com/roomkit-live/roomkit-oskv).

## Try the demo from source

Use macOS 14 or later, Xcode Command Line Tools and [Rust via rustup](https://rustup.rs/). Cargo fetches the pinned public dependencies on the first build.

```sh
git clone https://github.com/roomkit-live/roomkit-oskv.git
cd roomkit-oskv
./oskv demo
```

Type a sample request and press Return. Try **Tab** to approve and **Esc** to cancel. The demo simulates approval without a key, model request, microphone or desktop input.

## Set up desktop control

Open the installed app. If you are building from source, create and open a local app instead.

```sh
./scripts/bundle.sh --local
open dist/local/OSKV.app
```

The first build also installs cargo-about locally to generate notices. Use the same app bundle for Settings and later runs so macOS can associate permissions with it.

Click the RoomKit logo to open Settings. In **Providers and keys → Planning model**, choose a provider and save.

- **Uzu · Qwen4** runs locally on Apple silicon with macOS 27 or later. Choose **Install or check · 32 GB** to prepare the model. RoomKit reuses installed Mirai weights. No API key is required.
- **OpenAI** is the default. Add a key in **Providers and keys**. OSKV uses the login Keychain first and falls back to `OPENAI_API_KEY`. The default model is `gpt-6.1-terra`. Use **Load account models** or enter an ID. The model must support the Responses API with images, strict tools and low reasoning effort. API charges may apply.

Grant OSKV Screen Recording and Accessibility access in macOS System Settings. Reopen OSKV if prompted. Focus a disposable document and try a short typed command. Both providers use the same gesture checks and approval rules. See [model setup](docs/models.md) for temporary overrides and troubleshooting.

## Add voice when you need it

Typing works without a microphone, Python or speech model. To enable voice, install [uv](https://docs.astral.sh/uv/getting-started/installation/) and choose **Install voice** in **Providers and keys**. Allow about 2.1 GB for the weights plus space for Python, packages and caches. Setup runs only when requested. You can also use the terminal.

```sh
./oskv setup-voice
./oskv check-voice
```

Both commands test the local recognizer without opening the microphone. The second uses existing files. Press **Ctrl + Space** to start voice input and grant microphone access when prompted. Wait for **Listening** before speaking. Press the shortcut again to hang up. Change it under **Personalization**.

## Keep control

- **Review every gesture** is on for new profiles. Press and release **Tab** to approve a single action, or press **Esc** to cancel. The prompt also accepts clicks and expires after 30 seconds. Voice cannot approve a gesture.
- If you disable full review, ordinary clicks can happen while you speak. Recognized send, delete and discard actions still require approval. Detection can miss consequences. Watch the target and content before approving.
- Say “stop” to interrupt the current task and keep listening. Use the on-screen stop or hang-up control if speech recognition is delayed. Stopping cannot undo input already sent.
- Voice context covers up to eight recent successful exchanges. Muting or hanging up clears it. Local preferences and any saved API key persist.

## Develop and troubleshoot

```sh
make all
./oskv debug settings
./oskv debug
```

The debug launcher uses the local app and writes timing logs under `~/Library/Logs/OSKV/`. The legacy `./oskv terra` command is an alias for `./oskv debug`. The plain `./oskv` command runs the Cargo executable, which can have a different macOS permission identity.

Read the [architecture](docs/architecture.md), [validation guide](docs/validation.md), [contributing guide](CONTRIBUTING.md) and [security policy](SECURITY.md). See the [changelog](CHANGELOG.md) and the [release checklist](RELEASING.md).

## License

OSKV is available under the [MIT License](LICENSE). Inter and Space Grotesk use the [SIL Open Font License](desktop/assets/OFL.txt). The optional [Cohere Transcribe weights](https://huggingface.co/mlx-community/cohere-transcribe-2.0-6bit) are downloaded separately under their own license. The app bundle includes third-party notices.
