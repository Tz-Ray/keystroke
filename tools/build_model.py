#!/usr/bin/env python3
"""Turns the output of build_lm.py into a finished model, models/<lang>.ksm.

    python tools/build_model.py en de ...

Mines misspellings from the corpus statistics, learns the habits behind them
(for English also from how words sound), puts practice text aside for tuning,
and packs everything into one file. Benchmark data is only read to keep its
words out: with bench/data present, no misspelling is learned for a word on the
test side of the word lists (wikipedia, birkbeck, aspell). The sets of running
text are not looked at.
"""

import argparse
import json
import subprocess
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "build" / "lm-work"
CMUDICT = "https://raw.githubusercontent.com/cmusphinx/cmudict/master/"

# Uses per million words that make a word common enough to trust.
COMMON = 5

NOTICE = """\
This model contains word and n-gram statistics derived from:

- FineWeb and FineWeb-2 by Hugging Face
  (https://huggingface.co/datasets/HuggingFaceFW/fineweb,
  https://huggingface.co/datasets/HuggingFaceFW/fineweb-2), available under the
  Open Data Commons Attribution License (ODC-By) v1.0. These datasets are built
  from Common Crawl data, whose use is also subject to the Common Crawl Terms of
  Use (https://commoncrawl.org/terms-of-use).
- Sentences from Tatoeba (https://tatoeba.org), licensed under CC BY 2.0 FR.
"""


def run(*args):
    subprocess.run([str(a) for a in args], check=True, cwd=ROOT)


def python(tool, *args):
    run(sys.executable, ROOT / "tools" / tool, *args)


def sounds(vocab, out):
    """English only: spellings that sound alike, and the notice they need."""
    folder = ROOT / "build" / "raw" / "cmudict"
    folder.mkdir(parents=True, exist_ok=True)
    for name in ("cmudict.dict", "LICENSE"):
        if not (folder / name).exists():
            urllib.request.urlretrieve(CMUDICT + name, folder / name)
    if not out.exists():
        python("learn_sounds.py", folder / "cmudict.dict", vocab, out, "--words", 25000, "--rounds", 3)
    text = (folder / "LICENSE").read_text("utf-8").strip()
    return f"\nIt also contains spelling statistics derived from the CMU Pronouncing Dictionary:\n\n{text}\n"


def doubt(lm, work, out):
    """Marks the words to be a little wary of: those that no dictionary has,
    that are not written like a name and that are not common either. Many are
    misspellings. Nothing is taken out, so they still count as words."""
    known = set()
    with open(work / "wide.tsv", encoding="utf-8") as f:
        for line in f:
            word, _, _, status = line.rstrip("\n").split("\t")
            if status == "g":
                known.add(word)
    rows = [line.split("\t") for line in (lm / "vocab.tsv").read_text("utf-8").splitlines()]
    # Korean: a known stem with an ending is as good as a dictionary word.
    endings = {r[0][1:] for r in rows if r[0].startswith("+")}
    if endings:
        stems = set(known)
        known |= {r[0] for r in rows if any(r[0][:i] in stems and r[0][i:] in endings for i in range(1, len(r[0])))}
    common = COMMON * sum(int(r[1]) for r in rows) / 1e6
    doubtful = 0
    for r in rows:
        word, count, written = r[0], int(r[1]), r[2]
        if known and word not in known and written == word and count < common and not word.startswith("+"):
            r[3] = "0"
            doubtful += 1
    out.write_text("".join("\t".join(r) + "\n" for r in rows), "utf-8")
    print(f"{doubtful:,} of {len(rows):,} words are doubtful")


def build(lang, binary, practice):
    lm, work = ROOT / "build" / "lm" / lang, WORK / lang
    out = ROOT / "build" / "model" / lang
    out.mkdir(parents=True, exist_ok=True)
    layout = json.loads((ROOT / "data/layouts/index.json").read_text("utf-8"))["languages"][lang][0]
    notice, rules = NOTICE, []

    if (work / "typos.tsv").exists():
        mined, learn, aside = (out / f"{n}.jsonl" for n in ("mined", "learn", "practice"))
        tests = sorted((ROOT / "bench" / "data").glob("*.test.jsonl"))
        tests = [t for t in tests if t.stem.split(".")[0] in ("wikipedia", "birkbeck", "aspell")]
        python("mined_typos.py", lang, layout, work, mined, "--score", 0.5, *(["--without", *tests] if tests else []))
        python("practice.py", "split", mined, learn, aside)
        python("learn_habits.py", lang, out / "mined-habits.tsv", learn)
        rules.append(out / "mined-habits.tsv")
        if practice:
            web = ROOT / "build" / "raw" / lang / "web.txt"
            python("practice.py", "make", lang, layout, work, web, aside, ROOT / "build" / "practice" / lang)
    if lang == "en":
        notice += sounds(lm / "vocab.tsv", out / "sounds.tsv")
        rules.append(out / "sounds.tsv")

    best = {}
    for path in rules:
        for line in path.read_text("utf-8").splitlines():
            want, got, cost = line.split("\t")
            best[want, got] = min(best.get((want, got), 99.0), float(cost))
    rows = sorted((c, w, g) for (w, g), c in best.items())
    (out / "habits.tsv").write_text("".join(f"{w}\t{g}\t{c:.3f}\n" for c, w, g in rows), "utf-8")
    (out / "notice.txt").write_text(notice, "utf-8")
    for name in ("vocab.tsv", "lm.arpa.gz"):
        (out / name).unlink(missing_ok=True)
    (out / "lm.arpa.gz").symlink_to(lm / "lm.arpa.gz")
    doubt(lm, work, out / "vocab.tsv")
    (ROOT / "models").mkdir(exist_ok=True)
    run(binary, "pack", lang, out, ROOT / "models" / f"{lang}.ksm")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("languages", nargs="+")
    ap.add_argument("--binary", type=Path, default=ROOT / "target" / "release" / "keystroke-build")
    ap.add_argument("--no-practice", action="store_true", help="do not make practice text")
    args = ap.parse_args()
    for lang in args.languages:
        build(lang, args.binary, not args.no_practice)


if __name__ == "__main__":
    main()
