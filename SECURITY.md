# Security policy

## Supported versions

Security fixes target `main` during development. Include the commit from `git rev-parse HEAD`, macOS version and relevant review setting in your report.

## Reporting a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/roomkit-live/roomkit-oskv/security/advisories/new) for unintended input, approval bypasses, leaked credentials or sensitive content. Reproduce with fictional values. Omit real keys, recordings, screenshots and private logs. If a key was exposed, revoke it with its provider.

## Trust boundaries

- Live control can operate other applications. Use an isolated desktop and keep **Review every gesture** enabled. Inspect each proposed action and target. Screen content can be misleading and the model can make mistakes. Detection of sensitive actions is incomplete.
- In OpenAI mode, OSKV sends screen images of the main display, requests, recent conversational context and instructions to OpenAI. Windows from other applications can appear. Voice recognition runs locally, and recognized text can be sent to OpenAI before the utterance ends when early planning is enabled.
- Uzu runs Qwen4 on this Mac. RoomKit manages the Mirai model catalogue and downloads. Desktop requests stay local in this mode. OSKV disables persistent Uzu conversation checkpoints. An explicit `OSKV_MODEL` override takes priority over the saved selection.
- API keys saved in Settings use the login Keychain. Model IDs, custom instructions and preferences are local configuration. Avoid putting secrets in them. Voice history is held in memory for the conversation. Ending a call does not remove data already sent to a provider.
- Optional speech setup downloads Python and packages as needed and caches a model locally. Use trusted installations of uv, Python and the weights. See [model setup](docs/models.md) for checks and custom paths.
- Debug logs under `~/Library/Logs/OSKV/` include model IDs, process IDs, coordinates, timing and error details. The debug launcher can also log recognized text with `OSKV_LOG_TRANSCRIPTS=1` or replies with `OSKV_LOG_REPLIES=1`. Leave those options off when collecting diagnostics for a report. Review and redact any excerpts.

## Dependency advisories

The UI stack uses `ttf-parser` through `ab_glyph`. [RUSTSEC-2026-0192](https://rustsec.org/advisories/RUSTSEC-2026-0192.html) reports that the crate is unmaintained. OSKV supplies bundled fonts. Revisit the exception when updating the UI stack.

Uzu depends on the unmaintained `paste` macro through `tokenizers` and `rav1e`. The build-time exception for [RUSTSEC-2024-0436](https://rustsec.org/advisories/RUSTSEC-2024-0436.html) follows RoomKit Providers. Remove it once both dependencies migrate.
