# RoomKit OSKV

[![CI](https://github.com/roomkit-live/roomkit-oskv/actions/workflows/ci.yml/badge.svg)](https://github.com/roomkit-live/roomkit-oskv/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![MSRV: 1.95](https://img.shields.io/badge/MSRV-1.95-orange.svg)](desktop/Cargo.toml)

OSKV is a desktop assistant for English and French. On Apple silicon Macs, type or speak a request, watch the pointer and approve actions next to their targets. On [Linux](#linux-conversation), ask questions by keyboard or voice, read replies in a floating bubble and approve a click on a named control in a selected window.

**[Download OSKV 0.2.0 for Mac](https://github.com/roomkit-live/roomkit-oskv/releases/download/v0.2.0/OSKV-0.2.0-macos-arm64.zip)** · [Release notes and checksum](https://github.com/roomkit-live/roomkit-oskv/releases/tag/v0.2.0) · [Watch the demo](https://www.youtube.com/watch?v=Q_CG8JzaxTs) · [Website](https://www.roomkit.live/oskv/)

## Linux conversation

Build from source with [Rust via rustup](https://rustup.rs/), a C++ compiler, CMake, pkg-config and the ALSA and D-Bus development libraries. On Ubuntu, install `build-essential cmake pkg-config libasound2-dev libdbus-1-dev`. Use a desktop session with a Secret Service keyring for saved credentials.

1. Run `./oskv` from the checkout. Choose **Sign in with ChatGPT** or add an OpenAI API key. Select **Conversation model** if your account needs a different model. Click **Done**.
2. Type a question and press **Enter**. The white bubble shows the reply as it arrives and keeps the latest four lines visible. Press **Esc** in the bar to cancel or dismiss it.
3. For voice input, click the waveform. If prompted, download the [local speech model](docs/models.md#speech-on-linux), return to the bar and click again. Wait for **Listening** and speak. Pause to send each question. Use the red phone button or **Esc** to stop listening. **Ctrl + Space** also toggles listening where X11 shortcuts are available.

OpenAI receives your questions, final transcripts, custom instructions and recent voice context. Audio stays local. Ordinary questions have no desktop access. Linux supports one approved accessibility click per request. Keyboard input, coordinate-based gestures and spoken playback are unavailable.

### Ask about a window

Install Cua Driver (tested with 0.82.0) on your `PATH` or in `~/.local/bin`. The driver and an accessible application are required only for this feature.

1. Click the monitor icon in the bar. The list of window titles stays on this computer.
2. Choose a window. Its accessible text can include information outside the visible area. To include a window image as well, check **Also send a screenshot of this window** before selecting it.
3. Type a question or start listening and ask it aloud. For example, “What does this error mean?” The cyan monitor marks a pending attachment. Click it to remove the window before asking.
4. OSKV reads the window when you submit the question. OpenAI receives its accessible text and any requested image. Select it again for a new observation. The answer to a spoken question may remain in the current conversation history.

On GNOME Wayland, some windows expose text through AT-SPI but cannot be captured by Cua. If a capture fails, ask again with the screenshot option off. OSKV never substitutes a full desktop capture.

### Approve a click on Linux

1. Click the monitor icon. Check **Let OSKV propose one click for my approval** and select a window. The amber pointer marks this request. A screenshot is optional.
2. Type or say a specific request such as “Click Show meetings.” OSKV can propose a click on a single named control that the application exposes through accessibility.
3. Check the control, window and any sensitive consequence. Click **Tab** in the prompt or press **Tab** with OSKV focused. Use **Esc** or the close button to refuse. Approval expires after 30 seconds.

OSKV rechecks the window after approval. Ambiguous labels, incomplete text and unexpected changes stop the click. After a click, OSKV checks for a change locally. Check the result yourself if it is uncertain. There is no automatic retry. Select the window again for another request.

### Floating replies

With a local X11 or XWayland display, the bar opens at the top center and stays above ordinary windows. The halo follows your mouse. Replies stay where they opened and let clicks pass through. If a reply would cover the input, it appears in the middle of the screen and the bar stays in place.

XWayland can lose track of the mouse over native Wayland windows. On GNOME Shell 50, the optional [OSKV Pointer extension](desktop/gnome/README.md) supplies coordinates over those windows. While the position is unavailable, the halo disappears and new replies open in the middle of the screen. Tracking resumes when the mouse returns to an X11 window. On native Wayland or without a compositor, the bubble appears below the bar. Wayland controls window placement and stacking. OSKV reads the GNOME animation preference at startup when available.

Use `./oskv demo` for an offline simulation without a microphone or account.

## Install or update on macOS

Requires **macOS 14 or later on Apple silicon**. Quit any running copy of OSKV, unzip the download and move **OSKV.app** to Applications. Replace the previous app if prompted. Open OSKV from Applications. The app is signed with Developer ID and notarized by Apple.

**New in 0.2.0** — Sign in with ChatGPT, install voice input from Settings and open context menus with a right-click or long press. Settings now lets the browser come to the front during sign-in. Drag the top of the window to move it.

For future updates, choose **Settings → About → View releases**. To receive notifications, select **Watch → Custom → Releases** on the [GitHub repository](https://github.com/roomkit-live/roomkit-oskv).

## Your first request on macOS

**Before using live control**, move private information off the main display. OSKV can use your real mouse and keyboard. OpenAI receives screen images, requests, recent context and custom instructions. Speech recognition runs on your Mac. Transcripts, including partial phrases when early planning is enabled, can go to OpenAI.

1. **Connect OpenAI.** Open **Providers and keys** on first launch or from the RoomKit logo. Choose **Sign in with ChatGPT**, leave that page open and allow plan access in your browser. You can also save an OpenAI API key or set `OPENAI_API_KEY`. A ChatGPT connection takes priority until you sign out. API key usage may incur separate charges.
2. **Choose a model.** Open **Planning model → Load account models**. Select a compatible model and save. Access to the default `gpt-6.1-terra` depends on your account. The model needs Responses support with images, strict function tools and low reasoning effort. See [model setup](docs/models.md) if a listed model rejects requests.
3. **Allow desktop control.** Under **Settings → General**, grant Screen Recording and Accessibility in macOS System Settings. Reopen OSKV if macOS requests it.
4. **Try typing first.** Open a blank TextEdit document, then type “Write a two-line welcome note in this document” in the OSKV bar. Review the proposed target. Press and release **Tab** to approve a gesture or press **Esc** to cancel.

## Add voice input on macOS

Voice is optional. The Cohere Transcribe 2.0 model needs about 2.1 GB plus space for the runtime and caches. OSKV handles the installation, including Python and uv if needed.

1. Choose **Download model** during setup or in **Settings → Voice input**. If OSKV finds the model, choose **Set up voice** or **Test voice**.
2. OSKV downloads missing files, verifies the model and tests it without opening the microphone. Choose **Done** to type while setup runs. Return to **Voice input** to see progress, cancel or retry.
3. From the bar, press **Ctrl + Space** and grant microphone access when prompted. Wait for **Listening** before speaking. Press the shortcut again to hang up. Change it under **Personalization**.

See [voice setup](docs/models.md#speech-on-this-mac) for custom paths, offline checks and troubleshooting.

## Keep control

- **Review every gesture** is on for new profiles. Each approval covers one gesture. The prompt also accepts clicks and expires after 30 seconds. Voice cannot approve a gesture. If a dialog changes, OSKV checks the target again before acting.
- Ask OSKV to right-click a Dock icon to open its menu. An explicit long press holds the primary button for 650 ms. Both gestures wait for the final voice command. OSKV checks the new screen before choosing a menu item.
- If you disable full review, ordinary clicks can happen while you speak. Recognized send, delete and discard actions still require approval. Detection can miss consequences. Watch the target and content before approving.
- Say “stop” to interrupt the current task and keep listening. Use the on-screen stop or hang-up control if speech recognition is delayed. Stopping cannot undo input already sent.
- Voice context covers up to eight recent successful exchanges. Muting or hanging up clears it. Local preferences and the OpenAI connection persist.

## Measure response time

**Settings → General → Diagnostics → Local telemetry** is off by default. Turn it on before a session and turn it off to finish the file. **Open telemetry folder** shows the private JSONL files in `~/Library/Logs/OSKV/telemetry/`. The setting survives a restart. Each launch while enabled starts a new file. Delete old files in Finder when you are done.

Telemetry stays on this Mac. It records timings, gesture types and counts. It excludes audio, screenshots, coordinates, typed text, transcripts and keys. It runs independently of the debug launcher.

From a source checkout, run `python3 scripts/telemetry.py` for the latest session. Add `--timeline` for individual stages or pass a file path to select a session. See [how to read the timings](docs/telemetry.md).

## Build from source

Install [Rust via rustup](https://rustup.rs/) and, on macOS, Xcode Command Line Tools. Cargo fetches the pinned public dependencies on the first build, including the Cua source repository. Allow extra time and disk space for this initial download.

On macOS, RoomKit Tools runs [Cua Driver 0.82.0](https://github.com/trycua/cua/releases/tag/cua-driver-rs-v0.82.0) inside OSKV for mouse and keyboard input. There is no separate driver installation or service to start. The optional local speech runtime has its own setup.

```sh
git clone https://github.com/roomkit-live/roomkit-oskv.git
cd roomkit-oskv
./oskv demo
```

Type a sample request and press Return. Try **Tab** to approve and **Esc** to cancel. The demo simulates approval without a key, model request, microphone or desktop input.

To run live control on macOS, build and open the local app.

```sh
./scripts/bundle.sh --local
open dist/local/OSKV.app
```

The first build installs cargo-about locally to generate notices. Use the same bundle for Settings and later runs so macOS can associate permissions with it.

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
