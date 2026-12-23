#!/usr/bin/env python3
"""Builds the language-model inputs for Keystroke.

    python3.11 -m venv tools/.venv-lm
    tools/.venv-lm/bin/pip install -r tools/lm/requirements.txt
    tools/.venv-lm/bin/python tools/build_lm.py en de fr ...

It needs Rust, about 6 GB of memory and 5 GB of disk per language.

For each language this writes build/lm/<lang>/: vocab.tsv, lm.arpa.gz,
heldout.txt, meta.json and, last, READY. Work files go to build/lm-work/<lang>/
and raw downloads to build/raw/<lang>/. A step whose output already exists is
skipped, so an interrupted build carries on where it stopped.

Steps: fetch text and dictionaries, count words, pick a wide word list, encode
the training text as word numbers, find misspellings, choose the vocabulary,
build and prune the Kneser-Ney model, check the written file.
"""

import argparse
import datetime
import functools
import hashlib
import json
import math
import multiprocessing
import re
import subprocess
import sys
import unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LM = ROOT / "tools" / "lm"
sys.path.insert(0, str(LM))
from languages import LANGS  # noqa: E402

KSLM = LM / "target" / "release" / "kslm"
RAW = ROOT / "build" / "raw"
OUT = ROOT / "build" / "lm"
WORK = ROOT / "build" / "lm-work"
NICE = ["nice", "-n", "15"]
FIRST = 3  # word numbers 0, 1, 2 are </s>, <unk>, <num>

# Words that must survive vocabulary selection, and misspellings that must not.
PROBES = {
    "en": dict(keep="gonna wanna lol omg btw idk don't can't i'm y'all ain't john london google iphone covid bitcoin "
                    "chatgpt kubernetes javascript github youtube tiktok instagram selfie emoji",
               drop="teh recieve definately alot wich becuase thier seperate occured untill goverment"),
}


def rel(x) -> str:
    p = Path(x)
    try:
        return str(p.resolve().relative_to(ROOT))
    except ValueError:
        return str(x)


class Steps:
    """Runs kslm and remembers each step's JSON result in the work folder."""

    def __init__(self, lang: str):
        self.lang = lang
        self.dir = WORK / lang
        self.dir.mkdir(parents=True, exist_ok=True)
        self.file = self.dir / "steps.json"
        self.done = json.loads(self.file.read_text()) if self.file.exists() else {}

    def save(self, name: str, result, command: str) -> None:
        self.done[name] = {"result": result, "command": command}
        self.file.write_text(json.dumps(self.done, indent=1, ensure_ascii=False) + "\n")

    def kslm(self, name: str, *args, output: Path):
        if name in self.done and output.exists():
            return self.done[name]["result"]
        command = " ".join(["kslm", *(rel(a) if isinstance(a, Path) else str(a) for a in args)])
        print(f"[{self.lang}] {command}", flush=True)
        r = subprocess.run(NICE + [str(KSLM), *map(str, args)], stdout=subprocess.PIPE, text=True, check=True)
        lines = [line for line in r.stdout.splitlines() if line.startswith("{")]
        result = json.loads(lines[-1]) if lines else None
        self.save(name, result, command)
        return result


# Scripts ---------------------------------------------------------------------

@functools.lru_cache(maxsize=None)
def char_script(c: str) -> str:
    if c == "'":
        return "apos"
    if unicodedata.category(c).startswith("M"):
        return "mark"
    name = unicodedata.name(c, "")
    for s in ("LATIN", "CYRILLIC", "GREEK", "HANGUL"):
        if name.startswith(s):
            return s.lower()
    return "other"


def word_script(w: str):
    kinds = {char_script(c) for c in w.removeprefix("+")} - {"apos", "mark"}
    return kinds.pop() if len(kinds) == 1 else None


# Dictionaries ----------------------------------------------------------------

_H = None


def _hinit(names, folder, lang):
    global _H
    import hunspell

    _H = ([hunspell.Hunspell(n, hunspell_data_dir=folder) for n in names], lang)


def _cap(w: str, lang: str) -> str:
    if lang == "tr" and w[:1] in ("i", "ı"):
        return ("İ" if w[0] == "i" else "I") + w[1:]
    return w[:1].upper() + w[1:]


def _hcheck(batch):
    hs, lang = _H
    out = []
    for w, surf in batch:
        ok = False
        if not w.startswith("+"):
            for f in dict.fromkeys([surf, w, _cap(w, lang)]):  # commonest casing first
                for h in hs:
                    try:
                        ok = h.spell(f)
                    except (UnicodeError, ValueError):
                        ok = False
                    if ok:
                        break
                if ok:
                    break
        out.append(ok)
    return out


def hunspell_known(lang: str, rows) -> list[bool]:
    names = [d.rsplit("/", 1)[1] for d in LANGS[lang]["dicts"]]
    folder = str(RAW / lang / "dict")
    batches = [rows[i:i + 2000] for i in range(0, len(rows), 2000)]
    with multiprocessing.Pool(2, initializer=_hinit, initargs=(names, folder, lang)) as pool:
        return [x for b in pool.imap(_hcheck, batches) for x in b]


MOJIBAKE = re.compile("[\u0250-\u02af]|äô")  # IPA letters (spam) and UTF-8 read as Mac Roman
ENTITIES = {"ldquo", "rdquo", "lsquo", "rsquo", "bdquo", "laquo", "raquo", "nbsp", "mdash", "ndash", "hellip", "quot"}
VOCAB_RULES = 5  # bump when choose_vocab changes; older vocabularies are rebuilt
NOUN_CAPITALS = {"de"}  # capitalised words are not a sign of names here
ELIDED = {"fr": ["l", "d", "j", "m", "t", "s", "c", "n", "qu", "jusqu", "lorsqu", "puisqu"],
          "it": ["l", "d", "c", "un", "dell", "all", "dall", "nell", "sull", "quest", "quell"]}


CIRCUMFLEX = str.maketrans("âîû", "aiu")
TONOS = dict(zip("άέήίόύώΐΰ", "αεηιουωϊϋ"))


def fold(s: str) -> str:
    return "".join(ch for ch in unicodedata.normalize("NFD", s) if not unicodedata.combining(ch))


def ascii_only(s: str) -> str:
    return "".join(ch for ch in s if ch.isascii())


TOKEN_RULES = json.loads((ROOT / "data" / "tokenization_tests.json").read_text(encoding="utf-8"))["rules"]


def wordfreq_list(lang: str):
    import wordfreq

    wl = "large" if lang in wordfreq.available_languages("large") else "best"
    if lang not in wordfreq.available_languages(wl):
        return None, {}
    return wl, {w: wordfreq.zipf_frequency(w, lang, wl) for w in wordfreq.get_frequency_dict(lang, wl)}


# Steps -----------------------------------------------------------------------

def fetch(lang: str) -> dict:
    src = RAW / lang / "sources.json"
    if not src.exists():
        subprocess.run(NICE + [sys.executable, str(LM / "fetch.py"), lang, str(RAW)], check=True, cwd=LM)
    return json.loads(src.read_text())


def read_words(path: Path):
    rows = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            w, web, tat, df, seen, lower, surf, surf_n = line.rstrip("\n").split("\t")
            rows.append((w, int(web), int(tat), int(df), surf, int(seen), int(lower)))
    return rows


def wide_list(lang: str, st: Steps, rows) -> Path:
    """Words with a plausible spelling for the language, by count, with their
    Hunspell status: g (known) or c (to be checked)."""
    path = st.dir / "wide.tsv"
    cfg = LANGS[lang]
    if path.exists() and "wide" in st.done and st.done["wide"]["result"].get("dicts", cfg["dicts"]) == cfg["dicts"]:
        return path
    for k in ("encode", "idcount", "typos", "vocab", "kn", "check"):  # all depend on the list
        st.done.pop(k, None)
    main = cfg["script"]
    keep = []
    for w, web, tat, df, surf, *_ in rows:
        s = word_script(w)
        if s == main or (s == "latin" and main != "latin"):
            keep.append((w, web, tat, df, surf))
        if len(keep) >= cfg.get("wide", 2) * cfg["vocab"]:
            break
    known = hunspell_known(lang, [(r[0], r[4]) for r in keep])
    with open(path, "w", encoding="utf-8") as f:
        for r, k in zip(keep, known):
            f.write(f"{r[0]}\t{r[1]}\t{r[2]}\t{'g' if k else 'c'}\n")
    st.save("wide", {"words": len(keep), "limit": f"{cfg.get('wide', 2)} x vocab", "dicts": cfg["dicts"],
                     "hunspell_known": sum(known),
                     "min_count": keep[-1][1] + keep[-1][2]},
            "build_lm.py: wide word list")
    return path


def korean_wide(lang: str, st: Steps, rows, tokens_hint: int) -> Path:
    """Korean: the wide list is the final vocabulary. It holds eojeol with
    enough evidence plus `+ending` tokens: suffixes of one to three syllables
    that follow at least 50 different frequent eojeol. Unknown eojeol are split
    into stem and ending when the training text is encoded."""
    path = st.dir / "wide.tsv"
    if path.exists() and "wide" in st.done:
        return path
    cfg = LANGS[lang]
    m = tokens_hint / 1e6
    min_known, min_other = max(3, round(m / 100)), max(15, round(m / 10))
    min_docs = max(5, min_other // 3)
    count = {r[0]: r[1] + r[2] for r in rows}
    frequent = {w for w, c in count.items() if c >= 100 and not w.startswith("+") and word_script(w) == "hangul"}
    ends = {}
    for w, c in count.items():
        if w.startswith("+") or word_script(w) != "hangul":
            continue
        for k in range(1, min(3, len(w) - 1) + 1):
            if w[:-k] in frequent:
                e = ends.setdefault("+" + w[-k:], [0, 0])
                e[0] += c
                e[1] += 1
    ends = {e: v for e, v in ends.items() if v[1] >= 50}
    cand = []
    for w, web, tat, df, surf, *_ in rows:
        sc = word_script(w)
        if sc == "hangul" or (sc == "latin" and not w.startswith("+")):
            cand.append((w, web, tat, df, surf))
    # Only the commonest words can make the cut; checking the long tail
    # against Hunspell would take hours.
    cand.sort(key=lambda r: -(r[1] + r[2]))
    cand = [r for i, r in enumerate(cand) if i < cfg.get("wide", 2) * cfg["vocab"] or r[0] in ends]
    known = hunspell_known(lang, [(r[0], r[4]) for r in cand])
    _, wf = wordfreq_list(lang)
    keep = {}
    for r, k in zip(cand, known):
        w, c, df = r[0], r[1] + r[2], r[3]
        trusted = k or w in wf
        need = min_known if trusted else min_other * (3 if word_script(w) == "latin" else 1)
        if c >= need and df >= (2 if trusted else min_docs) or w in ends:
            keep[w] = (r[1], r[2], k)
    for e, (c, n) in ends.items():
        keep.setdefault(e, (c, 0, False))
    order = sorted(keep.items(), key=lambda x: -(x[1][0] + x[1][1]))
    top = order[:cfg["vocab"] - len(ends)]
    top_words = {w for w, _ in top}
    top += [(e, keep[e]) for e in ends if e not in top_words]
    with open(path, "w", encoding="utf-8") as f:
        for w, (web, tat, k) in top:
            f.write(f"{w}\t{web}\t{tat}\t{'g' if k else 'c'}\n")
    st.save("wide", {"words": len(top), "endings": len(ends), "hunspell_known": sum(1 for _, v in top if v[2]),
                     "rules": {"hunspell_or_wordfreq_min_count": min_known, "other_min_count": min_other,
                               "other_min_documents": min_docs, "ending_min_stems": 50, "stem_min_count": 100}},
            "build_lm.py: Korean word list with endings")
    return path


def korean_vocab(lang: str, st: Steps) -> dict:
    """Korean vocabulary: the wide list, with counts from the encoded text."""
    counts = [int(x) for x in (st.dir / "idcount.txt").read_text().split()]
    info = {r[0]: r for r in read_words(st.dir / "words.tsv")}
    _, wf = wordfreq_list(lang)
    rows = []
    with open(st.dir / "wide.tsv", encoding="utf-8") as f:
        for i, line in enumerate(f):
            w, web, tat, status = line.rstrip("\n").split("\t")
            c = counts[FIRST + i]
            if c > 0:
                surf = info[w][4] if w in info else w
                rows.append((w, c, surf, status == "g" or w in wf or w.startswith("+")))
    rows.sort(key=lambda r: (-r[1], r[0]))
    out = OUT / lang
    out.mkdir(parents=True, exist_ok=True)
    with open(out / "vocab.tsv", "w", encoding="utf-8") as f:
        for w, c, surf, trusted in rows:
            f.write(f"{w}\t{c}\t{surf}\t{int(trusted)}\n")
    result = {"size": len(rows), "trusted": sum(r[3] for r in rows), "endings": sum(1 for r in rows if r[0].startswith("+")),
              "smallest_count": rows[-1][1], "note": "eojeol plus +endings; see docs/tokenization.md"}
    st.save("vocab", result, "build_lm.py: Korean vocabulary")
    return result


def read_typos(path: Path):
    edits, joins = {}, {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            w, v, cw, cv, llr, kind, selfv = line.rstrip("\n").split("\t")
            if kind == "edit":
                edits.setdefault(w, []).append((v, int(cv), float(llr), float(selfv)))
            else:
                joins[w] = max(joins.get(w, (None, 0)), (v, int(cv)), key=lambda x: x[1])
    return edits, joins


def choose_vocab(lang: str, st: Steps, tokens: int) -> dict:
    """Final vocabulary. Hunspell words need little evidence; other words need
    a solid count and spread over documents, and must not look like a
    misspelling of a much more common neighbour."""
    cfg = LANGS[lang]
    wide = []
    with open(st.dir / "wide.tsv", encoding="utf-8") as f:
        for line in f:
            w, web, tat, status = line.rstrip("\n").split("\t")
            wide.append((w, status == "g"))
    counts = [int(x) for x in (st.dir / "idcount.txt").read_text().split()]
    info = {r[0]: r for r in read_words(st.dir / "words.tsv")}
    edits, joins = read_typos(st.dir / "typos.tsv")
    wl_name, wf = wordfreq_list(lang)
    main = cfg["script"]

    m = tokens / 1e6
    min_known = max(3, round(m / 100))
    min_other = max(15, round(m / 10))
    min_docs = max(5, min_other // 3)
    R = dict(context_ratio=0.55, apostrophe_context_ratio=0.5, protect_zipf=4.0, max_per_document=1.35,
             neighbour_ratio={"3": 1000, "4": 100, "5+": 30}, join_ratio=30,
             accent_ratio=3, accent_context_ratio=0.3, accent_only_ratio=10, function_words=30, function_word_join_ratio=2,
             function_word_join_min_length=7, capitals_mark_names=lang not in NOUN_CAPITALS)
    top = {w for w, _ in wide[:R["function_words"]]}
    # Dictionary words with letters outside ASCII, by the form they take when
    # those letters are lost (negociao) or typed without accents (negociacao).
    lost, plain = {}, {}
    for v, k in wide:
        if k and not v.isascii():
            lost.setdefault(ascii_only(v), v)
            plain.setdefault(fold(v), v)

    hun = {w for w, k in wide if k}
    rules = TOKEN_RULES.get(lang, {})
    leading = set(rules.get("leading_apostrophe", []))
    # Apostrophe forms the tokeniser keeps on purpose count as known words.
    listed = ({"'" + x for x in leading} | {x + "'" for x in rules.get("elisions", [])}
              | {x + "'" for x in rules.get("trailing_apostrophe", [])})
    elided_ok = rules.get("split_after_apostrophe") or "elisions" in rules

    def casual(w: str) -> bool:
        # Deliberate spellings: dropped g (lookin), reduplication (hehe, haha),
        # the language's own clipped forms ('bout, 'til).
        if lang == "en" and w.endswith("in") and w + "g" in hun:
            return True
        if w.startswith("'") and w[1:] in leading:
            return True
        if elided_ok and w.endswith("'"):  # com', anch', quand'
            return True
        n = len(w)
        return n >= 4 and any(n % k == 0 and w == w[:k] * (n // k) for k in (2, 3))

    def junk(w: str) -> bool:
        # Broken encodings (didnâ€™t read as Latin-1 or cp1252), HTML entity
        # names and stray single letters.
        if w in ENTITIES or MOJIBAKE.search(w) or (len(w) == 1 and lang != "ko" and wf.get(w, 0) < 4):
            return True
        if lang == "tr" and w.translate(CIRCUMFLEX) in hun:  # zekâ, âşık
            return False
        if w[0] in "âœ" and w[1:] in hun:
            return True
        for ch in "íâ":
            if ch in w[1:]:
                fixed = w.replace(ch, "'")
                if fixed in hun or fixed in wf or (fixed.endswith("'") and (fixed[:-1] in hun or fixed + "t" in hun)):
                    return True
        return False

    def enclitic(w: str) -> bool:
        # Greek adds an accent before μου, σου, του: η αίτησή μου.
        at = [i for i, ch in enumerate(w) if ch in TONOS] if lang == "el" else []
        return len(at) == 2 and w[:at[1]] + TONOS[w[at[1]]] + w[at[1] + 1:] in hun

    def typo(w: str):
        """The word w is taken for, or None."""
        c, df = info[w][1] + info[w][2], info[w][3]
        seen, lower = info[w][5], info[w][6]
        if casual(w):
            return None
        for v, cv, llr, sv in edits.get(w, []):
            if "'" in v and v.replace("'", "") == w and sv > 0 and llr / sv >= R["apostrophe_context_ratio"]:
                return v
        capitalised = seen >= 20 and lower < 0.5 * seen
        if not capitalised:  # elision with the apostrophe lost: laugmentation, lacqua
            for e in ELIDED.get(lang, ()):
                if w.startswith(e) and len(w) - len(e) >= 4 and w[len(e)] in "aeiouhàèéìòù" and w[len(e):] in hun:
                    return f"{e}' {w[len(e):]}"
        if not (wf.get(w, 0) >= R["protect_zipf"] or c / max(df, 1) > R["max_per_document"]):
            need = 1000 if len(w) <= 3 else 100 if len(w) == 4 else 30
            for v, ratio in ((lost.get(w), R["accent_ratio"]), (plain.get(w), R["accent_only_ratio"])):
                if v and v != w and not (capitalised and R["capitals_mark_names"]):
                    cv = info[v][1] + info[v][2] if v in info else 0
                    if cv >= ratio * c:
                        return v
            for v, cv, llr, sv in sorted(edits.get(w, []), key=lambda x: -x[2] / max(x[3], 1e-9)):
                # A capitalised word is taken for a name, unless capitals mark
                # nouns in this language and the neighbour is a dictionary word.
                if capitalised and (R["capitals_mark_names"] or v not in hun):
                    continue
                r = llr / sv if sv > 0 else 0.0
                # Lost letters (mglich: broken encoding) and missing accents
                # (moglich) for möglich need less evidence.
                if not v.isascii() and cv >= R["accent_ratio"] * c and (
                        ascii_only(v) == w or (fold(v) == fold(w) and r >= R["accent_context_ratio"])):
                    return v
                if r >= R["context_ratio"] and cv >= need * c:
                    return v
        j = joins.get(w)
        if j:
            # Long run-together words with a function word (undauch) need less evidence.
            a, b = j[0].split(" ", 1)
            fw = ({a, b} & top and min(len(a), len(b)) >= 3 and len(w) >= R["function_word_join_min_length"]
                  and not (capitalised and R["capitals_mark_names"]))
            if j[1] >= (R["function_word_join_ratio"] if fw else R["join_ratio"]) * c:
                return j[0]
        return None

    rows, dropped = [], {"typo": [], "evidence": 0, "junk": []}
    for i, (w, known) in enumerate(wide):
        c = counts[FIRST + i]
        if c == 0:
            continue
        df = info[w][3]
        known = known or enclitic(w)
        if known:
            ok = c >= min_known and df >= 2
        else:
            if junk(w):
                dropped["junk"].append((w, c))
                continue
            t = typo(w)
            if t is not None:
                dropped["typo"].append((w, t, c))
                continue
            web = info[w][1]
            if w in wf:  # in wordfreq: an independent list has it
                ok = c >= 2 * min_known and df >= 3 and web >= min_known
            else:
                # Evidence must come from web text, not only from Tatoeba,
                # whose stock names (Ziri, Mennad) say little about real use.
                need = min_other * (3 if word_script(w) != main else 1)
                ok = c >= need and df >= min_docs and web >= need // 2
        if ok:
            rows.append((w, c, info[w][4], known or w in wf or w in listed))
        else:
            dropped["evidence"] += 1
    rows.sort(key=lambda r: (-r[1], r[0]))
    cut = rows[cfg["vocab"]:]
    rows = rows[:cfg["vocab"]]
    out = OUT / lang
    out.mkdir(parents=True, exist_ok=True)
    with open(out / "vocab.tsv", "w", encoding="utf-8") as f:
        for w, c, surf, trusted in rows:
            f.write(f"{w}\t{c}\t{surf}\t{int(trusted)}\n")

    vocab = {r[0] for r in rows}
    dropped["typo"].sort(key=lambda x: -x[2])
    dropped["junk"].sort(key=lambda x: -x[1])
    review = [f"{w}\t-> {t}\t{c}" for w, t, c in dropped["typo"][:400]]
    review += ["", "## dropped as junk"] + [f"{w}\t{c}" for w, c in dropped["junk"][:200]]
    untrusted = [f"{w}\t{c}" for w, c, s, t in rows if not t][:400]
    (st.dir / "vocab_review.txt").write_text(
        "## dropped as misspellings\n" + "\n".join(review) + "\n\n## kept, untrusted\n" + "\n".join(untrusted) + "\n",
        encoding="utf-8")
    probes = PROBES.get(lang, {})
    result = {
        "size": len(rows),
        "trusted": sum(r[3] for r in rows),
        "hunspell": sum(1 for w, k in wide if k and w in vocab),
        "cut_by_size_limit": len(cut),
        "smallest_count": rows[-1][1],
        "rules_version": VOCAB_RULES,
        "dropped_as_misspelling": len(dropped["typo"]),
        "dropped_as_junk": len(dropped["junk"]),
        "rules": {"hunspell_min_count": min_known, "wordfreq_only_min_count": 2 * min_known,
                  "wordfreq_only_min_web_count": min_known, "other_min_count": min_other,
                  "other_min_documents": min_docs, "other_min_web_count": "half of other_min_count",
                  "other_script_factor": 3, "misspelling": R},
        "wordfreq_list": wl_name,
        "probes_kept": {w: w in vocab for w in probes.get("keep", "").split()},
        "probes_dropped": {w: w not in vocab for w in probes.get("drop", "").split()},
    }
    st.save("vocab", result, "build_lm.py: choose vocabulary")
    return result


def heldout(lang: str, st: Steps) -> dict:
    """heldout.txt: about 5,000 held-out sentences in blocks (Tatoeba, casual web,
    other web). eval.tsv: the same sentences with their block name."""
    blocks = {"tatoeba": [], "web-casual": [], "web-formal": []}
    seen = set()
    with open(st.dir / "heldout_all.tsv", encoding="utf-8") as f:
        for line in f:
            cat, text = line.rstrip("\n").split("\t", 1)
            toks = text.split()
            words = sum(1 for t in toks if not t.startswith("<"))
            if not 3 <= len(toks) <= 50 or words < 0.6 * len(toks) or text in seen:
                continue
            seen.add(text)
            blocks[cat].append(text)
    want = {"tatoeba": 2000, "web-casual": 1500, "web-formal": 1500}
    pick = {}
    for cat, lines in blocks.items():
        lines.sort(key=lambda s: hashlib.sha1(s.encode()).digest())
        pick[cat] = lines[:want[cat]]
    short = 5000 - sum(len(v) for v in pick.values())
    if short > 0:  # few Tatoeba sentences: fill up with web text
        for cat in ("web-casual", "web-formal"):
            extra = blocks[cat][len(pick[cat]):len(pick[cat]) + short // 2 + 1]
            pick[cat] += extra
    out = OUT / lang
    with open(out / "heldout.txt", "w", encoding="utf-8") as f, open(st.dir / "eval.tsv", "w", encoding="utf-8") as g:
        for cat, lines in pick.items():
            for s in lines:
                f.write(s + "\n")
                g.write(f"{cat}\t{s}\n")
    first = 1
    ranges = {}
    for cat, lines in pick.items():
        ranges[cat] = [first, first + len(lines) - 1]
        first += len(lines)
    return {"sentences": sum(len(v) for v in pick.values()), "lines": ranges,
            "tokens": sum(len(s.split()) + 1 for v in pick.values() for s in v)}


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def build(lang: str, stop: str = "") -> None:
    cfg = LANGS[lang]
    st = Steps(lang)
    out = OUT / lang
    out.mkdir(parents=True, exist_ok=True)
    (out / "READY").unlink(missing_ok=True)
    sources = fetch(lang)
    raw = [RAW / lang / "web.txt", RAW / lang / "tatoeba.txt"]
    words = st.kslm("words", "words", lang, st.dir / "words.tsv", 3, *raw, output=st.dir / "words.tsv")
    rows = read_words(st.dir / "words.tsv")
    target = int(cfg["tokens"] * 1e6)
    wide = korean_wide(lang, st, rows, target) if lang == "ko" else wide_list(lang, st, rows)
    del rows
    enc = st.kslm("encode", "encode", lang, wide, st.dir, target, 0.35, *raw, output=st.dir / "heldout_all.tsv")
    nwide = sum(1 for _ in open(wide, encoding="utf-8"))
    st.kslm("idcount", "idcount", st.dir, nwide + FIRST, st.dir / "idcount.txt", output=st.dir / "idcount.txt")
    if lang != "ko":
        st.kslm("typos", "typos", wide, st.dir, st.dir / "typos.tsv", output=st.dir / "typos.tsv")
    if stop == "typos":
        return
    tokens = enc["web_tokens"] + enc["tatoeba_tokens"]
    stale = lang != "ko" and st.done.get("vocab", {}).get("result", {}).get("rules_version") != VOCAB_RULES
    if "vocab" not in st.done or not (out / "vocab.tsv").exists() or stale:
        st.done.pop("kn", None)
        st.done.pop("check", None)
        korean_vocab(lang, st) if lang == "ko" else choose_vocab(lang, st, tokens)
    vocab = st.done["vocab"]["result"]
    held = heldout(lang, st)
    if stop == "vocab":
        return
    parts = max(8, round(tokens / 10e6))
    model = st.kslm("kn", "kn", st.dir, wide, out / "vocab.tsv", st.dir / "eval.tsv", out / "lm.arpa.gz",
                    cfg["ngrams"], parts, "adapt", output=out / "lm.arpa.gz")
    check = st.kslm("check", "check", out / "lm.arpa.gz", st.dir / "eval.tsv", output=out / "lm.arpa.gz")

    wl_name, _ = wordfreq_list(lang)
    from importlib.metadata import version

    meta = {
        "language": lang,
        "built": datetime.date.today().isoformat(),
        "format": "docs/architecture.md, section Language model inputs",
        "tokenizer": {"spec": "docs/tokenization.md", "rules_and_tests": "data/tokenization_tests.json", "version": 1},
        "licence": "ODC-By 1.0 (FineWeb text) and CC BY 2.0 FR (Tatoeba sentences); see docs/models.md",
        "sources": {"web": sources["web"], "tatoeba": sources["tatoeba"]},
        "membership_lists": {
            "hunspell": [dict(d, licence=DICT_LICENCES.get(d["dictionary"], "see the dictionary README"))
                         for d in sources["dictionaries"] if d["dictionary"] in cfg["dicts"]],
            "wordfreq": {"version": version("wordfreq"), "list": wl_name, "licence": "CC BY-SA 4.0 (data), MIT (code)",
                         "url": "https://github.com/rspeer/wordfreq"},
            "use": "only to set the trusted column and to choose words; no dictionary content is shipped",
        },
        "counts": {"word_count_pass": words, "training_text": enc,
                   "training_tokens_without_sentence_ends": tokens},
        "vocabulary": vocab,
        "model": dict(model, pruning=PRUNING),
        "check_of_written_file": check,
        "heldout": held,
        "commands": [f"tools/.venv-lm/bin/python tools/build_lm.py {lang}"] + [v["command"] for v in st.done.values()],
    }
    (out / "meta.json").write_text(json.dumps(meta, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    ready = {"files": {f: {"bytes": (out / f).stat().st_size, "sha256": sha256(out / f)}
                       for f in ("vocab.tsv", "lm.arpa.gz", "heldout.txt", "meta.json")}}
    (out / "READY").write_text(json.dumps(ready, indent=1) + "\n")
    print(f"[{lang}] ready: vocab {vocab['size']}, n-grams {model['ngrams']}, perplexity {check['perplexity']}", flush=True)


PRUNING = ("Entropy pruning (Stolcke 1998) with one threshold for bigrams and trigrams, chosen to hit the "
           "n-gram target; kept n-grams are closed under prefix and suffix. Lower orders are then re-estimated "
           "from what pruning kept (pruning-aware Kneser-Ney, Siivola et al. 2007) and backoff weights are "
           "recomputed. On the en held-out text this gave perplexity 124.7 (tatoeba), 289.5 (web-casual) and "
           "424.5 (web-formal), against 131.3, 304.6 and 444.2 for plain Kneser-Ney pruned to the same size.")

DICT_LICENCES = {
    "en/en_US": "SCOWL licence (BSD-style)",
    "en/en_GB": "LGPL 3", "de/de_DE_frami": "GPL 2 or 3", "de/de_CH_frami": "GPL 2 or 3",
    "fr_FR/dictionaries/fr": "MPL 2.0", "es/es_ES": "GPL 3, LGPL 3 or MPL 1.1", "es/es_MX": "GPL 3, LGPL 3 or MPL 1.1",
    "es/es_AR": "GPL 3, LGPL 3 or MPL 1.1",
    "pt_BR/pt_BR": "LGPL 3 or MPL", "pt_PT/pt_PT": "GPL 2 or later",
    "it_IT/it_IT": "GPL 3", "ru_RU/ru_RU": "BSD-style", "nl_NL/nl_NL": "BSD 3-clause or CC BY 3.0",
    "pl_PL/pl_PL": "GPL 2, LGPL 2.1, MPL 1.1, Apache 2.0 or CC BY 4.0", "tr_TR/tr_TR": "MPL 2.0",
    "el_GR/el_GR": "MPL 1.1, GPL 2 or LGPL 2.1", "uk_UA/uk_UA": "MPL 1.1", "sv_SE/dictionaries/sv_SE": "LGPL 3",
    "ko_KR/ko_KR": "GPL 3", "vi/vi_VN": "GPL 2",
}


def write_models_doc() -> None:
    """docs/models.md: sources, the attribution to ship, and a table of the built models."""
    from languages import DICT_REV, FINEWEB, FINEWEB2

    metas = {}
    for lang in LANGS:
        f = OUT / lang / "meta.json"
        if (OUT / lang / "READY").exists() and f.exists():
            metas[lang] = json.loads(f.read_text())
    tat_dates = sorted({m["sources"]["tatoeba"]["export_date"] for m in metas.values()})
    rows, checks = [], []
    for lang, m in metas.items():
        p = m["check_of_written_file"]["perplexity"]
        n = m["model"]["ngrams"]
        rows.append(f"| {lang} | {m['counts']['training_tokens_without_sentence_ends'] / 1e6:.0f}M | {m['vocabulary']['size']:,} "
                    f"| {m['vocabulary']['trusted'] / m['vocabulary']['size']:.1%} | {n[0]:,} / {n[1]:,} / {n[2]:,} "
                    f"| {p.get('tatoeba', float('nan')):.0f} | {p.get('web-casual', float('nan')):.0f} | {p.get('web-formal', float('nan')):.0f} |")
        base = m["model"]["perplexity"]
        cells = []
        for k in ("tatoeba", "web-casual", "web-formal"):
            b = base.get(k)
            cells.append(f"{p[k]:.0f} / {b['bigram_unpruned']:.0f} / {b['unigram_mle']:.0f}" if b and k in p else "n/a")
        checks.append(f"| {lang} | " + " | ".join(cells) + f" | {m['check_of_written_file']['sum_check']['max_abs_error']:.0e} |")
    dicts = "\n".join(f"| `{d}` | {lic} |" for d, lic in DICT_LICENCES.items())
    text = f"""# Language models

One trigram model per language, over the tokens described in
[tokenization.md](tokenization.md). `tools/build_lm.py` builds them into
`build/lm/<lang>/`; each `meta.json` there records the exact sources, counts,
settings and commands.

## Sources

- **FineWeb** (English) and **FineWeb-2** (all other languages) by Hugging Face,
  under the ODC Attribution License (ODC-By) v1.0. Both are filtered Common
  Crawl text, so the Common Crawl terms of use apply as well. Revisions used:
  `{FINEWEB[1]}` and `{FINEWEB2[1]}`. Each model samples whole Parquet row groups from shards spread over
  the dataset.
- **Tatoeba** sentences, under CC BY 2.0 FR. Export dated {", ".join(tat_dates) or "(see meta.json)"}.

Pages that advertise sex or gambling are left out (`tools/lm/src/ads.rs`).
Without that, such words were among the commonest in Swedish and Dutch.

No Wikipedia text is used, so the models carry no share-alike terms from the
training text.

## Attribution to ship with the models

```
The Keystroke language models contain word and n-gram statistics derived from:

- FineWeb and FineWeb-2 by Hugging Face
  (https://huggingface.co/datasets/HuggingFaceFW/fineweb,
  https://huggingface.co/datasets/HuggingFaceFW/fineweb-2), available under the
  Open Data Commons Attribution License (ODC-By) v1.0. These datasets are built
  from Common Crawl data, whose use is also subject to the Common Crawl Terms of
  Use (https://commoncrawl.org/terms-of-use).
- Sentences from Tatoeba (https://tatoeba.org), licensed under CC BY 2.0 FR.
```

The English model also has spelling rules learned from the
[CMU Pronouncing Dictionary](https://github.com/cmusphinx/cmudict), Copyright (C)
1993-2015 Carnegie Mellon University. Its BSD-style licence has to come along, so
the text is in the model file, as the notice above is in every one. `keystroke
notices` prints them.

## Lists used only at build time

Two kinds of word lists are read during the build to decide which words count
as known (the `trusted` column of `vocab.tsv`) and to spot misspellings. No
words, affix rules or frequencies from them are copied into the models; the
only trace is that yes or no per word.

- [wordfreq](https://github.com/rspeer/wordfreq) {metas[next(iter(metas))]["membership_lists"]["wordfreq"]["version"] if metas else ""}: code MIT, data CC BY-SA 4.0.
- Hunspell dictionaries from
  [LibreOffice/dictionaries](https://github.com/LibreOffice/dictionaries) at
  revision `{DICT_REV}`:

| dictionary | licence |
|---|---|
{dicts}

## How words are chosen

A word enters `vocab.tsv` when the training text gives enough evidence for it.
Words a Hunspell dictionary accepts need only a few uses. Other words need more
uses, spread over many web documents (Tatoeba alone is not enough), and must not
look like a misspelling: a word is dropped when a much more common word one edit
away (or the same word with an apostrophe, or two words written together) is
used in the same contexts. So `teh`, `recieve`, `alot` and `dont` go, while
`lol`, `gonna`, `lookin` and `kubernetes` stay. Text with broken encoding and
HTML entity names is dropped too. `meta.json` lists every threshold.

## How the models are built

Counts come from the training sentences, each wrapped in `<s>` and `</s>`.
Probabilities use interpolated modified Kneser-Ney smoothing with three
discounts per order, and continuation counts for the lower orders. Bigrams and
trigrams are then pruned by relative entropy (Stolcke 1998) down to the size
target, and the lower orders are re-estimated from what is kept (Siivola et al.
2007), which lowered held-out perplexity by about 5% for English compared with
plain pruning. Backoff weights are recomputed from the written values, so every
history sums to 1.

## Built models

Perplexity is measured on the held-out sentences in `heldout.txt` (never used
for training), per block, with the pruned model as written.

"Trusted" is the share of words that this step vouches for.
`tools/build_model.py` then doubts more of them, rare lower-case words that no
dictionary has: 92% stay trusted in the finished English model.

| lang | training tokens | vocabulary | trusted | n-grams (1 / 2 / 3) | ppl Tatoeba | ppl casual web | ppl other web |
|---|---|---|---|---|---|---|---|
""" + "\n".join(rows) + """

The same held-out text scored by the shipped trigram model, an unpruned bigram
model and a unigram model, plus the largest error found when summing the
shipped model's probabilities over the vocabulary for about 120 histories:

| lang | Tatoeba (3 / 2 / 1) | casual web (3 / 2 / 1) | other web (3 / 2 / 1) | sum error |
|---|---|---|---|---|
""" + "\n".join(checks) + "\n"
    (ROOT / "docs" / "models.md").write_text(text, encoding="utf-8")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("langs", nargs="+", choices=sorted(LANGS))
    ap.add_argument("--stop-after", default="", choices=["", "typos", "vocab"], help="stop after this step")
    args = ap.parse_args()
    if not KSLM.exists():
        subprocess.run(NICE + [str(Path.home() / ".cargo/bin/cargo"), "build", "--release", "-j", "3"], cwd=LM, check=True)
    for lang in args.langs:
        build(lang, args.stop_after)
        if not args.stop_after:
            write_models_doc()


if __name__ == "__main__":
    main()
