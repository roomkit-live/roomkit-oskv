# How OSKV handles a command

The desktop application owns the user experience, the current task and consent. RoomKit provides the model, microphone, transcription, desktop observation and input primitives.

| Responsibility | Owner |
| --- | --- |
| Provider construction, model selection, speech paths and key lookup | `desktop/src/providers.rs`, `config.rs` and `speech_setup.rs` |
| Audio device, channel conversion and resampling | RoomKit Providers `LocalMicSource` via `AudioCaptureSource` |
| WhatsApp account, call signaling, encryption and media transport | RoomKit Providers `Session` in `roomkit-providers-whatsapp-personal` |
| Linked account, allowed callers, call picture and approval messages | OSKV `whatsapp/` and `ui/phone.rs` |
| Utterance boundaries, silence, corrections and turn timing | OSKV `voice.rs`, `intent.rs` and `dictation/` |
| Partial and final recognition | RoomKit `StreamingSttAdapter` with `MlxAudioSttProvider` on macOS or `TranscribeCppSttProvider` on Linux and Windows |
| Browser sign-in, token rotation, plan catalog and revocation | RoomKit Auth `ChatGpt` via `desktop/src/chatgpt.rs` |
| HTTP, API credentials, streaming events and function schemas on the wire | RoomKit Providers `Anthropic`, `Gemini` and `OpenAi` via `DynAiProvider` |
| Instructions, streaming checks, consent fields and evidence | OSKV `planner.rs` and `prompt.txt` |
| Capture, control names, focus, permissions, pointer travel and input on the visible desktop | RoomKit Tools `ForegroundBackend` in `adapters/foreground` |
| Its macOS backend | `CuaForeground` with embedded Cua Driver 0.84.1, ScreenCaptureKit and Accessibility |
| Its Linux backend | `PortalForeground` with the XDG desktop portal, PipeWire, XWayland and AT-SPI |
| Its Windows backend | `Win32Foreground` with GDI, UI Automation and `SendInput` |
| Gesture definitions, argument decoding, display bounds and shortcut validation | RoomKit Tools `gestures`, re-exported by `roomkit_tools_foreground` |
| Typing a text in short steps that can be stopped | RoomKit Tools `Ongoing`, returned by `ForegroundBackend::begin` |
| Which labels need approval, messages for the user and global shortcuts | OSKV `platform/` |
| Gesture policy, progress tracking, consent and cancellation | OSKV `action.rs`, `session/` and `confirmation.rs` |
| Commands from an agent, as an MCP server on stdio | OSKV `mcp.rs` with the `rmcp` SDK, `mcp/local.rs` and `ui/agent.rs` |
| Picture of the window in front for an agent | RoomKit Tools `ScreenCaptureTool` with `LocalDesktop` |
| [Local timings](telemetry.md) and RoomKit telemetry export | OSKV `telemetry.rs` and `scripts/telemetry.py` |
| Technical cause of a failure, without private content | OSKV `cause.rs` |
| Bar, captions, pointer overlay and permission pages | OSKV `ui/` and `caption.rs` |

## Pointer and replies

`caption.rs` owns the incoming Markdown, grapheme timing and expiry. In `ui/overlay/`, the shared `Cursor` tracks the mouse during listening, work and replies. An explicit gesture can move the virtual pointer to a target. The halo is centered on the mouse hotspot. The reply and its badge stay anchored where the first letter appeared, even as the mouse crosses monitors. Neither overlay moves the system pointer.

The shared scene uses logical points and clips text to the newest four lines. If the largest visible reply, badge or initial halo would overlap the input, the reply and badge open together in the center of the work area, clear of a manually positioned bar. Gesture targets can still move the bar out of the way.

The `Host` adapter reports the mouse position and manages separate nonactivating windows for the pointer and reply. Each `Canvas` draws the shared scene with native glyph metrics. AppKit uses the rounded system font. The X11 host verifies that each transparent egui viewport has an empty input region before mapping it. On rootless XWayland the last coordinates can be stale when the pointer leaves all X11 windows. An optional GNOME Shell extension samples the pointer on request and converts its logical position to X11 pixels with Mutter’s X11 scaling factor. The X11 host reads at most one sample at a time, expires samples after 90 ms and converts them to egui points. Without a valid source the host reports no position. The shared cursor pauses the halo and centers new replies until the next valid position. On native Wayland, without a compositor or if the host fails, egui draws the same bubble under the bar. Neither adapter can dispatch a gesture.

## Linux desktop access

Text and voice use the same planner, RoomKit Cua gesture catalogue, approval policy and writer as macOS. `PortalForeground` in RoomKit Tools implements what this section describes and asks OSKV which labels need approval. Cua Driver's WinRects extension does not support GNOME Shell 50. OSKV uses neither a shell extension for control nor a private compositor API.

The first **Allow** in Settings requests one RemoteDesktop session with keyboard, pointer and a ScreenCast monitor. Only a complete grant enables control. When available, a single-use restore token allows the portal to restore the grant at launch. The application keeps this session open. Each active `LiveScreen` opens its own restricted PipeWire connection and drops the reader at the end of the request. The offline demo opens neither.

PipeWire pixels are sampled in the monitor's logical coordinate space. The writer sends gestures through the same portal session. For GNOME streams that report only `size`, the writer converts logical points to stream pixels. When an absolute coordinate exceeds the portal's logical bounds, the writer moves to an in-bounds point and finishes the motion with a relative offset. A change in stream dimensions invalidates the mapping until access is renewed. Linux hides the pointer halo during planning and target checks because the portal captures OSKV's own windows.

OSKV returns focus using the window manager's stack and checks X focus and available AT-SPI window events. Native Wayland applications can share an X focus ID. When accessibility is unavailable, the writer relies on the composited display and local pixel checks. There is no macOS-style window geometry or sheet tracking. After a handoff winit can still report the bar as focused, so the approval prompt asks the window manager for the keyboard and reads the X focus itself. The primary shortcut modifier maps to Control on Linux.

A GNOME dock button and a macOS menu bar item share the same target checks. OSKV compares the pixels around the proposed point and verifies the native item again during dispatch. On GNOME, OSKV matches the shell process on the session and accessibility buses, checks that its desktop matches the shared monitor and resolves a single visible, enabled button on the panel at that point. The identity includes its bounds and label. Changes elsewhere on screen can then be ignored for an ordinary click. Missing or ambiguous targets and sensitive actions retain the full display check on Linux.

A composited image does not say which application holds a recipient or a draft. For a gesture that needs approval, OSKV therefore compares the whole shared monitor with the image used for planning, before the prompt and again after it. It ignores a few pixels for a blinking caret and the bounds of its own windows, which it reads from X11 and converts to portal coordinates. If OSKV cannot match the shared monitor with a single X11 monitor, it ignores none of its windows and cancels when one of them moved. Continuous motion such as a video prevents approval.

On GNOME, a Wayland application does not know where its window is and reports the corner of the screen. The accessibility tree of GNOME Shell holds the bounds and the stacking order of every window, but not its owner. OSKV takes the topmost window under the point other than its own, finds the application window of the same size, allowing for a shadow, and asks that application with coordinates relative to its window. If several windows have that size, it reads all of them. A menu can be a separate window whose items accessibility lists in the window that opened it. Its items are placed in the menu, and a menu that cannot be placed counts as unidentified if one of its items needs approval. The same applies to an X11 application that ignores the scale of the monitor. An application that exposes nothing to accessibility, such as Chrome by default, has no names to read. If GNOME Shell or the application does not answer, the control counts as unidentified. GNOME before version 47 and other desktops do not list their windows. OSKV then uses the coordinates that the application reports. A Wayland application has none to report, so a click needs approval if the application shows a control that requires it or cannot list its controls. While a menu is open, only its items count.

An application has 55 ms to name the control under a gesture, and OSKV asks again for up to 250 ms. If there is still no answer, the control counts as unidentified and needs approval. An application that answers without a name keeps the ordinary checks.

Before a text and between its parts, OSKV also reads whether the control that has the keyboard hides what is typed: the role of the object in AT-SPI, `IsPassword` in UI Automation and the secure text field of Accessibility. If macOS names no text field, OSKV relies on the keyboard protection that browsers request for the password fields of a page. It then sends nothing, whatever was approved, and the task stops. This covers `type`, a single character and a paste. Return, Tab and the arrows still work, so OSKV can submit a form that the user filled in.

**Enter**, **Space** and a text that contains a space activate a button that has the keyboard. OSKV follows the focus events of the applications to know which object that is, and reads its name like the one under a click. It checks that the object still has the keyboard, and otherwise searches the window for the one that does, for at most two seconds. An application that was active before OSKV started has sent its events already, so OSKV first asks every application for its active window. During either search, the control counts as unidentified. If the window answers but nothing in it says that it has the keyboard, the ordinary checks apply. A page shown by WebKit only tells it when the focus moves.

After a verified GNOME launcher click, voice and typed commands wait up to 2.5 seconds for a foreground change. The new foreground must stay stable for 200 ms before a fresh plan. If the focus ID stays the same, OSKV inspects the current image for an existing window or chooser. No gesture planned for the previous foreground is replayed.

## Windows desktop access

Windows uses the same planner, gesture catalogue, approval policy and writer as Linux and macOS. `Win32Foreground` in RoomKit Tools calls Win32 directly. No Cua driver, service or extra process is involved, and Windows needs no permission grant. The writer refuses an elevated window, because Windows drops input to it without reporting an error.

Each request captures the primary monitor with GDI at its logical size. The writer maps a screenshot pixel to the center of the matching physical pixel and moves the real pointer there before it sends the click with `SendInput`. Text is sent as Unicode characters, independent of the keyboard layout. The primary shortcut modifier maps to Control. The frame lists visible top-level windows front to back, and topmost windows count as panels. While a request reads frames, OSKV marks its own windows `WDA_EXCLUDEFROMCAPTURE` so the pixels match the macOS model without its windows. If Windows refuses, the frame falls back to the composited checks used on Linux.

The target identity is a top-level window and the dialogs it owns, not a process: UWP apps share one host process. OSKV restores the keyboard to that window with `SetForegroundWindow` after a click on the bar. UI Automation names the control under a gesture on a dedicated worker thread, with the same 55 ms answer time as Linux. If the answer comes later, the next attempt for the same control uses it, up to 250 ms after the question and never after an input. UI Automation first asks the windows at that point, including the halo, so the thread that owns them keeps answering messages from other threads while it waits. A taskbar button is verified like a GNOME dock button.

The pointer and reply are layered Win32 windows that let clicks through, stay out of Alt+Tab and never take focus. Direct2D draws them in software with Segoe UI, and Windows blends each pixel with its own transparency. The approval prompt registers Tab and Esc as global shortcuts, as on macOS.

## From speech to a desktop decision

1. The UI warms the local recognizer before opening the microphone. Each utterance has a separate stream. OSKV uses Earshot to time the start and the endpoint. A new hypothesis replaces the previous one.
2. Dictation can prepare a proposal against the latest image. With full review turned off, ordinary pointer actions may run early through the same UI writer. Preparation during another task cannot send input. A new stop or redirection takes priority over a queued proposal.
3. Text and speech use the same planner. Its input includes the current command, the latest screen and input receipts. Voice also carries up to eight recent successful exchanges in the open conversation. A muted or closed microphone drops that history.
4. A proposal needs one complete allowed tool call and a matching terminal event. An interrupted stream cannot produce a gesture. The planner never calls native input directly.
5. The writer checks the target and any required approval. The driver rechecks the foreground process and the host's target condition before delivery. A fresh frame records the effect. When it shows none, or when a wait ends on the same screen, the planner hears it, since the same image and the same history would give the same answer. Progress can continue across many decisions. OSKV does not send a repeated cycle, nor the same input again on a screen that it did not change: a button can save without a sign. The planner can choose another way or explain what blocks it, twice at most, then OSKV pauses, as it does after an unchanged wait. A sensitive proposal gets no other try.

## A phone in place of the microphone

`whatsapp.rs` keeps one RoomKit session open for the linked account, because each session locks the device. It moves between offline, pairing, online and unlinking without blocking the UI. It opens nothing until the user turns WhatsApp on in the experimental settings, which also shows its page. `ui/phone.rs` checks each video offer against the allowed callers before it answers.

A call becomes a `Line`. It implements `AudioCaptureSource`, so `Mic`, the speech detector and the dictation run unchanged on the voice of the caller. WhatsApp sends no audio while the phone is muted, and the line fills the gap with silence. The `Line` belongs to `Call`, so everything that ends a voice call also hangs up the phone.

The picture comes from the `LiveScreen` that the planner reads, which stays open for the call. Captures on macOS and Windows omit OSKV's own windows. The picture therefore adds the reply, the state or the gesture under review with the RoomKit text overlay, and a ring at the target. It is scaled to 1280 × 720 at most, or 1440 × 640 for a phone held sideways, and encoded as H.264 with OpenH264, built from source, because the FFmpeg encoder of RoomKit Providers needs libraries that the app does not ship. A refused picture or a request from the phone restarts from a complete one. A picture that the phone already shows is not encoded again. It goes out twice, because the encoder sharpens a large change on its second pass, then twice a second so that the phone notices a loss.

WhatsApp shows the whole picture on a phone held upright, but fills the display of a phone held sideways and cuts the rest. OSKV then adds black bars, so only the bars are cut. `whatsapp/camera.rs` finds how the phone is held from the size and the rotation of its camera picture, which are in the stream. It does not decode that picture.

An approval still goes through the single-use reply of its prompt. For a caller, OSKV also sends a message with two buttons that carry the number of that gesture. RoomKit accepts one press per message, from the chat that received it. OSKV compares the number with the gesture on screen before it answers the prompt.

## Commands from an agent

An agent starts `oskv mcp` and speaks MCP with it on stdio. That process answers the handshake and the tool list without a window or the profile lock, because agents start their servers long before they need them. Each `control_desktop` call then tries to open the profile. If another OSKV holds it, `mcp/local.rs` forwards the command there. Otherwise the call opens the window in this process, on the main thread. On macOS that window opens in the background, so the application in front keeps the keyboard and the first command can look at it.

While the option is on, the OSKV that holds the profile listens on `agents.sock` in its configuration directory, which only the user can open, or on a named pipe on Windows. A command is one connection with one line of JSON each way: the command with the access code of the agent, then the outcome with the journal. Closing the connection cancels the command. The protocol carries no approval and no setting. An OSKV that does not answer within three seconds is reported to the agent.

Before each use of a tool, the server reads the saved option of the experimental settings and the access code. While the option is off or the code is wrong, the call fails with what the user has to do, and no window opens. `config/agents.rs` creates the code when the option is first turned on and keeps it in `agents.json`, a private file, because the process of the agent has to check it too. The agent gives it in the environment variable `OSKV_MCP_CODE`, since an argument would show up in the list of processes. The socket checks it again, because another program could connect without `oskv mcp`. The tool list does not change, so the user can turn the option on without connecting the agent again.

The server, or the socket, and the window share a channel. `mcp.rs` sends each command with a single-use reply. `ui/agent.rs` starts it with the same `submit` as the bar and keeps the reply in the turn, so every way to end a turn answers the agent: `finish` sends the outcome, and dropping the turn reports a stop. In the other direction, a cancelled request closes the reply and the next tick stops the task. A closed stdin closes the window that this agent opened, up to five seconds later if a command is running. An OSKV that the user opened stays. A second channel carries the journal: `ui/agent.rs` adds a line for each gesture sent, each approval given and each gesture stopped on its way. The server returns it with every outcome, so an agent knows what was already done before it tries again. The name of a control comes from the safety check that already reads it before a click. The name of the application in front is read before a gesture, only for an agent, and reported when it changes. RoomKit Tools reads both. A name is shortened and kept on one line, because any page can choose it. Typed text is reported by its length. Neither channel carries an approval back. A second command is refused rather than queued.

`oskv mcp --screenshots` adds the `screen_capture` tool. The server calls RoomKit Tools directly, without the window, the profile or the live screen of a task, so an agent can also look before the first command or while one runs. OSKV only decides whether the tool exists and which target it takes: the window in front, or the main display on Wayland.

## One voice at a time

The microphone of the computer never takes part while a phone or an agent has control. RoomKit owns that microphone through `AudioCaptureSource`: `stop` releases the device and its subscriptions survive until the next `start`. For an agent, `hold_call` sets the whole `Call` aside with its microphone stopped, so nothing said meanwhile reaches the turn of the agent, and the history of the conversation does not mix with its commands. `resume_call` puts it back on the first tick after the command. For a phone, `join` ends that `Call`, since nobody may be at the desk after the call. Neither interrupts a person who is speaking, waits for a transcription or has a spoken task: `engaged` refuses the agent and leaves the phone unanswered.

## Desktop input

Both voice and typed commands use the [RoomKit Tools foreground adapter](https://github.com/roomkit-live/roomkit-tools/tree/main/adapters/foreground). `ForegroundBackend` is its contract, with one implementation for each system. OSKV contains no capture, inspection or input code of its own: `platform/mod.rs` provides its name, the labels that need approval and its log, and turns the errors into messages. The portable catalogue pairs each schema with its decoder. OSKV adds the immediate effect and approval target where required and exposes a separate voice-only hang-up tool. The writer validates a complete sequence before sending its first click.

Every gesture leaves through `delivery.rs`, on the UI thread, whether a task planned it or the user is still speaking. It waits up to 500 ms for the bar to move off the target and for the pointer to arrive. It then checks the foreground application, the control and its name, and sends the input. A text is typed in steps of about 16 ms. The interface keeps responding between two steps. OSKV checks the foreground application before each character, or on macOS before each part of at most 20 bytes, which Cua sends at once. A part never contains a space after another character. Before a space, OSKV leaves the application 10 ms to handle the previous character, then reads the control that has the keyboard. A busy application has two seconds to answer, or the typing ends. Stopping the task, pressing a mouse button on the bar or changing application ends the typing. What was already typed stays, and no key is left down.

On macOS, the adapter links the Rust driver of Cua into the app. Cua posts foreground events in logical display coordinates. This supports system panels that have no regular window ID. The app starts no MCP process and never retries a rejected input through a second driver.

Context menus use a secondary click. A timed primary press reserves the writer until the RoomKit guard releases the button. The UI polls the guard between frames, so a cancellation drops the guard and releases early. Releasing can activate a control even after cancellation. Both gestures wait for the final transcript. Each subsequent menu selection requires a new image and a separate decision.

The foreground application and the keyboard owner can differ when a system panel is open. Cua routes foreground typing and shortcuts through the macOS HID event stream. OSKV compares the keyboard owner from the planning frame against the latest frame and rechecks it during dispatch. An input receipt only records submission. If a live click gets no new frame within six seconds, the turn stops and the speech session stays open.

After Quit, a native modal dialog keeps the original app as the target. The planner receives a fresh image and any discard or deletion still requires approval. A focus change alone cannot confirm exit.

The local check matches complete button labels in the English and French control dictionaries. It ignores trailing ellipses, so “Delete…” and “Empty…” require approval and “Delete the last digit” does not trigger the label check. Model-declared consequences, protected shortcuts and **Review every gesture** still require approval independently.

Before showing a prompt, the worker checks a fresh frame against the image used for planning. If a window or panel has moved, it can request a new plan up to twice before stopping. A sensitive proposal must still require confirmation after replanning. The worker checks the same target again after approval. A new confirmation dialog needs its own approval.

The approval prompt sits beside the proposed target or the mouse for a keyboard gesture. On macOS the prompt temporarily registers Tab and Esc with the same shortcut manager as the microphone. A fresh Tab press and release approves one request. The bindings are dropped before dispatch. On Linux the prompt takes the keyboard instead, and returns it before dispatch. Tab must first stay up for 120 ms, so a key held in the application cannot approve the prompt. The worker still checks the original process, screen and target. Demo mode handles keys locally.

Clicking the prompt or falling back to local shortcuts can briefly give OSKV focus. If the previous app exits and macOS supplies no successor for 180 ms during a command, the bar asks the running Finder to take focus once. Only a newly observed external foreground and fresh image can authorize further input. The recovery code never replays the approved click.

## Dependencies

The [manifest](../desktop/Cargo.toml) pins [RoomKit Core and AI](https://github.com/roomkit-live/roomkit-rs), [RoomKit Auth](https://github.com/roomkit-live/roomkit-auth), [RoomKit Providers](https://github.com/roomkit-live/roomkit-providers) and [RoomKit Tools](https://github.com/roomkit-live/roomkit-tools) by public Git revision. Core and AI use the same revision as the provider stack. The desktop has one provider configuration for previews, committed commands and follow-ups. A ChatGPT registration supplies a renewable `TokenSource` to this provider. The built-in connection uses the public OpenAI Responses endpoint with streaming enabled and storage disabled. The active connection supplies the reasoning effort to the same planner context for every adapter. The typed gesture catalogue, validation and approval policy are shared. See [model setup](models.md) for account discovery and local speech provisioning.

## Changing the system

The connection selects its RoomKit adapter once per session. OpenAI uses Responses, Anthropic uses Messages, Google uses Gemini, and OpenRouter and manual servers use Chat Completions. Discovery and inference share the same adapter configuration. The client declares which finish reason completes a tool call. Gemini uses `Stop` and the other adapters use `ToolCalls`. The planner reads a reply to its end, checks every call it uses and applies the same consent rules to every connection.

A refused reply sends nothing. OSKV tells the model why and asks again with a new image, twice at most before the next gesture. It does not ask again if the reply marked a deletion, a discard or a message, because the next answer could leave the mark out. When a reply holds several calls, a typed command follows up to three clicks, keys and texts like the steps of a `plan`, with the same screen checks in between. A voice command takes the first call only, since a spoken correction can arrive before the second. The other calls are left out and the model is told so. Sensitive calls are never grouped.

Keep model IDs and concrete provider imports in the `providers` module. A provider change belongs in RoomKit Providers when it concerns request encoding, authentication or streaming. For a new gesture, add its typed arguments, definition, decoder, bounds and Cua mapping in RoomKit Tools. Test cancellation and rejected arguments there. Then pin that revision in OSKV and review the consent rules, live voice eligibility, translated labels and planner tests. Keep decisions about which gestures require consent and how to report their results in OSKV.

English UI text is the fallback. Put French translations, spoken control vocabulary, localized test cases and native permission strings in `desktop/i18n/`. Never translate user content by looking it up as a UI label.
