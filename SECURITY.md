# Security policy

## Supported versions

Security fixes target `main` during development. Include the commit from `git rev-parse HEAD`, macOS version and relevant review setting in your report.

## Reporting a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/roomkit-live/roomkit-oskv/security/advisories/new) for unintended input, approval bypasses, leaked credentials or sensitive content. Reproduce with fictional values. Omit real keys, recordings, screenshots and private logs. If a key was exposed, revoke it with its provider.

## Trust boundaries

- Live control can operate other applications. Use an isolated desktop and keep **Review every gesture** enabled. Inspect each proposed action and target. Screen content can be misleading and the model can make mistakes. Detection of sensitive actions is incomplete.
- On Linux, a selected window can expose off-screen or sensitive text through accessibility. Its accessible text and any explicitly requested window screenshot are sent to OpenAI for one question. Only use a trusted local Cua Driver. The optional GNOME extension shares pointer coordinates with the configured OSKV executable.
- On Linux, click proposals are off by default. An approved accessibility click can have real effects in the selected window, even in the background. Check its label, window and consequences before approving. Accessibility data comes from the target application and can be misleading. The window can change between the final check and delivery. Cancelling cannot undo input already sent.
- On macOS, OSKV sends screen images of the main display, requests, recent conversational context and instructions to OpenAI. Windows from other applications can appear. Voice recognition runs locally, and recognized text can be sent to OpenAI before the utterance ends when early planning is enabled.
- RoomKit Auth handles browser sign-in, the temporary loopback callback and token renewal. It keeps ChatGPT tokens in the system Keychain and registration metadata, including an optional email address, in the private `chatgpt` directory under OSKV’s configuration directory. Keep sign-in links, callback URLs and account files out of reports. Sign out in OSKV to remove this registration.
- API keys saved in Settings use the login Keychain. Model IDs, custom instructions and preferences are local configuration. Avoid putting secrets in them. Voice history is held in memory for the conversation. Ending a call does not remove data already sent to a provider.
- Optional speech setup can download a digest-verified temporary uv executable from GitHub, Python, hash-locked packages and a pinned model from Hugging Face. Use trusted local installations and custom paths. See [model setup](docs/models.md) for checks and custom paths.
- Debug logs under `~/Library/Logs/OSKV/` include model IDs, process IDs, coordinates, timing and error details. The debug launcher can also log recognized text with `OSKV_LOG_TRANSCRIPTS=1` or replies with `OSKV_LOG_REPLIES=1`. Leave those options off when collecting diagnostics for a report. Review and redact any excerpts.

## Dependency advisories

The UI stack uses `ttf-parser` through `ab_glyph`. [RUSTSEC-2026-0192](https://rustsec.org/advisories/RUSTSEC-2026-0192.html) reports that the crate is unmaintained. OSKV supplies bundled fonts. The dependency policy exempts this advisory alone. Revisit the exception when updating the UI stack.
