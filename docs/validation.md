# Validation

## Automated checks

Run from the OSKV root. The ordinary tests use mock devices, synthetic frames and RoomKit model events. They require no credentials.

```sh
make all
make deny
```

The Anthropic and Gemini tests use loopback servers to check catalogue requests, synthetic screenshots and streamed tool calls. To check the live public OpenRouter catalogue without sending credentials or screen content, run `cargo test --locked openrouter_public_catalogue -- --ignored`.

For local speech tests, install the voice files as described in [model setup](models.md). Use a synthetic phrase of at least two seconds in mono, little-endian signed PCM16 at 16 kHz. These tests exercise recognition across two utterances, cancellation and the speech detector without a live microphone.

```sh
OSKV_TEST_PCM=/absolute/path/to/phrase.pcm cargo test --locked --bin oskv -- \
  --ignored roomkit_streams_before discarded_final_cannot_become synthetic_speech --test-threads=1
```

## Linux desktop control

Run `./scripts/test-linux-desktop.sh` on Ubuntu with GNOME Shell 50, XWayland, PipeWire, WirePlumber, xdg-desktop-portal-gnome, dbus-run-session, Python PyGObject, AT-SPI and GTK 3. The script runs a private headless compositor, session bus, portal and test app. It handles one consent dialog, restores the grant, checks that returning focus twice keeps the bar on top without a GNOME attention banner, validates live capture, clicks a GTK button, types accented text, uses Control+A and closes the portal. It stops in the middle of a long text and checks that no key stays down, sends a click proposed before the end of a sentence, and checks the name of a focused button before **Enter** and **Space**. It also edits a field after a gesture was planned and checks that the review refuses it, stops the application from answering accessibility requests, checks the names read in a floating dialog and in its open menu, and gives the keyboard to the bar as the approval prompt does. No account or audio hardware is required.

With Ubuntu Dock installed, the test also changes a maximized window while targeting a launcher. It checks that a different button identity cancels dispatch and the original button launches the test application. Run `./scripts/test-linux-desktop.sh --chrome` with Google Chrome installed to use a disposable browser profile. The test reads the scroll position from the background color of a focused local page. Only scrolling inside the lower-right pane updates the position. It checks two downward scrolls followed by one upward scroll.

Run `OSKV_TEST_SCALE=2 ./scripts/test-linux-desktop.sh --chrome` with `python3-dbus` installed to repeat the same checks at 200%. Only the private virtual monitor changes scale.

Run `./scripts/bench-linux.sh` in the same environment to check the planner benchmark harness. It runs every benchmark task with a scripted planner, so no account or key is needed, and prints a verdict for each. See [benchmark](benchmark.md).

On GNOME, focus a text editor, start `./oskv debug` and click the waveform. Mute and unmute several times. Check that the bar stays visible, the editor retains keyboard focus and the log shows no remap during those clicks. Hang up, click the command field and verify that it accepts typing. Close OSKV and check the exit status in the log printed at startup.

For a manual test, use an isolated desktop. Open `./oskv settings` with a test account. Refuse sharing and check that a typed request stays in the bar. Grant both access types under General and repeat. Ask OSKV to click a button and type in a disposable document. Repeat by voice with the [Linux model](models.md#speech-on-linux). Verify the approval prompt with **Review every gesture**, interrupt a gesture with Esc and stop sharing in GNOME. Verify that the next request points back to permissions. The offline demo must never request access.

Check the approval prompt on GNOME with a mock form that has a recipient, a draft and a send button. Ask OSKV to send it.

- Turn off **Review every gesture**, make the window float and ask OSKV to click the send button without saying that it sends. Expect the prompt. Repeat with a button that has another name and expect no prompt.
- Press and release Tab without clicking the prompt first. Expect one click on the button. Repeat with Esc and expect none.
- Hold Tab while the prompt opens, then release it. Nothing should be sent.
- Type a sentence with a few Tabs in a text editor on a Mac while the prompt opens. Nothing should be sent until you stop typing for half a second and press Tab again.
- Change the recipient from a script while the prompt is visible, then press Tab. Expect a cancellation that mentions the shared screen.
- Play a video next to the form. Expect the same message and no prompt.
- With two monitors, share the one on the right. The bar and the prompt should appear there, next to the target.

To check unreadable preferences, start OSKV with a temporary `XDG_CONFIG_HOME` that holds an invalid `oskv/preferences.json`. The panel must show its path and the bar must refuse to send. Correct the file and choose **Read again**. Damage `providers.json` and choose **Reset**. Verify that a copy remains, the other file is unchanged and **Providers and keys** opens.

To check that a typed command can refer to the previous one, prepare two files with similar names and type “Open the report”. If OSKV asks which one, type “The second”. It should open that file. Type the same words after five minutes, or after choosing another provider: OSKV should no longer know what they refer to.

## Approval in full screen on a Mac

Turn on **Review every gesture**. Put a browser in full screen on a page that has a button, open the microphone with the shortcut and ask OSKV to click it.

- The prompt should appear over the page, next to the button, with the pointer of OSKV on it. The browser keeps the keyboard and stays in full screen.
- Press Tab once the key in the prompt is no longer gray. Expect one click. Repeat with Esc and expect none.
- Leave full screen. The bar should be where it was.
- Repeat on an ordinary second desktop.

Then turn off **Review every gesture**. Select a note in the list of Notes and ask OSKV to press Backspace: expect the prompt, and decline it. Ask it to erase the last letter of a text: expect none.

## Faster voice commands

Open a local form with a few text fields and a button that shows how often it was pressed. Turn on **Faster voice commands** in **Settings → Experimental**, turn off **Review every gesture** and turn on local telemetry.

- Ask for two fields and the button in one sentence. Expect one press of the button.
- Ask for three fields, and say another value for the last one while the first is being typed. The later gestures should wait, and the last field should hold the new value.
- Say “stop” during a series. Nothing more should be sent.
- Correct yourself before the end of a sentence. Only the corrected value should be typed.

`python3 scripts/telemetry.py --timeline` shows `plan.stop.speech` when speech stopped a series. Repeat with the setting off to compare the times.

## Memory between screens

Open a local page that shows a number, with a link to a second page that has a text field and does not show the number. Turn on **Memory between screens** in **Settings → Experimental** and turn on local telemetry.

- Type “Enter this number on the next page”. The field should hold the exact number.
- Do the same by voice.
- Start another command that asks for the number without showing it. OSKV should not know it, unless a reply gave it.

The trace should have an `llm.memo` event and must not hold the number. Repeat with the setting off: OSKV should say that it does not know the number, or go back to read it.

## WhatsApp calls

`cargo test --locked whatsapp_offers -- --ignored` asks WhatsApp for a pairing code and links nothing. The other tests replace the phone and the network.

Use two test accounts and an isolated desktop. Follow the [setup](whatsapp.md#set-it-up), then check:

- Call from an allowed phone. The screen should appear within a few seconds, upright, with small text readable when the phone is held sideways.
- Turn the phone sideways, then upright, with its camera on. Within a second, the four corners of the screen should be visible both ways, on an iPhone and on an Android phone.
- Start listening at the computer, then call from the phone. The microphone indicator of the system should go out, words said near the computer should do nothing, and the microphone should stay closed after the call.
- Look at the bar during the call and during a task. It should show **Controlled by** and the WhatsApp logo, then nothing after the call.
- Turn off **Control from WhatsApp** in **Settings → Experimental** during a call. The call should end and the WhatsApp page should disappear. Turn it on again and expect the same linked account.
- Leave the screen still for two minutes. The video should stay up without a warning on the phone, and the next change should show at once.
- Ask for a gesture with **Review every gesture**. The message should arrive with both buttons. Approve one, cancel one and let one expire. Press an old button and expect nothing.
- Mute the phone for ten seconds during a call, unmute it and speak. The call should continue.
- Hang up on the phone during a spoken task. The task should stop. Repeat with **Hang up** on the bar and expect the call to end on the phone.
- Call from another phone, with audio only, and during a local voice call. OSKV should not answer.
- Call from two phones that are not allowed. The page should show both with the time of their calls, the first one on top, and drop each after five minutes.
- Use **Call** in Settings, decline on the phone, then answer a second call. Let a third one ring: OSKV should hang up after a minute, the phone should stop ringing and a call from it should then work.
- Remove OSKV under **Linked devices** on the phone. Settings should offer a new code.
- Link again, turn off **Answer video calls**, remove OSKV on the phone, then choose **Unlink**. The page should say that WhatsApp did not confirm, and **Forget** should bring back the code.
- Choose **Unlink** without a network. The account should stay, with **Forget** and **Cancel**, and come back online with the network.

## Commands from an agent

The automated tests replace the agent and send no input. [Connect a real one](mcp.md), then check:

- Send a command with **Control from an agent (MCP)** off. The agent should learn what to turn on, and nothing should happen on screen. Turn the option on, return to the bar and send it again without connecting the agent again.
- Choose **New code** and send a command. The agent should learn that its code is no longer valid. Copy the configuration into it again and expect the next command to work.
- Start listening at the computer, stay silent, then send a command. The microphone indicator of the system should go out during the command and come back after it. Speak and press the microphone shortcut meanwhile: nothing should be heard.
- Ask for a short note in a text editor with OSKV open. The bar should show **Controlled by MCP** until the reply. The journal should name the application and the buttons clicked.
- Ask for a long text and stop it from the bar, then refuse an approval. The agent should learn of both and receive the gestures already sent.
- Quit the agent. An OSKV that you opened should stay. Quit it, connect the agent again and send a command. OSKV should open, then close with the agent.
- Let the agent open OSKV, then quit OSKV. The agent should stay connected, and its next command should open OSKV again.
- Let the agent open OSKV, start listening and quit the agent. OSKV should stay open and keep listening.

## Windows desktop control

Two automated tests need a live desktop with a taskbar. In a RoomKit Tools checkout, `cargo test --locked --manifest-path adapters/foreground/Cargo.toml -- --ignored under_an_overlay` checks that a control can be read under the halo of its host. Here, `cargo test --locked -- --ignored the_model_does_not` checks that the pointer is visible but absent from OSKV’s captures. Use an isolated Windows 10 2004 or Windows 11 account and run `.\oskv.cmd debug` in PowerShell or `./oskv debug` in Git Bash so the timing log records each step. Minimize that terminal before a request.

- Open `./oskv settings` with a test account. **General → Windows permissions** should show both rows as **Allowed**. The offline demo must still send no input.
- Ask OSKV to click a button and type accented text in Notepad. Repeat by voice with the [Windows model](models.md#speech-on-windows). Check the pointer lands on the target at 100%, 150% and 200% display scale.
- Ask for Control+A in Notepad with **Review every gesture**. Approve with Tab without clicking the prompt, then repeat with Esc and expect no input. Hold Tab while the prompt opens and release it. Nothing should be sent.
- Click the bar during a task. The keyboard should return to Notepad before the next gesture.
- Ask OSKV to open an application from the taskbar. Expect a click on that button and a fresh plan once the window appears.
- Start a screen recording or a meeting share during a request. OSKV's windows should be missing from the recording during the request and visible again after it.
- Open an elevated PowerShell and ask OSKV to type in it. Expect the administrator message and no input.
- Move the mouse during a gesture and expect the gesture to stop. Hold Shift and expect the same.
- With two monitors, check that the bar and the prompt stay on the primary monitor and that the halo follows the mouse on both.
- With two monitors at different scales, one of them on the left of or above the primary one, turn on **Work on every screen** in **Settings → Experimental**. Repeat the following with the monitors at the same size and scale.
  - Click a window on the second monitor, then ask OSKV to click a button in it. The bar should go to that monitor, and the click should land on the button.
  - Ask for a gesture with **Review every gesture**. While the prompt is open, move the window to the other monitor with the mouse, then approve. Expect no click.
  - Ask OSKV for something that opens a dialog or a window on the other monitor. It should go on there.
  - Start with the mouse on the monitor that OSKV does not control. The pointer should reach the target without the error “Pointer movement interrupted”.
  - Click the empty desktop, then ask for an application. OSKV should look at the primary monitor.
  - Turn the option off. OSKV should only look at the primary monitor again, whichever window is active.
- In Settings, open the telemetry folder. Explorer should show `%LOCALAPPDATA%\RoomKit\OSKV\data\telemetry`.

## Pointer and reply checks

- In `./oskv demo`, type a short request, press Enter and approve with Tab. With the mouse over the input, expect a centered reply and the bar back at its original position. Dismiss it with Esc. Repeat with the mouse well away from the bar. Check that the reply stays at that position when you move the mouse. In both cases the system pointer should stay where you left it.
- On macOS and composited X11, start simulated listening and move the mouse across the input and away. Check that the cyan halo surrounds the tip of the system cursor. Repeat during a reply, including over its text. Only the halo should follow the mouse.
- On GNOME with XWayland, move from the OSKV bar to a native Wayland window and back while listening. If the mouse position is unavailable, the halo should disappear and resume at the new position on return. A reply already on screen should stay put. A new reply should open centered while the position is unknown.
- On macOS and composited X11 or XWayland, check near the corners at normal and high display scales. Click a harmless control behind the bubble. It should receive the click. The overlay should never acquire focus.
- Try a reply longer than four lines. Check the newest line remains visible, the bar stays put as the text grows and the bubble eventually disappears. With reduced motion enabled, restart and check the text appears without the typewriter effect.
- On native Wayland or X11 without compositing, confirm the same text and badge appear below the input. No second window should open.

## First run on macOS

Use a clean macOS account with no adjacent RoomKit checkouts. Run `./oskv demo` before adding credentials. Verify that you can approve or cancel a simulated request. Check that typing works without a speech installation. Change the model, restart, verify the saved ID and confirm that a temporary `OSKV_MODEL` takes precedence without replacing the preference.

In **Providers and keys → OpenAI**, start a ChatGPT sign-in and cancel it before granting access. Check that the next attempt opens a fresh browser session. Check that the browser can cover Settings and that dragging the header moves the window. With a test account, grant plan access, load the catalog, select a compatible model and restart. Check the connection persists. Test declined plan access with an API key present. OSKV should require reauthorization or explicit sign-out before it can use the key. Check sign-out clears the local registration and restores the key path.

On a clean Apple silicon Mac without uv, start [voice setup](models.md) from **Providers and keys → Cohere**. Confirm that no files download until you choose the action. Close Settings, type a command, then open **Voice input**. Cancel during the download and restart it. Verify that the model loads with microphone access still denied and that the first recording requires an explicit start. Try the offline check again with the installed files. Confirm that a broken custom path reports a setup problem without writing into it.

## Supervised checks on a Mac

Use a disposable document and a local mock form. Real sessions send screenshots to the configured provider and can operate the desktop.

- Launch the local bundle with `./oskv debug`. Check for `OSKV input · driver=cua-driver-rs/0.84.1` and verify that no separate driver process is required.
- Scroll down and up on a long page. Check that the signed line count is positive for down and negative for up. An invalid scroll may trigger up to two fresh plans before dispatch. Verify that rejected proposals never move the pointer.
- Ask for a target farther down the page. Allow a correction after an overshoot. A second reversal in the same window should log `replan reason=ScrollReversal` without moving the pointer. A fresh spoken instruction can change direction.
- With Finder active and no Finder windows, leave a scrolling log visible in the background. Ask OSKV to open Spotlight and search for Calculator. Once the panel settles, check for `keyboard_panel=true` and confirm the query appears only in Spotlight. With gesture review enabled, dismiss the panel while a keystroke awaits approval. A change of keyboard owner must invalidate the gesture.
- Ask for a text of several hundred characters in the disposable document and stop the task in the middle. Check that the typing ends at once, that what was typed stays and that no key is held.
- Open a disposable browser tab with a shortcut, then enter a test query. Confirm the query appears once and all modifiers are released. If input is interrupted, check `OSKV input · failed` for the rejection reason. The log should omit the typed text.
- Ask for a right-click on an identifiable Dock icon. Check the menu opens without launching the application. With a window scrolling behind the menu, hover over Options. Check that the move logs `panel=true` and the next image shows the submenu. Dismiss it without changing the Dock. Repeat with an explicit long press. Check that a stop during the hold releases the button and sends no further selection. Confirm that neither gesture executes on partial speech.
- Open a blank board in Freeform and ask “draw a house with a round sun”. With **Review every gesture**, one prompt should name the number of strokes. Check that the lines are straight, that the sun is round, that lines which meet are all drawn and that nothing is moved or selected. Ask for another figure and press Esc in the middle of a stroke, then do it again and move the mouse. The drawing should end at once, and the button should be up: move the pointer and check that no line follows it. Ask for a drawing while the selection tool is active: OSKV should choose a pen first. Repeat in Paint on Windows. In a drawing application on Linux, end the stroke with the stop control instead.
- Keep a terminal in front with a log that scrolls without end, for example `while true; do date; sleep 0.1; done`. Ask OSKV to open another application, then come back to the terminal and ask it to open a new window. The first command should log no `retry reason=Content` when the model uses Cmd+Tab or Cmd+Space. The second should log one `replan reason=Content`, then send the same key. Neither should end with “Window content keeps changing”. Opening an application from Spotlight should log no `retry reason=Window` for the text or for Return.
- Repeat a command while the computer is busy, so that `capture_ms` is above 350 in the log. The time between `gesture` and `checking` should stay under two captures, without “No recent image”.
- During a task of several steps on a Mac, let another program open by itself, for example with `sleep 15; open -a Calculator` in a terminal. The log should show `setback reason=Front`, and the task should come back to its application and finish. Do it again and click another application yourself: the task should end with “Active application changed”. Do both while an approval for a message is on screen: nothing should be sent, and the task should end.
- Ask for a search in a browser, such as “search for the weather in Paris”. The text should appear in its field without `replan reason=InvalidText` in the log, and the model should press Return on its own. If the line still appears, `why=` names the fault and never holds the text.
- Ask for something that takes a page a few seconds to load. `observed` should come once the page is still, or after 1.5 seconds at most, and a page that loads in one go should take one wait instead of several in a row.
- Target a menu bar item while a background window scrolls. For `system_item=true`, background motion alone should allow the click. Changing the item under the pointer must invalidate it.
- Refuse the Linux sharing dialog, or turn off Screen Recording on macOS. Check that one `OSKV failure` line names the step and the cause, also without `./oskv debug` on Linux.
- Check `front` and `keyboard` in the debug log. These process IDs can differ. If capture stops, look for `no_foreground`, `foreground_changed`, or `capture_failed`. A `post_input_timeout` should leave the microphone ready for the next command.
- Give a multi-step request, correct the tab, then refer to it in the next turn. Verify that later instructions take priority.
- Ask for a fictional contact's details, with an email address in the middle of a reply longer than 192 characters. Switch apps and ask for a draft addressed to that contact. Verify the exact address, including any plus tag, without reopening the source. Do not send the draft. Mute and resume with the source and draft hidden. Verify that the old address is no longer available.
- Interrupt a long task with “no, not that one, stop”, then with “stop it”. Neither should start another command.
- During a voice task, say “no, the second one” while OSKV prepares a click. The first click should not happen, and the log should have `replan reason=NewInstruction`. Do the same while it prepares a text, then with a sentence of about fifteen seconds: nothing should be sent before its end.
- During a voice task, say “close the window once you are done”. The task should go on, then close the window. Say “close the window” alone: the task should end at the end of the sentence, and the window should close.
- Play a song with vocals next to the microphone for a minute during a voice task. The microphone should stay open. The task can wait while OSKV hears words, for 30 seconds at most, then it should go on. Stop the music and give a command: OSKV should hear it.
- With the microphone open, suspend the recognizer of OSKV, say a sentence and wait for ten seconds. The bar should ask you to say it again, with the microphone still open. Resume it and give a command: only that command should run. Do it again without resuming the process: listening should end after 30 seconds. On a Mac, the recognizer is the Python process that `pgrep -P` lists for the process ID of OSKV: use `kill -STOP` and `kill -CONT` on that ID only, since other applications can run the same model.
- Interrupt a long task with “stop”. Check that pending input and queued work disappear while the microphone stays open. Repeat with a request to close the window. Verify that the new instruction takes over.
- Enable gesture review. Check the prompt near each screen edge. The action and target should remain readable. With the external app focused, press Esc, then let a second request expire. Neither attempt should produce input. Outside review, Tab should move focus normally.
- Request a discard on a disposable document. Hold Tab before the prompt opens and release it. Nothing should happen. Press and release Tab again. Verify one click on the original target, no focus traversal and the resulting window state. Repeat with the clickable Tab key on the prompt.
- Quit an app with an unsaved disposable document. Check for `quit_dialog` and a fresh image. Approve the discard once. If focus returns to OSKV after exit, look for `desktop_requested=true` followed by `state=active` and `approval_result`. Ask for another action without selecting an app manually. Repeat with an external app taking focus naturally and check that Finder is left alone.
- Prepare a send action in the mock form. Change the recipient during review. Verify that the old approval cannot authorize the changed target.
- In a mock window, make an “Empty…” button open a floating confirmation dialog with a click counter. Move the dialog while the model plans. Check for `approval_stale` and a new plan before the dialog prompt. A stable dialog should receive one click after approval. Repeat with a move or a change to the confirmation text while the prompt is visible. The counter should stay unchanged.
- On a screen larger than 2,560 × 1,440 points, or with a Claude model before 4.7, ask for a click on a small control near the bottom right corner. The pointer should stop on it.
- Turn off the network, then send a command. Turn it on again within 3 seconds. The command should go on. Repeat with the network off: expect the connection message after about 4 seconds. Press Stop during the wait. It should end at once.
- Try the same checks in each language and with the review setting enabled.

## Packaging

`./scripts/bundle.sh --local` builds and verifies a local app. It uses the selected Developer ID identity or ad hoc signing if none is available. `OSKV_SIGN_IDENTITY=-` explicitly selects ad hoc signing. Inspect the build with `./oskv debug --version`.

Running `./scripts/bundle.sh` without arguments creates a ZIP and checksum under `dist/local/`. Distribution signing requires `OSKV_SIGN_IDENTITY`. Notarization is a separate upload through `scripts/notarize.sh`. A local build never submits the app to Apple.

### Linux and Windows downloads

`./scripts/package.sh` builds them in `dist/`, on Linux or in Git Bash on Windows. CI does the same for each commit on `main`. Try the files that a release will offer on computers without Rust or the development libraries.

- On Ubuntu, install the `.deb` with `sudo apt install ./OSKV-*.deb`. Open **OSKV** from the applications and expect its icon in the dock. `apt remove oskv` should remove the program and the pointer extension.
- Unpack the `.tar.gz` on another distribution and run `./oskv demo`.
- Unzip the Windows ZIP and open `oskv.exe` from Explorer. No terminal window should stay behind OSKV. Run `.\oskv.exe --version` in PowerShell and expect the version in that window.
- On each system, download the speech model, run **Test voice** and send one typed and one spoken request.
