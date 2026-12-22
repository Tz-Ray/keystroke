"""Measures how fingers miss, from sentences people really typed.

Reads (text, target) records, lines the presses up with the intended keys, and
prints the statistics that the key-press model needs: how often presses go
wrong, where wrong presses land relative to the intended key, and how error
rates differ from one sentence to the next (the model's "ways of typing").

    python tools/learn_presses.py bench/data/aalto-raw.train.jsonl [--limit 50000]
"""

import argparse
import json
import math
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
KEYS = json.loads((ROOT / "data/geometry.json").read_text(encoding="utf-8"))["keys"]


def layout(name, cache={}):
    if name not in cache:
        keys = json.loads((ROOT / f"data/layouts/{name}.json").read_text(encoding="utf-8"))["keys"]
        table = {" ": "Space"}
        for level in (0, 1):
            for code, chars in keys.items():
                if code in KEYS and len(chars) > level and chars[level]:
                    table.setdefault(chars[level], code)
        cache[name] = table
    return cache[name]


def near(a, b):
    ka, kb = KEYS[a], KEYS[b]
    return math.hypot(ka["x"] - kb["x"], ka["y"] - kb["y"])


def align(want, got):
    """Cheapest edit script as (kind, want index, got index)."""
    n, m = len(want), len(got)
    row = [[0.0] * (m + 1) for _ in range(n + 1)]
    back = [[""] * (m + 1) for _ in range(n + 1)]
    for i in range(n + 1):
        lo, hi = max(0, i - 12), min(m, i + 12)
        for j in range(m + 1):
            if i == j == 0:
                continue
            if not lo <= j <= hi:
                row[i][j] = 1e9
                continue
            best = (1e9, "")
            if i and j:
                a, b = want[i - 1], got[j - 1]
                cost = 0 if a == b else 0.9 if near(a, b) < 1.3 else 1.4
                best = min(best, (row[i - 1][j - 1] + cost, "hit" if a == b else "sub"))
            if i:
                best = min(best, (row[i - 1][j] + 1, "del"))
            if j:
                best = min(best, (row[i][j - 1] + 1, "ins"))
            if i > 1 and j > 1 and want[i - 1] == got[j - 2] and want[i - 2] == got[j - 1] and want[i - 1] != want[i - 2]:
                best = min(best, (row[i - 2][j - 2] + 1.1, "swap"))
            row[i][j], back[i][j] = best
    out, i, j = [], n, m
    while i or j:
        kind = back[i][j]
        i -= {"hit": 1, "sub": 1, "del": 1, "ins": 0, "swap": 2}[kind]
        j -= {"hit": 1, "sub": 1, "del": 0, "ins": 1, "swap": 2}[kind]
        out.append((kind, i, j))
    return out[::-1], row[n][m]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--limit", type=int, default=30000)
    args = ap.parse_args()
    kinds, offsets, pairs, extra, spaces = Counter(), Counter(), Counter(), Counter(), Counter()
    hands, presses = Counter(), 0
    rates = []
    with open(args.file, encoding="utf-8") as f:
        for n, line in enumerate(f):
            if n == args.limit:
                break
            r = json.loads(line)
            keys = layout(r["layout"])
            want = [keys.get(c) or keys.get(c.lower()) for c in r["target"]]
            got = [keys.get(c) or keys.get(c.lower()) for c in r["text"]]
            if None in want or None in got or not want:
                continue
            script, cost = align(want, got)
            if cost > 0.6 * len(want):
                continue
            presses += len(want)
            wrong = 0
            for kind, i, j in script:
                kinds[kind] += 1
                wrong += kind != "hit"
                if kind == "sub":
                    a, b = want[i], got[j]
                    if "Space" in (a, b):
                        spaces["other key for space" if a == "Space" else "space for other key"] += 1
                    else:
                        offsets[round(KEYS[b]["x"] - KEYS[a]["x"], 2), KEYS[b]["y"] - KEYS[a]["y"]] += 1
                        pairs[r["target"][i].lower(), r["text"][j].lower()] += 1
                        hands[KEYS[a]["hand"] == KEYS[b]["hand"]] += 1
                elif kind == "del":
                    double = i and want[i - 1] == want[i] or i + 1 < len(want) and want[i + 1] == want[i]
                    extra["skipped space" if want[i] == "Space" else "skipped one of a double" if double else "skipped"] += 1
                elif kind == "ins":
                    around = [want[k] for k in (i - 1, i) if 0 <= k < len(want)]
                    d = min((near(got[j], a) for a in around), default=9)
                    extra["extra space" if got[j] == "Space" else "extra repeat" if d == 0 else "extra neighbour" if d < 1.3 else "extra other"] += 1
                elif kind == "swap":
                    a, b = want[i], want[i + 1]
                    if "Space" in (a, b):
                        extra["swap with space"] += 1
                    else:
                        extra["swap across hands" if KEYS[a]["hand"] != KEYS[b]["hand"] else "swap in one hand"] += 1
            rates.append(wrong / len(want))
    show = lambda c, k=99: "\n".join(f"  {str(a):34}{n:8}{100 * n / presses:9.4f}%" for a, n in c.most_common(k))
    print(f"{len(rates)} sentences, {presses} presses\n{show(kinds)}\n{show(extra)}\n{show(spaces)}")
    print("wrong key, same hand:", dict(hands))
    total = sum(offsets.values()) or 1
    print("where wrong presses land (dx, dy in key widths):")
    print("\n".join(f"  {str(a):16}{100 * n / total:7.2f}%" for a, n in offsets.most_common(24)))
    adjacent = sum(n for (x, y), n in offsets.items() if math.hypot(x, y) < 1.3)
    print(f"  on a neighbour: {100 * adjacent / total:.1f}%")
    print("commonest:", " ".join(f"{a}>{b}:{n}" for (a, b), n in pairs.most_common(40)))
    rates.sort()
    print("wrong presses per sentence, percentiles:", {q: round(rates[min(len(rates) - 1, int(q / 100 * len(rates)))], 4) for q in (10, 25, 50, 75, 90, 95, 99)})


if __name__ == "__main__":
    main()
