"""Correctors behind one interface.

    correct(text, lang, layout) -> str
    suggest(word, lang, layout, left="", right="") -> list[str]

Word-level correctors all go through WordSystem: the same tokenizer hands them
bare words and puts punctuation and casing back. Sources, versions and
licences are listed in BASELINES.md. Heavy imports happen on first use.
"""

import ctypes
import hashlib
import importlib.util
import os
from functools import lru_cache
from importlib import metadata
from pathlib import Path

import regex

BENCH = Path(__file__).resolve().parent
ROOT = BENCH.parent
CACHE = BENCH / "cache"
PREFIX = CACHE / "prefix"
DICT = CACHE / "dict"

LANGS = ("en", "de", "fr", "es", "pt", "it", "ru", "nl", "pl", "tr", "el", "uk", "sv", "ko", "vi")

_CHUNK = regex.compile(r"\S+")
_TOKEN = regex.compile(r"[\p{L}\p{M}\p{N}_]+(?:['\u2019][\p{L}\p{M}\p{N}_]+)*")
_LETTER = regex.compile(r"\p{L}")


def _package(name):
    try:
        return metadata.version(name)
    except metadata.PackageNotFoundError:
        return "missing"


@lru_cache(maxsize=None)
def _file_hash(path):
    # Editing the adapter of our own engine must not throw the baselines away.
    code = Path(path).read_bytes().split(b"\n# --- Our engine")[0]
    return hashlib.sha1(code).hexdigest()[:8]


def word_spans(text):
    """(start, end) of the tokens a word-level corrector may change.

    URLs, e-mail addresses, numbers, things that start with a digit and
    identifiers with underscores are left alone.
    """
    spans = []
    for chunk in _CHUNK.finditer(text):
        s = chunk.group()
        if "@" in s or "://" in s or s.lower().startswith("www."):
            continue
        for m in _TOKEN.finditer(text, chunk.start(), chunk.end()):
            tok = m.group()
            if tok[0].isdigit() or "_" in tok or not _LETTER.search(tok):
                continue
            spans.append(m.span())
    return spans


def lower(s, lang):
    if lang == "tr":
        s = s.replace("I", "\u0131").replace("\u0130", "i")
    return s.lower()


def upper(s, lang):
    if lang == "tr":
        s = s.replace("i", "\u0130")
    return s.upper()


def recase(original, new, lang):
    """Give new the casing pattern of original."""
    if not new or lower(new, lang) == lower(original, lang):
        return original
    if len(original) > 1 and original.isupper():
        out = upper(new, lang)
    elif original[0].isupper() and original[1:] == lower(original[1:], lang):
        out = upper(new[0], lang) + new[1:]
    elif original == lower(original, lang):
        out = lower(new, lang)
    else:
        out = new
    if "\u2019" in original:
        out = out.replace("'", "\u2019")
    return out


def _dedup(items, limit=10):
    return list(dict.fromkeys(x for x in items if x))[:limit]


class System:
    name = ""
    languages = None  # None means any
    slow = False  # may be run on a smaller sample
    slow_languages = ()  # the same, but only for these languages

    def version(self):
        return f"{self.package_version()}+{_file_hash(__file__)}"

    def package_version(self):
        return "1"

    def supports(self, lang):
        return self.languages is None or lang in self.languages

    def is_slow(self, lang):
        return self.slow or lang in self.slow_languages

    def load(self, lang):
        """Load whatever the language needs, so that it is not timed."""

    def forget(self):
        """Drop remembered lookups, so that the next call is timed honestly."""

    def prepare(self, record):
        """Called before each record, for what a user would have configured."""

    def correct(self, text, lang, layout):
        raise NotImplementedError

    def suggest(self, word, lang, layout, left="", right=""):
        return [self.correct(word, lang, layout)]


class Noop(System):
    name = "noop"

    def correct(self, text, lang, layout):
        return text


class WordSystem(System):
    """A corrector that only ever sees one word at a time."""

    elides = False  # split French and Italian l'article before looking up

    def __init__(self):
        self._models = {}
        self._memos = []

    def memo(self, fn):
        """Remember fn's answers until forget(), for correct() then suggest()."""
        fn = lru_cache(maxsize=None)(fn)
        self._memos.append(fn)
        return fn

    def forget(self):
        for fn in self._memos:
            fn.cache_clear()

    def load(self, lang):
        if lang not in self._models:
            self._models[lang] = self.build(lang)
        return self._models[lang]

    def build(self, lang):
        raise NotImplementedError

    def candidates(self, model, word, lang):
        """Ranked replacements for one word; the word itself first if accepted."""
        raise NotImplementedError

    def best(self, model, word, lang):
        found = self.candidates(model, word, lang)
        return found[0] if found else word

    def _word(self, tok, lang):
        model = self.load(lang)
        plain = tok.replace("\u2019", "'")
        if self.elides and lang in ("fr", "it") and "'" in plain:
            out = "'".join(
                recase(p, self.best(model, p, lang), lang) if len(p) > 1 else p
                for p in plain.split("'")
            )
            return out.replace("'", "\u2019") if "\u2019" in tok else out
        return recase(tok, self.best(model, plain, lang), lang)

    def correct(self, text, lang, layout):
        out, last = [], 0
        for start, end in word_spans(text):
            out.append(text[last:start])
            out.append(self._word(text[start:end], lang))
            last = end
        out.append(text[last:])
        return "".join(out)

    def suggest(self, word, lang, layout, left="", right=""):
        ranked = [self.correct(word, lang, layout)]
        spans = word_spans(word)
        if len(spans) == 1:
            start, end = spans[0]
            tok = word[start:end]
            found = self.candidates(self.load(lang), tok.replace("\u2019", "'"), lang)
            ranked += [word[:start] + recase(tok, c, lang) + word[end:] for c in found]
        return _dedup(ranked)


# --- SymSpell ---------------------------------------------------------------


class SymSpell(System):
    name = "symspell"
    extra = ("de", "es", "fr", "it", "ru")

    def __init__(self):
        self._models = {}
        self.languages = {"en"} | {x for x in self.extra if (DICT / "symspell" / f"{x}.txt").exists()}

    def package_version(self):
        return _package("symspellpy")

    def load(self, lang):
        if lang not in self._models:
            from symspellpy import SymSpell as Engine

            engine = Engine(max_dictionary_edit_distance=2, prefix_length=7)
            if lang == "en":
                data = Path(importlib.util.find_spec("symspellpy").origin).parent
                engine.load_dictionary(str(data / "frequency_dictionary_en_82_765.txt"), 0, 1)
                engine.load_bigram_dictionary(
                    str(data / "frequency_bigramdictionary_en_243_342.txt"), 0, 2
                )
            else:
                path = DICT / "symspell" / f"{lang}.txt"
                if not engine.load_dictionary(str(path), 0, 1, encoding="utf-8"):
                    raise FileNotFoundError(path)
            self._models[lang] = engine
        return self._models[lang]

    def _runs(self, text):
        """Groups of word spans separated by nothing but white space."""
        runs, prev = [], None
        for start, end in word_spans(text):
            if prev is not None and text[prev:start].isspace():
                runs[-1].append((start, end))
            else:
                runs.append([(start, end)])
            prev = end
        return runs

    def correct(self, text, lang, layout):
        from metrics import align

        engine = self.load(lang)
        out, last = [], 0
        for run in self._runs(text):
            originals = [text[s:e] for s, e in run]
            plain = [lower(t, lang).replace("\u2019", "'") for t in originals]
            result = engine.lookup_compound(
                " ".join(plain), max_edit_distance=2, ignore_non_words=True
            )[0].term.split()
            # Put casing and spacing back chunk by chunk.
            pieces = []
            for i1, i2, j1, j2 in align(plain, result):
                new = result[j1:j2]
                if i1 == i2:  # inserted word
                    if pieces:
                        pieces[-1][2].extend(new)
                    continue
                if new:
                    new = [recase(originals[i1], new[0], lang)] + new[1:]
                pieces.append([run[i1][0], run[i2 - 1][1], new])
            for start, end, new in pieces:
                out.append(text[last:start])
                out.append(" ".join(new))
                last = end
        out.append(text[last:])
        return "".join(out)

    def suggest(self, word, lang, layout, left="", right=""):
        from symspellpy import Verbosity

        ranked = [self.correct(word, lang, layout)]
        spans = word_spans(word)
        if len(spans) == 1:
            start, end = spans[0]
            tok = word[start:end]
            found = self.load(lang).lookup(lower(tok, lang), Verbosity.ALL, max_edit_distance=2)
            ranked += [word[:start] + recase(tok, c.term, lang) + word[end:] for c in found[:10]]
        return _dedup(ranked)


# --- Hunspell and Aspell (C libraries through ctypes) ------------------------


def _libreoffice(lang):
    return DICT / "libreoffice" / f"{lang}.aff", DICT / "libreoffice" / f"{lang}.dic"


class Hunspell(WordSystem):
    name = "hunspell"

    def __init__(self):
        super().__init__()
        self.lib_path = PREFIX / "lib" / "libhunspell-1.7.so"
        self.languages = {x for x in LANGS if all(p.exists() for p in _libreoffice(x))}

    def package_version(self):
        if self.lib_path.exists():
            return "hunspell-1.7.6"
        return f"spylls-{_package('spylls')}"

    def build(self, lang):
        aff, dic = _libreoffice(lang)
        if not self.lib_path.exists():
            from spylls.hunspell import Dictionary

            d = Dictionary.from_files(str(aff.with_suffix("")))
            return d.lookup, self.memo(lambda w: list(_take(d.suggest(w), 10)))

        lib = ctypes.CDLL(str(self.lib_path))
        lib.Hunspell_create.restype = ctypes.c_void_p
        lib.Hunspell_create.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
        lib.Hunspell_get_dic_encoding.restype = ctypes.c_char_p
        lib.Hunspell_get_dic_encoding.argtypes = [ctypes.c_void_p]
        lib.Hunspell_spell.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        lib.Hunspell_suggest.argtypes = [
            ctypes.c_void_p, ctypes.POINTER(ctypes.POINTER(ctypes.c_char_p)), ctypes.c_char_p,
        ]
        lib.Hunspell_free_list.argtypes = [
            ctypes.c_void_p, ctypes.POINTER(ctypes.POINTER(ctypes.c_char_p)), ctypes.c_int,
        ]
        handle = lib.Hunspell_create(str(aff).encode(), str(dic).encode())
        enc = lib.Hunspell_get_dic_encoding(handle).decode()
        enc = enc.lower().replace("microsoft-", "")

        def spell(word):
            try:
                raw = word.encode(enc)
            except UnicodeEncodeError:
                return True  # outside this dictionary's alphabet
            return bool(lib.Hunspell_spell(handle, raw))

        def suggest(word):
            try:
                raw = word.encode(enc)
            except UnicodeEncodeError:
                return []
            found = ctypes.POINTER(ctypes.c_char_p)()
            n = lib.Hunspell_suggest(handle, ctypes.byref(found), raw)
            out = [found[i].decode(enc, "replace") for i in range(n)]
            lib.Hunspell_free_list(handle, ctypes.byref(found), n)
            return out

        return spell, self.memo(suggest)

    def best(self, model, word, lang):
        spell, suggest = model
        if spell(word):
            return word
        found = suggest(word)
        return found[0] if found else word

    def candidates(self, model, word, lang):
        spell, suggest = model
        return ([word] if spell(word) else []) + suggest(word)


def _take(it, n):
    for i, x in enumerate(it):
        if i >= n:
            return
        yield x


class Aspell(WordSystem):
    name = "aspell"

    def __init__(self):
        super().__init__()
        self.lib_path = PREFIX / "lib" / "libaspell.so"
        data = PREFIX / "lib" / "aspell-0.60"
        self.languages = set()
        if self.lib_path.exists():
            self.languages = {x for x in LANGS if (data / f"{x}.dat").exists()}

    def package_version(self):
        return "aspell-0.60.8"

    def build(self, lang):
        lib = ctypes.CDLL(str(self.lib_path))
        vp = ctypes.c_void_p
        for fn, res, args in [
            ("new_aspell_config", vp, []),
            ("aspell_config_replace", ctypes.c_int, [vp, ctypes.c_char_p, ctypes.c_char_p]),
            ("new_aspell_speller", vp, [vp]),
            ("aspell_error_number", ctypes.c_uint, [vp]),
            ("aspell_error_message", ctypes.c_char_p, [vp]),
            ("to_aspell_speller", vp, [vp]),
            ("aspell_speller_check", ctypes.c_int, [vp, ctypes.c_char_p, ctypes.c_int]),
            ("aspell_speller_suggest", vp, [vp, ctypes.c_char_p, ctypes.c_int]),
            ("aspell_word_list_elements", vp, [vp]),
            ("aspell_string_enumeration_next", ctypes.c_char_p, [vp]),
            ("delete_aspell_string_enumeration", None, [vp]),
        ]:
            f = getattr(lib, fn)
            f.restype, f.argtypes = res, args
        config = lib.new_aspell_config()
        for key, value in (("lang", lang), ("encoding", "utf-8"), ("sug-mode", "normal")):
            lib.aspell_config_replace(config, key.encode(), value.encode())
        made = lib.new_aspell_speller(config)
        if lib.aspell_error_number(made):
            raise RuntimeError(lib.aspell_error_message(made).decode())
        speller = lib.to_aspell_speller(made)

        def spell(word):
            raw = word.encode()
            return lib.aspell_speller_check(speller, raw, len(raw)) != 0

        def suggest(word):
            raw = word.encode()
            found = lib.aspell_speller_suggest(speller, raw, len(raw))
            if not found:
                return []
            elements = lib.aspell_word_list_elements(found)
            out = []
            while (item := lib.aspell_string_enumeration_next(elements)) is not None:
                out.append(item.decode("utf-8", "replace"))
            lib.delete_aspell_string_enumeration(elements)
            return out

        return spell, self.memo(suggest)

    best = Hunspell.best
    candidates = Hunspell.candidates


# --- Python packages ---------------------------------------------------------


class Norvig(WordSystem):
    name = "norvig"
    slow = True
    elides = True
    long_word = 12

    def __init__(self):
        super().__init__()
        spec = importlib.util.find_spec("spellchecker")
        have = set()
        if spec:
            have = {p.name.split(".")[0] for p in (Path(spec.origin).parent / "resources").glob("*.json.gz")}
        self.languages = have & set(LANGS)

    def package_version(self):
        return _package("pyspellchecker")

    def build(self, lang):
        from spellchecker import SpellChecker

        near = SpellChecker(language=lang, distance=1)
        far = SpellChecker(language=lang, distance=2)

        def search(w):
            if far.known([w]):
                return None
            # Its documentation advises distance 1 for long words; distance 2
            # takes minutes on the longest ones.
            model = near if len(w) > self.long_word else far
            found = model.candidates(w) or []
            return sorted(found, key=lambda c: (-model.word_usage_frequency(c), c))[:10]

        return self.memo(search)

    def candidates(self, model, word, lang):
        found = model(lower(word, lang))
        return [word] if found is None else found


class Autocorrect(WordSystem):
    name = "autocorrect"
    slow_languages = ("pl", "ru", "tr", "uk")  # long search for unknown words
    elides = True
    all_languages = ("en", "es", "fr", "pt", "it", "ru", "pl", "tr", "el", "uk", "vi")

    def __init__(self):
        super().__init__()
        spec = importlib.util.find_spec("autocorrect")
        self.languages = set()
        if spec:
            data = Path(spec.origin).parent / "data"
            self.languages = {x for x in self.all_languages if (data / f"{x}.tar.gz").exists()}

    def package_version(self):
        return _package("autocorrect")

    def build(self, lang):
        from autocorrect import Speller

        return Speller(lang)

    def best(self, model, word, lang):
        return model.autocorrect_word(word)

    def candidates(self, model, word, lang):
        found = model.get_candidates(word)
        if word[0].isupper():
            found += model.get_candidates(word[0].lower() + word[1:])
        return [w for _, w in sorted(found, reverse=True)]


class TextBlob(WordSystem):
    name = "textblob"
    slow = True
    languages = {"en"}

    def package_version(self):
        return _package("textblob")

    def build(self, lang):
        from textblob import Word

        return self.memo(lambda w: [c for c, _ in Word(w).spellcheck()])

    def candidates(self, model, word, lang):
        return model(word.lower())


# --- JamSpell ----------------------------------------------------------------


class JamSpell(System):
    name = "jamspell"

    def __init__(self):
        self._models = {}
        self.languages = set()
        if importlib.util.find_spec("jamspell"):
            self.languages = {x for x in ("en", "fr", "ru") if self._model_path(x)}

    @staticmethod
    def _model_path(lang):
        found = sorted((DICT / "jamspell" / lang).rglob("*.bin"))
        return found[0] if found else None

    def package_version(self):
        return _package("jamspell")

    def load(self, lang):
        if lang not in self._models:
            import jamspell

            corrector = jamspell.TSpellCorrector()
            if not corrector.LoadLangModel(str(self._model_path(lang))):
                raise RuntimeError(f"jamspell could not load the {lang} model")
            self._models[lang] = corrector
        return self._models[lang]

    def correct(self, text, lang, layout):
        return self.load(lang).FixFragment(text)

    def suggest(self, word, lang, layout, left="", right=""):
        corrector = self.load(lang)
        before = [lower(left[s:e], lang) for s, e in word_spans(left)]
        after = [lower(right[s:e], lang) for s, e in word_spans(right)]
        spans = word_spans(word)
        ranked = []
        if not before and not after:
            ranked.append(corrector.FixFragment(word))
        if len(spans) == 1:
            start, end = spans[0]
            tok = word[start:end]
            found = corrector.GetCandidates(before + [lower(tok, lang)] + after, len(before))
            ranked += [word[:start] + recase(tok, c, lang) + word[end:] for c in found[:10]]
        return _dedup(ranked) or [word]


# --- Neural ------------------------------------------------------------------


class Neural(System):
    """A BART model trained for English spelling correction, on one CPU thread."""

    name = "neural"
    languages = {"en"}
    slow = True
    model_id = "oliverguhr/spelling-correction-english-base"
    revision = "0e3958355a09d2816ed2701fdc2f4471d46c320e"

    def __init__(self):
        self._model = None
        if not (importlib.util.find_spec("torch") and importlib.util.find_spec("transformers")):
            self.languages = set()

    def package_version(self):
        return f"{self.revision[:8]}+tf{_package('transformers')}"

    def load(self, lang):
        if self._model is None:
            os.environ.setdefault("HF_HOME", str(CACHE / "hf"))
            import torch
            from transformers import AutoModelForSeq2SeqLM, AutoTokenizer

            torch.set_num_threads(1)
            tokenizer = AutoTokenizer.from_pretrained(self.model_id, revision=self.revision)
            model = AutoModelForSeq2SeqLM.from_pretrained(self.model_id, revision=self.revision)
            self._model = torch, tokenizer, model.eval()
        return self._model

    def _generate(self, text, **kwargs):
        torch, tokenizer, model = self.load("en")
        batch = tokenizer(text, return_tensors="pt", truncation=True, max_length=512)
        limit = min(512, 2 * batch.input_ids.shape[1] + 16)
        with torch.inference_mode():
            out = model.generate(**batch, max_new_tokens=limit, **kwargs)
        return [s.strip() for s in tokenizer.batch_decode(out, skip_special_tokens=True)]

    def correct(self, text, lang, layout):
        return self._generate(text)[0]

    def suggest(self, word, lang, layout, left="", right=""):
        # The model rewrites whole sentences, so candidates are only asked for
        # words on their own.
        found = self._generate(word, num_beams=10, num_return_sequences=10)
        return _dedup([self.correct(word, lang, layout)] + found)


# --- Our engine --------------------------------------------------------------


class Keystroke(System):
    """The installed package. Models are found as the package finds them, so
    KEYSTROKE_MODELS chooses which are measured."""

    name = "keystroke"
    # The language whose usual keyboard each switched-on layout is.
    layout_lang = {
        "us": "en", "ru": "ru", "ua": "uk", "gr": "el", "kr": "ko", "fr": "fr",
        "tr-q": "tr", "de": "de",
    }

    def __init__(self):
        self._engines = {}
        self._also = ()

    def version(self):
        """A fingerprint of the adapter, the installed package and the models."""
        spec = importlib.util.find_spec("keystroke")
        if spec is None or spec.origin is None:
            return "missing"
        files = [p for p in Path(spec.origin).parent.rglob("*") if p.is_file()]
        from keystroke.models import cache_dir

        folders = [ROOT / "models", ROOT / "data", cache_dir()]
        folders += [Path(d) for d in os.environ.get("KEYSTROKE_MODELS", "").split(os.pathsep) if d]
        for folder in folders:
            files += [p for p in folder.rglob("*") if p.is_file()]
        h = hashlib.sha1(Path(__file__).read_bytes())
        for p in sorted(files):
            if p.suffix != ".pyc":
                s = p.stat()
                h.update(f"{p.name}:{s.st_size}:{s.st_mtime_ns};".encode())
        return h.hexdigest()[:12]

    def supports(self, lang):
        try:
            from keystroke import ModelNotFound, find_model
        except ImportError:
            return False
        try:
            find_model(lang)
        except (ModelNotFound, ValueError):
            return False
        return True

    def prepare(self, record):
        # A record typed on the wrong layout names it. Somebody who switches
        # layouts has both installed, so the engine is told about the other one.
        active = record.get("active")
        self._also = ((self.layout_lang[active], active),) if active else ()

    def _engine(self, lang, layout):
        key = (lang, layout, self._also)
        if key not in self._engines:
            from keystroke import Corrector

            self._engines[key] = Corrector(lang, layout=layout, also=list(self._also))
        return self._engines[key]

    def load(self, lang):
        pass  # an engine depends on the layout too; see correct()

    def correct(self, text, lang, layout):
        return self._engine(lang, layout).correct(text).text

    def suggest(self, word, lang, layout, left="", right=""):
        found = self._engine(lang, layout).suggest(word, left, right, count=10)
        return _dedup([self.correct(word, lang, layout)] + [s.text for s in found])


SYSTEMS = {
    cls.name: cls
    for cls in (
        Noop, SymSpell, Hunspell, Aspell, Norvig, Autocorrect, TextBlob, JamSpell, Neural,
        Keystroke,
    )
}


def get_system(name):
    try:
        return SYSTEMS[name]()
    except KeyError:
        raise SystemExit(f"unknown system {name!r}; choose from {', '.join(SYSTEMS)}") from None
