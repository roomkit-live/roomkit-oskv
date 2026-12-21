# Validation

## Automated checks

Run from the OSKV root. The ordinary tests use mock devices, synthetic frames and RoomKit model events. They require no credentials.

```sh
make all
make deny
```

For local speech tests, configure the interpreter and model as described in the [setup guide](../README.md). Use a synthetic phrase of at least two seconds in mono, little-endian signed PCM16 at 16 kHz. These tests exercise recognition across two utterances, cancellation and the speech detector without a live microphone.

```sh
OSKV_TEST_PCM=/absolute/path/to/phrase.pcm cargo test --locked --bin oskv -- \
  --ignored roomkit_streams_before discarded_final_cannot_become synthetic_speech --test-threads=1
```

## Linux conversation

Use `./oskv check-voice` with the [Linux model](models.md#speech-on-linux) installed. On a fresh profile, `./oskv` should open Providers and keys. Connect a test account, type a question and check the reply appears progressively. Click the waveform and wait for Listening. Speak a question and a follow-up. Each pause should produce one reply. Check that Esc releases the microphone and closes the bubble. No screen permissions or gesture prompts should appear. Check `./oskv demo` separately with no credentials.

Run `./scripts/test-window-click.sh` on Linux with Cua Driver, Xvfb, xauth, dbus-run-session, Python PyGObject, AT-SPI and GTK 3 installed. The script starts its own X server and session bus, creates a disposable GTK button and runs the real RoomKit driver with a mocked OpenAI response. A refused proposal must deliver no input. A typed request and a final transcript each require their own approval and produce exactly one click. For UI validation, check the amber pointer after opting in, the label and window in the prompt, and the return to read-only mode on the next selection.

For window questions, use an isolated session and Cua Driver. Open an accessible test window titled `Test Calendar` with a label containing `RoomKit fixture text`. Run `OSKV_TEST_WINDOW_TITLE="Test Calendar" cargo test --locked read_fixture_window -- --ignored`. This checks a typed request and a final transcript with real Cua and a mock OpenAI transport. Repeat with `OSKV_TEST_SCREENSHOT=1` on X11. On compositors without verified window capture, expect the screenshot request to stop before model access. Verify that closing or renaming the window cancels the request and that Esc clears any pending attachment.

## Pointer and reply checks

- In `./oskv demo`, type a short request, press Enter and approve with Tab. With the mouse over the input, expect a centered reply and the bar back at its original position. Dismiss it with Esc. Repeat with the mouse well away from the bar. Check that the reply stays at that position when you move the mouse. In both cases the system pointer should stay where you left it.
- On macOS and composited X11, start simulated listening and move the mouse across the input and away. Check that the cyan halo surrounds the tip of the system cursor. Repeat during a reply, including over its text. Only the halo should follow the mouse.
- On GNOME with XWayland, move from the OSKV bar to a native Wayland window and back while listening. If the mouse position is unavailable, the halo should disappear and resume at the new position on return. A reply already on screen should stay put. A new reply should open centered while the position is unknown.
- On macOS and composited X11 or XWayland, check near the corners at normal and high display scales. Click a harmless control behind the bubble. It should receive the click. The overlay should never acquire focus.
- Try a reply longer than four lines. Check the newest line remains visible, the bar stays put as the text grows and the bubble eventually disappears. With reduced motion enabled, restart and check the text appears without the typewriter effect.
- On native Wayland or X11 without compositing, confirm the same text and badge appear below the input. No second window should open.

## First run on macOS

Use a clean macOS account with no adjacent RoomKit checkouts. Run `./oskv demo` before adding credentials. Verify that you can approve or cancel a simulated request. Check that typing works without a speech installation. Change the model, restart, verify the saved ID and confirm that a temporary `OSKV_MODEL` takes precedence without replacing the preference.

In **Providers and keys**, start a ChatGPT sign-in and cancel it before granting access. Check that the next attempt opens a fresh browser session. Check that the browser can cover Settings and that dragging the header moves the window. With a test account, grant plan access, load the catalog, select a compatible model and restart. Check the connection persists. Test declined plan access with an API key present. OSKV should require reauthorization or explicit sign-out before it can use the key. Check sign-out clears the local registration and restores the key path.

On a clean Apple silicon Mac without uv, start [voice setup](models.md) from **Providers and keys**. Confirm that no files download until you choose the action. Close Settings, type a command, then open **Voice input**. Cancel during the download and restart it. Verify that the model loads with microphone access still denied and that the first recording requires an explicit start. Try the offline check again with the installed files. Confirm that a broken custom path reports a setup problem without writing into it.

## Supervised checks on a Mac

Use a disposable document and a local mock form. Real sessions send screenshots to the configured provider and can operate the desktop.

- Launch the local bundle with `./oskv debug`. Check for `OSKV input · driver=cua-driver-rs/0.82.0` and verify that no separate driver process is required.
- With an empty disposable document focused, ask OSKV to open Spotlight and search for Calculator. Confirm the query appears only in Spotlight. With gesture review enabled, dismiss the panel while a keystroke awaits approval. A change of keyboard owner must invalidate the gesture.
- Open a disposable browser tab with a shortcut, then enter a test query. Confirm the query appears once and all modifiers are released. If input is interrupted, check `OSKV input · failed` for the rejection reason. The log should omit the typed text.
- Ask for a right-click on an identifiable Dock icon. Check the menu opens without launching the application. With a window scrolling behind the menu, hover over Options. Check that the move logs `panel=true` and the next image shows the submenu. Dismiss it without changing the Dock. Repeat with an explicit long press. Check that a stop during the hold releases the button and sends no further selection. Confirm that neither gesture executes on partial speech.
- Target a menu bar item while a background window scrolls. For `menu_bar=true`, background motion alone should allow the click. Changing the item under the pointer must invalidate it.
- Check `front` and `keyboard` in the debug log. These process IDs can differ. If capture stops, look for `no_foreground`, `foreground_changed`, or `capture_failed`. A `post_input_timeout` should leave the microphone ready for the next command.
- Give a multi-step request, correct the tab, then refer to it in the next turn. Verify that later instructions take priority.
- Interrupt a long task with “stop”. Check that pending input and queued work disappear while the microphone stays open. Repeat with a request to close the window. Verify that the new instruction takes over.
- Enable gesture review. Check the prompt near each screen edge. The action and target should remain readable. With the external app focused, press Esc, then let a second request expire. Neither attempt should produce input. Outside review, Tab should move focus normally.
- Request a discard on a disposable document. Hold Tab before the prompt opens and release it. Nothing should happen. Press and release Tab again. Verify one click on the original target, no focus traversal and the resulting window state. Repeat with the clickable Tab key on the prompt.
- Quit an app with an unsaved disposable document. Check for `quit_dialog` and a fresh image. Approve the discard once. If focus returns to OSKV after exit, look for `desktop_requested=true` followed by `state=active` and `approval_result`. Ask for another action without selecting an app manually. Repeat with an external app taking focus naturally and check that Finder is left alone.
- Prepare a send action in the mock form. Change the recipient during review. Verify that the old approval cannot authorize the changed target.
- In a mock window, make an “Empty…” button open a floating confirmation dialog with a click counter. Move the dialog while the model plans. Check for `approval_stale` and a new plan before the dialog prompt. A stable dialog should receive one click after approval. Repeat with a move or a change to the confirmation text while the prompt is visible. The counter should stay unchanged.
- Try the same checks in each language and with the review setting enabled.

## Packaging

`./scripts/bundle.sh --local` builds and verifies a local app. It uses the selected Developer ID identity or ad hoc signing if none is available. `OSKV_SIGN_IDENTITY=-` explicitly selects ad hoc signing. Inspect the build with `./oskv debug --version`.

Running `./scripts/bundle.sh` without arguments creates a ZIP and checksum under `dist/local/`. Distribution signing requires `OSKV_SIGN_IDENTITY`. Notarization is a separate upload through `scripts/notarize.sh`. A local build never submits the app to Apple.
