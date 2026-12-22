# OSKV — Talk to your computer.

**See the next click before it happens.** OSKV is an open-source alternative to OpenAI Skydive. Speak or type in English or French. OSKV reads your screen and uses your mouse and keyboard.

> “Save this page as a PDF.”

<p>
  <a href="https://www.youtube.com/watch?v=Q_CG8JzaxTs"><img src="https://www.roomkit.live/oskv/request.png?v=62ae563931c0" width="337" alt="OSKV demo showing the Save as PDF request"></a>
  <a href="https://www.youtube.com/watch?v=Q_CG8JzaxTs"><img src="https://www.roomkit.live/oskv/approval.png?v=8ccae61179d2" width="215" alt="OSKV asks you to approve the gesture with Tab"></a>
</p>

*OSKV on macOS in demo mode. The demo simulates the approval and sends no input to other apps.*

By default, you review each gesture. Press **Tab** to approve it or **Esc** to cancel. Say **“stop”** to interrupt a voice task.

**[Watch the demo](https://www.youtube.com/watch?v=Q_CG8JzaxTs)** · **[Download OSKV 0.2.0 for Mac](https://github.com/roomkit-live/roomkit-oskv/releases/download/v0.2.0/OSKV-0.2.0-macos-arm64.zip)** · **[Linux setup](#linux-desktop-control)** · **[Windows preview](#windows-desktop-control)**

The [Mac download](#install-or-update-on-macos) is for Apple silicon ([release notes and checksum](https://github.com/roomkit-live/roomkit-oskv/releases/tag/v0.2.0)). Both Linux and the Windows preview are available from source on `main`. The Windows preview accepts voice and text commands on your primary monitor.

Speech recognition runs locally. For live control, your chosen model provider receives screen images, text and context. Source builds support OpenAI, Claude, Gemini, OpenRouter and compatible servers.

[Explore OSKV](https://www.roomkit.live/oskv/) · [Looking for a full AI assistant? Try RoomKit Assistant](https://www.roomkit.live/assistant/)

[![CI](https://github.com/roomkit-live/roomkit-oskv/actions/workflows/ci.yml/badge.svg)](https://github.com/roomkit-live/roomkit-oskv/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![MSRV: 1.95](https://img.shields.io/badge/MSRV-1.95-orange.svg)](desktop/Cargo.toml)

## Linux desktop control

Build from source with [Rust via rustup](https://rustup.rs/). On Ubuntu, install `build-essential cmake pkg-config libasound2-dev libdbus-1-dev libpipewire-0.3-dev libspa-0.2-dev libclang-dev`. Use a local desktop with a Secret Service keyring, XWayland for the bar, PipeWire and an XDG portal implementing RemoteDesktop and ScreenCast. Tested with GNOME 50 on Wayland. The optional pointer extension is independent of desktop control.

1. Run `./oskv settings`. In **Providers and keys**, select OpenAI, Anthropic, Google or OpenRouter. Use **Advanced** for [other compatible servers](docs/models.md#openai-compatible-providers). Choose a model with vision, streaming and tool support.
2. Under **General → Linux permissions**, click **Allow**. Select the screen with the bar in the system dialog. On GNOME, turn on **Allow Remote Interaction**, leave **Remember This Selection** checked to reuse access and click **Share**. Both rows should show **Allowed**. The desktop can ask again if the grant expires or cannot be restored.
3. Return to the bar. Type a request and press **Enter**, or click the waveform and speak after **Listening** appears. If prompted, download the [local speech model](docs/models.md#speech-on-linux). Subsequent launches use `./oskv`. **Review every gesture** and the on-screen approval work for both ways of asking.

**Privacy.** During a request, the selected provider receives screen images of the shared monitor, requests, recent context and custom instructions. Move sensitive information off that screen. Audio stays local. With early planning, partial transcripts can go to that provider. The portal session stays open between requests so GNOME may show a sharing indicator. Stop sharing from the system menu to revoke the session.

### Floating replies

With a local X11 or XWayland display, the bar opens at the top center and stays above ordinary windows. The halo follows your mouse. Replies stay where they opened and let clicks pass through. If a reply would cover the input, it appears in the middle of the screen and the bar stays in place.

XWayland can lose track of the mouse over native Wayland windows. On GNOME Shell 50, the optional [OSKV Pointer extension](desktop/gnome/README.md) supplies coordinates over those windows. While the position is unavailable, the halo disappears and new replies open in the middle of the screen. Tracking resumes when the mouse returns to an X11 window. On native Wayland or without a compositor, the bubble appears below the bar. Wayland controls window placement and stacking. OSKV reads the GNOME animation preference at startup when available.

Use `./oskv demo` for an offline simulation without a microphone or account.

## Windows desktop control

Windows support is a preview built from source. Typed and spoken requests were tried on one Windows 11 PC over Remote Desktop. Windows 10, several monitors and most of the [validation checklist](docs/validation.md#windows-desktop-control) have not been tested yet. It requires Windows 10 version 2004 or later.

Install [Rust via rustup](https://rustup.rs/), [Git for Windows](https://gitforwindows.org/) and the Visual Studio Build Tools with **Desktop development with C++**, which provide MSVC and CMake for local speech. The TLS library needs [NASM](https://www.nasm.us/), or set `AWS_LC_SYS_PREBUILT_NASM=1` to use its prebuilt assembly. In Git Bash, `./oskv` works as on Linux. In PowerShell or cmd, `.\oskv.cmd` takes the same commands, for example `.\oskv.cmd settings`, and uses the prebuilt assembly unless you set the variable yourself.

1. Run `./oskv settings`. In **Providers and keys**, select OpenAI, Anthropic, Google or OpenRouter. Use **Advanced** for [other compatible servers](docs/models.md#openai-compatible-providers). Choose a model with vision, streaming and tool support. Keys are saved in Windows Credential Manager.
2. Windows grants no separate permission to read the screen or send input, so **General → Windows permissions** shows both rows as **Allowed**. Windows blocks input to windows that run as administrator, so OSKV refuses those windows with an explanation. It cannot reach UAC prompts or the lock screen.
3. Return to the bar. Type a request and press **Enter**, or click the waveform and speak after **Listening** appears. If prompted, download the [local speech model](docs/models.md#speech-on-windows). **Review every gesture** and the on-screen approval work for both ways of asking.

**Privacy.** During a request, the selected provider receives screen images of the primary monitor, requests, recent context and custom instructions. Move sensitive information off that screen. Audio stays local. With early planning, partial transcripts can go to that provider. While a request reads the screen, OSKV's own windows are left out of every screen capture, including your recordings and meetings. They reappear in captures when the request ends.

OSKV controls the primary monitor only. The bar, halo and replies stay above ordinary windows, and the halo and replies let clicks pass through. Over Remote Desktop, the pointer you see may not follow the gesture. In debug mode, minimize the terminal: OSKV acts on the window in front, and a scrolling log there cancels every gesture. A shortcut that uses `[` or `]` is refused when the keyboard layout needs Shift or AltGr for that character.

## Install or update on macOS

Requires **macOS 14 or later on Apple silicon**. Quit any running copy of OSKV, unzip the download and move **OSKV.app** to Applications. Replace the previous app if prompted. Open OSKV from Applications. The app is signed with Developer ID and notarized by Apple.

**New in 0.2.0** — Sign in with ChatGPT, install voice input from Settings and open context menus with a right-click or long press. Settings now lets the browser come to the front during sign-in. Drag the top of the window to move it.

For future updates, choose **Settings → About → View releases**. To receive notifications, select **Watch → Custom → Releases** on the [GitHub repository](https://github.com/roomkit-live/roomkit-oskv).

## Your first request on macOS

**Before using live control**, move private information off the main display. OSKV can use your real mouse and keyboard. The selected provider receives screen images, requests, recent context and custom instructions. Speech recognition runs on your Mac. Transcripts, including partial phrases when early planning is enabled, can go to that provider.

1. **Connect a provider.** In **Providers and keys**, choose **OpenAI** to sign in with ChatGPT or use an OpenAI API key. Source builds also offer **Anthropic** (Claude), **Google** (Gemini) and **OpenRouter**. For other OpenAI-compatible servers, choose **Advanced → Add provider**. Only use endpoints you trust. API usage may incur charges.
2. **Choose a model.** Select a vision model supporting streaming and tool calls. For OpenAI, open **Planning model → Load account models**. A ChatGPT registration takes priority over your OpenAI API key. For other providers, choose **Load models**, filter by name or ID, then choose **Save and use**. Keep **Reasoning effort** on **Low** for quick responses. See [model setup](docs/models.md).
3. **Allow desktop control.** Under **Settings → General**, grant Screen Recording and Accessibility in macOS System Settings. Reopen OSKV if macOS requests it.
4. **Try typing first.** Open a blank TextEdit document, then type “Write a two-line welcome note in this document” in the OSKV bar. Review the proposed target. Press and release **Tab** to approve a gesture or press **Esc** to cancel.

## Add voice input on macOS

Voice is optional. The Cohere Transcribe 2.0 model needs about 2.1 GB plus space for the runtime and caches. OSKV handles the installation, including Python and uv if needed.

1. Choose **Download model** in **Settings → Voice input**. In source builds, the **Cohere** row in **Providers and keys** also opens voice setup. If OSKV finds the model, choose **Set up voice** or **Test voice**.
2. OSKV downloads missing files, verifies the model and tests it without opening the microphone. Choose **Done** to type while setup runs. Return to **Voice input** to see progress, cancel or retry.
3. From the bar, press **Ctrl + Space** and grant microphone access when prompted. Wait for **Listening** before speaking. Press the shortcut again to hang up. Change it under **Personalization**.

See [voice setup](docs/models.md#speech-on-this-mac) for custom paths, offline checks and troubleshooting.

## Call your computer from WhatsApp

Source builds can answer a WhatsApp video call from your phone. This is experimental and off by default. Turn it on in **Settings → Experimental**. You see the screen, speak your requests and approve gestures with buttons in the chat. OSKV needs its own WhatsApp account, linked with a code in **Settings → WhatsApp**. The connection is unofficial and WhatsApp can ban that account. See [WhatsApp calls](docs/whatsapp.md) before you allow a phone.

## Keep control

- **Review every gesture** is on for new profiles. Each approval covers one gesture. The prompt also accepts clicks and expires after 30 seconds. Voice cannot approve a gesture. If a dialog changes, OSKV checks the target again before acting.
- Ask OSKV to right-click a Dock icon to open its menu. An explicit long press holds the primary button for 650 ms. Both gestures wait for the final voice command. OSKV checks the new screen before choosing a menu item.
- If you disable full review, ordinary clicks can happen while you speak. Recognized send, delete and discard actions still require approval. Detection can miss consequences. Watch the target and content before approving.
- Say “stop” or “wait” to interrupt the current task and keep listening. Use the on-screen stop or hang-up control if speech recognition is delayed. Stopping cannot undo input already sent.
- Voice context covers up to eight recent successful exchanges, including the full replies shown. Details visible only on a previous screen may need to be checked again. Muting or hanging up clears this context. Local preferences and saved connections persist.

## Let an agent use OSKV

This is experimental, built from source and off by default. `oskv mcp` is an [MCP](https://modelcontextprotocol.io/) server on stdio with one tool, `control_desktop`. An agent sends a command in plain words, such as “Open TextEdit and write a two-line welcome note”. OSKV carries it out like a command typed in the bar. It returns its reply and a journal of the gestures it sent, also when it stops before the end. The journal names the application in front and the control under each click, when the system gives their names. It gives the length of a typed text, not the text. If you allow it, a second tool, `screen_capture`, shows the agent the window in front.

Set up a provider and desktop access in OSKV first. On macOS, build the local app with `./scripts/bundle.sh --local`. On Linux and Windows, run `cargo build --release --locked` so the first start is quick.

Turn on **Settings → Experimental → Control from an agent (MCP)**, then quit OSKV. Until you do, the agent sees the tools but OSKV refuses to use them. Add the server to your agent, for example Claude Code:

```sh
claude mcp add oskv -- "$PWD/oskv" mcp
```

Other clients take the same command, with the full path of the `oskv` launcher and `mcp` as its argument.

To let the agent check a result on the screen, add `--screenshots` after `mcp`. It can then take a picture of the window in front at any time, and that picture goes to the agent and its model provider with everything the window shows. On Linux with Wayland, the picture covers the whole main display. Without this option the agent never receives an image.

- The bar opens at the first command, not when the agent starts. It shows **Controlled by MCP** while a command runs. It closes when the agent disconnects, even during a call.
- **Review every gesture** and the approval of sensitive actions apply as usual. Only you can approve, on screen. The stop button ends the command and tells the agent.
- Quit OSKV before an agent uses it. Only one copy can run, and the agent gets an error if yours is open.
- OSKV runs one command at a time and refuses another while it works, listens or shows its settings. Each command stands alone, without memory of the previous ones.
- A command can take minutes. If your client has a short tool timeout, raise it. A cancelled command stops.
- On macOS, OSKV uses the permissions of the application that runs the agent, such as your terminal. Allow Screen Recording and Accessibility for it.

## Check model usage and cost

Open **Settings → Usage and cost** to see token counts and an estimate in USD since launch. The page works with timing logs turned off. It separates uncached input, cached input and output. The voice preview subtotal shows how much of the total came from early requests, including those that never produced a gesture.

OSKV applies the standard API price in RoomKit's bundled model catalog to each request. For a ChatGPT connection, the number shows what the same usage would cost at API rates. [ChatGPT and API billing are separate](https://help.openai.com/en/articles/9039756-managing-billing-for-chatgpt-and-the-api-platform). Check [current OpenAI prices](https://developers.openai.com/api/docs/pricing/) and your account for actual charges. Unpriced or interrupted requests may still cost money. OSKV shows how many requests it could price.

**Enable history** starts saving daily totals locally from that point. Choose **Today** or **Last 30 days** to review them after restarting OSKV. The private `usage.json` file sits beside `preferences.json`. It contains daily aggregates by model and access type, including preview subtotals. **Turn off and erase** removes that history after confirmation. The current launch stays in memory until quit. Timing logs have a separate switch and retention policy.

## Measure response time

**Settings → General → Diagnostics → Local telemetry** is off by default. Turn it on before a session and turn it off to finish the file. **Open telemetry folder** shows the private JSONL files. They are in `~/Library/Logs/OSKV/telemetry/` on macOS, `~/.local/state/oskv/telemetry/` on Linux and `%LOCALAPPDATA%\RoomKit\OSKV\data\telemetry` on Windows. The setting survives a restart. Each launch while enabled starts a new file. Delete old files when you are done.

Telemetry stays on this computer. It records timings, gesture types, model IDs, access types, token counts, estimated costs, reasoning effort, the build, the platform and whether gesture review was on. It excludes audio, screenshots, coordinates, typed text, transcripts and keys. It runs independently of the debug launcher.

From a source checkout, run `python3 scripts/telemetry.py` for the latest session. Add `--timeline` for individual stages or pass a file path to select a session. See [how to read the timings](docs/telemetry.md).

## Build from source

Install [Rust via rustup](https://rustup.rs/) and, on macOS, Xcode Command Line Tools. For Windows, see [the prerequisites](#windows-desktop-control). Cargo fetches the pinned public dependencies on the first build, including the Cua source repository. Allow extra time and disk space for this initial download.

On macOS, RoomKit Tools runs [Cua Driver 0.84.1](https://github.com/trycua/cua/releases/tag/cua-driver-rs-v0.84.1) inside OSKV for mouse and keyboard input. There is no separate driver installation or service to start. The optional local speech runtime has its own setup.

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

On Linux, `./oskv debug` runs the normal Cargo launcher and saves a private log in `$XDG_STATE_HOME/oskv/logs` (by default `~/.local/state/oskv/logs`). It prints the file path at startup and records the exit status when the command returns. Timing logs omit transcripts and replies by default. Running `./oskv` alone creates no debug log.

On Windows, `./oskv debug` in Git Bash or `.\oskv.cmd debug` in PowerShell does the same and saves the log in `%LOCALAPPDATA%\RoomKit\OSKV\logs`.

On macOS, the debug launcher uses the local app and writes timing logs under `~/Library/Logs/OSKV/`. The legacy `./oskv terra` command is an alias for `./oskv debug`. On macOS, `./oskv`, `./oskv settings` and `./oskv about` also use that bundle when present, without debug logging. Rebuild it with `./scripts/bundle.sh --local` after source changes. Without the local bundle these commands use Cargo, whose executable can have a different Keychain identity.

When something fails, the interface says what to do and OSKV writes the technical cause on its error output, even without the debug launcher. Each line starts with `OSKV failure`, for example `OSKV failure · portal · Start · cancelled in the system dialog`. On Linux, run `journalctl --user -g "OSKV failure"` for an app opened from the desktop, or read the terminal. On macOS, reproduce the problem with `./oskv debug`. These lines omit typed and spoken text, window names, keys, file paths and server messages.

Voice previews and the final command share one RoomKit client per call. A denied Keychain request stays denied for that call. Hang up and start a new call to try again.

Read the [architecture](docs/architecture.md), [validation guide](docs/validation.md), [contributing guide](CONTRIBUTING.md) and [security policy](SECURITY.md). See the [changelog](CHANGELOG.md) and the [release checklist](RELEASING.md).

## License

OSKV is available under the [MIT License](LICENSE). Inter and Space Grotesk use the [SIL Open Font License](desktop/assets/OFL.txt). The optional [Cohere Transcribe weights](https://huggingface.co/mlx-community/cohere-transcribe-2.0-6bit) are downloaded separately under their own license. The [provider logos](desktop/assets/providers/SOURCES.txt) belong to their respective owners. The app bundle includes third-party notices.
