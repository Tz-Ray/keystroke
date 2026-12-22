"""Lists the model files of a directory with their sizes and checksums.

    python tools/list_models.py models

writes python/keystroke/models.json, which `keystroke download` checks files
against. The demo uses the same list, with --out, to know what it can load.
"""

import argparse
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MAGIC = b"KSMODEL"


def describe(path):
    data = path.read_bytes()
    if not data.startswith(MAGIC):
        raise SystemExit(f"{path} is not a Keystroke model")
    lang = data[9 : 9 + data[8]].decode("utf-8")  # after the magic: length, name
    if lang != path.stem:
        raise SystemExit(f"{path} is a model for {lang!r}: name it {lang}.ksm")
    return {"sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("directory", type=Path, help="where the .ksm files are")
    p.add_argument("--out", type=Path, default=ROOT / "python" / "keystroke" / "models.json")
    args = p.parse_args()
    files = sorted(args.directory.glob("*.ksm"))
    if not files:
        raise SystemExit(f"no .ksm files in {args.directory}")
    listing = {"models": {f.stem: describe(f) for f in files}}
    args.out.write_text(json.dumps(listing, indent=2) + "\n", encoding="utf-8")
    size = sum(m["size"] for m in listing["models"].values()) / 1e6
    print(f"{args.out}: {len(files)} models, {size:.1f} MB")


if __name__ == "__main__":
    main()
