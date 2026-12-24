# Model setup

## Choose a provider

Open **Settings → Providers and keys**. The **Active** label marks the connection selected for typed requests and speech transcripts. During desktop control it also receives screenshots. Choose a service you trust with that information. API usage can incur charges.

| Provider | Credentials | Model selection |
| --- | --- | --- |
| [OpenAI](#openai-connection) | ChatGPT sign-in or an [OpenAI key](https://platform.openai.com/api-keys) | **Planning model → Load account models** |
| Anthropic | [Claude Console key](https://platform.claude.com/keys/api-keys) | [Claude model ID](https://platform.claude.com/docs/en/models/overview) |
| Google | [Google AI Studio key](https://aistudio.google.com/apikey) | [Gemini API model ID](https://ai.google.dev/gemini-api/docs/models) without the `models/` prefix |
| OpenRouter | [OpenRouter key](https://openrouter.ai/keys) | [Routed ID](https://openrouter.ai/docs/quickstart) including the provider prefix |
| [Advanced](#openai-compatible-providers) | Token for your own server | Model ID accepted by the server |

For Anthropic, Google and OpenRouter, choose **Connect** and paste the key. The API address is fixed. **Load models** requests the catalogue from that service without sending screenshots or conversation text. OpenRouter also lets you browse its public catalogue before adding a key.

Filter by name or ID, or enter an ID manually. Choose a model with streaming and tool calls. Desktop control also requires image input. The list hides known image generators, live audio and other specialized models, deprecated entries and models explicitly marked as lacking vision for desktop use. Incomplete catalogues can still include incompatible models.

On a large screen, prefer Claude 4.7 or later. Earlier Claude models read a screenshot of about 1,456 × 819 pixels at most, so small text is harder to read for them. OSKV shrinks the image to the size that the model keeps, so its clicks land in the right place with both.

**Reasoning effort** defaults to **Low** for faster responses, including on existing connections. **Medium** and **High** request more reasoning. **Auto** leaves the choice to the provider. Support varies by model. Each connection keeps its own setting for typed commands, voice previews and follow-ups. ChatGPT and the built-in OpenAI API key share one setting.

Choose **Save and use** to activate a named connection. **Manage** opens the settings without switching providers. **Use** activates a configured provider, including OpenAI. Removing the active connection selects OpenAI again. Switching planning providers leaves local Cohere transcription unchanged. Open **Voice input → Data handling** to see the two destinations.

OSKV keeps connection names, base URLs, model IDs, reasoning preferences and the active selection in `providers.json`. Each key stays in the system keychain, bound to its connection and endpoint. ChatGPT credentials, the OpenAI key and the `OSKV_MODEL` override apply only to OpenAI.

**Longest reply** is the most tokens that a model can write in one reply, reasoning included. A drawing with many strokes needs several thousand. You pay for what the model writes, not for the limit. It is 16,000 with Anthropic, Google and OpenRouter, and OSKV sets none for OpenAI. You can change it for OpenRouter, where a model or a provider with shorter replies is left out, and for [your own server](#openai-compatible-providers). A model has 90 seconds to finish, whatever the limit.

## OpenAI-compatible providers

Choose **Advanced → Add provider** for a server that implements Chat Completions. Enter its name and API base URL. Use HTTPS or a loopback HTTP address. Leave off the final `/models` or `/chat/completions` path. Enter the API key, choose a model and select **Save and use**. Changing the URL requires a key for the new address. **Longest reply** starts at 1,024 tokens, because a server can have a small context and refuse a request that reserves too much of it. Raise it if yours has room, for example to draw. A gateway can forward requests to another service.

Existing manual connections remain under **Advanced**, including any named OpenRouter. Their saved URLs, model IDs and keys still work independently of the built-in entries.

## OpenAI connection

Choose **OpenAI** in **Settings → Providers and keys**.

- **Sign in with ChatGPT** opens the default browser through [RoomKit Auth](https://github.com/roomkit-live/roomkit-auth). Allow OSKV to use your ChatGPT plan and return to the app. Remain on the OpenAI page until the browser finishes. Cancelling or leaving the page stops a pending sign-in. If a session expires or you declined plan access, choose **Sign in again**.
- **OpenAI API key** uses the entry saved in the system keychain. OSKV does not read `OPENAI_API_KEY` from the environment. If the keychain is unavailable, OSKV says so and sends nothing. Key usage can incur separate API charges. While a ChatGPT registration exists, a failed request never switches to the key. **Sign out** removes the registration and reactivates any configured key. Sign in again to switch ChatGPT accounts. If remote revocation could not be confirmed, review connected apps in ChatGPT.

Open **Planning model**, then **Load account models**. ChatGPT lists the [models available to your plan](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference) in catalog order. Select a display name to fill in the model ID, then save. The default `gpt-6.1-terra` may be unavailable on a given account. OSKV keeps your model choice when you switch connections.

The **Default** button restores the built-in model and **Low** effort after you save. Choose a model supporting Responses streaming. Voice sessions use strict function calling to end listening on request. Desktop control also needs vision.

The effective ID comes from `OSKV_MODEL`, then the saved preference, then the built-in default. An environment override locks the model ID and leaves the effort setting editable. Quit any running instance before launching from a terminal with overrides. Use `./oskv debug --version` to inspect the effective ID. Keep credentials in the key field. The model ID can appear in logs.

| Symptom | What to check |
| --- | --- |
| Key rejected | Replace or remove the saved key in Settings. |
| Keychain unavailable | Unlock the system keychain or allow OSKV to use it, then send the request again. Linux needs a running Secret Service such as GNOME Keyring. |
| Preferences unreadable | See [Repair unreadable preferences](#repair-unreadable-preferences). |
| Access denied or unknown model | Check plan access or select a model enabled for your API project. |
| Request rejected | Verify support for the complete request format. OSKV keeps its tool constraints when you change models. |
| List empty or timed out | Enter the exact model ID manually. |
| Not enough credit | Add credit to your account. OpenRouter counts the longest possible reply before it accepts a request, so you can also lower **Longest reply**. |
| Request limit reached | OSKV already asked again twice. Check your account limits before retrying. |
| Provider unavailable | OSKV already asked again twice, after 1 second and then 3. Check your connection and the status page of the provider. |

## Repair unreadable preferences

If `preferences.json` or `providers.json` is damaged or contains an invalid value, OSKV shows its path. It sends and saves nothing until you choose:

- **Read again** loads the file after you correct it.
- **Reset** renames it to `preferences.damaged-1.json` or `providers.damaged-1.json` in the same folder, then restores the original settings for that file only. Earlier copies are kept. Resetting `providers.json` removes your named connections, so the built-in OpenAI connection becomes active.

## Speech on Linux

Use **Settings → Voice input**, or run `oskv setup-voice` (`./oskv` from a source checkout). The embedded RoomKit transcribe.cpp provider uses the CPU and [Cohere Transcribe 2.0 Nano Q8_0](https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/tree/e964315c3683c5c767418452ccce0819f455ac11) (528 MB). OSKV verifies the file before installing it and before opening the microphone. Run `oskv check-voice` to check the model offline without opening the microphone. In the downloads, speech needs a processor with AVX2. A build from source adapts to the processor that compiles it.

The default file is `~/.cache/roomkit/models/cohere-transcribe-2.0-nano-gguf/cohere-transcribe-2.0-nano-Q8_0.gguf`. OSKV respects `XDG_CACHE_HOME` and `ROOMKIT_MODELS_DIR`. To reuse a copy elsewhere, set `OSKV_STT_MODEL_DIR` to the absolute directory containing the same file. OSKV never replaces custom files. Set `OSKV_STT_LANGUAGE=fr` or `en` to override the interface language for recognition.

## Speech on Windows

Windows uses the same transcribe.cpp provider, model, verification and commands as [Linux](#speech-on-linux). In the folder of OSKV, the program is `.\oskv.exe`. The build compiles transcribe.cpp with MSVC and CMake. The default file is `%LOCALAPPDATA%\roomkit\models\cohere-transcribe-2.0-nano-gguf\cohere-transcribe-2.0-nano-Q8_0.gguf`. `ROOMKIT_MODELS_DIR`, `OSKV_STT_MODEL_DIR` and `OSKV_STT_LANGUAGE` work as on Linux.

## Speech on this Mac

Open **Providers and keys → Cohere** or **Settings → Voice input** and choose **Download model**. The microphone button on the bar also opens setup when voice files are missing. You can use text while setup runs, cancel the operation and start it again. A retry reuses complete files. Allow about 2.1 GB for the model plus the runtime and caches.

OSKV can reuse a compatible local runtime. When it needs a new environment, it uses an installed uv or downloads the [pinned Apple silicon build of uv](https://github.com/astral-sh/uv/releases/tag/0.13.0) into a temporary directory. OSKV checks the archive’s SHA-256 digest before extraction. The temporary executable stays off your PATH. uv provisions Python 3.12 if necessary and installs hash-locked wheels from PyPI.

The Hugging Face client retrieves missing files from [the pinned 6-bit model](https://huggingface.co/mlx-community/cohere-transcribe-2.0-6bit/tree/5084d9c8cb806833dbd92568fb333dfb12a4c49a). OSKV verifies the default weights against a bundled SHA-256 digest and loads them through the RoomKit speech provider without opening the microphone.

- OSKV looks for its runtime under `~/Library/Application Support/live.RoomKit.OSKV/voice/`. It can reuse an existing compatible RoomKit Assistant environment if the managed runtime is absent.
- Model files live in the Hugging Face cache, normally `~/.cache/huggingface/hub/`. Set `HF_HUB_CACHE` for a different hub directory. OSKV also respects `HF_HOME` and `XDG_CACHE_HOME`.
- For a custom environment set `ROOMKIT_MLX_AUDIO_PYTHON` to an absolute, trusted Python executable. Set `OSKV_STT_MODEL_DIR` to an absolute directory containing the complete, trusted model snapshot. OSKV leaves custom paths untouched and skips the default checksum for custom weights.
- Set `OSKV_LANGUAGE=en` or `OSKV_LANGUAGE=fr` to override the system language. Set `OSKV_STT_LANGUAGE` to choose the speech recognition language independently.

**Test voice** checks the installed files offline. If a download fails, check your network and free space and choose **Retry**. If the default weights fail verification, **Repair** downloads fresh weights into the shared cache. On macOS, if the files are complete but the test fails, **Repair** reinstalls OSKV's private Python runtime and keeps the model. Custom paths and runtimes installed by other applications are never changed.

For a terminal setup, use `./oskv setup-voice` to install missing components or `./oskv check-voice` to run the offline check. Both use the same installer and verification code as Settings. To repair damaged files, open **Settings → Voice input** and choose **Test voice**, then **Repair**.

A cold start can take time. The app waits for recognition to be ready before opening the microphone. After the model is installed, voice recognition runs locally. The selected planning provider receives the transcript.
