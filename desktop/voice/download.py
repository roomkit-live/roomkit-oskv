"""Forward the pinned Hub client's file progress to OSKV, even without a TTY."""

import sys
from pathlib import Path

from huggingface_hub import hf_hub_download
from huggingface_hub.utils import tqdm


class Meter(tqdm):
    def __init__(self, *args, **kwargs):
        self.received = int(kwargs.get("initial") or 0)
        self.report = not (kwargs.get("name") or "").endswith(".transfer")
        kwargs["disable"] = True
        super().__init__(*args, **kwargs)

    def update(self, n=1):
        self.received += int(n or 0)
        if self.report:
            print(self.received, flush=True)


repo, revision, cache, snapshot, *files = sys.argv[1:]
for name in files:
    hf_hub_download(
        repo,
        name,
        revision=revision,
        cache_dir=cache,
        token=False,
        force_download=(Path(snapshot) / name).exists(),
        tqdm_class=Meter if name.endswith(".safetensors") else None,
    )
