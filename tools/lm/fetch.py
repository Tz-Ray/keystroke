"""Download text samples and spelling dictionaries for one language.

Web text comes from FineWeb / FineWeb-2: whole Parquet row groups, taken from
shards spread evenly over the dataset, are read over HTTP until the wanted
amount of text is reached. Documents are written to web.txt separated by NUL
bytes. Tatoeba sentences go to tatoeba.txt in the same format.
"""

import bz2
import json
import os
import sys
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")

from languages import DICT_REV, FINEWEB, FINEWEB2, LANGS  # noqa: E402

DICT_URL = "https://raw.githubusercontent.com/LibreOffice/dictionaries/{rev}/{path}"
TATOEBA_URL = "https://downloads.tatoeba.org/exports/per_language/{c}/{c}_sentences.tsv.bz2"


def get(url: str) -> tuple[bytes, str]:
    for attempt in range(5):
        try:
            with urllib.request.urlopen(url, timeout=60) as r:
                return r.read(), r.headers.get("Last-Modified", "")
        except OSError:
            if attempt == 4:
                raise
            time.sleep(3 * (attempt + 1))
    raise AssertionError


def fetch_web(lang: str, out: Path, shards_wanted: int = 8, threads: int = 3) -> dict:
    import pyarrow.parquet as pq
    from huggingface_hub import HfFileSystem

    cfg = LANGS[lang]
    repo, rev = FINEWEB2 if cfg["fw2"] else FINEWEB
    folder = f"data/{cfg['fw2']}/train" if cfg["fw2"] else "sample/10BT"
    fs = HfFileSystem()
    files = sorted(f for f in fs.ls(f"datasets/{repo}@{rev}/{folder}", detail=False) if f.endswith(".parquet"))
    step = max(1, len(files) // shards_wanted)
    chosen = files[::step][:shards_wanted]
    quota = int(cfg["gb"] * 1e9 / len(chosen))
    lock = threading.Lock()
    total = {"documents": 0, "bytes": 0}
    used = []
    with open(out, "wb") as sink:

        def one(path: str) -> None:
            got = docs = groups = 0
            for attempt in range(5):
                try:
                    f = fs.open(path, "rb", block_size=8 << 20, cache_type="readahead")
                    pf = pq.ParquetFile(f, pre_buffer=False)
                    break
                except Exception:
                    if attempt == 4:
                        raise
                    time.sleep(5 * (attempt + 1))
            n = pf.metadata.num_row_groups
            # A fixed stride visits row groups across the whole shard.
            order = [(i * 7919) % n for i in range(n)] if n % 7919 else list(range(n))
            for g in order:
                for attempt in range(5):
                    try:
                        t = pf.read_row_group(g, columns=["text", "language_score"])
                        break
                    except Exception:
                        if attempt == 4:
                            raise
                        time.sleep(5 * (attempt + 1))
                buf = []
                for text, score in zip(t["text"].to_pylist(), t["language_score"].to_pylist()):
                    if text and (score is None or score >= 0.7):
                        buf.append(text.replace("\0", " ").encode())
                blob = b"\0".join(buf) + b"\0"
                with lock:
                    sink.write(blob)
                    total["documents"] += len(buf)
                    total["bytes"] += len(blob)
                got += len(blob)
                docs += len(buf)
                groups += 1
                if got >= quota:
                    break
            with lock:
                used.append({"file": path.split("@")[-1].split("/", 1)[1] if "@" in path else path,
                             "row_groups": groups, "of": n, "documents": docs, "bytes": got})
                print(f"{lang} {path.rsplit('/', 1)[1]} {groups}/{n} groups {got / 1e6:.0f} MB", flush=True)

        with ThreadPoolExecutor(threads) as pool:
            list(pool.map(one, chosen))
    return {"dataset": repo, "revision": rev, "folder": folder, "license": "ODC-By 1.0",
            "url": f"https://huggingface.co/datasets/{repo}", **total,
            "shards": sorted(used, key=lambda u: u["file"])}


def fetch_tatoeba(lang: str, out: Path) -> dict:
    url = TATOEBA_URL.format(c=LANGS[lang]["tat"])
    data, modified = get(url)
    lines = bz2.decompress(data).decode("utf-8").splitlines()
    texts = [p[2] for p in (line.split("\t") for line in lines) if len(p) >= 3]
    out.write_bytes(b"\0".join(t.encode() for t in texts) + b"\0")
    return {"dataset": "Tatoeba", "url": url, "export_date": modified, "license": "CC BY 2.0 FR",
            "sentences": len(texts)}


def fetch_dicts(lang: str, out: Path) -> list[dict]:
    out.mkdir(parents=True, exist_ok=True)
    rows = []
    for d in LANGS[lang]["dicts"]:
        for ext in ("aff", "dic"):
            data, _ = get(DICT_URL.format(rev=DICT_REV, path=f"{d}.{ext}"))
            (out / f"{d.rsplit('/', 1)[1]}.{ext}").write_bytes(data)
        rows.append({"dictionary": d, "revision": DICT_REV,
                     "url": f"https://github.com/LibreOffice/dictionaries/tree/{DICT_REV}/{d.split('/')[0]}"})
    return rows


def main() -> None:
    lang = sys.argv[1]
    raw = Path(sys.argv[2]) / lang
    raw.mkdir(parents=True, exist_ok=True)
    info = {"dictionaries": fetch_dicts(lang, raw / "dict"),
            "tatoeba": fetch_tatoeba(lang, raw / "tatoeba.txt")}
    print(lang, "tatoeba sentences", info["tatoeba"]["sentences"], flush=True)
    info["web"] = fetch_web(lang, raw / "web.txt")
    (raw / "sources.json").write_text(json.dumps(info, indent=1) + "\n")
    print(lang, "done", info["web"]["bytes"], "bytes", info["web"]["documents"], "documents", flush=True)


if __name__ == "__main__":
    main()
