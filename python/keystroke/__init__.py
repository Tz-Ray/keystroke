"""Autocorrect that thinks in key presses instead of spellings.

>>> from keystroke import Corrector
>>> c = Corrector("en")
>>> c.correct("the main vhatixyrt").text
'the main character'
"""

from ._core import __version__
from .corrector import (
    Change,
    Correction,
    Corrector,
    Reading,
    Suggestion,
    default_options,
    model_from_counts,
)
from .layouts import languages, layouts
from .models import ModelNotFound, download, find_model, model_dirs

__all__ = [
    "Change",
    "Correction",
    "Corrector",
    "ModelNotFound",
    "Reading",
    "Suggestion",
    "__version__",
    "default_options",
    "download",
    "find_model",
    "languages",
    "layouts",
    "model_dirs",
    "model_from_counts",
]
