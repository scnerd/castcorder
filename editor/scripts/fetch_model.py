# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Fetch the Whisper model the editor's installers ship.

It goes into editor/crates/editor-app/models, which tauri.bundle.conf.json ships beside the app.
The app never downloads anything. A file that is already there with the right hash is kept.

Usage: uv run editor/scripts/fetch_model.py
"""

import hashlib
import sys
import urllib.request
from pathlib import Path

BASE = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/"
NAME = "ggml-large-v3-turbo-q5_0.bin"
# As whisper.cpp's models/README.md has it.
SHA1 = "e050f7970618a659205450ad97eb95a18d69c9ee"
FOLDER = Path(__file__).resolve().parent.parent / "crates/editor-app/models"


def digest(path: Path, kind: str) -> str:
    with path.open("rb") as file:
        return hashlib.file_digest(file, kind).hexdigest()


def main() -> int:
    FOLDER.mkdir(parents=True, exist_ok=True)
    path = FOLDER / NAME
    if path.is_file() and digest(path, "sha1") == SHA1:
        print(f"{NAME}: already here")
        return 0
    part = path.with_suffix(".part")
    for attempt in range(1, 5):
        try:
            urllib.request.urlretrieve(BASE + NAME, part)
        except OSError as error:
            print(f"{NAME}: attempt {attempt} failed: {error}")
            continue
        got = digest(part, "sha1")
        if got == SHA1:
            part.replace(path)
            print(f"{NAME}: ok, {path.stat().st_size} bytes, sha256 {digest(path, 'sha256')}")
            return 0
        print(f"{NAME}: attempt {attempt} got the wrong file, sha1 {got}")
    part.unlink(missing_ok=True)
    return 1


if __name__ == "__main__":
    sys.exit(main())
