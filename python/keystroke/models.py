"""Finding language models on this machine, and fetching them."""

import hashlib
import json
import os
import re
import sys
import tempfile
import urllib.error
import urllib.request
from pathlib import Path
from typing import Callable, Optional

MODEL_URL = "https://raw.githubusercontent.com/Tz-Ray/keystroke/models/v1"
"""Where models are published. $KEYSTROKE_MODEL_URL takes its place if set."""

SUFFIX = ".ksm"


class ModelNotFound(FileNotFoundError):
    """There is no model for this language on this machine."""


def cache_dir() -> Path:
    """Where downloaded models are kept."""
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA") or Path.home() / "AppData" / "Local"
    elif sys.platform == "darwin":
        base = Path.home() / "Library" / "Caches"
    else:
        base = os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache"
    return Path(base) / "keystroke"


def model_dirs() -> list[Path]:
    """The directories searched for models, in order: $KEYSTROKE_MODELS, the
    user's cache, and `models/` in a checkout of the source."""
    dirs = [Path(d) for d in os.environ.get("KEYSTROKE_MODELS", "").split(os.pathsep) if d]
    dirs.append(cache_dir())
    for root in (Path(__file__).resolve().parents[2], Path.cwd()):
        if (root / "crates" / "keystroke-core").is_dir() and root / "models" not in dirs:
            dirs.append(root / "models")
    return dirs


def find_model(lang: str) -> Path:
    """The model file for a language."""
    check_name(lang)
    dirs = model_dirs()
    for d in dirs:
        path = d / (lang + SUFFIX)
        if path.is_file():
            return path
    looked = "\n".join(f"  {d}" for d in dirs)
    if lang in published() or os.environ.get("KEYSTROKE_MODEL_URL"):
        hint = f"Get it with:\n  keystroke download {lang}"
    else:
        have = ", ".join(sorted(published())) or "none yet"
        hint = f"There is no published model for it either (published: {have})."
    raise ModelNotFound(f"no model for language {lang!r}. {hint}\nLooked in:\n{looked}")


def installed() -> dict[str, Path]:
    """Languages with a model on this machine."""
    found: dict[str, Path] = {}
    for d in model_dirs():
        if d.is_dir():
            for path in sorted(d.glob("*" + SUFFIX)):
                found.setdefault(path.stem, path)
    return found


def published() -> dict[str, dict]:
    """The models that can be downloaded, with their size and SHA-256."""
    text = Path(__file__).with_name("models.json").read_text(encoding="utf-8")
    return json.loads(text)["models"]


def check_name(lang: str) -> None:
    # The name becomes part of a path and of an address.
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", lang):
        raise ValueError(f"not a language code: {lang!r}")


def download(
    lang: str,
    directory: Optional[os.PathLike] = None,
    progress: Optional[Callable[[int, Optional[int]], None]] = None,
) -> Path:
    """Fetches the model for a language into the user's cache, or into
    `directory`, and returns its path. The file is checked against the SHA-256
    that came with this package. `progress(done, total)` is called on the way.
    """
    check_name(lang)
    own_url = os.environ.get("KEYSTROKE_MODEL_URL")
    entry = published().get(lang)
    if entry is None and not own_url:
        have = ", ".join(sorted(published())) or "none yet"
        raise ValueError(f"no model is published for {lang!r} (published: {have})")
    want = entry["sha256"] if entry else None
    target = Path(directory) if directory is not None else cache_dir()
    path = target / (lang + SUFFIX)
    if want and path.is_file() and _sha256(path) == want:
        return path
    url = f"{(own_url or MODEL_URL).rstrip('/')}/{lang}{SUFFIX}"
    target.mkdir(parents=True, exist_ok=True)
    fd, name = tempfile.mkstemp(prefix=f".{lang}-", suffix=".part", dir=target)
    part = Path(name)
    try:
        digest = hashlib.sha256()
        with os.fdopen(fd, "wb") as out:
            try:
                with urllib.request.urlopen(url, timeout=60) as reply:
                    length = reply.headers.get("Content-Length")
                    total = int(length) if length else (entry or {}).get("size")
                    done = 0
                    while True:
                        block = reply.read(1 << 16)
                        if not block:
                            break
                        out.write(block)
                        digest.update(block)
                        done += len(block)
                        if progress:
                            progress(done, total)
                if length and done != int(length):
                    raise ConnectionError(f"{url} broke off after {done} of {length} bytes")
            except urllib.error.URLError as e:
                raise ConnectionError(f"could not download {url}: {e}") from e
        if want and digest.hexdigest() != want:
            raise ValueError(
                f"{url} is not the file this version of Keystroke expects "
                f"(SHA-256 {digest.hexdigest()}, expected {want}). Nothing was installed."
            )
        os.chmod(part, 0o644)
        os.replace(part, path)
    finally:
        if part.exists():
            part.unlink()
    return path


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()
