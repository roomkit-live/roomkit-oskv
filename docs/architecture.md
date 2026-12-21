# How OSKV handles a command

The desktop application owns the user experience, the current task and consent. RoomKit provides the model, microphone, transcription, desktop observation and input primitives.

| Responsibility | Owner |
| --- | --- |
| Provider construction, model selection, speech paths and key lookup | `desktop/src/providers.rs`, `config.rs` and `speech_setup.rs` |
| Audio device, channel conversion and resampling | RoomKit Providers `LocalMicSource` via `AudioCaptureSource` |
| Utterance boundaries, silence, corrections and turn timing | OSKV `voice.rs`, `intent.rs` and `dictation/` |
| Partial and final recognition | RoomKit `StreamingSttAdapter` with `MlxAudioSttProvider` on macOS or `TranscribeCppSttProvider` on Linux |
| Browser sign-in, token rotation, plan catalog and revocation | RoomKit Auth `ChatGpt` via `desktop/src/chatgpt.rs` |
| HTTP, bearer credentials, streaming events and function schemas on the wire | RoomKit Providers `OpenAi` via `DynAiProvider` |
| Instructions, streaming checks, consent fields and evidence | OSKV `planner.rs` and `prompt.txt` |
| Main display pixels, window geometry and read-only control inspection | RoomKit Tools `desktop` with the `macos-desktop` feature |
| Gesture definitions, argument decoding, display bounds and shortcut validation | RoomKit Tools `roomkit_tools_cua::gestures` |
| Foreground checks, pointer travel and hold cancellation | RoomKit Tools `ForegroundInput::check_ready`, `PointerTravel` and `PointerHold` |
| Mouse and keyboard delivery | RoomKit Tools `roomkit_tools_cua::begin` with embedded Cua Driver 0.82.0 |
| Gesture policy, progress tracking, consent and cancellation | OSKV `action.rs`, `session.rs`, `session/progress.rs` and `confirmation.rs` |
| [Local timings](telemetry.md) and RoomKit telemetry export | OSKV `telemetry.rs` and `scripts/telemetry.py` |
| Bar, captions, pointer overlay, focus restoration and permissions | OSKV `ui/`, `caption.rs` and `platform/` |

## Pointer and replies

`caption.rs` owns the incoming Markdown, grapheme timing and expiry. In `ui/overlay/`, the shared `Cursor` tracks the mouse during listening, work and replies. An explicit gesture can move the virtual pointer to a target. The halo is centered on the mouse hotspot. The reply and its badge stay anchored where the first letter appeared, even as the mouse crosses monitors. Neither overlay moves the system pointer.

The shared scene uses logical points and clips text to the newest four lines. If the largest visible reply, badge or initial halo would overlap the input, the reply and badge open together in the center of the work area, clear of a manually positioned bar. Gesture targets can still move the bar out of the way.

The `Host` adapter reports the mouse position and manages separate nonactivating windows for the pointer and reply. Each `Canvas` draws the shared scene with native glyph metrics. AppKit uses the rounded system font. The X11 host verifies that each transparent egui viewport has an empty input region before mapping it. On rootless XWayland the last coordinates can be stale when the pointer leaves all X11 windows. An optional GNOME Shell extension samples the pointer on request and converts its logical position to X11 pixels with Mutter’s X11 scaling factor. The X11 host reads at most one sample at a time, expires samples after 90 ms and converts them to egui points. Without a valid source the host reports no position. The shared cursor pauses the halo and centers new replies until the next valid position. On native Wayland, without a compositor or if the host fails, egui draws the same bubble under the bar. Neither adapter can dispatch a gesture.

## Linux conversation

The Linux bar uses the same account, preferences, microphone, turn detection and reply stream as the Mac. Only a typed question or a final transcript starts a conversation job. There is no continuous frame reader or foreground input loop. Ordinary spoken questions can use the end-listening tool. The explicit `demo` command still uses simulated approvals on both platforms.

The optional window picker uses RoomKit Tools to list local Cua windows on demand. The UI transfers its selection to one conversation job. The worker rechecks the handle, application and title, then asks for text and optionally a window image. The same cancellation token covers both operations. A missing or invalid attachment stops the request. The planner labels the bounded text and image as untrusted data, sends the actual question last and defaults to read-only access. Raw observations never enter the voice history.

A separate opt-in for that same turn exposes only `propose_window_click`. The model supplies an accessibility row, exact label and immediate consequence. OSKV binds the window and Cua backend locally. It checks the named action against the original tree and uses the same consequence checks, approval prompt and single-use reply channel as the Mac. Neither a speculative transcript nor a follow-up inherits this capability.

After approval OSKV checks the window identity and complete accessibility text again. RoomKit Tools resolves the row and name to a fresh element token and sends a single background `ClickElement`. It reads the resulting tree with the same driver session. That observation stays local. A change alone cannot prove the intended outcome. No automatic retry or fallback to pointer coordinates is allowed.

## From speech to a desktop decision on macOS

1. The UI warms the local recognizer before opening the microphone. Each utterance has a separate stream. OSKV uses Earshot to time the start, pauses and endpoint. A new hypothesis replaces the previous one.
2. Dictation can prepare a proposal against the latest image. With full review turned off, ordinary pointer actions may run early through the same UI writer. Preparation during another task cannot send input. A new stop or redirection takes priority over a queued proposal.
3. Text and speech use the same planner. Its input includes the current command, the latest screen and input receipts. Voice also carries up to eight recent successful exchanges in the open conversation. A muted or closed microphone drops that history.
4. A proposal needs one complete allowed tool call and a matching terminal event. An interrupted stream cannot produce a gesture. The planner never calls native input directly.
5. The writer checks the target and any required approval. The driver rechecks the foreground process and the host's target condition before delivery. A fresh frame records the effect. Progress can continue across many decisions. Repeated cycles or an unchanged wait cause a pause.

## Desktop input

Both voice and typed commands use the [RoomKit Tools Cua adapter](https://github.com/roomkit-live/roomkit-tools/tree/main/adapters/cua). Its portable catalogue pairs each schema with its decoder. OSKV adds the immediate effect and approval target where required and exposes a separate voice-only hang-up tool. The writer validates a complete sequence before sending its first click.

The adapter links the Rust driver into the macOS app. Cua posts foreground events in logical display coordinates. This supports system panels that have no regular window ID. The app starts no MCP process and never retries a rejected input through a second driver.

Context menus use a secondary click. A timed primary press reserves the writer until the RoomKit guard releases the button. The UI polls the guard between frames, so a cancellation drops the guard and releases early. Releasing can activate a control even after cancellation. Both gestures wait for the final transcript. Each subsequent menu selection requires a new image and a separate decision.

The foreground application and the keyboard owner can differ when a system panel is open. Cua routes foreground typing and shortcuts through the macOS HID event stream. OSKV compares the keyboard owner from the planning frame against the latest frame and rechecks it during dispatch. An input receipt only records submission. If a live click gets no new frame within six seconds, the turn stops and the speech session stays open.

After Quit, a native modal dialog keeps the original app as the target. The planner receives a fresh image and any discard or deletion still requires approval. A focus change alone cannot confirm exit.

The local check matches complete button labels in the English and French control dictionaries. It ignores trailing ellipses, so “Delete…” and “Empty…” require approval and “Delete the last digit” does not trigger the label check. Model-declared consequences, protected shortcuts and **Review every gesture** still require approval independently.

Before showing a prompt, the worker checks a fresh frame against the image used for planning. If a window or panel has moved, it can request a new plan up to twice before stopping. A sensitive proposal must still require confirmation after replanning. The worker checks the same target again after approval. A new confirmation dialog needs its own approval.

The approval prompt sits beside the proposed target or the mouse for a keyboard gesture. On macOS the prompt temporarily registers Tab and Esc with the same shortcut manager as the microphone. A fresh Tab press and release approves one request. The bindings are dropped before dispatch. The worker still checks the original process, screen and target. Demo mode handles keys locally.

Clicking the prompt or falling back to local shortcuts can briefly give OSKV focus. If the previous app exits and macOS supplies no successor for 180 ms during a command, the bar asks the running Finder to take focus once. Only a newly observed external foreground and fresh image can authorize further input. The recovery code never replays the approved click.

## Dependencies

The [manifest](../desktop/Cargo.toml) pins [RoomKit Core and AI](https://github.com/roomkit-live/roomkit-rs), [RoomKit Auth](https://github.com/roomkit-live/roomkit-auth), [RoomKit Providers](https://github.com/roomkit-live/roomkit-providers) and [RoomKit Tools](https://github.com/roomkit-live/roomkit-tools) by public Git revision. Core and AI use the same revision as the provider stack. The desktop has one provider configuration for previews, committed commands and follow-ups. A ChatGPT registration supplies a renewable `TokenSource` to this provider. The desktop uses the public OpenAI Responses endpoint with streaming enabled and storage disabled. See [model setup](models.md) for account discovery and local speech provisioning.

## Changing the system

Keep model IDs and concrete provider imports in `providers.rs`. A provider change belongs in RoomKit Providers when it concerns request encoding, authentication or streaming. For a new gesture, add its typed arguments, definition, decoder, bounds and Cua mapping in RoomKit Tools. Test cancellation and rejected arguments there. Then pin that revision in OSKV and review the consent rules, live voice eligibility, translated labels and planner tests. Keep decisions about which gestures require consent and how to report their results in OSKV.

English UI text is the fallback. Put French translations, spoken control vocabulary, localized test cases and native permission strings in `desktop/i18n/`. Never translate user content by looking it up as a UI label.
