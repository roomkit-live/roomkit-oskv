# Model setup

The effective ID comes from `OSKV_MODEL`, then the saved preference, then the built-in default. An environment override makes the selector read-only. Quit any running instance before launching from a terminal with overrides. Use `./oskv debug --version` to inspect the effective ID. Keep credentials in the key field or `OPENAI_API_KEY`. The model ID can appear in logs.

## Planning locally with RoomKit Uzu

On an Apple silicon Mac with macOS 27 or later, choose **Settings → Providers and keys → Planning model → Uzu · Qwen4** and save. Choose **Install or check · 32 GB** to download or reuse the `trymirai/Qwen4-35B-A3B-M` checkpoint and load it. Allow space for the weights and enough unified memory to run the model alongside your apps. The first load can take time.

For an existing Mirai installation, try the local build temporarily with the following command.

```sh
OSKV_MODEL=trymirai/Qwen4-35B-A3B-M ./oskv debug
```

RoomKit manages the Mirai catalogue and cache. Planning never initiates a weights download. A missing or incompatible model stops the request. No key or cloud fallback is used. The loaded model is shared until OSKV quits. Conversation checkpoints on disk are disabled. A model catalogue refresh or an explicit installation can use the network.

## Planning on OpenAI

Settings → Providers and keys → Planning model stores an ID for the next request. The Default button restores the built-in choice after you save. Use a model available to your account with Responses, vision, strict function calling and low reasoning effort. Account discovery runs only when requested. It filters deprecated models and models explicitly marked as lacking vision. A model may be listed with incomplete metadata.

| Symptom | What to check |
| --- | --- |
| Key rejected | A saved Keychain entry takes priority over your shell environment. Replace or remove it in Settings. |
| Access denied or unknown model | Choose a model enabled for the project associated with your key. |
| Request rejected | Verify support for the complete request format. OSKV keeps its tool constraints when you change models. |
| List empty or timed out | Enter the exact model ID manually. |
| Request limit reached | Check your account limits before retrying. |

## Speech on this Mac

The voice installer creates a Python 3.12 environment with uv, installs hash-locked wheels from PyPI and retrieves [the pinned 6-bit model](https://huggingface.co/mlx-community/cohere-transcribe-2.0-6bit/tree/5084d9c8cb806833dbd92568fb333dfb12a4c49a) from Hugging Face. uv can also fetch Python. OSKV checks the default weight file against a bundled SHA-256 digest during setup and verification. Both commands load the model through the same RoomKit provider used by the app.

- OSKV looks for its runtime under `~/Library/Application Support/live.RoomKit.OSKV/voice/`. It can reuse an existing compatible RoomKit Assistant environment if the managed runtime is absent.
- Model files live in the Hugging Face cache, normally `~/.cache/huggingface/hub/`. Set `HF_HUB_CACHE` for a different hub directory. OSKV also respects `HF_HOME` and `XDG_CACHE_HOME`.
- For a custom environment set `ROOMKIT_MLX_AUDIO_PYTHON` to an absolute, trusted Python executable. Set `OSKV_STT_MODEL_DIR` to an absolute directory containing the complete, trusted model snapshot. OSKV leaves custom paths untouched and skips the default checksum for custom weights.
- Set `OSKV_LANGUAGE=en` or `OSKV_LANGUAGE=fr` to override the system language. Set `OSKV_STT_LANGUAGE` to choose the speech recognition language independently.

If setup was interrupted, run `./oskv setup-voice` again. Check free space and network access if the download fails. Use `./oskv check-voice` to verify an existing installation. If the checksum fails, check the snapshot and restore a known-good copy before retrying. The cache may also serve other applications. Avoid deleting the whole cache.

A cold start can take time. The app waits for recognition to be ready before opening the microphone. After the model is installed, voice recognition runs locally. The planning provider is independent of the speech recognizer.
