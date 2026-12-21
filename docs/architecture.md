# How OSKV handles a command

The desktop application owns the user experience, the current task and consent. RoomKit provides the model, microphone, transcription, desktop observation and input primitives.

| Responsibility | Owner |
| --- | --- |
| Provider construction, model selection, speech paths and key lookup | `desktop/src/providers.rs`, `config.rs` and `speech_setup.rs` |
| Audio device, channel conversion and resampling | RoomKit Providers `LocalMicSource` via `AudioCaptureSource` |
| Utterance boundaries, silence, corrections and turn timing | OSKV `voice.rs`, `intent.rs` and `dictation/` |
| Partial and final recognition | RoomKit `StreamingSttAdapter` with `MlxAudioSttProvider` |
| HTTP, authentication, streaming events and function schemas on the wire | RoomKit Providers `OpenAi` via `DynAiProvider` |
| Instructions, tool descriptions, evidence and proposal validation | OSKV `planner.rs` and `prompt.txt` |
| Main display pixels, window geometry and read-only control inspection | RoomKit Tools `desktop` with the `macos-desktop` feature |
| Pointer travel, clicks, scrolling, text and shortcuts | RoomKit Tools `PointerTravel` and `ForegroundInput` |
| Gesture policy, progress tracking, consent and cancellation | OSKV `action.rs`, `session.rs`, `session/progress.rs` and `confirmation.rs` |
| Bar, captions, pointer overlay, focus restoration and permissions | OSKV `ui/`, `caption.rs` and `platform/` |

## From speech to a decision

1. The UI warms the local recognizer before opening the microphone. Each utterance has a separate stream. OSKV uses Earshot to time the start, pauses and endpoint. A new hypothesis replaces the previous one.
2. Dictation can prepare a proposal against the latest image. With full review turned off, ordinary pointer actions may run early through the same UI writer. Preparation during another task cannot send input. A new stop or redirection takes priority over a queued proposal.
3. Text and speech use the same planner. Its input includes the current command, the latest screen and input receipts. Voice also carries up to eight recent successful exchanges in the open conversation. A muted or closed microphone drops that history.
4. A proposal needs one complete allowed tool call and a matching terminal event. An interrupted stream cannot produce a gesture. The planner never calls native input directly.
5. The writer checks the target and any required approval. The driver rechecks the foreground process and the host's target condition before delivery. A fresh frame records the effect. Progress can continue across many decisions. Repeated cycles or an unchanged wait cause a pause.

The foreground application and the keyboard owner can differ when a system panel is open. RoomKit routes foreground typing and shortcuts through the macOS session. OSKV compares the keyboard owner from the planning frame against the latest frame and rechecks it during dispatch. An input receipt only records submission. If a live click gets no new frame within six seconds, the turn stops and the speech session stays open.

After Quit, a native modal dialog keeps the original app as the target. The planner receives a fresh image and any discard or deletion still requires approval. A focus change alone cannot confirm exit.

The local check matches complete button labels in the English and French control dictionaries. It ignores trailing ellipses, so “Delete…” requires approval and “Delete the last digit” does not trigger the label check. Model-declared consequences, protected shortcuts and **Review every gesture** still require approval independently.

The approval prompt sits beside the proposed target or the mouse for a keyboard gesture. On macOS the prompt temporarily registers Tab and Esc with the same shortcut manager as the microphone. A fresh Tab press and release approves one request. The bindings are dropped before dispatch. The worker still checks the original process, screen and target. Demo mode handles keys locally.

Clicking the prompt or falling back to local shortcuts can briefly give OSKV focus. If the previous app exits and macOS supplies no successor for 180 ms during a command, the bar asks the running Finder to take focus once. Only a newly observed external foreground and fresh image can authorize further input. The recovery code never replays the approved click.

## Dependencies

The [manifest](../desktop/Cargo.toml) pins [RoomKit Core and AI](https://github.com/roomkit-live/roomkit-rs), [RoomKit Providers](https://github.com/roomkit-live/roomkit-providers) and [RoomKit Tools](https://github.com/roomkit-live/roomkit-tools) by public Git revision. Core and AI use the same revision as the provider stack. The desktop has one provider configuration for previews, committed commands and follow-ups. See [model setup](models.md) for account discovery and local speech provisioning.

## Changing the system

The `BACKENDS` registry in `providers.rs` pairs each model with its RoomKit provider factory, request configuration, privacy text and setup action. Account setup exposes key and discovery controls. Local setup exposes installation. Both return `Arc<dyn DynAiProvider>` and use the same `AiContext` and structured stream. The Uzu factory shares one engine across commands and uses the on-device RoomKit adapter.

To add a planning provider, define its `Backend` beside the factory in `desktop/src/providers/`, then register it in `BACKENDS`. Add a unique default model ID and test its request configuration and credential requirements. Bare custom model IDs retain the OpenAI behavior from 0.1.0.

Keep model IDs and concrete provider imports in the `providers` module. A provider change belongs in RoomKit Providers when it concerns request encoding, authentication or streaming. Extend RoomKit Tools for reusable platform capabilities. Keep decisions about which gestures require consent and how to report their results in OSKV.

English UI text is the fallback. Put French translations, spoken control vocabulary, localized test cases and native permission strings in `desktop/i18n/`. Never translate user content by looking it up as a UI label.
