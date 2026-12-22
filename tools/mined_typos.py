"""Picks the likely misspellings from what `kslm typos` found in a corpus.

The corpus pass pairs every rare word with much more frequent words of nearly
the same letters, and scores whether both turn up in the same contexts. Only
pairs that score well, where the rare word is no word of its own and neither is
a name, are kept, as one record per pair, ready for learn_habits.py and learn_presses.py.

    python tools/mined_typos.py en us build/lm-work/en out.jsonl [--without test.jsonl ...]

`--without` leaves out every pair whose right word is in the given files. It is
there to keep what is learned apart from what is tested.
"""

import argparse
import json
from pathlib import Path


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("lang")
    ap.add_argument("layout")
    ap.add_argument("work", type=Path, help="the directory with words.tsv, wide.tsv and typos.tsv")
    ap.add_argument("out", type=Path)
    ap.add_argument("--score", type=float, default=1.0, help="least context score")
    ap.add_argument("--ratio", type=float, default=30, help="how much more frequent the right word must be")
    ap.add_argument("--count", type=int, default=8, help="least count of the misspelling")
    ap.add_argument("--without", type=Path, nargs="*", default=[])
    ap.add_argument("--letters", type=int, default=5, help="least length of the right word")
    args = ap.parse_args()

    # Names look like each other and turn up in the same places.
    names = set()
    with open(args.work / "words.tsv", encoding="utf-8") as f:
        for line in f:
            word, *_, usual, _ = line.rstrip("\n").split("\t")
            if usual != word:
                names.add(word)

    # Letters that no key types are encoding faults, not slips.
    layouts = Path(__file__).resolve().parent.parent / "data" / "layouts"
    layout = json.loads((layouts / f"{args.layout}.json").read_text("utf-8"))
    typeable = set("".join(c for levels in layout["keys"].values() for c in levels if c).lower())
    for table in layout.get("dead", {}).values():
        typeable.update(table.values())
    composed = bool(layout.get("compose"))

    known = set()
    with open(args.work / "wide.tsv", encoding="utf-8") as f:
        for line in f:
            word, _, _, status = line.rstrip("\n").split("\t")
            if status.startswith("g"):
                known.add(word)
    held = set()
    for name in args.without:
        for line in open(name, encoding="utf-8"):
            r = json.loads(line)
            if r["lang"] == args.lang and " " not in r["target"].strip():
                held.add(r["target"].strip().lower())

    best = {}
    with open(args.work / "typos.tsv", encoding="utf-8") as f:
        for line in f:
            typed, meant, n, m, score, kind, _ = line.rstrip("\n").split("\t")
            n, m, score = int(n), int(m), float(score)
            if kind != "edit" or typed in known or meant in held or n < args.count:
                continue
            if not composed and not typeable.issuperset(typed) and not set(meant).issuperset(set(typed) - typeable):
                continue
            if typed in names or meant in names or len(meant) < args.letters:
                continue
            if score > best.get(typed, (args.score - 1e-9, None))[0] and m >= args.ratio * n:
                best[typed] = score, meant
    with open(args.out, "w", encoding="utf-8") as f:
        for i, (typed, (_, meant)) in enumerate(sorted(best.items())):
            r = dict(id=f"mined-{args.lang}-{i}", lang=args.lang, layout=args.layout, text=typed, target=meant)
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    print(f"{args.lang}: {len(best)} misspellings, {len(held)} words held back")


if __name__ == "__main__":
    main()
