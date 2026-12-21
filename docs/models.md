# Model setup

## Planning on OpenAI

Choose a connection in **Settings → Providers and keys**.

- **Sign in with ChatGPT** opens the default browser through [RoomKit Auth](https://github.com/roomkit-live/roomkit-auth). Allow OSKV to use your ChatGPT plan and return to the app. Remain on the providers page until the browser finishes. Cancelling or leaving the page stops a pending sign-in. If a session expires or you declined plan access, choose **Sign in again**.
- **OpenAI API key** uses the saved login Keychain entry first, then `OPENAI_API_KEY`. Key usage can incur separate API charges. While a ChatGPT registration exists, a failed request never switches to the key. **Sign out** removes the registration and reactivates any configured key. Sign in again to switch ChatGPT accounts. If remote revocation could not be confirmed, review connected apps in ChatGPT.

Open **Planning model → Load account models** after connecting. ChatGPT lists the [models available to your plan](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference) in catalog order. Select a display name to fill in the model ID, then save. The default `gpt-6.1-terra` may be unavailable on a given account. OSKV keeps your model choice when you switch connections.

Settings → Providers and keys → Planning model stores an ID for the next request. The Default button restores the built-in choice after you save. Choose a model supporting Responses, vision, strict function calling and low reasoning effort. Account discovery runs only when requested. For API keys, it filters deprecated models and models explicitly marked as lacking vision. A model may be listed with incomplete metadata.

The effective ID comes from `OSKV_MODEL`, then the saved preference, then the built-in default. An environment override makes the selector read-only. Quit any running instance before launching from a terminal with overrides. Use `./oskv debug --version` to inspect the effective ID. Keep credentials in the key field or `OPENAI_API_KEY`. The model ID can appear in logs.

| Symptom | What to check |
| --- | --- |
| Key rejected | A saved Keychain entry takes priority over your shell environment. Replace or remove it in Settings. |
| Access denied or unknown model | Check plan access or select a model enabled for your API project. |
| Request rejected | Verify support for the complete request format. OSKV keeps its tool constraints when you change models. |
| List empty or timed out | Enter the exact model ID manually. |
| Request limit reached | Check your account limits before retrying. |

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

A cold start can take time. The app waits for recognition to be ready before opening the microphone. After the model is installed, voice recognition runs locally. Desktop planning still requires an OpenAI connection.
