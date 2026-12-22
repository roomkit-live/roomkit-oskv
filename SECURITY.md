# Security policy

## Supported versions

Security fixes target `main` during development. Include the commit from `git rev-parse HEAD`, your operating system and its version, and the relevant review setting in your report.

## Reporting a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/roomkit-live/roomkit-oskv/security/advisories/new) for unintended input, approval bypasses, leaked credentials or sensitive content. Reproduce with fictional values. Omit real keys, recordings, screenshots and private logs. If a key was exposed, revoke it with its provider.

## Trust boundaries

- Live control can operate other applications. Use an isolated desktop and keep **Review every gesture** enabled. Inspect each proposed action and target. Screen content can be misleading and the model can make mistakes. Detection of sensitive actions is incomplete.
- On Linux, the system portal grants a monitor stream and foreground keyboard and pointer input. OSKV keeps a portal restore token in a private file if the desktop offers one. Stop sharing in the desktop UI to close the current session. Do not include tokens in reports. The optional GNOME extension shares pointer coordinates with the configured OSKV executable.
- Wayland does not expose a reliable window ID or accessible control for every application. OSKV checks the screen and available focus information. When native control names are unavailable, as in Chrome by default, detection of sensitive actions depends on the model and shortcut checks. Check the target before approving. Stopping cannot undo delivered input.
- Windows asks for no permission before an application reads the screen or sends input. OSKV refuses windows that run as administrator. Its consent rests on the review policy alone.
- OSKV sends screen images of the main or shared display, requests, recent conversational context and instructions to the selected planning provider. A gateway may forward requests to another service. Windows from other applications can appear. Voice recognition runs locally, and recognized text can be sent to that provider before the utterance ends when early planning is enabled.
- RoomKit Auth handles browser sign-in, the temporary loopback callback and token renewal. It keeps ChatGPT tokens in the system keychain and registration metadata, including an optional email address, in the private `chatgpt` directory under OSKV’s configuration directory. Keep sign-in links, callback URLs and account files out of reports. Sign out in OSKV to remove this registration.
- `oskv mcp` lets the program that starts it send commands. It listens on stdio only and opens no port. A command from an agent follows the review setting and needs the same approvals as a typed one. The server has no way to approve a gesture or change a setting. The agent receives OSKV's replies, which can describe what is on the screen. An agent can be misled by what it reads, so keep **Review every gesture** on when you use one.
- API keys saved in Settings go to the system keychain: the login Keychain on macOS, the Secret Service on Linux and Credential Manager on Windows. Anthropic, Google, OpenRouter and manual connections have dedicated keys bound to each profile and URL. Use only trusted servers. Provider names, base URLs, model IDs and custom instructions are local configuration. Avoid putting secrets in them. Voice history is held in memory for the conversation. Ending a call does not remove data already sent to a provider.
- WhatsApp calls are experimental. They are off until you turn them on, link an account and allow a phone. Whoever holds an allowed phone sees the screen and controls the computer, and can approve gestures from its chat. OSKV trusts the sender identity that WhatsApp authenticates, and answers no other caller, voice call or group. An approval needs the button of the message sent for that gesture. The private `whatsapp` directory under OSKV's configuration directory holds the keys of the linked device, and the preferences hold the phone numbers. Keep pairing codes, that directory and phone numbers out of reports. The client is unofficial. See [WhatsApp calls](docs/whatsapp.md).
- Optional speech setup downloads a pinned model from Hugging Face and verifies the digest of its weights. On macOS it can also download a digest-verified temporary uv executable from GitHub, Python and hash-locked packages. Use trusted local installations and custom paths. See [model setup](docs/models.md) for checks and custom paths.
- Debug logs are in `~/Library/Logs/OSKV/` on macOS, `~/.local/state/oskv/logs` on Linux and `%LOCALAPPDATA%\RoomKit\OSKV\logs` on Windows. They include model IDs, process IDs, coordinates, timing and error details. The debug launcher can also log recognized text with `OSKV_LOG_TRANSCRIPTS=1` or replies with `OSKV_LOG_REPLIES=1`. Leave those options off when collecting diagnostics for a report. Review and redact any excerpts.
- `OSKV failure` lines are written even without the debug launcher. On Linux they reach the user journal when the desktop starts OSKV. They name the step and a technical cause, never typed or spoken text, window names, keys or file paths.

## Dependency advisories

The UI stack uses `ttf-parser` through `ab_glyph`. [RUSTSEC-2026-0192](https://rustsec.org/advisories/RUSTSEC-2026-0192.html) reports that the crate is unmaintained. OSKV supplies bundled fonts. The dependency policy exempts this advisory alone. Revisit the exception when updating the UI stack.
