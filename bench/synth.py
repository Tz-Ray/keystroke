#!/usr/bin/env python3
"""Mistype clean sentences with a simulated pair of hands.

    python bench/synth.py            # needs bench/data/clean.*.jsonl

Writes synth-05, synth-15, synth-30, synth-50 (the number is the percentage of
wrong key presses), synth-shift (a hand resting one column off) and
synth-layout (another layout is active).

The simulation has no table of likely errors and no edit operations: a finger
aims at the middle of a key, lands somewhere else, and whatever lies under it
goes down. It reads only data/geometry.json and data/layouts/*.json. The engine
does not use it, but its settings were tuned on text that this simulation
mistyped (tools/practice.py), which gives it an advantage on these sets.
"""

from __future__ import annotations

import collections
import concurrent.futures as cf
import hashlib
import json
import math
import random
import sys
import unicodedata
from pathlib import Path

HERE = Path(__file__).resolve().parent
DATA = HERE.parent / "data"
OUT = HERE / "data"

RATES = (0.05, 0.15, 0.30, 0.50)
SHIFT_RATE = 0.02  # ordinary mistakes on top of a shifted hand
SIZE = {"dev": 200, "test": 300}  # sentences per language and set


# --------------------------------------------------------------------------
# Text <-> key presses. A press is (key code, level).

JAMO_L = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"
JAMO_V = "ㅏㅐㅑㅒㅓㅔㅕㅖㅗㅘㅙㅚㅛㅜㅝㅞㅟㅠㅡㅢㅣ"
JAMO_T = " ㄱㄲㄳㄴㄵㄶㄷㄹㄺㄻㄼㄽㄾㄿㅀㅁㅂㅄㅅㅆㅇㅈㅊㅋㅌㅍㅎ"
JOINED = {
    "ㅘ": "ㅗㅏ", "ㅙ": "ㅗㅐ", "ㅚ": "ㅗㅣ", "ㅝ": "ㅜㅓ", "ㅞ": "ㅜㅔ", "ㅟ": "ㅜㅣ", "ㅢ": "ㅡㅣ",
    "ㄳ": "ㄱㅅ", "ㄵ": "ㄴㅈ", "ㄶ": "ㄴㅎ", "ㄺ": "ㄹㄱ", "ㄻ": "ㄹㅁ", "ㄼ": "ㄹㅂ", "ㄽ": "ㄹㅅ",
    "ㄾ": "ㄹㅌ", "ㄿ": "ㄹㅍ", "ㅀ": "ㄹㅎ", "ㅄ": "ㅂㅅ",
}  # fmt: skip
JOIN = {v: k for k, v in JOINED.items()}


def hangul_split(text: str) -> str:
    """Syllables to the letters a Dubeolsik keyboard has."""
    out = []
    for c in unicodedata.normalize("NFC", text):
        n = ord(c) - 0xAC00
        if 0 <= n < 11172:
            parts = JAMO_L[n // 588] + JAMO_V[n % 588 // 28] + JAMO_T[n % 28].strip()
        else:
            parts = c
        out += [JOINED.get(p, p) for p in parts]
    return "".join(out)


def hangul_join(letters: str) -> str:
    """What a Korean input method shows for a run of letters."""
    out, lead, vowel, tail = [], "", "", ""

    def flush():
        nonlocal lead, vowel, tail
        if lead and vowel:
            n = JAMO_L.index(lead) * 588 + JAMO_V.index(vowel) * 28 + JAMO_T.index(tail or " ")
            out.append(chr(0xAC00 + n))
        else:
            out.append(lead + vowel)
        lead = vowel = tail = ""

    for c in letters:
        if c in JAMO_V:
            if tail:  # the last consonant belongs to the new syllable
                keep, move = JOINED[tail] if tail in JOINED else ("", tail)
                tail = keep
                flush()
                lead, vowel = move, c
            elif vowel:
                if vowel + c in JOIN:
                    vowel = JOIN[vowel + c]
                else:
                    flush()
                    vowel = c
            else:
                vowel = c
        elif c in JAMO_L:
            if lead and vowel and not tail and c in JAMO_T:
                tail = c
            elif tail and tail + c in JOIN:
                tail = JOIN[tail + c]
            else:
                flush()
                lead = c
        else:
            flush()
            out.append(c)
    flush()
    return "".join(out)


TONES = {"s": "\u0301", "f": "\u0300", "r": "\u0309", "x": "\u0303", "j": "\u0323"}
TONE_KEY = {v: k for k, v in TONES.items()}
SHAPE = {"\u0302": None, "\u031b": "w", "\u0306": "w"}  # circumflex doubles the letter


def telex_keys(word: str) -> str:
    """Vietnamese letters to Telex keys, with the tone key at the end."""
    out, tone = [], ""
    for c in unicodedata.normalize("NFD", word):
        if c in TONE_KEY:
            tone = TONE_KEY[c]
        elif c in SHAPE:
            out.append(SHAPE[c] or out[-1].lower())
        elif c in "đĐ":
            out += ["d" if c == "đ" else "D", "d"]
        else:
            out.append(c)
    return "".join(out) + tone


def place_tone(letters: list[str]) -> int:
    """Index of the vowel that carries the tone (hòa, thúy; toán, thuế)."""
    low = [unicodedata.normalize("NFD", c.lower())[0] for c in letters]
    start = 0
    if "".join(low[:2]) in ("qu", "gi") and any(c in "aeiouy" for c in low[2:]):
        start = 2
    vowels = [i for i in range(start, len(low)) if low[i] in "aeiouy"]
    if not vowels:
        return -1
    run = [i for i in vowels if i - vowels[0] == vowels.index(i)]
    marked = [i for i in run if len(unicodedata.normalize("NFD", letters[i])) > 1]
    if marked:
        return marked[-1]
    if len(run) == 1:
        return run[0]
    if run[-1] + 1 < len(low):  # a consonant follows
        return run[-1]
    return run[1] if len(run) > 2 else run[0]


def telex_word(keys: str) -> str:
    """What a Telex input method shows for the keys of one word."""
    out: list[str] = []  # letters with their shape, without tone
    tone = ""
    for k in keys:
        low = k.lower()
        base = [unicodedata.normalize("NFD", c.lower())[0] for c in out]
        if low in TONES and any(b in "aeiouy" for b in base):
            if tone == low:  # the same tone twice types the key itself
                tone = ""
                out.append(k)
            else:
                tone = low
            continue
        if low == "d" and out and out[-1] in "dD":
            out[-1] = "đ" if out[-1] == "d" else "Đ"
            continue
        if low in "aeo" and out and base[-1] == low and len(unicodedata.normalize("NFD", out[-1])) == 1:
            out[-1] = unicodedata.normalize("NFC", out[-1] + "\u0302")
            continue
        if low == "w" and base:
            if base[-2:] == ["u", "o"]:
                out[-2:] = [unicodedata.normalize("NFC", c[0] + "\u031b") for c in map(strip_marks, out[-2:])]
                continue
            i = max((i for i, b in enumerate(base) if b in "aou"), default=-1)
            if i >= 0 and len(unicodedata.normalize("NFD", out[i])) == 1:
                if base[i] == "o" and i and base[i - 1] == "u" and (i < 2 or base[i - 2] != "q"):
                    out[i - 1] = unicodedata.normalize("NFC", strip_marks(out[i - 1]) + "\u031b")
                out[i] = unicodedata.normalize("NFC", out[i] + ("\u0306" if base[i] == "a" else "\u031b"))
                continue
        out.append(k)
    if tone:
        i = place_tone(out)
        if i < 0:
            out.append(tone)
        else:
            out[i] = unicodedata.normalize("NFC", out[i] + TONES[tone])
    return "".join(out)


def strip_marks(c: str) -> str:
    return unicodedata.normalize("NFD", c)[0]


class Keyboard:
    def __init__(self, layout: str):
        geo = json.loads((DATA / "geometry.json").read_text("utf-8"))["keys"]
        lay = json.loads((DATA / "layouts" / f"{layout}.json").read_text("utf-8"))
        self.id, self.keys, self.compose = layout, lay["keys"], lay.get("compose", "")
        self.dead = lay.get("dead", {})
        self.place = {}
        for code in self.keys:
            if code in geo:
                g = geo[code]
                if "iso" in g and "IntlBackslash" in self.keys:
                    g = {**g, **g["iso"]}
                self.place[code] = (g["x"], g["y"], g.get("width", 1.0) / 2, g["hand"])
        self.rows = collections.defaultdict(list)
        for code, (x, y, half, _) in self.place.items():
            self.rows[round(y)].append((x - half, x + half, code))
        self.to_keys: dict[str, list] = {}
        order = [(lv, code) for lv in range(4) for code in self.keys if code in self.place]
        for lv, code in order:
            c = self.keys[code][lv]
            if c and c not in self.dead and len(c) == 1:
                self.to_keys.setdefault(c, [(code, lv)])
        marks = {self.keys[code][lv]: (code, lv) for lv, code in reversed(order) if self.keys[code][lv] in self.dead}
        for mark, table in self.dead.items():
            for base, result in table.items():
                if mark in marks and base in self.to_keys and len(self.to_keys[base]) == 1:
                    self.to_keys.setdefault(result, [marks[mark], *self.to_keys[base]])

    def press(self, text: str) -> list | None:
        """The key presses for a text, or None if it cannot be typed here."""
        if self.compose == "hangul":
            text = hangul_split(text)
        elif self.compose == "telex":
            text = "".join(telex_keys(w) for w in letter_runs(text))
        out = []
        for c in text:
            if c not in self.to_keys:
                return None
            out += self.to_keys[c]
        return out

    def show(self, presses: list) -> str:
        """The text that appears for a list of key presses."""
        out, mark = [], ""
        for code, lv in presses:
            c = self.keys.get(code, [""])
            c = c[lv] if lv < len(c) else ""
            if not c:
                continue
            if mark:
                c = self.dead[mark].get(c, "" if c in self.dead else c)
                mark = ""
                if c:
                    out.append(c)
            elif c in self.dead:
                mark = c
            else:
                out.append(c)
        text = "".join(out)
        if self.compose == "hangul":
            return hangul_join(text)
        if self.compose == "telex":
            return "".join(telex_word(w) for w in letter_runs(text))
        return text

    def under(self, x: float, y: float) -> str:
        """The key at a point, or "" beside the keyboard."""
        for a, b, code in self.rows.get(math.floor(y + 0.5), ()):
            if a <= x < b:
                return code
        return ""


def letter_runs(text: str) -> list[str]:
    out: list[str] = []
    for c in unicodedata.normalize("NFC", text):
        if out and c.isalpha() and out[-1][-1].isalpha():
            out[-1] += c
        else:
            out.append(c)
    return out


# --------------------------------------------------------------------------
# The typist


class Typist:
    """Two hands with a position error that wanders, and imperfect timing.

    `slop` is the spread of landing points in key widths. `hurry` scales the
    faults of timing and force: a key not pressed deep enough, a key that
    bounces, two keys in the wrong order.
    """

    FINGER = 0.13  # half the width of the part of a fingertip that presses
    SPACE = 0.030  # chance at hurry 1 that the thumb does not press through
    SOFT = 0.018  # the same for a finger
    BOUNCE = 0.012
    JITTER = 0.16  # spread of the moment of a press, in mean intervals between keys

    def __init__(self, board: Keyboard, slop: float, hurry: float, rng: random.Random, rest=None):
        self.board, self.slop, self.hurry, self.rng = board, slop, hurry, rng
        self.rest = rest or {"L": (0.0, 0.0), "R": (0.0, 0.0)}

    def type(self, presses: list) -> list[tuple[float, int, str, int]]:
        """[(time, index of the intended press, key that went down, level)]"""
        rng, s = self.rng, self.slop
        drift = {"L": [rng.gauss(0, s / 2), rng.gauss(0, s / 3)], "R": [rng.gauss(0, s / 2), rng.gauss(0, s / 3)]}
        events, clock = [], 0.0
        for i, (code, lv) in enumerate(presses):
            x, y, half, hand = self.board.place[code]
            thumb = code == "Space"
            for d, spread in zip((0, 1), (s / 2, s / 3)):  # each hand wanders slowly
                drift[hand][d] = 0.9 * drift[hand][d] + math.sqrt(1 - 0.81) * rng.gauss(0, spread)
            clock += rng.gammavariate(6, 1 / 6)
            when = clock + rng.gauss(0, self.JITTER * min(self.hurry, 1.5))
            if rng.random() < self.hurry * (self.SPACE if thumb else self.SOFT):
                continue
            px = x + rng.gauss(0, 0.9 * s) + drift[hand][0] + (0 if thumb else self.rest[hand][0])
            py = y + rng.gauss(0, 0.7 * s) + drift[hand][1] + (0 if thumb else self.rest[hand][1])
            down = self.board.under(px, py)
            if down:
                events.append((when, i, down, lv))
                if rng.random() < self.hurry * self.BOUNCE:
                    events.append((when + 0.1, i, down, lv))
            # The rest of the fingertip may take a neighbouring key along.
            side = self.board.under(px + rng.choice((-1, 1)) * self.FINGER, py)
            if side and side != down and rng.random() < 0.35:
                events.append((when + rng.uniform(-0.1, 0.1), i, side, lv))
        return sorted(events)


def wrong_share(presses: list, events: list) -> float:
    """Share of intended presses that did not come out as exactly that key, in turn."""
    got = collections.defaultdict(list)
    for pos, (_, i, code, _) in enumerate(events):
        got[i].append((pos, code))
    bad, last = 0, -1
    for i, (code, _) in enumerate(presses):
        ok = len(got[i]) == 1 and got[i][0][1] == code and got[i][0][0] > last
        last = max([last] + [pos for pos, _ in got[i]])
        bad += not ok
    return bad / max(1, len(presses))


def hurry_for(rate: float) -> float:
    """Timing faults grow with the rate, but more slowly than bad aim."""
    return 3 * rate**0.7


def calibrate(job) -> float:
    """The slop at which this share of presses goes wrong on these sentences."""
    layout, samples, rate = job
    board = Keyboard(layout)
    lo, hi = 0.0, 2.0
    for _ in range(10):
        mid = (lo + hi) / 2
        rng = random.Random(1)
        bad = total = 0
        for p in samples:
            bad += wrong_share(p, Typist(board, mid, hurry_for(rate), rng).type(p)) * len(p)
            total += len(p)
        lo, hi = (mid, hi) if bad / total < rate else (lo, mid)
    return (lo + hi) / 2


# --------------------------------------------------------------------------
# The sets

PLAIN = str.maketrans(
    {
        "\u2019": "'", "\u2018": "'", "\u201c": '"', "\u201d": '"', "\u201e": '"', "\u00ab": '"', "\u00bb": '"',
        "\u2013": "-", "\u2014": "-", "\u2212": "-", "\u00a0": " ", "\u202f": " ", "\u2026": "...",
    }
)  # fmt: skip


def rng_for(*key) -> random.Random:
    return random.Random(int.from_bytes(hashlib.sha256(repr(key).encode()).digest()[:8], "big"))


def load(split: str, boards: dict) -> dict[str, list]:
    """Clean sentences per language that the layout can type and show again."""
    out, lost = collections.defaultdict(list), collections.Counter()
    for line in open(OUT / f"clean.{split}.jsonl", encoding="utf-8"):
        r = json.loads(line)
        board = boards.setdefault(r["layout"], Keyboard(r["layout"]))
        text = " ".join(r["target"].translate(PLAIN).split())
        if "://" in text or "@" in text:
            continue
        presses = board.press(text)
        if presses is None or board.show(presses) != text:
            lost[r["lang"]] += 1
        elif len(presses) >= 15:
            out[r["lang"]].append((r["id"], r["layout"], text, presses))
    for items in out.values():
        items.sort(key=lambda t: hashlib.sha256(f"synth:{t[0]}".encode()).digest())
    print(f"clean.{split}: cannot be typed on the layout:", dict(lost), file=sys.stderr)
    return out


def write(name: str, split: str, records: list[dict]) -> None:
    with open(OUT / f"{name}.{split}.jsonl", "w", encoding="utf-8") as f:
        for r in records:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    share = sum(r.get("wrong", 0) for r in records) / max(1, len(records))
    langs = collections.Counter(r["lang"] for r in records)
    print(f"{name}.{split}: {len(records)}, mean share of wrong presses {share:.3f}", dict(langs), file=sys.stderr)


def record(name, item, lang, text, **more) -> dict:
    rid, layout, target, _ = item
    return {
        "id": f"{name}-{rid}", "lang": lang, "layout": layout, "text": text, "target": target, "source": "synth", **more
    }  # fmt: skip


def aims(boards: dict) -> dict:
    """slop for each (language, rate), always measured on the dev sentences."""
    clean, jobs = load("dev", boards), {}
    for lang, items in clean.items():
        for rate in (SHIFT_RATE, *RATES):
            jobs[lang, rate] = (items[0][1], [it[3] for it in items[:20]], rate)
    with cf.ProcessPoolExecutor(2) as pool:
        return dict(zip(jobs, pool.map(calibrate, jobs.values())))


def build(split: str, boards: dict, slops: dict) -> None:
    clean = load(split, boards)
    n = SIZE[split]
    for rate in RATES:
        name, out = f"synth-{round(100 * rate):02d}", []
        for lang, items in clean.items():
            board = boards[items[0][1]]
            for it in items[:n]:
                rng = rng_for(name, it[0])
                events = Typist(board, slops[lang, rate], hurry_for(rate), rng).type(it[3])
                text = " ".join(board.show([(c, lv) for _, _, c, lv in events]).split())
                out.append(record(name, it, lang, text, wrong=round(wrong_share(it[3], events), 3)))
        write(name, split, out)

    out = []
    for lang, items in clean.items():
        board = boards[items[0][1]]
        for it in items[:n]:
            rng = rng_for("synth-shift", it[0])
            hands = rng.choice(("L", "R", "L", "R", "LR"))
            by = 1.0 if rng.random() < 0.75 else -1.0
            rest = {h: (by if h in hands else 0.0, 0.0) for h in "LR"}
            events = Typist(board, slops[lang, SHIFT_RATE], hurry_for(SHIFT_RATE), rng, rest).type(it[3])
            text = " ".join(board.show([(c, lv) for _, _, c, lv in events]).split())
            share = round(wrong_share(it[3], events), 3)
            out.append(record("synth-shift", it, lang, text, hands=hands, shift=int(by), wrong=share))
    write("synth-shift", split, out)

    out = []
    for lang, items in clean.items():
        if lang == "en":
            others = ["ru", "ua", "gr", "kr", "de", "fr", "tr-q"]
            jobs = [(it, others[k % len(others)]) for k, it in enumerate(items[: 2 * n])]
        else:
            jobs = [(it, "us") for it in items[:n]]
        for it, active in jobs:
            board = boards.setdefault(active, Keyboard(active))
            text = " ".join(board.show(it[3]).split())
            if text != it[2]:
                out.append(record("synth-layout", it, lang, text, active=active))
    write("synth-layout", split, out)


def main() -> None:
    boards: dict[str, Keyboard] = {}
    slops = aims(boards)
    for rate in (SHIFT_RATE, *RATES):
        print(f"slop at {rate}:", {lang: round(v, 2) for (lang, r), v in slops.items() if r == rate}, file=sys.stderr)
    for split in sys.argv[1:] or ("dev", "test"):
        build(split, boards, slops)


if __name__ == "__main__":
    main()
