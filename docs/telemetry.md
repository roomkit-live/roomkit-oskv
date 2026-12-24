# Local response times

Enable **Settings → General → Diagnostics → Local telemetry** in the live app. Try a few spoken requests, including one with several actions. Turn the switch off or quit OSKV to close the file. The switch is saved and each activation or enabled launch creates a separate file. Microphone sessions within that file have their own warmup, listening and close events.

From the checkout, use Python 3 with the standard library.

```sh
python3 scripts/telemetry.py
python3 scripts/telemetry.py --timeline
python3 scripts/telemetry.py /path/to/session.jsonl --timeline
```

## Where did the wait happen?

The summary uses milliseconds. A negative delay from speech end means OSKV acted while you were speaking. The first target is the first cue requested by the UI, which can be an approval prompt. `input.begin` is an attempt to send input. The first **gesture** is the first successful driver receipt. Applications can still take time to respond. The summary includes approval time in the total and shows the wait separately. A dash means there was no measurement.

| Timeline events | What to check |
| --- | --- |
| `speech.start`, `speech.end`, `speech.endpoint` | The first two are estimates from the audio callback, sample positions and voice detector. They exclude pre-roll and trailing silence. The endpoint includes the silence required by the detector and UI scheduling. |
| `stt.stream`, `stt.audio_end`, `stt.ready`, `stt.final` | The stream spans listening and recognition. Compare last audio consumed, final result ready and final text picked up by the UI. `stt.preview` and `stt.partial` are the corresponding interim events. |
| `capture`, `frame.wait`, `frame.live` | Captures run independently across commands. A wait can include a deliberate delay for the desktop to settle. The live marker is the accepted post-click frame. |
| `provider`, `context`, `llm` | Provider setup, preparation of the image and messages, then model streaming. Each model request has a unique ID. `llm.first_tool` includes tool-only responses. RoomKit reports `roomkit.llm.ttfb_ms` for text or reasoning when available. |
| `decision`, `preview.ready`, `preview.race`, `preview.won`, `full.won` | Time the worker actually waited, including immediate reuse of a prepared answer or a race with a full request. The losing call can finish later. |
| `aim`, `aim.live`, `approval.shown`, `approval.accepted`, `validate`, `dispatch` | Follow pointer feedback, consent, screen checks and delivery. The worker's approval interval includes UI scheduling. |
| `input.sent`, `input.live`, `observed`, `hang_up` | Count a gesture only after successful delivery. A multi-click tool counts once at its first successful gesture. Completed observations and voice hang-ups count as tools with no gesture. A model proposal alone never increments the execution count. |
| `input.no_reaction` | The screen did not change after a gesture, and OSKV told the model. A blinking caret does not count as a change. OSKV says nothing when another part of the same window moves. |
| `input.withheld` | The model proposed again what had led back to the same screen, or what had just changed nothing on it. OSKV did not send it and asked for another way, twice at most in a task before it pauses. |
| `input.superseded` | The person said something while the model prepared a gesture. OSKV did not send it and asked again with these words. |
| `input.secure` | The task stopped because the keyboard was in a field that hides what is typed, such as a password field. |
| `secret.refused`, `secret.read` | The model named a saved secret in an application where it is not allowed, or while the field did not hide its text, so nothing was read. `secret.read` times the keychain or 1Password after your approval, including the time you take to unlock it. Neither says which secret. |
| `plan.steps`, `plan.sent`, `plan.stop.*` | How many steps the model planned at once, how many were sent, and why OSKV stopped before the last one. `plan.stop.speech` means that the person started to speak. A sequence of clicks or a drawing that stops before its end also counts in `plan.sent` and `plan.stop.*`. |
| `llm.refused.*`, `llm.calls`, `job.refused` | Why OSKV did not use a reply: `tool` (not offered), `unreadable` (cut or garbled), `length` (the reply reached its token limit), `arguments`, `effect` (missing, or it does not match `target`), `step` (invalid plan), `hang_up` (with something else) or `sensitive` (a marked consequence without a valid description). The row names the gesture if OSKV knows it, never what the model wrote. The model can answer again twice before the next gesture, except after `sensitive`. `job.refused` marks a command that ended this way. `llm.calls` is the number of calls in a reply that held several. |
| `llm.memo` | The model wrote something down for a later step (**Memory between screens**). The text is never recorded. A preview counts even if OSKV did not use it. |
| `llm.error`, `llm.retry` | A model request ended without a complete reply. `llm.retry` follows when OSKV asked again, twice in a row at most, because the reason can pass: a lost connection or a busy provider. No input had been sent from the lost reply. |
| `approval.window_gone`, `approval.sheet_gone`, `approval.still_visible`, `approval.unsettled`, `close.observed` | What OSKV saw after an approved click in a dialog, or after a gesture that closes a window. The model gets the same result, and writes the reply. |
| `job.setback` | Another program came to the front, an image was missing or the target moved at the last moment. The task went on from a new image. `OSKV … setback` in the debug log names the reason. |
| `job.ok`, `job.error`, `job.closed`, `job.finish` | Check the time after the last gesture. `job.finish` marks a turn that ended without another model request, after a gesture the model marked as its last (`finish`). Closing without a result can indicate cancellation. Follow-ups can join an existing command. `queued`, `incorporated`, `merged` and `continued` point to the related turn in `value`. |

With `--timeline`, the indented line after each gesture shows time spent in each phase since the preceding gesture. For the first gesture the window starts at speech end, or at speech start for an early gesture. Typed commands start at submission. The timeline below uses the session clock. A preview used during speech carries its request ID through the gesture. A handoff records which preview won or lost.

Sort intervals by start and compare overlapping work. Adding nested durations overstates latency. The reader counts time with two or more simultaneous model calls only once. It also measures model calls overlapping speech and the final transcription window. A cancelled or incomplete request may have no completed interval.

## Model usage

The reader reports tokens and the known cost subtotal for each turn and session. Use `--timeline` to see each request. A preview is already included in the total, even if its decision lost the race. OSKV incurs no extra model request to calculate these estimates. Local speech recognition and desktop gestures have no model token charge of their own.

Each `llm.usage` event contains a `usage` object for one request. OSKV groups new input and cache writes in `input_tokens`. Cache hits appear separately in `cache_read_input_tokens`. RoomKit prices reads and writes separately using the original request counters. Add both to `output_tokens` for the total. Reasoning is included in output. The final response replaces any intermediate usage snapshot. The model identifier is the validated requested model. Access is `api` or `chat_gpt`. `effort` is the reasoning effort of the connection that sent the request: `low`, `medium`, `high`, or `auto` when OSKV leaves the choice to the model. Traces recorded before this field show no effort. A ChatGPT estimate is an API equivalent.

Anthropic, Google, OpenRouter and manual profiles use `api` access. The report groups identical model IDs under the same access type across connections. It omits profile names, endpoints and keys. RoomKit requests streaming usage from compatible servers. A server can omit counters, and a model can have no catalog price.

RoomKit's `ModelPricing::cost_for` applies the bundled standard rate and long-context threshold to each response before summation. Pricing can lag vendor changes. Updating the catalogue affects new requests only. Daily totals lack the per-request data needed to recalculate prior estimates. `reported: false` indicates that final counters were missing. Partial counts can still be visible. A null `estimated_usd` means the request is excluded from the subtotal because counters or pricing were unavailable. An older trace without these events cannot recover historical costs from timings alone.

The Usage and cost page stays available without a timing trace. Optional daily history uses local dates. OSKV prunes days outside the 30-day window when loading or updating history. Enabling it starts a new history and does not import past requests or timing logs.

## File format and privacy

OSKV implements RoomKit's `TelemetryProvider` and binds each model request with `with_telemetry`. Each line is a JSON object. The header gives the schema version, OSKV version and approximate wall-clock origin in Unix microseconds. Schema 2 adds `build`, `platform` and `config`. `build` is the source revision that `scripts/bundle.sh` recorded, with `-dirty` for uncommitted changes, or `null` for other builds. `platform` is `macos`, `linux-gnome`, `linux` or `windows`. `config.review` says whether **Review every gesture** was on when the file opened. `config.finish` and `config.plan` say whether the model could mark its last gesture, and how many steps it could plan at once, as in the [benchmark](benchmark.md). `config.quick_voice` says whether both applied to spoken commands. `config.memo` says whether the model could write something down for a later step. Each command also marks `job.review` or `job.auto`, so the reader reports a change made in Settings while the file was open. The reader still opens schema 1 files and shows their build and settings as unknown. Event times use a shared monotonic clock. An interval runs from `at_us - duration_us` to `at_us`. Audio events can arrive out of timestamp order. Turn or request ID zero means the event is shared or outside a request.

A bounded queue feeds a local writer. The `closed` line reports dropped rows. Treat an open file, missing footer or nonzero drop count as incomplete. The file is owner-only and remains until you remove it, in `~/Library/Logs/OSKV/telemetry/` on macOS or `$XDG_STATE_HOME/oskv/telemetry/` on Linux (by default `~/.local/state/oskv/telemetry/`). On Windows it is in `%LOCALAPPDATA%\RoomKit\OSKV\data\telemetry\`. Timing and gesture patterns can still reveal activity. The exporter ignores arbitrary provider attributes, raw errors and tool arguments. No telemetry service is contacted.

Run the offline reader checks with `python3 -m unittest discover -s scripts -p 'test_telemetry.py'`.
