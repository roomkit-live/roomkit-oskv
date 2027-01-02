# Changelog

## Unreleased

- On Windows, OSKV can work on all your screens: turn on **Work on every screen** in **Settings → Experimental**. It then sees and controls the screen that shows the active window, one at a time, instead of the main one only. It is off by default, because your provider then receives images of any of these screens. If the active window changes screen after OSKV planned a gesture, the gesture is dropped. This has not been tried on a real PC with several monitors yet.
- On a Mac, an approval prompt now appears over an application in full screen, and on whichever desktop you are. It stayed on the desktop of the bar, out of sight, while **Tab** could still approve it. OSKV also ignores **Tab** and clicks whenever the prompt is not visible. The pointer and the replies of OSKV show in full screen too.
- On a Mac, **Backspace** now needs your approval when the keyboard is not in a text, even with **Review every gesture** off. In a list or on a canvas, such as in Mail, Notes or Freeform, this key deletes what is selected. Erasing characters in a field or an editor still needs none.
- An approval prompt that opens while you type can no longer be approved by the Tab that you were about to press. **Tab** and a click count once the prompt has been on screen for half a second, and on a Mac once you have stopped typing for as long. Until then the key in the prompt is gray. **Esc** cancels at once.
- On Linux, a message from another program in the session can no longer cut OSKV off from the screen sharing portal, the keyring or the accessibility bus (RUSTSEC-2026-0724, RUSTSEC-2026-0740, RUSTSEC-2026-0752).
- The examples in the empty fields of the settings are now gray, so they no longer look like text that you typed. The interface uses egui 0.38.

## 0.4.0 - 2026-12-27

**OSKV 0.4.0** can draw freehand, understands a typed command that refers to the one before it, and no longer gives up when the connection drops for a moment or a window keeps moving. It is available for Mac and Linux and, as a preview, for Windows.

### Drawing and follow-ups

- OSKV can draw freehand in an application such as Freeform or Paint: “draw a cat”, “write my name by hand”. The model chooses a pen, then sends the strokes of the figure, straight or curved, and the pointer follows them with the button down. One approval covers the strokes sent together. **Stop** ends the drawing in the middle of a stroke and releases the button. On a Mac and on Windows, so do Esc and moving the mouse. A stroke stays in one window. On Linux OSKV cannot check that, since it does not know the windows. This does not add drag and drop.
- A typed command now comes with the exchanges before it, as a spoken one does. You can answer “The second” when OSKV asks “Which file?”. OSKV keeps up to eight exchanges in memory, together with those of the open microphone. It forgets them five minutes after the last command, when the microphone closes, and when you change the provider, its model or the ChatGPT account. Commands from an agent still stand alone, and nothing passes between the bar and a phone on WhatsApp.

### Steadier commands

- A lost connection or a busy provider no longer ends a command at once. OSKV asks again after 1 second, then after 3 more, on a new image of the screen. Nothing is sent twice, and **Stop** works during the wait. A refused key, a missing model or a request lost after more than 15 seconds still stops the command.
- A window in front that keeps moving, such as a terminal with a log or a page with a video, no longer stops every command with “Window content keeps changing”. OSKV asks the model once more, on a new image, and sends the gesture if the answer is the same. On a Mac, Cmd+Tab and Cmd+Space leave such a window at once. A click still needs its target to be unchanged, and a message or a deletion still needs the exact content you approved. On Linux, the screen is shared as a whole and this limit remains.
- A command no longer ends because of something that has nothing to do with it. When another program comes to the front on a Mac, a capture of the screen fails for a moment, or a target moves just before the click, OSKV looks at the screen again and goes on, five times at most in a command. It still stops at once when you change the application yourself, and never plans a message, a deletion or a password again after such an incident. On Linux and Windows, a change of application still ends the command.
- A window or a target that changes while the model is planning gives it four other tries instead of two. A gesture that needs your approval keeps two.
- A gesture with a wrong argument, such as a click outside the image or an unknown key, no longer ends the command at once. The model hears what was wrong and can correct it twice. One that would delete or send something still ends the command.
- Commands lose less time to texts that OSKV refuses. When the model ends a text with a line break or a tab, OSKV types the text without it, and the model presses the key in its next step. Before, the whole text was refused and asked for again. Nothing is submitted without the usual checks.
- When the model waits for a page to load, OSKV asks it again once the page is still, instead of at the first change.
- Opening an application from Spotlight takes fewer model requests. OSKV waits until the panel keeps its size before it asks for the next step, instead of planning on an image that is about to change.
- Gestures no longer hang for several seconds on a busy computer. When a capture of the screen took more than 350 ms, OSKV found its own image too old as soon as it was ready, and waited for a faster one, up to the error “No recent image”. It now counts the age of an image from the moment it is ready.
- A long reply of the model, such as a drawing with many strokes, no longer ends the command with “Response interrupted”. Claude, Gemini and OpenRouter can now answer with 16,000 tokens instead of 1,024, and every model has 90 seconds to finish instead of 35. If a reply is still too long, nothing in it is sent, and OSKV asks the model for a shorter one.
- For OpenRouter and for your own OpenAI-compatible server, **Longest reply** in the settings of the connection sets how many tokens the model can write: 1,024, 4,096, 8,192 or 16,000. Your own server starts at 1,024, as before.

### Claude models

- Clicks land where Claude points on a large screen. Claude shrinks a large image before it reads it and gives coordinates for its own copy, so clicks fell short, more so toward the right and the bottom. OSKV now sends an image that Claude keeps as it is and converts the coordinates. This affected models before Claude 4.7 from 1,440 × 900 points, a usual laptop screen, and later ones above 2,560 × 1,440. It also applies to Claude through OpenRouter.
- Commands cost less with a Claude model connected through Anthropic: about 16% less with Opus 5.6 or Sonnet 5.6 and 12% less with Haiku 5.5, estimated from the token counts of 1,765 past requests. OSKV no longer pays to keep each image of the screen in Claude's cache, where nothing read it again. The model receives the same content.

### Approvals

- An approval now starts with the gesture that OSKV is about to send, the control under it and the application, such as “Press cmd+return in Mail”. What the model says it leads to comes below. Before, only the description written by the model was shown for a deletion, a discard or a message.
- More buttons need your approval even when the model does not report them: “Send (Ctrl+Enter)”, “Move to Bin”, “Delete 3 messages”, and buttons that pay, order or publish.
- On a Mac, a control that a busy application does not name in time now needs your approval, as on Linux and Windows. Before, OSKV treated it as a control without a name and clicked in automatic mode.

### Voice

- What you say while the model prepares a gesture now counts before that gesture. OSKV lets you finish your sentence, then asks the model again with your words instead of sending the click, the key or the text it had prepared. A noise without words holds it for eight seconds at most. Before, only a scroll was dropped.
- “Stop” works after other words, as in “No, not that one, stop!”, and “stop it” or “cancel that” no longer starts a new command.
- “Close the file once you are done” no longer ends the current task. OSKV used to stop at “close the file”. It now waits for the end of the sentence, and sends nothing meanwhile. “Stop” still acts at once.
- Thirty seconds of sound without a pause, such as music, no longer closes the microphone and cancels the task. OSKV ignores that sound, says so, and listens again after a short silence.
- A sentence that is not transcribed in time, on a very busy computer, no longer closes the microphone and cancels the task. OSKV asks you to say it again and keeps listening. A “Stop” that comes late still stops the task. Listening ends only after 30 seconds without a reply.

### WhatsApp calls (experimental)

- OSKV no longer logs in to WhatsApp again every 30 seconds after a refusal, which could get the account banned. It says why it stopped and waits for **Try again**. It still reconnects by itself after a network problem.
- An unanswered WhatsApp call now shows its time, stays on the page for five minutes and no longer hides the one before. Before, a call from a stranger took the place of yours, and **Allow** could give that phone control of the computer.
- A WhatsApp call from the computer that nobody answers ends after a minute. Before, it could keep the line busy and block voice, agents and calls from your phone.
- When WhatsApp does not confirm **Unlink**, OSKV goes back online instead of staying offline with **Answer video calls** on. **Forget** then deletes the keys on this computer, for an account that the phone removed already.
- WhatsApp uses a newer revision of its client, which fixes message retries and the sound of some calls. The first connection adds a table to the database of the linked device.

### Commands from an agent (experimental)

- Quitting an OSKV that an agent opened no longer disconnects the agent. Its next command opens OSKV again. Before, you had to reconnect the agent.
- When an agent leaves, the OSKV that it opened stays open if you have used it. Before, it closed even during a call or while you were speaking.
- An agent is no longer told that no gesture was sent when OSKV ends in the middle of its command. It is told to look at the screen first.

### Experimental, off by default

Turn it on in **Settings → Experimental**.

- **Memory between screens** lets the model write down what it reads for a later step of the same command, such as a number to enter on another page. Without it, the model sees only the current screen and the list of past gestures. OSKV forgets these notes when the command ends. Each request is a little longer, and no measurement shows yet how often this helps.

### Install or update

Quit any running copy, then take the download for your system below.

- **macOS 14 or later on Apple silicon**: unzip `OSKV-0.4.0-macos-arm64.zip` and move **OSKV.app** to Applications. The app is signed with Developer ID and notarized by Apple.
- **Ubuntu 24.04 or later, or Debian 13**: run `sudo apt install ./OSKV-0.4.0-linux-x86_64.deb`, then open **OSKV** from your applications. For another distribution, unpack `OSKV-0.4.0-linux-x86_64.tar.gz`. See [what Linux needs](https://github.com/roomkit-live/roomkit-oskv/tree/v0.4.0#linux-desktop-control).
- **Windows 10 version 2004 or later (preview)**: unzip `OSKV-0.4.0-windows-x86_64.zip` into a folder that you keep and open **oskv.exe**. The program is not signed, so Windows can show a warning. [Check the download first](https://github.com/roomkit-live/roomkit-oskv/tree/v0.4.0#windows-desktop-control).

Speech on Linux and Windows needs a processor with AVX2.

### Before using desktop control

Choose a model that supports images, streaming and tool calls, and, on a Mac, grant Screen Recording and Accessibility access. Linux asks you to share the screen, and Windows asks for nothing. Access to the default `gpt-6.1-terra` model depends on your account. API usage may incur separate charges.

Speech recognition runs locally. Its model takes about 2.1 GB plus the runtime on a Mac, and 528 MB on Linux and Windows. You can type without installing voice support. The provider that you select receives screen images, requests, recent context and voice transcripts, which may include partial phrases. New in this version, the recent context of a typed command includes up to eight exchanges before it. It also receives the names of your saved passwords and of the applications where they can be used, never their values. Move private information off the main display, keep gesture review enabled and supervise actions. Stopping a task cannot undo input already sent.

[Setup guide](https://github.com/roomkit-live/roomkit-oskv/tree/v0.4.0#readme) · [Model access and voice troubleshooting](https://github.com/roomkit-live/roomkit-oskv/blob/v0.4.0/docs/models.md)

## 0.3.0 - 2026-12-23

**OSKV 0.3.0** works with Claude, Gemini and OpenRouter as well as OpenAI, finishes typed commands with fewer model requests and can fill in a password that the model never sees. It can also be downloaded for Linux and, as a preview, for Windows.

### Models and cost

- Choose Anthropic, Google or OpenRouter alongside OpenAI in **Providers and keys**, or add named OpenAI-compatible servers under **Advanced**. Each connection keeps its key in the system keychain, its model and its reasoning effort. **Low** remains the default.
- Search model lists by name or ID. OSKV hides known media generators.
- See the tokens used and an estimated cost in **Settings → Usage and cost**, with an optional local history. The page distinguishes missing rates from missing counters.
- OSKV no longer reads `OPENAI_API_KEY`. Save the key in **Providers and keys**. An unavailable keychain is now reported as such instead of as a missing key.

### Faster and steadier commands

- The model can plan up to three gestures of a typed command at once, such as the fields of a form, and mark the last one. OSKV checks the screen after each gesture and asks the model again as soon as something unexpected shows. In our benchmark with Claude Haiku 5.5, ten tasks took 277 requests instead of 364 and about a fifth less time. When a command ends this way, the bar says “Done. Check the result on screen.”
- OSKV tells the model when a gesture or a wait changed nothing, and no longer sends the same click or key twice in a row on a screen that did not change. A form that saves without a message could be saved several times.
- A model that goes round in circles can try another way or say what blocks it before OSKV pauses.
- A reply that OSKV cannot use no longer stops the task at once with “Unexpected response”. OSKV tells the model what was wrong and asks again, twice at most. A reply that marks a deletion, a discard or a message in an unclear way still stops.
- OSKV types a text of more than 1,000 characters in several parts. You can stop it on the way. What was already typed stays.
- Scrolling keeps overlapping views, rechecks the page before a second reversal and pauses if the same back-and-forth continues.
- After you approve a closure or a deletion, the reply describes the result that the screen shows.

### Passwords and approvals

- OSKV can fill in a password without showing it to the model. Save it with `oskv secrets add`, in the system keychain or from 1Password, and name the applications where it can be used. The model only gets its name. OSKV asks you each time, then types the value only into a field that hides its text. See [how to use it](https://github.com/roomkit-live/roomkit-oskv/tree/v0.3.0#let-oskv-fill-in-a-password).
- OSKV never types anything else into a field that hides its text, and no approval can allow it. It asks you to fill it in, then you can ask it to continue. The application must say that the field hides its text: Chrome does not by default on Linux.
- On a Mac, the check for deletions and messages also reads check boxes, tabs, pop-ups, text fields, menu titles and Dock icons.
- Unreadable preferences no longer fall back to the defaults, which could send requests to OpenAI instead of the selected provider. OSKV sends and saves nothing until you read the file again or reset it. A reset keeps a copy.

### Voice

- Voice stops now work with an explanation (“Stop, not that one”), after an unfinished sentence and with “wait”. Taking back a request cancels its early click. With no task running, “arrête de…” is sent as a command.
- A click made while you are still speaking passes the same checks as the others. The bar moves off the target instead of cancelling the click.
- A failed microphone or speech model no longer cancels a typed task.
- Displayed replies stay intact across follow-ups, so contact details in the middle of an answer remain available when switching apps.
- On a Mac, **Repair** reinstalls the private voice runtime when the voice test fails with complete files.

### Experimental, off by default

Turn these on in **Settings → Experimental**.

- **Faster voice commands** plans several gestures at once for spoken commands too. OSKV stops the series when it hears you speak.
- **Control from WhatsApp** answers video calls from the phones you allow. You see the screen, speak your requests and approve gestures with two buttons in the chat. It needs a second WhatsApp account, which WhatsApp can ban. See [WhatsApp calls](https://github.com/roomkit-live/roomkit-oskv/blob/v0.3.0/docs/whatsapp.md) for the risks.
- **Control from an agent (MCP)** lets an AI agent on the same computer send commands in plain words. It needs the access code of its configuration, and receives the reply and a journal of the gestures. Approvals stay on screen, for you only. See [how to add OSKV to your agent](https://github.com/roomkit-live/roomkit-oskv/blob/v0.3.0/docs/mcp.md).

The bar shows who is in control, and the microphone of the computer closes meanwhile.

### Interface

- The bar keeps its size while OSKV listens and works. Click its logo to open Settings, or drag it to move the bar. It no longer shows the name of the provider.
- Floating replies that would cover the input appear in the middle of the screen.
- On a Mac, the Settings header follows the pointer while you drag it, hovering works in context menus such as **Options** in the Dock, and the permission prompts name the provider selected in Settings instead of OpenAI.

### Linux and Windows

- OSKV can be installed without building it: a package for Ubuntu 24.04 or later and Debian 13, an archive for other Linux distributions and a ZIP for Windows. They are for 64-bit Intel and AMD processors.
- Linux has the same typed and spoken requests and gesture approvals as the Mac, through the system portal. It was tested with GNOME 50 on Wayland. Speech is recognized locally.
- Approvals on Linux check the whole shared screen, read the button that is really under a click or that has the keyboard, and answer to **Tab** and **Esc** without a click first. OSKV asks too when the application does not name the control in time.
- The optional OSKV Pointer extension for GNOME Shell 50 keeps the halo aligned over native Wayland windows.
- The Windows preview handles typed and spoken requests, gesture approvals and local speech on the primary monitor. OSKV stays out of screen captures while a request reads the screen and refuses windows that run as administrator.

### Diagnostics

- **Local telemetry**, off by default, measures each step of a request. The files name the build, the platform and a few settings, never what you said, typed or saw.
- When something fails, OSKV writes the technical cause on its error output. The lines start with `OSKV failure` and hold no private content.

### Install or update

Quit any running copy, then take the download for your system below.

- **macOS 14 or later on Apple silicon**: unzip `OSKV-0.3.0-macos-arm64.zip` and move **OSKV.app** to Applications. The app is signed with Developer ID and notarized by Apple.
- **Ubuntu 24.04 or later, or Debian 13**: run `sudo apt install ./OSKV-0.3.0-linux-x86_64.deb`, then open **OSKV** from your applications. For another distribution, unpack `OSKV-0.3.0-linux-x86_64.tar.gz`. See [what Linux needs](https://github.com/roomkit-live/roomkit-oskv/tree/v0.3.0#linux-desktop-control).
- **Windows 10 version 2004 or later (preview)**: unzip `OSKV-0.3.0-windows-x86_64.zip` into a folder that you keep and open **oskv.exe**. The program is not signed, so Windows can show a warning. [Check the download first](https://github.com/roomkit-live/roomkit-oskv/tree/v0.3.0#windows-desktop-control).

Speech on Linux and Windows needs a processor with AVX2.

### Before using desktop control

Choose a model that supports images, streaming and tool calls, and, on a Mac, grant Screen Recording and Accessibility access. Linux asks you to share the screen, and Windows asks for nothing. Access to the default `gpt-6.1-terra` model depends on your account. API usage may incur separate charges.

Speech recognition runs locally. Its model takes about 2.1 GB plus the runtime on a Mac, and 528 MB on Linux and Windows. You can type without installing voice support. The provider that you select receives screen images, requests, recent context and voice transcripts, which may include partial phrases. It also receives the names of your saved passwords and of the applications where they can be used, never their values. Move private information off the main display, keep gesture review enabled and supervise actions. Stopping a task cannot undo input already sent.

[Setup guide](https://github.com/roomkit-live/roomkit-oskv/tree/v0.3.0#readme) · [Model access and voice troubleshooting](https://github.com/roomkit-live/roomkit-oskv/blob/v0.3.0/docs/models.md)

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
