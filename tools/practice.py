"""Makes practice text to tune the engine on, so that no benchmark is needed.

Takes sentences that the language model has not seen, and spoils them in two
ways: a simulated pair of hands (bench/synth.py) mistypes them, or words are
replaced by misspellings found in the corpus (mined_typos.py). A share of the
misspellings is set aside for this and must not be used to learn habits.

    python tools/practice.py split mined.jsonl learn.jsonl practice.jsonl
    python tools/practice.py make en us build/lm-work/en build/raw/en/web.txt practice.jsonl OUTDIR

Writes slips, sloppy, wild, spelling, words and clean, one record per line in
the format of bench/DATA.md.
"""

import argparse
import hashlib
import json
import random
import re
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "bench"))

WORD = re.compile(r"\d[\d.,:]*|[^\W\d_]+(?:['’][^\W\d_]+)*")
SIZE = 1500


def read(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f]


def write(path, records):
    with open(path, "w", encoding="utf-8") as f:
        f.writelines(json.dumps(r, ensure_ascii=False) + "\n" for r in records)
    print(f"{path}: {len(records)}")


def split(args):
    """By the right word, so that no word is on both sides."""
    sides = [], []
    for r in read(args.mined):
        sides[hashlib.sha256(r["target"].encode()).digest()[0] % 4 == 0].append(r)
    write(args.learn, sides[0])
    write(args.practice, sides[1])


def normal(sentence):
    return " ".join("<num>" if w[0].isdigit() else w.lower().replace("’", "'") for w in WORD.findall(sentence))


def unseen(work, web, wanted, megabytes):
    """Held-out sentences the way they stand in the corpus."""
    held = set()
    with open(work / "heldout_all.tsv", encoding="utf-8") as f:
        for line in f:
            held.add(line.rstrip("\n").split("\t")[1])
    out, read_so_far = {}, 0
    with open(web, encoding="utf-8", errors="replace") as f:
        while len(out) < wanted and read_so_far < megabytes * 1e6:
            line = f.readline(1 << 20)
            if not line:
                break
            read_so_far += len(line)
            for s in re.split(r"(?<=[.!?…])\s+", line.strip()):
                if 20 <= len(s) <= 220 and "\ufffd" not in s:
                    n = normal(s)
                    if n in held and 4 <= n.count(" ") + 1 <= 35:
                        out[n] = " ".join(s.split())
    return out


def make(args):
    import synth  # the simulated hands of the benchmark

    rng = random.Random(7)
    pairs = read(args.pairs)
    misspelled = defaultdict(list)
    for r in pairs:
        misspelled[r["target"]].append(r["text"])
    typos = set()
    with open(args.work / "typos.tsv", encoding="utf-8") as f:
        for line in f:
            c = line.split("\t")
            if float(c[4]) > 0.5 and int(c[3]) > 30 * int(c[2]):
                typos.add(c[0])

    board = synth.Keyboard(args.layout)
    items = []
    for n, s in unseen(args.work, args.web, 12 * SIZE, args.megabytes).items():
        s = " ".join(s.translate(synth.PLAIN).split())
        presses = board.press(s)
        if presses and board.show(presses) == s and not typos.intersection(n.split()):
            items.append((s, presses))
    items.sort(key=lambda x: hashlib.sha256(x[0].encode()).digest())
    print(f"{len(items)} sentences")

    def record(name, i, text, target):
        return dict(id=f"practice-{name}-{i}", lang=args.lang, layout=args.layout, text=text, target=target)

    args.out.mkdir(parents=True, exist_ok=True)
    write(args.out / "clean.jsonl", [record("clean", i, s, s) for i, (s, _) in enumerate(items[:SIZE])])
    # Everyday typing has a few slips in a hundred presses.
    for name, rates in dict(slips=(0.01, 0.02, 0.04), sloppy=(0.08, 0.15), wild=(0.30,)).items():
        out = []
        for rate in rates:
            slop = synth.calibrate((args.layout, [p for _, p in items[:40]], rate))
            for s, presses in items[SIZE : SIZE + SIZE // len(rates)]:
                typist = synth.Typist(board, slop, synth.hurry_for(rate), rng)
                text = board.show([(code, lv) for _, _, code, lv in typist.type(presses)])
                if normal(text) != normal(s):
                    out.append((text, s))
        rng.shuffle(out)
        write(args.out / f"{name}.jsonl", [record(name, i, *x) for i, x in enumerate(out)])
    out = []
    for s, _ in items:
        found = [m for m in WORD.finditer(s) if m.group() in misspelled]
        if found:
            m = rng.choice(found)
            out.append((s[: m.start()] + rng.choice(misspelled[m.group()]) + s[m.end() :], s))
    write(args.out / "spelling.jsonl", [record("spelling", i, *x) for i, x in enumerate(out[:SIZE])])
    rng.shuffle(pairs)
    write(args.out / "words.jsonl", pairs[:SIZE])


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(required=True)
    p = sub.add_parser("split")
    for name in ("mined", "learn", "practice"):
        p.add_argument(name, type=Path)
    p.set_defaults(run=split)
    p = sub.add_parser("make")
    p.add_argument("lang")
    p.add_argument("layout")
    for name in ("work", "web", "pairs", "out"):
        p.add_argument(name, type=Path)
    p.add_argument("--megabytes", type=int, default=600, help="how much of the corpus to look through")
    p.set_defaults(run=make)
    args = ap.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
