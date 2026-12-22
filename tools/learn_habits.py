"""Learns how people misspell a language from (typed, meant) word pairs.

Every mistake is cut out with up to one letter of context on each side and
counted, after Brill and Moore (2000). The cost of a habit is the negative log
of how often its left side is written that way among misspelled words.

    python tools/learn_habits.py en build/lm/en/habits.tsv bench/data/birkbeck.train.jsonl ...
"""

import json
import math
import re
import sys
from collections import Counter, defaultdict

MAX_WANT, MAX_GOT = 4, 3
VOWELS = set("aeiouyäöüåæøœáéíóúàèìòùâêîôûãõаеёиоуыэюяіїєαεηιουωάέήίόύώ")


def words(record):
    """Pairs of words that differ, from one benchmark record."""
    typed, meant = (re.findall(r"[^\W\d_]+(?:'[^\W\d_]+)*", record[k].lower().replace("’", "'")) for k in ("text", "target"))
    if len(typed) == len(meant):
        yield from ((a, b) for a, b in zip(typed, meant) if a != b)


def align(typed, meant):
    """Edit script as [(meant part, typed part)], with sensible tie breaks."""
    n, m = len(meant), len(typed)
    cost = [[0.0] * (m + 1) for _ in range(n + 1)]
    back = [[None] * (m + 1) for _ in range(n + 1)]
    for i in range(n + 1):
        for j in range(m + 1):
            if i == j == 0:
                continue
            best = []
            if i and j:
                a, b = meant[i - 1], typed[j - 1]
                same = 0 if a == b else 0.9 if (a in VOWELS) == (b in VOWELS) else 1.3
                best.append((cost[i - 1][j - 1] + same, (1, 1)))
            if i:
                double = i > 1 and meant[i - 1] == meant[i - 2]
                best.append((cost[i - 1][j] + (0.8 if double else 1), (1, 0)))
            if j:
                double = j > 1 and typed[j - 1] == typed[j - 2]
                best.append((cost[i][j - 1] + (0.8 if double else 1), (0, 1)))
            if i > 1 and j > 1 and meant[i - 2 : i] == typed[j - 2 : j][::-1] and meant[i - 1] != meant[i - 2]:
                best.append((cost[i - 2][j - 2] + 1, (2, 2)))
            cost[i][j], back[i][j] = min(best)
    out, i, j = [], n, m
    while i or j:
        a, b = back[i][j]
        out.append((meant[i - a : i], typed[j - b : j]))
        i, j = i - a, j - b
    return out[::-1], cost[n][m]


def habits(typed, meant):
    """Every habit that explains one mistake, or a run of them, in the word."""
    script, distance = align(typed, meant)
    if distance > max(2.2, 0.45 * len(meant)):
        return
    script = [("^", "^"), *script, ("$", "$")]
    k = 0
    while k < len(script):
        if script[k][0] == script[k][1]:
            k += 1
            continue
        end = k
        while script[end][0] != script[end][1]:
            end += 1
        for lo in (k, k - 1):
            for hi in (end, end + 1):
                want = "".join(a for a, _ in script[lo:hi])
                got = "".join(b for _, b in script[lo:hi])
                if want.strip("^$") and got.strip("^$"):
                    yield want, got
        k = end


def main(lang, out, files):
    count, spread, seen = Counter(), defaultdict(set), Counter()
    pairs = 0
    for name in files:
        for line in open(name, encoding="utf-8"):
            record = json.loads(line)
            if record["lang"] != lang:
                continue
            for typed, meant in words(record):
                pairs += 1
                marked = f"^{meant}$"
                parts = {marked[i:j] for i in range(len(marked)) for j in range(i + 1, min(len(marked), i + MAX_WANT + 2) + 1)}
                seen.update(parts)
                for h in set(habits(typed, meant)):
                    count[h] += 1
                    spread[h].add(meant)
    rows = []
    for (want, got), n in count.items():
        size = len(want.strip("^$")), len(got.strip("^$"))
        if n < 3 or len(spread[want, got]) < 3 or size[0] > MAX_WANT or size[1] > MAX_GOT:
            continue
        rows.append((-math.log((n - 0.7) / (seen[want] + 2)), want, got))
    # A longer habit earns its place only by being likelier than a shorter one inside it.
    best = {(w, g): c for c, w, g in rows}
    kept = []
    for c, w, g in rows:
        inner = [(w[a : len(w) - b], g[a : len(g) - b]) for a in (0, 1) for b in (0, 1) if a + b]
        if any(best.get(x, 99) <= c + 0.15 for x in inner if x[0] and x[1]):
            continue
        kept.append((c, w, g))
    kept.sort()
    with open(out, "w", encoding="utf-8") as f:
        f.writelines(f"{w}\t{g}\t{c:.3f}\n" for c, w, g in kept)
    print(f"{lang}: {pairs} misspellings, {len(kept)} habits")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], sys.argv[3:])
