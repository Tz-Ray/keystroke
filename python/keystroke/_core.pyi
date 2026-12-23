from collections.abc import Sequence
from typing import Optional

__version__: str

_Change = tuple[int, int, str, str]
_Reading = tuple[str, Optional[str], int, Optional[str]]
_Outcome = tuple[str, list[_Change], str, str, str, _Reading, float, float]

class Engine:
    def __new__(
        cls,
        lang: str,
        layout: str,
        also: Sequence[tuple[str, str]],
        models: Sequence[bytes],
        options: str,
        words: Sequence[str],
    ) -> Engine: ...
    def correct(self, text: str) -> _Outcome: ...
    def correct_many(self, texts: Sequence[str], threads: int) -> list[_Outcome]: ...
    def suggest(
        self, word: str, left: str, right: str, count: int, typing: Optional[str]
    ) -> list[tuple[str, float]]: ...

def model_from_counts(lang: str, counts: Sequence[tuple[str, float]]) -> bytes: ...
def model_notice(data: bytes) -> str: ...
def default_options() -> str: ...
def layout_index() -> str: ...
def layout_files() -> list[tuple[str, str]]: ...
