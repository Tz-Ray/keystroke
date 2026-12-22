"""Learns which spellings sound alike from a pronunciation dictionary.

People who do not know a spelling write what they hear: `pershion` for
`precision`, `boutyfull` for `beautiful`. Letters are aligned with sounds, and
the cost of writing `want` as `got` is the negative log of the chance that the
sound of `want` is spelled `got`:

    P(got | want) = sum over sounds of P(sound | want) * P(got | sound)

    python tools/learn_sounds.py cmudict.dict vocab.tsv sounds.tsv [--words 40000]

`cmudict.dict` is the CMU Pronouncing Dictionary; `vocab.tsv` has a word and
its count on each line and says which words are common.
"""

import argparse
import math
import re
from collections import Counter, defaultdict

MAX_LETTERS = 4
MAX_GOT = 3
SILENT = ()


def pronunciations(path, common):
    out = []
    for line in open(path, encoding="utf-8"):
        head, *sounds = line.split("#")[0].split()
        word = re.sub(r"\(\d+\)$", "", head)
        if word in common and word.isalpha() and word.isascii():
            out.append((word, tuple(s.rstrip("012") for s in sounds)))
    return out


def pieces(i, j, n, m):
    """How many letters and sounds the next piece may take."""
    for a in range(1, min(MAX_LETTERS, n - i) + 1):
        if j < m:
            yield a, 1
    if j + 1 < m:
        yield 1, 2
    yield 1, 0


def align(word, sounds, cost):
    n, m = len(word), len(sounds)
    best = {(0, 0): (0.0, None)}
    for i in range(n):
        for j in range(m + 1):
            if (i, j) not in best:
                continue
            c = best[i, j][0]
            for a, b in pieces(i, j, n, m):
                to = i + a, j + b
                new = c + cost(word[i : i + a], sounds[j : j + b])
                if to not in best or new < best[to][0]:
                    best[to] = new, (i, j)
    if (n, m) not in best:
        return None
    out, at = [], (n, m)
    while best[at][1] is not None:
        i, j = best[at][1]
        out.append((word[i : at[0]], sounds[j : at[1]]))
        at = i, j
    return out[::-1]


def first_guess(letters, sounds):
    """Before anything is counted: short pieces, consonants for consonants."""
    if not sounds:
        return 3.0 if letters in "aeiouhwy" else 3.5
    vowel = [s[0] in "AEIOU" for s in sounds]
    agree = (letters[0] in "aeiouy") == vowel[0]
    return 1.5 * (len(letters) - 1) + 2.0 * (len(sounds) - 1) + (0 if agree else 3) + 1


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("dictionary")
    ap.add_argument("vocab")
    ap.add_argument("out")
    ap.add_argument("--words", type=int, default=40000)
    ap.add_argument("--rounds", type=int, default=4)
    ap.add_argument("--most", type=float, default=4.5, help="leave out what costs more")
    args = ap.parse_args()

    counts = {}
    for line in open(args.vocab, encoding="utf-8"):
        word, count = line.rstrip("\n").split("\t")[:2]
        counts[word.lower()] = max(float(count), counts.get(word.lower(), 0))
    common = set(sorted(counts, key=counts.get, reverse=True)[: args.words])
    entries = pronunciations(args.dictionary, common)

    cost = first_guess
    for _ in range(args.rounds):
        pair, by_sound = Counter(), Counter()
        for word, sounds in entries:
            for piece in align(word, sounds, cost) or ():
                pair[piece] += 1
                by_sound[piece[1]] += 1
        total = sum(pair.values())
        table = {p: -math.log(n / total) for p, n in pair.items()}
        unseen = math.log(total) + 2
        # Joint probabilities already make long pieces pay for being rare.
        cost = lambda a, b, table=table, unseen=unseen: table.get((a, b), unseen + len(a))  # noqa: E731

    by_letters = defaultdict(list)
    spelled = defaultdict(list)
    # `pr` stands for one sound now and then, but nearly always for two.
    seen = Counter(
        word[i : i + a]
        for word, _ in entries
        for a in range(1, MAX_LETTERS + 1)
        for i in range(len(word) - a + 1)
    )
    for (letters, sound), n in pair.items():
        if n >= 5:
            by_letters[letters].append((sound, n))
            spelled[sound].append((letters, n))
    rows = []
    for want, sounds in by_letters.items():
        chance = Counter()
        for sound, n in sounds:
            if sound == SILENT:
                continue
            for got, k in spelled[sound]:
                chance[got] += n / seen[want] * k / by_sound[sound]
        for got, p in chance.items():
            if got != want and len(got) <= MAX_GOT and -math.log(p) <= args.most:
                rows.append((-math.log(p), want, got))
    rows.sort()
    with open(args.out, "w", encoding="utf-8") as f:
        f.writelines(f"{w}\t{g}\t{c:.3f}\n" for c, w, g in rows)
    print(f"{len(entries)} pronunciations, {len(spelled)} sounds, {len(rows)} ways to misspell by ear")


if __name__ == "__main__":
    main()
