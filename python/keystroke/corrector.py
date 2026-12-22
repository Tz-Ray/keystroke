"""The corrector and what it returns."""

import json
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass
from typing import Any, Optional, Union

from . import _core
from .layouts import check_layout, default_layout
from .models import find_model

Also = Iterable[Union[str, tuple[str, str]]]


@dataclass(frozen=True)
class Change:
    """One stretch of the text that was changed: `text[start:end]` was
    `before` and is now `after`."""

    start: int
    end: int
    before: str
    after: str


@dataclass(frozen=True)
class Reading:
    """How the text had to be read to make sense of it.

    `kind` is `direct` (as it stands), `shifted_hands` (`hand` rested `columns`
    keys to the right of where it belongs, to the left if negative) or
    `wrong_layout` (`active` was switched on).
    """

    kind: str = "direct"
    hand: Optional[str] = None
    columns: int = 0
    active: Optional[str] = None

    def __str__(self) -> str:
        if self.kind == "shifted_hands":
            side = "right" if self.columns > 0 else "left"
            hands = "both hands" if self.hand == "both" else f"{self.hand} hand"
            return f"{hands} {abs(self.columns)} key too far {side}"
        if self.kind == "wrong_layout":
            return f"typed with layout {self.active} switched on"
        return self.kind


@dataclass(frozen=True)
class Correction:
    """A corrected text.

    `lang` and `layout` are what the text turned out to be typed in, `typing`
    the way of typing that explains it best: `careful`, `hasty`, `sloppy`,
    `wild` or `by ear`. `cost` is the negative log probability of this reading,
    `literal_cost` that of the text being right as it was.
    """

    text: str
    changes: list[Change]
    lang: str
    layout: str
    typing: str
    reading: Reading
    cost: float
    literal_cost: float

    def __str__(self) -> str:
        return self.text


@dataclass(frozen=True)
class Suggestion:
    """One thing a word may have been meant as."""

    text: str
    probability: float


def default_options() -> dict[str, Any]:
    """Every option of the engine with its default value."""
    return json.loads(_core.default_options())


def model_from_counts(lang: str, counts: Mapping[str, float]) -> bytes:
    """A model file made from word counts alone, without any context. Write it
    to `<lang>.ksm` in one of `keystroke.model_dirs()` to use it by name."""
    return _core.model_from_counts(lang, [(w, float(n)) for w, n in counts.items()])


def _merge(base: dict[str, Any], given: Mapping[str, Any], where: str = "") -> dict[str, Any]:
    out = dict(base)
    for key, value in given.items():
        if key not in base:
            known = ", ".join(base)
            raise ValueError(f"unknown option {where + key!r}. Known options: {known}")
        if isinstance(base[key], dict):
            value = _merge(base[key], value, f"{where}{key}.")
        out[key] = value
    return out


class Corrector:
    """Corrects text typed in one language on one keyboard layout.

    `layout` defaults to the usual one for the language. `also` lists what else
    the person types, as language codes or (language, layout) pairs: text typed
    with the wrong layout switched on is then recognised. `options` overrides
    some of `default_options()`; nested ones may be given in part. `words` are
    names, jargon and the like that the person uses, written as usual.

    A corrector can be shared between threads.
    """

    def __init__(
        self,
        lang: str = "en",
        layout: Optional[str] = None,
        also: Also = (),
        options: Optional[Mapping[str, Any]] = None,
        words: Iterable[str] = (),
    ) -> None:
        self._start(lang, layout, also, options, words, {})

    @classmethod
    def from_counts(
        cls,
        counts: Mapping[str, float],
        lang: str = "en",
        layout: Optional[str] = None,
        also: Also = (),
        options: Optional[Mapping[str, Any]] = None,
        words: Iterable[str] = (),
    ) -> "Corrector":
        """A corrector for your own word list: `{"character": 60, "cat": 50}`.
        It knows how common each word is, but nothing about context."""
        self = cls.__new__(cls)
        models = {lang: model_from_counts(lang, counts)}
        self._start(lang, layout, also, options, words, models)
        return self

    def _start(
        self,
        lang: str,
        layout: Optional[str],
        also: Also,
        options: Optional[Mapping[str, Any]],
        words: Iterable[str],
        models: dict[str, bytes],
    ) -> None:
        self.lang = lang
        self.layout = check_layout(layout or default_layout(lang))
        self.also: list[tuple[str, str]] = []
        for pair in [also] if isinstance(also, str) else also:
            other, on = (pair, None) if isinstance(pair, str) else pair
            self.also.append((other, check_layout(on or default_layout(other))))
        for code in dict.fromkeys([lang, *(p[0] for p in self.also)]):
            if code not in models:
                models[code] = find_model(code).read_bytes()
        if isinstance(words, str):
            raise TypeError("words takes a list of words, not one text")
        merged = json.dumps(_merge(default_options(), options or {}))
        self._engine = _core.Engine(
            self.lang, self.layout, self.also, list(models.values()), merged, list(words)
        )

    def __repr__(self) -> str:
        also = f", also={self.also!r}" if self.also else ""
        return f"Corrector({self.lang!r}, layout={self.layout!r}{also})"

    def correct(self, text: str) -> Correction:
        """The likeliest intended text. Context counts: pass whole sentences."""
        return _correction(self._engine.correct(text))

    def correct_many(self, texts: Iterable[str], threads: int = 0) -> list[Correction]:
        """Corrects independent texts, on every processor unless `threads` says
        otherwise."""
        if isinstance(texts, str):
            raise TypeError("correct_many() takes a list of texts, not one text")
        if threads < 0:
            raise ValueError("threads must not be negative")
        return [_correction(o) for o in self._engine.correct_many(list(texts), threads)]

    def suggest(
        self,
        word: str,
        left: str = "",
        right: str = "",
        count: int = 5,
        typing: Optional[str] = None,
    ) -> list[Suggestion]:
        """What one word may have been meant as, likeliest first, between the
        text to its `left` and to its `right`. With the `typing` that
        `correct()` reported for the text, its choice comes first."""
        if count < 1:
            return []
        return [Suggestion(*s) for s in self._engine.suggest(word, left, right, count, typing)]


def _correction(raw: Sequence[Any]) -> Correction:
    text, changes, lang, layout, typing, reading, cost, literal_cost = raw
    return Correction(
        text=text,
        changes=[Change(*c) for c in changes],
        lang=lang,
        layout=layout,
        typing=typing,
        reading=Reading(*reading),
        cost=cost,
        literal_cost=literal_cost,
    )
