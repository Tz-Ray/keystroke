"""The languages and keyboard layouts that the engine knows."""

import json
from functools import cache

from . import _core


@cache
def _index() -> dict[str, list[str]]:
    return json.loads(_core.layout_index())["languages"]


@cache
def _names() -> dict[str, str]:
    return {id_: json.loads(text)["name"] for id_, text in _core.layout_files()}


def languages() -> dict[str, list[str]]:
    """Language codes, each with its layouts, the usual one first."""
    return {lang: list(ids) for lang, ids in _index().items()}


def layouts() -> dict[str, str]:
    """Layout ids and their names."""
    return dict(_names())


def default_layout(lang: str) -> str:
    """The usual layout of a language."""
    ids = _index().get(lang)
    if not ids:
        raise ValueError(
            f"no usual layout is known for language {lang!r}: pass layout=..., "
            "one of keystroke.layouts()"
        )
    return ids[0]


def check_layout(layout: str) -> str:
    if layout not in _names():
        known = ", ".join(sorted(_names()))
        raise ValueError(f"unknown layout {layout!r}. Known layouts: {known}")
    return layout
