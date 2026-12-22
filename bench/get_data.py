#!/usr/bin/env python3
"""Download the benchmark sources and write bench/data/<set>.<split>.jsonl.

    pip install wordfreq spylls
    python bench/get_data.py                 # everything
    python bench/get_data.py github words    # some of it

Downloads are cached in bench/cache/data. Nothing written by this script may
be committed: the sources keep their own terms, which bench/DATA.md lists.
"""

from __future__ import annotations

import argparse
import collections
import concurrent.futures as cf
import csv
import gzip
import hashlib
import html
import io
import itertools
import json
import os
import re
import struct
import sys
import tarfile
import time
import unicodedata
import urllib.request
import zipfile
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
CACHE = HERE / "cache" / "data"
OUT = HERE / "data"
AGENT = {"User-Agent": "keystroke-bench/1"}

AALTO = "https://userinterfaces.aalto.fi/136Mkeystrokes/data/Keystrokes.zip"
MOBILE = "https://userinterfaces.aalto.fi/typing37k/data/csv_raw_and_processed.zip"
# The corpus' own S3 bucket is gone; this is the Internet Archive's copy of it.
GITHUB = (
    "https://web.archive.org/web/20200906123950id_/https://github-typo-corpus"
    ".s3.amazonaws.com/data/github-typo-corpus.v1.0.0.jsonl.gz"
)
GITHUB_SHA256 = "98219d275a49ad28fca832891876c255581b890d893b6d9c974ceb454ba2909d"
MITTON = "https://titan.dcs.bbk.ac.uk/~ROGER/"
FLORES = "https://dl.fbaipublicfiles.com/nllb/flores200_dataset.tar.gz"
WMT = "https://huggingface.co/datasets/google/wmt24pp/resolve/main/en-%s.jsonl"


# --------------------------------------------------------------------------
# Small helpers


def log(*a) -> None:
    print(*a, file=sys.stderr, flush=True)


def h01(key: str) -> float:
    """A fixed pseudo-random number in [0, 1) for a string."""
    return int.from_bytes(hashlib.sha256(key.encode()).digest()[:8], "big") / 2**64


def split_of(key: str) -> str:
    return "dev" if h01("split:" + key) < 0.4 else "test"


def http(url: str, start: int | None = None, end: int | None = None) -> bytes:
    """GET, or bytes start..end-1 of a file, with a few retries."""
    head = dict(AGENT)
    if start is not None:
        head["Range"] = f"bytes={start}-{end - 1}"
    for attempt in range(5):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=head), timeout=120) as r:
                data = r.read()
            if start is None or len(data) == end - start:
                return data
        except OSError as err:
            if attempt == 4:
                raise
            log("retry", url, err)
        time.sleep(4 * 2**attempt)
    raise OSError(f"short read from {url}")


def cached(name: str, url: str) -> Path:
    path = CACHE / name
    if not path.exists():
        log("download", url)
        tmp = path.with_suffix(path.suffix + ".part")
        tmp.write_bytes(http(url))
        tmp.rename(path)
    return path


class RemoteFile(io.RawIOBase):
    """A seekable view of a file on a server that supports range requests."""

    def __init__(self, url: str):
        self.url, self.pos = url, 0
        with urllib.request.urlopen(urllib.request.Request(url, method="HEAD", headers=AGENT)) as r:
            self.size = int(r.headers["Content-Length"])

    def seekable(self):
        return True

    def readable(self):
        return True

    def tell(self):
        return self.pos

    def seek(self, off, whence=0):
        self.pos = off + (0, self.pos, self.size)[whence]
        return self.pos

    def readinto(self, buf):
        if self.pos >= self.size:
            return 0
        end = min(self.size, self.pos + len(buf))
        data = http(self.url, self.pos, end)
        buf[: len(data)] = data
        self.pos = end
        return len(data)


def stream_map(fn, items, chunk: int, workers: int = 2):
    """Like Pool.map, in order, but reading the input only as fast as needed."""
    waiting = collections.deque()
    items = iter(items)
    with cf.ProcessPoolExecutor(workers) as pool:
        while True:
            batch = list(itertools.islice(items, chunk))
            if batch:
                waiting.append(pool.submit(_batch, fn, batch))
            if waiting and (not batch or len(waiting) > 3 * workers):
                yield from waiting.popleft().result()
            if not batch and not waiting:
                return


def _batch(fn, batch):
    return [fn(x) for x in batch]


def write_set(name: str, split: str, records: list[dict]) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    path = OUT / f"{name}.{split}.jsonl"
    with open(path, "w", encoding="utf-8") as f:
        for r in records:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    n = collections.Counter(r["lang"] for r in records)
    log(f"{path.name}: {len(records)}", dict(n.most_common()))


def cap(records: list[dict], n: int, key="id") -> list[dict]:
    """A fixed random sample of at most n records, in a fixed order."""
    return sorted(records, key=lambda r: h01("cap:" + r[key]))[:n]


# --------------------------------------------------------------------------
# Aalto 136M keystrokes: fetch

AALTO_QWERTY = 6000  # participants sampled from the plain "qwerty" group
AALTO_TRAIN = 36000  # more participants, all from the dev side, for the train files


def aalto_participants(train: bool = False) -> dict[str, dict]:
    """Participants to read, with their questionnaire answers."""
    path = CACHE / "aalto_meta.txt"
    if not path.exists():
        z = zipfile.ZipFile(io.BufferedReader(RemoteFile(AALTO), 1 << 22))
        path.write_bytes(z.read("Keystrokes/files/metadata_participants.txt"))
    rows = csv.DictReader(io.StringIO(path.read_text("utf-8", "replace")), delimiter="\t", quoting=csv.QUOTE_NONE)
    rows = [r for r in rows if r["KEYBOARD_TYPE"] in ("full", "laptop")]
    plain = [r for r in rows if r["LAYOUT"] == "qwerty" and r["COUNTRY"] != "GB"]
    plain.sort(key=lambda r: h01("aalto:" + r["PARTICIPANT_ID"]))
    if train:
        rest = [r for r in plain[AALTO_QWERTY:] if split_of("person:" + r["PARTICIPANT_ID"]) == "dev"]
        return {r["PARTICIPANT_ID"]: r for r in rest[:AALTO_TRAIN]}
    keep = [r for r in rows if r["LAYOUT"] != "qwerty" or r["COUNTRY"] == "GB"]
    return {r["PARTICIPANT_ID"]: r for r in keep + plain[:AALTO_QWERTY]}


def parse_keystrokes(raw: bytes) -> list[dict]:
    """One participant's log as [{ts, target, input, keys: [[ms, letter, code]]}]."""
    out: dict[str, dict] = {}
    for line in raw.decode("utf-8", "replace").split("\n")[1:]:
        c = line.rstrip("\r").split("\t")
        if len(c) != 9 or not c[5].isdigit():
            continue
        s = out.setdefault(c[1], {"ts": c[1], "target": c[2], "input": c[3], "keys": []})
        s["keys"].append([int(c[5]), c[7], c[8]])
    for s in out.values():
        s["keys"].sort(key=lambda k: k[0])  # stable: ties keep the logged order
        t0 = s["keys"][0][0]
        for k in s["keys"]:
            k[0] -= t0
    return list(out.values())


def aalto_block(args) -> bytes:
    """Fetch one byte range of the archive; return the wanted logs, compressed."""
    start, end, members, train = args
    blob = http(AALTO, start, end)
    lines = []
    for pid, off, csize in members:
        p = off - start
        n, e = struct.unpack("<HH", blob[p + 26 : p + 30])
        a = p + 30 + n + e
        raw = zlib.decompressobj(-15).decompress(blob[a : a + csize])
        for s in parse_keystrokes(raw):
            if train and split_of("sentence:" + plain(tidy(s["target"]))) != "dev":
                continue
            lines.append(json.dumps({"pid": pid, **s}, ensure_ascii=False))
    return gzip.compress(("\n".join(lines) + "\n").encode() if lines else b"")


def fetch_aalto(train: bool = False) -> Path:
    """Read the 1.6 GB archive in 16 MB ranges, keeping only the sampled people."""
    path = CACHE / ("aalto_logs_train.jsonl.gz" if train else "aalto_logs.jsonl.gz")
    if path.exists():
        return path
    want = aalto_participants(train)
    log("aalto: reading", len(want), "participants")
    z = zipfile.ZipFile(io.BufferedReader(RemoteFile(AALTO), 1 << 22))
    info = sorted(z.infolist(), key=lambda i: i.header_offset)
    ends = [i.header_offset for i in info[1:]] + [z.start_dir]
    blocks, cur = [], None
    for i, end in zip(info, ends):
        m = re.fullmatch(r"Keystrokes/files/(\d+)_keystrokes\.txt", i.filename)
        if not m or m[1] not in want:
            continue
        member = (m[1], i.header_offset, i.compress_size)
        # Join neighbours; a gap of more than 256 kB starts a new request.
        if cur and i.header_offset - cur[1] < 1 << 18 and end - cur[0] < 1 << 24:
            cur[1] = end
            cur[2].append(member)
        else:
            cur = [i.header_offset, end, [member], train]
            blocks.append(cur)
    log("aalto:", len(blocks), "requests,", sum(b[1] - b[0] for b in blocks) >> 20, "MB")
    tmp = path.with_suffix(".part")
    with cf.ProcessPoolExecutor(2) as pool, open(tmp, "wb") as f:
        for k, data in enumerate(pool.map(aalto_block, blocks)):
            f.write(data)
            if k % 20 == 0:
                log(f"aalto: block {k + 1}/{len(blocks)}")
    tmp.rename(path)
    return path


# --------------------------------------------------------------------------
# Aalto mobile typing: fetch


def mobile_member(name: str):
    """Yield decompressed chunks of a file in the mobile archive.

    The archive is over 4 GB and was written without zip64 records, so its
    offsets are only right modulo 2^32.
    """
    z = zipfile.ZipFile(io.BufferedReader(RemoteFile(MOBILE), 1 << 20))
    info = z.getinfo(name)
    for off in (info.header_offset - 2**32, info.header_offset):
        head = http(MOBILE, off, off + 30) if off >= 0 else b""
        if head[:4] == b"PK\3\4":
            break
    else:
        raise ValueError(f"cannot find {name}")
    n, e = struct.unpack("<HH", head[26:30])
    pos, end = off + 30 + n + e, off + 30 + n + e + info.compress_size
    inflate = zlib.decompressobj(-15)
    while pos < end:
        step = min(1 << 24, end - pos)
        yield inflate.decompress(http(MOBILE, pos, pos + step))
        pos += step


def mysql_rows(chunks):
    """Rows of a MySQL OUTFILE csv: backslash escapes, \\N for null."""
    rest = b""
    for chunk in chunks:
        data = rest + chunk
        cut = data.rfind(b"\n") + 1
        rest = data[cut:]
        text = data[:cut].decode("utf-8", "replace")
        yield from csv.reader(io.StringIO(text), escapechar="\\", doublequote=False)


def fetch_mobile() -> Path:
    """Sentences typed without swipe, prediction or autocorrection, with the
    text box after every event."""
    path = CACHE / "mobile_logs.jsonl.gz"
    if path.exists():
        return path
    log("mobile: reading the tables")
    sent = {r[0]: r[1] for r in mysql_rows(mobile_member("Data_Raw/sentences.csv"))}
    people = {r[0]: r for r in mysql_rows(mobile_member("Data_Processed/open_participants.csv"))}
    sections = {}
    for r in mysql_rows(mobile_member("Data_Processed/open_test_sections.csv")):
        swipe, pred, auto = r[20:23]
        if r[1] in sent and swipe == pred == auto == "0":
            sections[r[0]] = {"pid": r[2], "ts": r[0], "target": sent[r[1]], "input": r[3], "states": []}
    log("mobile:", len(people), "participants,", len(sections), "plainly typed sentences; reading the event log")
    for k, r in enumerate(mysql_rows(mobile_member("Data_Processed/open_input_logdata.csv"))):
        s = sections.get(r[2])
        if s is not None and r[3] == "input":
            s["states"].append((int(r[0]), int(r[1]), r[7]))
        if k % 2_000_000 == 0:
            log("mobile: event", k)
    tmp = path.with_suffix(".part")
    with gzip.open(tmp, "wt", encoding="utf-8", compresslevel=4) as f:
        for s in sections.values():
            p = people.get(s["pid"])
            if p is None or not s["states"]:
                continue
            s["states"] = [t for _, _, t in sorted(s["states"])]
            s["layout"], s["device"], s["browser"] = p[9], p[3], p[2] or ""
            f.write(json.dumps(s, ensure_ascii=False) + "\n")
    tmp.rename(path)
    return path


# --------------------------------------------------------------------------
# Transcription logs: from key events to typed text

WORD = re.compile(r"[^\W_]+(?:['\u2019][^\W_]+)*")


def plain(text: str) -> str:
    """Lower case, letters, digits, apostrophes and single spaces only."""
    text = unicodedata.normalize("NFC", text).casefold().replace("\u2019", "'")
    text = "".join(c if c.isalnum() or c == "'" or unicodedata.combining(c) else " " for c in text)
    return " ".join(text.split())


class Prefix:
    """Which prefix of `target` does the text typed so far stand for?

    One row of a Damerau-Levenshtein table per typed character, kept on a
    stack so that a backspace costs nothing. Case is ignored.
    """

    BAND = 12

    def __init__(self, target: str):
        self.t = target.casefold()
        if len(self.t) != len(target):
            self.t = target.lower()
        self.rows = [list(range(len(self.t) + 1))]
        self.text: list[str] = []

    def push(self, c: str) -> None:
        c = c.lower()
        t, up, i = self.t, self.rows[-1], len(self.rows)
        lo, hi = max(1, i - self.BAND), min(len(t), i + self.BAND)
        row = [99] * (len(t) + 1)
        if lo == 1:
            row[0] = i
        before = self.rows[-2] if i > 1 else None
        last = self.text[-1] if self.text else ""
        for j in range(lo, hi + 1):
            best = min(up[j - 1] + (t[j - 1] != c), up[j] + 1, row[j - 1] + 1)
            if before and j > 1 and t[j - 2] == c and t[j - 1] == last:
                best = min(best, before[j - 2] + 1)
            row[j] = best
        self.rows.append(row)
        self.text.append(c)

    def pop(self) -> None:
        if self.text:
            self.rows.pop()
            self.text.pop()

    def where(self) -> tuple[int, bool]:
        """(end of the prefix, whether the evidence settles it).

        When the last key was wrong and the typist stopped there, several
        prefixes are equally close. The choice then uses no keyboard
        knowledge: the key that belongs next means one was skipped, a repeat
        of the last key is an extra press, anything else replaces the
        expected key.
        """
        row = self.rows[-1]
        if not self.text:
            return 0, True
        low = min(row)
        ends = [j for j, v in enumerate(row) if v == low]
        if len(ends) == 1:
            j = ends[0]
            return j, j > 0 and self.t[j - 1] == self.text[-1] or low == 0
        prev = self.rows[-2]
        was = min(range(len(prev)), key=lambda j: (prev[j], abs(j - len(self.text) + 1)))
        c = self.text[-1]
        for j in ends:
            if j == was + 2 and self.t[j - 1] == c:
                return j, False
        if was in ends and len(self.text) > 1 and self.text[-2] == c:
            return was, False
        return min(ends, key=lambda j: (abs(j - was - 1), j)), False


BACK = "\b"


def replay(keys: list[str]) -> str:
    out: list[str] = []
    for c in keys:
        if c == BACK:
            if out:
                out.pop()
        else:
            out.append(c)
    return "".join(out)


def first_pass(keys: list[str], target: str) -> tuple[str, int, bool]:
    """What the fingers produced at the first attempt at every place.

    Text that was deleted stays. Text typed afterwards is skipped for as long
    as it covers a part of the sentence that had already been attempted.
    Returns (text, number of corrections, whether every one was unambiguous).
    """
    buf, out = Prefix(target), []
    frontier, repairing, fixes, sure = 0, False, 0, True
    prev = ""
    for c in keys:
        if c == BACK:
            if prev != BACK and buf.text:
                end, clear = buf.where()
                if not repairing or end > frontier:
                    fixes += 1
                    sure = sure and clear
                frontier = max(frontier, end)
                repairing = True
            buf.pop()
        else:
            if repairing and buf.where()[0] >= frontier:
                repairing = False
            if not repairing:
                out.append(c)
            buf.push(c)
        prev = c
    return "".join(out), fixes, sure


def chunks(text: str, target: str) -> list[tuple[str, str]]:
    """Pair up the words of two strings: [(typed, meant)].

    Equal words at both ends are paired first. The middle is cut where an
    optimal character alignment matches a space with a space, so a pair may
    hold several words when a space was missed or added.
    """
    a, b = text.split(), target.split()
    i = 0
    while i < min(len(a), len(b)) and a[i] == b[i]:
        i += 1
    k = 0
    while k < min(len(a), len(b)) - i and a[-1 - k] == b[-1 - k]:
        k += 1
    head = [(w, w) for w in a[:i]]
    tail = [(w, w) for w in a[len(a) - k :]]
    text, target = " ".join(a[i : len(a) - k]), " ".join(b[i : len(b) - k])
    if not text or not target:
        return head + ([(text, target)] if text or target else []) + tail
    return head + align_words(text, target) + tail


def align_words(text: str, target: str) -> list[tuple[str, str]]:
    n, m = len(text), len(target)
    cost = [[0] * (m + 1) for _ in range(n + 1)]
    for i in range(n + 1):
        cost[i][0] = i
    for j in range(m + 1):
        cost[0][j] = j
    for i in range(1, n + 1):
        a, row, up = text[i - 1], cost[i], cost[i - 1]
        for j in range(1, m + 1):
            b = target[j - 1]
            sub = 0 if a == b else (3 if (a == " ") != (b == " ") else 1)
            row[j] = min(up[j - 1] + sub, up[j] + 1, row[j - 1] + 1)
    cuts, i, j = [], n, m
    while i and j:
        a, b = text[i - 1], target[j - 1]
        sub = 0 if a == b else (3 if (a == " ") != (b == " ") else 1)
        if cost[i][j] == cost[i - 1][j - 1] + sub:
            i, j = i - 1, j - 1
            if a == b == " ":
                cuts.append((i, j))
        elif cost[i][j] == cost[i - 1][j] + 1:
            i -= 1
        else:
            j -= 1
    out, pi, pj = [], 0, 0
    for i, j in cuts[::-1] + [(n, m)]:
        out.append((text[pi:i], target[pj:j]))
        pi, pj = i + 1, j + 1
    return out


def distance(a: str, b: str) -> int:
    """Damerau-Levenshtein distance (adjacent swaps count once)."""
    older, prev = [], list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        row = [i]
        for j, y in enumerate(b, 1):
            v = min(prev[j - 1] + (x != y), prev[j] + 1, row[j - 1] + 1)
            if i > 1 and j > 1 and x == b[j - 2] and a[i - 2] == y:
                v = min(v, older[j - 2] + 1)
            row.append(v)
        older, prev = prev, row
    return prev[-1]


_known: dict[tuple[str, str], float] = {}


def zipf(word: str, lang: str) -> float:
    from wordfreq import zipf_frequency

    key = (word, lang)
    if key not in _known:
        _known[key] = zipf_frequency(word, lang)
    return _known[key]


def strayed(text: str, target: str, lang: str = "en") -> str:
    """Why this is another sentence, not a mistyped one; "" if it is not.

    Works on `plain` text. Looks at each stretch between matching spaces. A
    stretch is a different text when nothing answers it, when its length is
    far off, or when it is made of real words that share less than half their
    letters with the target. Heavily mistyped non-words of about the right
    length stay in, however few letters they share.
    """
    for a, b in chunks(text, target):
        if a == b:
            continue
        if not a or not b:
            return "missing or extra word"
        d, size = distance(a, b), max(len(a), len(b))
        if abs(len(a) - len(b)) > max(2, 0.4 * len(b)):
            return "length"
        if 2 * d > size and size > 1 and all(zipf(w, lang) >= 3 for w in a.split()):
            return "different word"
    return ""


# --------------------------------------------------------------------------
# GitHub Typo Corpus

ISO = {
    "eng": "en", "deu": "de", "fra": "fr", "spa": "es", "por": "pt", "ita": "it", "rus": "ru",
    "nld": "nl", "pol": "pl", "tur": "tr", "ell": "el", "ukr": "uk", "swe": "sv", "kor": "ko",
    "vie": "vi", "ces": "cs", "hun": "hu", "dan": "da", "fin": "fi", "nob": "nb", "ron": "ro",
    "cat": "ca",
}  # fmt: skip
LAYOUT = {
    "en": "us", "de": "de", "fr": "fr", "es": "es", "pt": "br", "it": "it", "ru": "ru",
    "nl": "us-intl", "pl": "pl", "tr": "tr-q", "el": "gr", "uk": "ua", "sv": "se", "ko": "kr",
    "vi": "vn", "cs": "cz", "hu": "hu", "da": "dk", "fi": "fi", "nb": "no", "ro": "ro", "ca": "es",
}  # fmt: skip

CODE = re.compile(
    r"[{}<>=|\\$`~^\[\]@#%&*+]|\w[_/]\w|\w\(|\(\)|::|->|https?:|www\.|\w\.\w{2,}|--|;$|\.\.|(?<![\w'])'\w+'(?![\w'])"
)
CAMEL = re.compile(r"[a-z][A-Z]|[A-Z]{2,}[a-z]{2,}|[A-Za-z]\d|\d[A-Za-z]")
LEAD = re.compile(r"^\s*(?:(?://+[/!]?|/\*+|\*+/?|#+|--+|;+|%+|>+|<!--+|\"{3}|'{3}|[-+*\u2022]|\d+[.)]|\.\.|dnl|REM|rem)\s+|[*#>\"'/]+\s*)*")
TAIL = re.compile(r" ?(?:\*/|-->|\"{3}|\\n|\\)$")
SENT = re.compile(r"(?<=[.!?\u2026])\s+(?=[\"'\u201c\u00ab(]?\w)")


# The text of a translation or settings entry: msgstr "...", key: "...", <x>...</x>
ENTRY = re.compile(
    r"""^(?:msg\w+(?:\[\d\])?\s+"(?P<a>.+)"|"""
    r"""["']?[\w. -]+["']?\s*(?:=>|[:=])\s*(?P<q>["'])(?P<b>.+)(?P=q)[,;]?|"""
    r"""[\w-]+(?:[._][\w-]+)+\s*=\s*(?P<c>.+)|"""
    r"""<(?P<t>\w+)[^>]*>(?P<d>.+)</(?P=t)>)$"""
)


def unmark(line: str) -> str:
    """Drop comment signs, list marks and simple inline Markdown and HTML."""
    line = " ".join(html.unescape(line).split())
    if entry := ENTRY.match(line):
        line = entry["a"] or entry["b"] or entry["c"] or entry["d"]
    line = re.sub(r"\\([\"'])", r"\1", line)
    line = LEAD.sub("", line, count=1)
    while (cut := TAIL.sub("", line)) != line:
        line = cut
    line = re.sub(r"!?\[([^\]]*)\]\((?:[^()]|\([^()]*\))*\)", r"\1", line)
    line = re.sub(r"`([^`]+)`", r"\1", line)
    line = re.sub(r"</?(?:b|i|em|strong|p|li|a|code|span|h\d|br)\b[^>]*>", "", line)
    line = re.sub(r"(\*\*|__|\*)(?=\S)(.+?)(?<=\S)\1", r"\2", line)
    return " ".join(unicodedata.normalize("NFC", line).split())


def local_edit(a: str, b: str) -> bool:
    """A quick test: not a huge line, and the change spans at most 60 characters."""
    if max(len(a), len(b)) > 1500 or a == b:
        return False
    k = len(os.path.commonprefix([a, b]))
    tail = len(os.path.commonprefix([a[k:][::-1], b[k:][::-1]]))
    return max(len(a), len(b)) - k - tail <= 60


def bare(c: str) -> str:
    return unicodedata.normalize("NFD", c)[0]


def jamo(word: str) -> str:
    return unicodedata.normalize("NFD", word)


TENSES = {frozenset(p.split()) for p in ("run ran", "make made", "build built", "send sent", "get got", "come came")}
ENDINGS = ("s", "es", "ed", "d", "ing", "er", "ly", "n", "'s")


def inflection(a: str, b: str) -> bool:
    """English only: do the words differ by an ending, as in a grammar fix?"""
    if a[:-1] == b[:-1] and {a[-1:], b[-1:]} == {"s", "d"} or frozenset((a, b)) in TENSES:
        return True  # provides, provided
    for x, y in ((a, b), (b, a)):
        for e in ENDINGS:
            if x == y + e or (y.endswith("e") and x == y[:-1] + e) or (y.endswith("y") and x == y[:-1] + "i" + e):
                return True
    return a.replace("'", "") == b.replace("'", "") or {a, b} <= {"a", "an", "the", "is", "are", "was", "were", "be"}


def typo_kind(a: str, b: str, lang: str) -> str:
    """Is `a` -> `b` (words, lower case) the repair of a typing or spelling slip?

    "nonword": `a` is not a word and `b` is. "real": both are words. "": no.
    """
    if not a or not b or any(c.isdigit() for c in a + b):
        return ""
    if len(b.replace(" ", "")) < 2:
        return ""
    if lang == "ko":
        d = distance(jamo(a), jamo(b))
        return "nonword" if 0 < d <= 2 and " " not in a + b else ""
    d, size = distance(a, b), max(len(a), len(b))
    if d > max(1, 0.4 * size) or d > 4:
        return ""
    fa = min(zipf(w, lang) for w in a.split())
    fb = min(zipf(w, lang) for w in b.split())
    if a.replace("ё", "е") == b.replace("ё", "е"):
        return ""  # both spellings are normal Russian
    if fb >= 1.5 and fb - fa >= 1 and fa < 3 and not (" " in a and " " not in b):
        return "nonword"
    if fb >= 2 and fb - fa >= 0.5 and "".join(map(bare, a)) == "".join(map(bare, b)):
        return "nonword"  # only an accent is missing or wrong
    if lang == "en" and " " not in a + b and d == 1 and fa >= 3 and fb >= 3 and not inflection(a, b):
        return "real"
    return ""


def github_commit(line: str) -> list[dict]:
    """The edits of one commit that repair one mistyped line of prose."""
    commit, out = json.loads(line), []
    for k, e in enumerate(commit["edits"]):
        src, tgt = e["src"], e["tgt"]
        lang = ISO.get(tgt["lang"])
        if not lang or src["lang"] != tgt["lang"] or e.get("prob_typo", 1) < 0.7:
            continue
        if not local_edit(src["text"], tgt["text"]):
            continue
        a, b = unmark(src["text"]), unmark(tgt["text"])
        sa, sb = SENT.split(a), SENT.split(b)
        if len(sa) == len(sb):
            diff = [(x, y) for x, y in zip(sa, sb) if x != y]
            if len(diff) != 1:
                continue
            a, b = diff[0]
        if not 12 <= len(b) <= 220 or CODE.search(b) or CODE.search(a) or (lang == "en" and CAMEL.search(b)):
            continue
        pa, pb = plain(a), plain(b)
        if pa == pb or not 4 <= len(pb.split()) <= 40 or sum(c.isalpha() for c in b) < 0.7 * len(b):
            continue
        pairs = [(x, y) for x, y in chunks(pa, pb) if x != y]
        kinds = {typo_kind(x, y, lang) for x, y in pairs}
        if len(pairs) > 3 or "" in kinds:
            continue
        out.append(
            {
                "id": f"github-{commit['commit'][:12]}-{k}", "lang": lang, "layout": LAYOUT[lang],
                "text": a, "target": b, "source": "github-typo-corpus",
                "repo": commit["repo"].lower(), "pairs": pairs, "real": "real" in kinds,
            }
        )  # fmt: skip
    return out


def github_rows() -> list[dict]:
    path = cached("github-typo-corpus.v1.0.0.jsonl.gz", GITHUB)
    if hashlib.sha256(path.read_bytes()).hexdigest() != GITHUB_SHA256:
        raise ValueError("unexpected GitHub Typo Corpus file")
    with gzip.open(path, "rt", encoding="utf-8") as f:
        return [r for out in stream_map(github_commit, f, 200) for r in out]


def build_github() -> None:
    """github: the wrong word is not a word. github-real: it is (English)."""
    rows = github_rows()
    log("github: typo edits", len(rows))
    wrong = {(r["lang"], a) for r in rows if not r["real"] for a, _ in r["pairs"]}
    drop, seen, good = collections.Counter(), set(), []
    for r in rows:
        right = {b for _, b in r["pairs"]}
        others = [w for w in plain(r["target"]).split() if w not in right]
        if (r["text"], r["target"]) in seen:
            drop["same line again"] += 1
        elif r["lang"] != "ko" and any((r["lang"], w) in wrong and zipf(w, r["lang"]) < 3.5 for w in others):
            drop["another typo left in the target"] += 1
        elif r["real"] and any(variant(a, b, "") for a, b in r["pairs"]):
            drop["another accepted spelling"] += 1
        else:
            seen.add((r["text"], r["target"]))
            good.append(r)
    log("github: dropped", dict(drop))
    for name, real in (("github", False), ("github-real", True)):
        used = set()
        for split, limit in (("dev", 2500), ("test", 4000), ("train", None)):
            kept = []
            for lang in sorted({r["lang"] for r in good}):
                side = "test" if split == "test" else "dev"
                pool = [r for r in good if r["lang"] == lang and r["real"] == real and split_of("repo:" + r["repo"]) == side]
                pairs = collections.Counter()
                for r in cap(pool, len(pool)):
                    key = tuple(map(tuple, r["pairs"]))
                    if split == "train":
                        if r["id"] in used:
                            continue
                    elif pairs[key] >= 3 or pairs.total() >= limit:
                        continue
                    pairs[key] += 1
                    used.add(r["id"])
                    kept.append({k: v for k, v in r.items() if k not in ("repo", "pairs", "real")})
            write_set(name, split, kept)


# --------------------------------------------------------------------------
# Lists of misspelled words

WIKI = {  # fixed revisions of the misspelling lists that editors of each Wikipedia keep
    "es": "159102205",
    "nl": "68660614",
    "pt": "62178396",
    "tr": "30081596",
    "de": "242622304|245635998|246457570|246467164|249512505|251300579|253988756|254764885|"
    "256977457|257509176|257876198|259365185|270097922|270273122|271034174|271068254|"
    "271308367|272238762|272362088|272411735|272529896|272907679|273001451",
}


def wiki_pages(lang: str) -> str:
    path = CACHE / f"wiki-misspellings-{lang}.txt"
    if not path.exists():
        q = "action=query&prop=revisions&rvprop=content|ids&rvslots=main&format=json&formatversion=2"
        pages = json.loads(http(f"https://{lang}.wikipedia.org/w/api.php?{q}&revids={WIKI[lang]}"))
        path.write_text(
            "\n".join(p["revisions"][0]["slots"]["main"]["content"] for p in pages["query"]["pages"]), "utf-8"
        )
    return path.read_text("utf-8")


def wiki_pairs(lang: str):
    text = wiki_pages(lang)
    if lang == "de":
        yield from re.findall(r"\{\{\s*[Tt]ippfehler\s*\|([^|{}]+)\|([^|{}]+)\}\}", text)
    else:
        yield from re.findall(r"^\s+([^\s>][^>\n]*?)->([^\n,]+)$", text, re.M)


def mitton_pairs(name: str):
    """`$word` lines, each followed by its misspellings."""
    right = ""
    for line in cached(name, MITTON + name).read_text("latin-1").splitlines():
        line = line.strip()
        if line.startswith("$"):
            right = line[1:]
        elif line and right and right != "?":
            yield line, right


def word_records(pairs, name: str, lang: str, valid: set[str]) -> list[dict]:
    """One record per usable pair, with what was dropped counted in the log."""
    drop, right_of = collections.Counter(), collections.defaultdict(set)
    for a, b in pairs:
        a, b = (unicodedata.normalize("NFC", w.strip().replace("\u2019", "'")) for w in (a, b))
        if not all(re.fullmatch(r"[^\W\d_]+(?:['-][^\W\d_]+)*\.?", w) for w in (a, b)) or len(b) < 2:
            drop["not a single word"] += 1
        elif a.casefold() == b.casefold():
            drop["case only"] += 1
        elif a.casefold() in valid or zipf(a.casefold(), lang) >= 4:
            drop["the misspelling is itself a word"] += 1
        elif 2 * distance(a.casefold(), b.casefold()) > max(len(a), len(b)) + 1:
            drop["more than half the letters differ"] += 1
        else:
            right_of[a].add(b)
    out = []
    for a, bs in right_of.items():
        if len({b.casefold() for b in bs}) > 1:
            drop["several right answers"] += 1
            continue
        b = min(bs)
        rid = f"{name}-{lang}-{hashlib.sha256(f'{a}>{b}'.encode()).hexdigest()[:10]}"
        out.append({"id": rid, "lang": lang, "layout": LAYOUT[lang], "text": a, "target": b, "source": name})
    log(f"{name} {lang}: kept {len(out)}, dropped", dict(drop))
    return out


def build_words() -> None:
    files = {"birkbeck": "missp.dat", "aspell": "aspell.dat", "wikipedia": "wikipedia.dat"}
    lists = {k: list(mitton_pairs(f)) for k, f in files.items()}
    valid = {b.casefold() for pairs in lists.values() for _, b in pairs}
    for name, pairs in lists.items():
        pairs = [(a, b) for a, b in pairs if "_" not in a + b]
        records = word_records(pairs, name, "en", valid)
        if name == "wikipedia":
            for lang in WIKI:
                pairs = list(wiki_pairs(lang))
                records += word_records(pairs, name, lang, {b.casefold() for _, b in pairs})
        by_split = {"dev": [], "test": []}
        for r in records:
            by_split[split_of("word:" + r["target"].casefold())].append(r)
        used = set()
        for split, limit in (("dev", 2000), ("test", 3000), ("train", None)):
            kept = []
            for lang in sorted({r["lang"] for r in records}):
                pool = by_split["test" if split == "test" else "dev"]
                kept += cap([r for r in pool if r["lang"] == lang and r["id"] not in used], limit)
            used |= {r["id"] for r in kept}
            write_set(name, split, kept)


def build_holbrook() -> None:
    """Schoolchildren's sentences with tagged errors. The writer is the group."""
    out = {"dev": [], "test": []}
    writer, n, drop = "", 0, collections.Counter()
    tag = re.compile(r"<ERR targ=(.*?)>\s*(.*?)\s*</ERR>")
    for line in cached("holbrook-tagged.dat", MITTON + "holbrook-tagged.dat").read_text("latin-1").splitlines():
        line = line.strip()
        head = re.fullmatch(r"([A-Z][A-Z' .-]+?)\s+page \d+.*", line)
        if head:
            writer = head[1]
            continue
        if "<ERR" not in line:
            continue
        n += 1
        text, target, pos, spelling = "", "", 0, 0
        for m in tag.finditer(line):
            between = line[pos : m.start()]
            right, wrong = m[1].strip(), m[2].strip()
            if inflection(wrong.lower(), right.lower()) and wrong.lower().replace("'", "") != right.lower().replace("'", ""):
                wrong = right  # a grammar error, not a slip: repair it on both sides
            spelling += plain(wrong) != plain(right)
            text, target, pos = text + between + wrong, target + between + right, m.end()
            if right in ("?", ""):
                spelling = -999
        text, target = (re.sub(r"\s+([.,!?;:])", r"\1", " ".join((t + line[pos:]).split())) for t in (text, target))
        if spelling < 1:
            drop["unknown target or grammar only"] += 1
        elif "<" in text + target or not 2 <= len(target.split()) <= 40:
            drop["length or broken tag"] += 1
        else:
            out[split_of("holbrook:" + writer)].append(
                {"id": f"holbrook-{n}", "lang": "en", "layout": "us", "text": text, "target": target, "source": "holbrook"}
            )
    log("holbrook: dropped", dict(drop))
    for split, records in out.items():
        write_set("holbrook", split, records)
    write_set("holbrook", "train", [])  # the whole dev side is already in dev


# --------------------------------------------------------------------------
# Clean sentences

NLLB = {
    "en": "eng_Latn", "de": "deu_Latn", "fr": "fra_Latn", "es": "spa_Latn", "pt": "por_Latn",
    "it": "ita_Latn", "ru": "rus_Cyrl", "nl": "nld_Latn", "pl": "pol_Latn", "tr": "tur_Latn",
    "el": "ell_Grek", "uk": "ukr_Cyrl", "sv": "swe_Latn", "ko": "kor_Hang", "vi": "vie_Latn",
}  # fmt: skip
WMT_LANG = {
    "de": "de_DE", "fr": "fr_FR", "es": "es_MX", "pt": "pt_BR", "it": "it_IT", "ru": "ru_RU",
    "nl": "nl_NL", "pl": "pl_PL", "tr": "tr_TR", "el": "el_GR", "uk": "uk_UA", "sv": "sv_SE",
    "ko": "ko_KR", "vi": "vi_VN",
}  # fmt: skip


def tidy(text: str) -> str:
    return " ".join(unicodedata.normalize("NFC", text).replace("\u200b", "").replace("\ufeff", "").split())


DICTIONARIES = (
    "https://raw.githubusercontent.com/wooorm/dictionaries/8cfea406b505e4d7df52d5a19bce525df98c54ab/dictionaries/%s/index.%s"
)


def one_edit(word: str, letters: list[str]):
    """Every string one insertion, deletion, substitution or swap away."""
    for i in range(len(word) + 1):
        a, b = word[:i], word[i:]
        if b:
            yield a + b[1:]
            for c in letters:
                yield a + c + b[1:]
        if len(b) > 1:
            yield a + b[1] + b[0] + b[2:]
        for c in letters:
            yield a + c + b


def suspects(job: tuple[str, list[str]]) -> set[str]:
    """Words that are probably misspelled, by one rule for every language.

    A lower-case word of three letters or more that the Hunspell dictionary
    does not accept and that is one edit away from a word at least 100 times
    as frequent (wordfreq; a word it lacks counts as 1 in 10^9). Being in
    wordfreq does not clear a word: its lists include common misspellings.
    """
    from spylls.hunspell import Dictionary
    from wordfreq import get_frequency_dict

    lang, words = job
    freq = get_frequency_dict(lang, "best")
    letters = collections.Counter(c for w, f in freq.items() if f > 1e-6 for c in w if c.isalpha())
    letters = [c for c, n in letters.items() if n >= 20]
    near = set()
    for w in words:
        floor = 100 * (freq.get(w) or 1e-9)
        if floor < 0.1 and any(freq.get(x, 0) >= floor for x in one_edit(w, letters)):
            near.add(w)
    for ext in ("aff", "dic"):
        cached(f"hunspell-{lang}.{ext}", DICTIONARIES % (lang, ext))
    known = Dictionary.from_files(str(CACHE / f"hunspell-{lang}"))
    return {w for w in near if not known.lookup(w)}


def lower_words(text: str, lang: str) -> list[str]:
    """Lower-case words of 3+ letters; not parts of hyphenated words, tags or links."""
    out = []
    for token in text.replace("\u2019", "'").split():
        if re.search(r"[@#/\\_]|\w\.\w|\w-|-\w|\d", token):
            continue
        for w in WORD.findall(token):
            parts = w.split("'") if lang in ("fr", "it") else [w]
            out += [p for p in parts if len(p) >= 3 and p.islower()]
    return out


def drop_misspelled(parts: dict[str, list[dict]]) -> None:
    """Take records with a suspect word out of the clean sets, in place."""
    words = collections.defaultdict(set)
    for r in parts["dev"] + parts["test"]:
        words[r["lang"]].update(lower_words(r["text"], r["lang"]))
    langs = [lang for lang in words if lang != "ko"]  # wordfreq has no whole Korean words
    bad = dict(zip(langs, stream_map(suspects, [(lang, sorted(words[lang])) for lang in langs], 1)))
    for split, records in parts.items():
        kept = [r for r in records if bad.get(r["lang"], set()).isdisjoint(lower_words(r["text"], r["lang"]))]
        gone = collections.Counter(r["lang"] for r in records)
        gone.subtract(r["lang"] for r in kept)
        log(f"clean.{split}: {gone.total()} records dropped for a suspect word", dict(gone))
        records[:] = kept


def build_clean() -> None:
    """FLORES (encyclopedia, news, travel) and WMT24++ (posts, speech, fiction)."""
    tar = tarfile.open(cached("flores200_dataset.tar.gz", FLORES))
    parts = {"dev": [], "test": []}
    for lang, code in NLLB.items():
        pool = {"dev": [], "test": []}

        def add(rid, group, text, source, casual):
            text = tidy(text)
            if 3 <= len(text.split()) <= 45 and len(text) <= 300:
                r = {"id": rid, "lang": lang, "layout": LAYOUT[lang], "text": text, "target": text, "source": source}
                pool[split_of(group)].append((casual, r))

        for part in ("dev", "devtest"):
            data = tar.extractfile(f"./flores200_dataset/{part}/{code}.{part}").read().decode("utf-8")
            for i, line in enumerate(data.splitlines()):
                add(f"flores-{lang}-{part}-{i}", f"flores:{part}:{i}", line, "flores200", False)
        region = WMT_LANG.get(lang, "de_DE")
        path = cached(f"wmt24pp-{region}.jsonl", WMT % region)
        for line in path.read_text("utf-8").splitlines():
            r = json.loads(line)
            if r["is_bad_source"] or r["domain"] not in ("social", "speech", "literary"):
                continue
            text = r["source"] if lang == "en" else r["target"]
            for i, s in enumerate(p for q in text.splitlines() for p in SENT.split(q)):
                if lang == "en" and any(zipf(w, "en") == 0 for w in WORD.findall(s) if w.islower()):
                    continue  # the English side is raw posts, which do contain typos
                add(f"wmt24-{lang}-{r['segment_id']}-{i}", "wmt24:" + r["document_id"], s, "wmt24pp", True)
        for split, limit in (("dev", 400), ("test", 600)):
            for casual in (False, True):
                parts[split] += cap([r for c, r in pool[split] if c == casual], limit)
    drop_misspelled(parts)
    for split, records in parts.items():
        write_set("clean", split, records)


# --------------------------------------------------------------------------
# Aalto: build

# Which key gave ' and ? tells the layout that was really active; what people
# reported about their keyboard is often wrong. (character, JavaScript code)
EVIDENCE = {
    "us": {("'", "222"), ("?", "191")},
    "gb": {("'", "192"), ("?", "191")},
    "de": {("'", "191"), ("?", "219")},
    "fr": {("'", "52"), ("?", "188")},
    "hu": {("'", "49"), ("?", "188")},
}
REPORTED = {"us": "qwerty", "gb": "qwerty", "de": "qwertz", "hu": "qwertz", "fr": "azerty"}


def active_layout(sentences: list[dict], person: dict) -> str:
    """The layout id the key codes prove, or "" when they do not settle it."""
    seen = collections.Counter((c, k) for s in sentences for _, c, k in s["keys"] if c in ("'", "?"))
    if not seen:
        return ""
    fit = {lay: sum(n for x, n in seen.items() if x in ev) / seen.total() for lay, ev in EVIDENCE.items()}
    best = max(fit, key=fit.get)
    if fit[best] < 0.8 or ("'" not in {c for c, _ in seen} and best in ("us", "gb")):
        return ""
    if best not in ("us", "gb") and person["LAYOUT"] != REPORTED[best]:
        return ""  # Nordic keyboards share the German place of '
    if best == "us" and person["COUNTRY"] in ("GB", "IE"):
        return ""  # Firefox and Macs report 222 for a British ' as well
    return "be" if best == "fr" and person["COUNTRY"] == "BE" else best


def read_sentence(keys: list[str], typed: str, target: str) -> dict:
    """Compare one transcription with its target.

    final: (why it is not usable, text) as submitted.
    raw: the same for the first pass, whether every correction was
    unambiguous, and whether it has a mistake that was repaired later. Only
    when replaying the keys gives exactly the submitted text.
    """
    goal, done = plain(target), plain(typed)
    if broken(typed):  # often a curly apostrophe that the database lost
        return {"final": ("broken character", ""), "raw": ("broken character", "", True, False)}
    out = {"final": (strayed(done, goal) if done != goal else "", " ".join(typed.split()))}
    if done != goal:
        out["pairs"] = chunks(done, goal)
        if any(a != b and variant(a, b, target) for a, b in out["pairs"]):
            out["final"] = ("another accepted spelling", "")
    if keys and replay(keys).strip() == typed.strip():
        raw, _, sure = first_pass(keys, target) if BACK in keys else (typed, 0, True)
        got = plain(raw)
        why = strayed(got, goal) if got != goal else ""
        if any(a != b and variant(a, b, target) for a, b in chunks(got, goal)):
            why = "another accepted spelling"
        elif broken(raw):
            why = "broken character"
        out["raw"] = (why, " ".join(raw.split()), sure, got not in (goal, done))
    return out


def broken(text: str) -> bool:
    return "\ufffd" in text or not text.replace("\t", " ").strip().isprintable()


def aalto_person(job) -> tuple[str, list[dict]]:
    person, lines = job
    sentences = [json.loads(line) for line in lines]
    layout = active_layout(sentences, person)
    if not layout:
        return "", []
    mine, out = split_of("person:" + person["PARTICIPANT_ID"]), []
    for s in sentences:
        target, typed = tidy(s["target"]), tidy(s["input"])
        split = split_of("sentence:" + plain(target))
        if split != mine or not typed:
            continue
        keys = [BACK if c == "BKSP" else c for _, c, _ in s["keys"] if c == "BKSP" or len(c) == 1]
        if any(c == "" or c in ("DELETE", "INSERT") or c.startswith("ARW") for _, c, _ in s["keys"]):
            keys = []  # unlabelled keys or a moved caret: the log cannot be replayed
        r = read_sentence(keys, s["input"], target)
        r.update(ts=s["ts"], pid=person["PARTICIPANT_ID"], split=split, target=target, typed=typed)
        out.append(r)
    return layout, out


# Misspelled words in the prompts, found by reading the pool's rarest words.
PROMPT_SLIPS = {"azerbajian", "dijoubti", "fuschia", "importannce", "bereasonable"}


def bad_targets(rows: list[dict]) -> dict[str, str]:
    """Prompts whose own text has a mistake.

    Besides the listed words, the typists tell: when many people write the
    same other, much more ordinary word, the prompt is usually what is wrong
    ("we are dong OK"). A shared misspelling of a correct word is no reason
    to drop a prompt.
    """
    shown, other, out = collections.Counter(), collections.Counter(), {}
    for r in rows:
        shown[r["target"]] += 1
        words = plain(r["target"]).split()
        if PROMPT_SLIPS & set(words) or {"s", "t"} & set(words):
            out[r["target"]] = "listed word or lost apostrophe"
        for a, b in {(a, b) for a, b in r.get("pairs", []) if a != b and a and b}:
            other[r["target"], b, a] += 1
    for (t, b, a), n in other.items():
        share, plainer = n / shown[t], zipf(a, "en") - zipf(b, "en")
        if n >= 4 and (share >= 0.25 and plainer > 0 or share >= 0.08 and plainer >= 2):
            out[t] = f"{n} of {shown[t]} people wrote {a} for {b}"
    return out


BRITISH = [("our", "or"), ("tre", "ter"), ("ise", "ize"), ("isa", "iza"), ("isi", "izi"), ("ence", "ense")]
SPELLINGS = [set(p.split()) for p in ("fulfil fulfill", "practise practice", "disc disk", "grey gray", "discs disks")]


def variant(a: str, b: str, target: str) -> bool:
    """British and American spellings, and email for e-mail, are not mistakes."""
    if "-" in target and a.replace(" ", "") == b.replace(" ", ""):
        return True
    if {a, b} in SPELLINGS:
        return True
    if min(len(a), len(b)) < 5 or min(zipf(a, "en"), zipf(b, "en")) < 3.3:
        return False
    if min(len(a), len(b)) > 6 and a.endswith(("ed", "ing", "er")) and a.replace("ll", "l") == b.replace("ll", "l"):
        return True  # cancelled, canceled
    for x, y in BRITISH:
        a, b = a.replace(x, y), b.replace(x, y)
    return a == b


def spread(records: list[dict], limit: int, per_person: int = 3, per_target: int = 15) -> list[dict]:
    """A fixed random sample without a few people or sentences dominating it."""
    people, targets, out = collections.Counter(), collections.Counter(), []
    for r in sorted(records, key=lambda r: h01("cap:" + r["id"])):
        if people[r["participant"]] < per_person and targets[r["target"]] < per_target and len(out) < limit:
            people[r["participant"]] += 1
            targets[r["target"]] += 1
            out.append(r)
    return out


def emit_typing(rows: list[dict], name: str, source: str, limits: dict) -> None:
    """Write <name>-final and <name>-raw from read sentences with a layout.

    dev and test hold only sentences with a mistake (for raw: with one that
    the typist repaired). train holds every other usable sentence of the dev
    side, also those typed without a mistake, so that error rates can be read
    off it.
    """
    bad = bad_targets([r for r in rows if not r.get("more")])
    log(f"{name}: {len(bad)} sentences dropped for a mistake in the sentence itself")
    for t, why in sorted(bad.items()):
        log(f"    {t} ({why})")
    for kind in ("final", "raw"):
        drop, good = collections.Counter(), {"dev": [], "test": []}
        for r in rows:
            if kind not in r:
                drop["log does not replay"] += 1
                continue
            why, text, *more = r[kind]
            if r["target"] in bad:
                drop["mistake in target"] += 1
            elif why:
                drop[why] += 1
            else:
                rec = {
                    "id": f"{name}-{kind}-{r['ts']}", "lang": "en", "layout": r["layout"], "text": text,
                    "target": r["target"], "source": source,
                    "participant": hashlib.sha256(f"{name}:{r['pid']}".encode()).hexdigest()[:10],
                }  # fmt: skip
                if kind == "raw":
                    rec["certain"] = more[0]
                wrong = more[1] if kind == "raw" else plain(text) != plain(r["target"])
                good[r["split"]].append((wrong and not r.get("more"), rec))
        log(f"{name}-{kind}: usable", {k: len(v) for k, v in good.items()}, "dropped", dict(drop))
        used = set()
        for split, scale in (("dev", 1), ("test", 1.5)):
            kept = []
            for lay in sorted({rec["layout"] for _, rec in good[split]}):
                pool = [rec for ok, rec in good[split] if rec["layout"] == lay and ok]
                kept += spread(pool, int(limits.get(lay, 400) * scale))
            used |= {rec["id"] for rec in kept}
            write_set(f"{name}-{kind}", split, kept)
        rest = [rec for _, rec in good["dev"] if rec["id"] not in used]
        write_set(f"{name}-{kind}", "train", cap(rest, 200_000))


def build_aalto(train: bool = True) -> None:
    rows, layouts = [], collections.Counter()

    def jobs(more: bool):
        people = aalto_participants(more)
        pid, group = None, []
        with gzip.open(fetch_aalto(more), "rt", encoding="utf-8") as f:
            for line in f:
                who = line[9 : line.index('"', 9)]  # {"pid": "123", ...
                if who != pid:
                    if pid in people:
                        yield people[pid], group
                    pid, group = who, []
                group.append(line)
        if pid in people:
            yield people[pid], group

    for more in (False, True) if train else (False,):
        for layout, out in stream_map(aalto_person, jobs(more), 50):
            layouts[layout or "unsettled"] += 1
            rows += [{**r, "layout": layout, "more": more} for r in out]
    log("aalto: participants by layout", dict(layouts), "sentences", len(rows))
    emit_typing(rows, "aalto", "aalto-136m", {"us": 2000, "gb": 800})


def mobile_keys(states: list[str]) -> list[str]:
    """Turn successive contents of the text box into key presses."""
    keys, was = [], ""
    for now in states:
        if now == was:
            continue
        if len(now) == len(was) + 1 and now.startswith(was):
            keys.append(now[-1])
        elif was.startswith(now):
            keys += [BACK] * (len(was) - len(now))
        else:
            return []  # the caret moved or the phone inserted something
        was = now
    return keys


def mobile_line(line: str) -> dict | None:
    s = json.loads(line)
    # Nothing proves a phone's layout; the browser language must at least agree.
    layout = {"qwerty": "us", "qwertz": "de", "azerty": "fr"}.get(s["layout"])
    if layout in ("de", "fr") and not s["browser"].lower().startswith(layout):
        return None
    target, typed = tidy(s["target"]), tidy(s["input"])
    split = split_of("sentence:" + plain(target))
    keys = mobile_keys(s["states"])
    if not layout or not typed or not keys or split != split_of("mobile person:" + s["pid"]) or s["device"] != "mobile":
        return None
    r = read_sentence(keys, s["input"], target)
    r.update(ts=s["ts"], pid=s["pid"], split=split, target=target, typed=typed, layout=layout)
    return r if "raw" in r else None


def build_mobile() -> None:
    with gzip.open(fetch_mobile(), "rt", encoding="utf-8") as f:
        rows = [r for r in stream_map(mobile_line, f, 500) if r]
    log("mobile: usable sentences", len(rows))
    emit_typing(rows, "mobile", "aalto-37k", {"us": 2000})


# --------------------------------------------------------------------------

STEPS = {
    "aalto": build_aalto,
    "github": build_github,
    "words": build_words,
    "holbrook": build_holbrook,
    "clean": build_clean,
    "mobile": build_mobile,
}


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("steps", nargs="*", help=f"any of {', '.join(STEPS)} (default: all)")
    ap.add_argument("--no-train", action="store_true", help="skip the extra Aalto download for the train files")
    args = ap.parse_args()
    if unknown := set(args.steps) - set(STEPS):
        ap.error(f"unknown step: {', '.join(sorted(unknown))}")
    CACHE.mkdir(parents=True, exist_ok=True)
    for name in args.steps or STEPS:
        if name == "aalto":
            build_aalto(train=not args.no_train)
        else:
            STEPS[name]()


if __name__ == "__main__":
    main()
