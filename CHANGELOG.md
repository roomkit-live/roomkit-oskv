# Changelog

## Unreleased

- Typed commands need fewer model requests. The model can plan up to three gestures at once, such as the fields of a form, and mark the last one. OSKV checks the screen after each gesture and asks the model again as soon as something unexpected shows. In our benchmark with Claude Haiku 5.5, ten tasks took 277 requests instead of 364 and about a fifth less time. When a command ends this way, the bar says “Done. Check the result on screen.”
- Try the same for spoken commands with **Settings → Experimental → Faster voice commands**. It is off by default. OSKV stops a series of gestures when it hears you speak.
- Call OSKV on WhatsApp to control the computer from your phone. It answers video calls from the phones you allow, shows the screen and takes spoken requests. Gestures that need approval arrive as a message with two buttons. The bar shows that WhatsApp is in control. This is experimental and off by default: turn it on in **Settings → Experimental**, then link a second WhatsApp account, which WhatsApp can ban. See [WhatsApp calls](docs/whatsapp.md) for the risks.
- Let an AI agent send commands in plain words, through MCP. This is experimental and off by default: turn it on in **Settings → Experimental**, then copy the configuration, which holds an access code, into your agent. OSKV can stay open and refuses an agent without the code. The bar shows **Controlled by MCP** while a command runs. The agent receives the reply and a journal of the gestures sent, with the names of the applications and of the controls clicked when they are known. With `--screenshots`, it can also look at the window in front. Gesture approvals stay on screen, for you only. See [how to add OSKV to your agent](docs/mcp.md).
- The microphone of the computer closes while WhatsApp or an agent is in control, so nothing said near it joins their requests. A call or a command no longer has to wait until you hang up a microphone that only listens. It comes back after the command of an agent, and stays closed after a WhatsApp call.
- On a Mac, the check for deletions and messages also reads check boxes, tabs, pop-ups, text fields, menu titles and Dock icons, as on Linux and Windows.
- When something fails, OSKV now writes the technical cause on its error output, for example a refused screen share or a timeout, even without the debug launcher. The lines start with `OSKV failure` and hold no private content.
- A model reply that OSKV cannot use no longer stops the task at once with “Unexpected response”. OSKV tells the model what was wrong and asks again, twice at most. If that fails, the message says that nothing more was sent and what to try. A reply that marks a deletion, a discard or a message in an unclear way still stops.
- OSKV now tells the model when a gesture or a wait changed nothing on the screen. A model could press the same key or look at the same screen until OSKV paused, for example when Spotlight opened with an earlier search and no results.
- OSKV no longer sends the same click or key twice in a row on a screen that did not change. A form that saves without a message could be saved several times.
- OSKV never types or pastes into a field that hides its text, such as a password field, and no approval can allow it. It stops and asks you to fill it in, then you can ask it to continue. Until now, only the instructions given to the model prevented it. An application must say that the field hides its text: Chrome does not by default on Linux.
- OSKV can fill in a password without showing it to the model. Save it with `oskv secrets add`, in the system keychain or from 1Password, and name the applications where it can be used. The model only gets its name. OSKV asks you each time, then types the value only into a field that hides its text. See [how to use it](README.md#let-oskv-fill-in-a-password).
- When a model goes round in circles, OSKV still withholds the repeated gesture, but it now lets the model try another way or say what blocks it before it pauses with “Repeated gestures return to the same screen”.
- Asking OSKV to hang up while an approval is on screen could be missed with Claude Haiku 5.5, because its answer was cut before the end. OSKV now leaves it enough room.
- When a model proposes several gestures in one reply, a typed command now follows up to three of them and checks the screen in between. A voice command takes the first one.
- After you approve a closure or a deletion, OSKV no longer asks the model to doubt a result that the screen shows.
- Local telemetry and the error output now say why a reply was refused, and telemetry says what OSKV saw after an approved click. Neither holds the content of the reply.
- Claude models no longer stop a task by proposing two gestures at once. OSKV now asks them for one gesture per reply, as it does with OpenAI. This happened often with Claude Haiku 5.5.
- OSKV types a text of more than 1,000 characters in several parts. It stopped with “This gesture is unsupported”.
- On macOS, stopping a long text with a click on the bar no longer reports a keyboard failure or asks you to release keys.
- On macOS, **Repair** now reinstalls the private voice runtime when the voice test fails with complete files. **Retry** kept the damaged runtime and failed again.
- The macOS microphone and screen recording prompts now say that data goes to the provider selected in Settings. They named OpenAI only.
- `scripts/install-gnome-pointer.sh` now updates an installed GNOME extension. It stopped with an error and kept the old path.
- Local telemetry now records the reasoning effort of each model request next to its model and token counts.
- On Linux, local telemetry now goes to `~/.local/state/oskv/telemetry` beside the debug logs, instead of `~/Library/Logs/OSKV/telemetry`. Earlier files stay where they are.
- Local telemetry files now name the build, the platform and whether gesture review was on, so traces from two builds can be compared. `scripts/telemetry.py` still reads older files.
- Windows preview, built from source: typed and spoken requests with desktop control of the primary monitor, gesture approvals and local speech through transcribe.cpp. OSKV stays out of screen captures while a request reads the screen and refuses windows that run as administrator.
- The bar stays the same size while OSKV listens and works. The microphone and hang-up controls stay in place.
- The bar no longer shows the name of the provider, so the command has more room. The provider in use is in **Providers and keys**.
- Click the logo on the bar to open Settings on the first try. Drag it to move the bar.
- Choose Anthropic, Google or OpenRouter alongside OpenAI in **Providers and keys**. Existing OpenAI-compatible profiles remain under **Advanced**. The Cohere row opens local voice setup and shows where audio and transcripts go.
- Search model lists by name or ID. OSKV hides known media generators and lets you set reasoning effort for each connection. **Low** remains the default.
- Estimate new Anthropic requests for Claude Opus 5.6 and Sonnet 5.6, including prompt cache reads and writes. The usage page distinguishes missing rates from missing counters.
- On Linux, an approved send or deletion no longer goes ahead if the shared screen changed during the prompt, for example the recipient. OSKV cancels it and asks you to try again. A playing video has the same effect.
- On GNOME, **Tab** and **Esc** now answer the approval prompt. They used to reach the application underneath unless you clicked the prompt first. A Tab already held when the prompt opens approves nothing.
- On Linux, a click on a control that the application does not name in time now needs your approval.
- On GNOME, OSKV now reads the button that is really under a click, whatever the place of the window. A **Send** or **Delete** button or menu item could be clicked without approval when the model did not announce it.
- On Linux, **Enter** or **Space** on a **Send** or **Delete** button that has the keyboard now needs your approval, also in the middle of a text. OSKV did not know which button that was. It asks too when the application does not answer.
- You can stop OSKV while it types a long text, and the bar keeps responding. What was already typed stays.
- A click made while you are still speaking now passes the same checks as the others. The bar moves off the target instead of cancelling the click, and your next words can take it back until it is sent.
- With several monitors on Linux, the bar and the approval prompt stay on the shared one, next to the target.
- Keep the GNOME voice bar visible when muting or unmuting the microphone. The previous window keeps keyboard focus.
- Support `./oskv debug` on Linux with private timing logs and the command's exit status.
- Unreadable preferences no longer fall back to the defaults, which could send requests to OpenAI instead of the selected provider and overwrite saved instructions. OSKV sends and saves nothing until you read the file again or reset it. A reset keeps a copy.
- OSKV no longer reads `OPENAI_API_KEY`. Save the key in **Providers and keys**. An unavailable keychain is now reported as such instead of as a missing key.
- On scaled GNOME displays, clicks and scrolls now reach the point shown by OSKV. After a verified dock click, OSKV waits for the application to appear before planning the next gesture.
- Keep the Linux pointer halo out of target checks during repeated scrolls. Request one fresh plan if the model proposes an unsupported key for scrolling.
- Voice stops now work with an explanation (“Stop, not that one”), after an unfinished sentence and with “wait”. Taking back a request cancels its early click. With no task running, “arrête de…” is sent as a command.
- A failed microphone or speech model no longer cancels a typed task. A spoken task still ends with the call.
- Add named OpenAI-compatible connections with Keychain tokens, searchable RoomKit model discovery and a model selection per connection.
- Share the RoomKit client across voice previews and commands in the same call to avoid repeated Keychain prompts.
- Keep displayed voice replies intact across follow-ups so contact details in the middle of an answer stay available when switching apps.
- Keep overlapping views when scrolling toward a target. Recheck the page before a second reversal and pause if the same back-and-forth continues.
- On macOS, the Settings header follows the pointer while you drag it. Hover over the six dots to see how to move the window.
- Validate typing and key presses against the focused floating panel so unrelated desktop changes do not block Spotlight searches.
- Request one fresh plan when a scroll is rejected before delivery. Log signed line counts and display bounds to diagnose incorrect proposals.
- Linux desktop control uses the same typed and spoken requests and gesture approvals as macOS. Grant access in General settings through the system portal.
- On GNOME, a changing window no longer cancels clicks on a dock button that OSKV can verify through accessibility.
- The optional OSKV Pointer extension for GNOME Shell 50 keeps the halo aligned over native Wayland windows.
- Route macOS mouse and keyboard input through the embedded Rust Cua Driver 0.84.1 adapter in RoomKit Tools. Voice and typed commands share the same gesture definitions, bounds and delivery path.
- Fixed hovering over context menus such as **Options** in the Dock when the window behind the menu is scrolling.
- Linux now supports typed and spoken questions with streamed replies. RoomKit transcribes speech locally using Cohere Transcribe 2.0 Nano.
- With X11 or XWayland, the Linux bar opens at the top center of the screen and stays above other windows.
- Linux and macOS share the white reply bubble, pointer badge and automatic scrolling. Floating replies that would cover the input appear in the middle of the screen. On native Wayland or without X11 compositing, replies appear below the bar.
- On macOS and Linux, the halo follows the mouse independently of the reply. If XWayland stops reporting the mouse position, the halo disappears until tracking resumes.

## 0.2.0 - 2026-12-20

**OSKV 0.2.0** adds ChatGPT sign-in, guided voice setup and context menus on the Mac.

### What changed

- Sign in with ChatGPT from **Providers and keys** and load the models available to your account. You can still use an OpenAI API key. OSKV uses the ChatGPT connection until you sign out, even if it expires.
- Download the optional speech model during onboarding or in **Settings → Voice input**. OSKV sets up the runtime, shows progress and verifies the model without opening the microphone. You can cancel, retry or type while setup runs.
- Bring the browser or System Settings in front of OSKV during setup. Drag the top of Settings to move it.
- Ask for a right-click or a 650 ms long press to open a context menu, including on the Dock. Both gestures wait for the final voice command.
- OSKV rechecks dialogs before showing an approval request and recognizes short “Empty…” button labels in English and French. If the target changes, the previous approval cannot authorize a new click.

### Install or update

Download `OSKV-0.2.0-macos-arm64.zip` below, quit any running copy, unzip the archive and move **OSKV.app** to Applications. The app is signed with Developer ID and notarized by Apple. Requires **macOS 14 or later on Apple silicon**.

### Before using desktop control

Choose a compatible model and grant Screen Recording and Accessibility access. Access to the default `gpt-6.1-terra` model depends on your account. API key usage may incur separate charges.

Speech recognition runs locally and requires about 2.1 GB for the model plus the runtime. You can type without installing voice support. OpenAI receives screen images, requests, recent context and voice transcripts, which may include partial phrases. Move private information off the main display, keep gesture review enabled and supervise actions. Stopping a task cannot undo input already sent.

[Setup guide](https://github.com/roomkit-live/roomkit-oskv/tree/v0.2.0#readme) · [Model access and voice troubleshooting](https://github.com/roomkit-live/roomkit-oskv/blob/v0.2.0/docs/models.md)

## 0.1.0 - 2026-12-20

**OSKV's first public release for Apple silicon Macs** · [Watch the demo](https://www.youtube.com/watch?v=Q_CG8JzaxTs) · [Project website](https://www.roomkit.live/oskv/)

- Type a request or speak in English or French. Speech recognition runs locally and is optional.
- Review each gesture next to its target. Press **Tab** to approve or **Esc** to cancel. Interrupt a task by saying “stop” while voice is active.
- Choose a planning model, install voice support and check the recognizer without opening the microphone.
- Find new releases in **Settings → About → View releases**. To receive notifications, select **Watch → Custom → Releases** on [GitHub](https://github.com/roomkit-live/roomkit-oskv).

### Install

Download `OSKV-0.1.0-macos-arm64.zip` below, unzip it and move **OSKV.app** to Applications. The app is signed with Developer ID and notarized by Apple. Requires **macOS 14 or later** on Apple silicon.

### Before using desktop control

You need an OpenAI API key, a compatible model and macOS Screen Recording and Accessibility permissions. API charges may apply. OSKV sends screen images, requests, context and voice transcripts to OpenAI. Move private information off your main display. Keep gesture review enabled and supervise actions. Stopping a task cannot undo input already sent.

Voice setup requires a separate model download (about 2.1 GB). You can type without installing it. See the [setup guide](https://github.com/roomkit-live/roomkit-oskv/tree/v0.1.0#readme) for details.
