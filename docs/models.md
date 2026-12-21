# Model setup

## OpenAI-compatible providers

Launch the regular OSKV app. In **Settings → Providers and keys**, choose **Add provider**. Use a server you trust with screen images, typed requests, speech transcripts and custom instructions. A gateway can forward this data to another provider.

1. Enter a name and an API base URL. Use HTTPS or a loopback HTTP address. Leave off the final `/models` or `/chat/completions` path.
2. Paste the token in **API token**. **Load models** calls RoomKit’s `list_models()` on this endpoint. The public catalogue of some servers can be browsed before entering a token. Discovery sends no desktop image or conversation.
3. Filter by name or ID and select a model, or enter an ID manually. Choose a model that supports streaming and function calls. Desktop control on macOS and Linux also requires images. Discovery filters retired models and models explicitly marked as text-only. Incomplete metadata can still leave incompatible models in the list.
4. Choose **Save and use**. **Use** switches between saved connections. **Edit** lets you change the model, replace the token or remove a connection. Changing the URL requires entering a token for the new address.

For [OpenRouter](https://openrouter.ai/docs/quickstart), use `https://openrouter.ai/api/v1`. Select a model that supports the inputs and tools you need. Inference can incur charges. Compare models on a disposable document before trying sensitive work.

OSKV stores connection names, base URLs, model IDs and the active selection in a separate local `providers.json` file so builds that only support OpenAI can still save their general settings. The token stays in a separate Keychain entry bound to that connection and URL. ChatGPT credentials and the OpenAI key are never used for a compatible connection. The `OSKV_MODEL` override applies only to the built-in OpenAI connection.

## OpenAI connection

Choose a connection in **Settings → Providers and keys**.

- **Sign in with ChatGPT** opens the default browser through [RoomKit Auth](https://github.com/roomkit-live/roomkit-auth). Allow OSKV to use your ChatGPT plan and return to the app. Remain on the providers page until the browser finishes. Cancelling or leaving the page stops a pending sign-in. If a session expires or you declined plan access, choose **Sign in again**.
- **OpenAI API key** uses the entry saved in the system keychain. OSKV does not read `OPENAI_API_KEY` from the environment. If the keychain is unavailable, OSKV says so and sends nothing. Key usage can incur separate API charges. While a ChatGPT registration exists, a failed request never switches to the key. **Sign out** removes the registration and reactivates any configured key. Sign in again to switch ChatGPT accounts. If remote revocation could not be confirmed, review connected apps in ChatGPT.

Open **Planning model**, then **Load account models**. ChatGPT lists the [models available to your plan](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference) in catalog order. Select a display name to fill in the model ID, then save. The default `gpt-6.1-terra` may be unavailable on a given account. OSKV keeps your model choice when you switch connections.

The Default button restores the built-in choice after you save. Choose a model supporting Responses streaming and low reasoning effort. Voice sessions use strict function calling to end listening on request. Desktop control on macOS and Linux also needs vision. API key discovery filters deprecated models and models explicitly marked as lacking vision. A model may be listed with incomplete metadata.

The effective ID comes from `OSKV_MODEL`, then the saved preference, then the built-in default. An environment override makes the selector read-only. Quit any running instance before launching from a terminal with overrides. Use `./oskv debug --version` to inspect the effective ID. Keep credentials in the key field. The model ID can appear in logs.

| Symptom | What to check |
| --- | --- |
| Key rejected | Replace or remove the saved key in Settings. |
| Keychain unavailable | Unlock the system keychain or allow OSKV to use it, then send the request again. Linux needs a running Secret Service such as GNOME Keyring. |
| Preferences unreadable | See [Repair unreadable preferences](#repair-unreadable-preferences). |
| Access denied or unknown model | Check plan access or select a model enabled for your API project. |
| Request rejected | Verify support for the complete request format. OSKV keeps its tool constraints when you change models. |
| List empty or timed out | Enter the exact model ID manually. |
| Request limit reached | Check your account limits before retrying. |

## Repair unreadable preferences

If `preferences.json` or `providers.json` is damaged or contains an invalid value, OSKV shows its path. It sends and saves nothing until you choose:

- **Read again** loads the file after you correct it.
- **Reset** renames it to `preferences.damaged-1.json` or `providers.damaged-1.json` in the same folder, then restores the original settings for that file only. Earlier copies are kept. Resetting `providers.json` removes your named connections, so the built-in OpenAI connection becomes active.

## Speech on Linux

Run `./oskv setup-voice` or use **Settings → Voice input**. The embedded RoomKit transcribe.cpp provider uses the CPU and [Cohere Transcribe 2.0 Nano Q8_0](https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/tree/e964315c3683c5c767418452ccce0819f455ac11) (528 MB). OSKV verifies the file before installing it and before opening the microphone. Run `./oskv check-voice` to check the model offline without opening the microphone.

The default file is `~/.cache/roomkit/models/cohere-transcribe-2.0-nano-gguf/cohere-transcribe-2.0-nano-Q8_0.gguf`. OSKV respects `XDG_CACHE_HOME` and `ROOMKIT_MODELS_DIR`. To reuse a copy elsewhere, set `OSKV_STT_MODEL_DIR` to the absolute directory containing the same file. OSKV never replaces custom files. Set `OSKV_STT_LANGUAGE=fr` or `en` to override the interface language for recognition.

## Speech on this Mac

Choose **Download model** in **Providers and keys** during onboarding or in **Settings → Voice input**. The microphone button on the bar also opens setup when voice files are missing. You can use text while setup runs, cancel the operation and start it again. A retry reuses complete files. Allow about 2.1 GB for the model plus the runtime and caches.

OSKV can reuse a compatible local runtime. When it needs a new environment, it uses an installed uv or downloads the [pinned Apple silicon build of uv](https://github.com/astral-sh/uv/releases/tag/0.13.0) into a temporary directory. OSKV checks the archive’s SHA-256 digest before extraction. The temporary executable stays off your PATH. uv provisions Python 3.12 if necessary and installs hash-locked wheels from PyPI.

The Hugging Face client retrieves missing files from [the pinned 6-bit model](https://huggingface.co/mlx-community/cohere-transcribe-2.0-6bit/tree/5084d9c8cb806833dbd92568fb333dfb12a4c49a). OSKV verifies the default weights against a bundled SHA-256 digest and loads them through the RoomKit speech provider without opening the microphone.

- OSKV looks for its runtime under `~/Library/Application Support/live.RoomKit.OSKV/voice/`. It can reuse an existing compatible RoomKit Assistant environment if the managed runtime is absent.
- Model files live in the Hugging Face cache, normally `~/.cache/huggingface/hub/`. Set `HF_HUB_CACHE` for a different hub directory. OSKV also respects `HF_HOME` and `XDG_CACHE_HOME`.
- For a custom environment set `ROOMKIT_MLX_AUDIO_PYTHON` to an absolute, trusted Python executable. Set `OSKV_STT_MODEL_DIR` to an absolute directory containing the complete, trusted model snapshot. OSKV leaves custom paths untouched and skips the default checksum for custom weights.
- Set `OSKV_LANGUAGE=en` or `OSKV_LANGUAGE=fr` to override the system language. Set `OSKV_STT_LANGUAGE` to choose the speech recognition language independently.

**Test voice** checks the installed files offline. If a download fails, check your network and free space and choose **Retry**. If the default weights fail verification, **Repair** downloads fresh weights into the shared cache. Custom model paths are never repaired automatically.

For a terminal setup, use `./oskv setup-voice` to install missing components or `./oskv check-voice` to run the offline check. Both use the same installer and verification code as Settings.

A cold start can take time. The app waits for recognition to be ready before opening the microphone. After the model is installed, voice recognition runs locally. The selected planning provider receives the transcript.
