"""The `keystroke` command."""

import argparse
import os
import sys
from pathlib import Path
from typing import Optional

from ._core import __version__, model_notice
from .corrector import Corrector
from .layouts import languages, layouts
from .models import download, installed, published


def _pair(text: str) -> tuple[str, Optional[str]]:
    lang, _, layout = text.partition(":")
    return lang, layout or None


def _parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        prog="keystroke",
        description="Autocorrect that thinks in key presses instead of spellings.",
    )
    p.add_argument("--version", action="version", version=f"keystroke {__version__}")
    commands = p.add_subparsers(dest="command", metavar="command", required=True)

    typing = argparse.ArgumentParser(add_help=False)
    typing.add_argument("--lang", default="en", help="language of the text (default: en)")
    typing.add_argument("--layout", help="keyboard layout (default: the usual one)")
    typing.add_argument(
        "--also",
        action="append",
        default=[],
        type=_pair,
        metavar="LANG[:LAYOUT]",
        help="another language the text may have been meant in; can be repeated",
    )

    typing.add_argument(
        "--words", type=Path, metavar="FILE", help="your own words, one on each line"
    )

    fix = commands.add_parser("fix", parents=[typing], help="correct text")
    fix.add_argument("text", nargs="*", help="the text; read from standard input if left out")

    suggest = commands.add_parser(
        "suggest", parents=[typing], help="show what a word may have been meant as"
    )
    suggest.add_argument("word")
    suggest.add_argument("--left", default="", help="the text before the word")
    suggest.add_argument("--right", default="", help="the text after the word")
    suggest.add_argument("--count", type=int, default=5, help="how many to show (default: 5)")

    get = commands.add_parser("download", help="fetch language models")
    get.add_argument("lang", nargs="+", help="language codes, such as en or de")

    commands.add_parser("languages", help="list the languages")
    commands.add_parser("layouts", help="list the keyboard layouts")
    commands.add_parser("notices", help="show what the installed models were made from")
    return p


def _download(lang: str) -> None:
    shown = -1

    def progress(done: int, total: Optional[int]) -> None:
        nonlocal shown
        if sys.stderr.isatty():
            share = f" {100 * done // total}%" if total else ""
            text = f"\r{lang}: {done / 1e6:.1f} MB{share}"
            if done * 200 // (total or 100_000_000) != shown:
                shown = done * 200 // (total or 100_000_000)
                sys.stderr.write(text)
                sys.stderr.flush()

    path = download(lang, progress=progress)
    if shown >= 0:
        sys.stderr.write("\r")
    print(f"{lang}: {path}")


def _table(rows: list[tuple[str, ...]]) -> None:
    widths = [max(map(len, column)) for column in zip(*rows)]
    for row in rows:
        print("  ".join(c.ljust(w) for c, w in zip(row, widths)).rstrip())


def _corrector(args: argparse.Namespace) -> Corrector:
    lines = args.words.read_text("utf-8-sig").splitlines() if args.words else []
    words = [w.strip() for w in lines if w.strip()]
    return Corrector(args.lang, layout=args.layout, also=args.also, words=words)


def _run(args: argparse.Namespace) -> None:
    if args.command == "fix":
        c = _corrector(args)
        if args.text:
            print(c.correct(" ".join(args.text)).text)
        else:
            for stream in (sys.stdin, sys.stdout):
                if hasattr(stream, "reconfigure"):
                    stream.reconfigure(newline="")  # leave line ends as they are
            for line in sys.stdin:
                body = line.rstrip("\r\n")
                print(c.correct(body).text, end=line[len(body) :], flush=True)
    elif args.command == "suggest":
        c = _corrector(args)
        for s in c.suggest(args.word, left=args.left, right=args.right, count=args.count):
            print(f"{100 * s.probability:5.1f}%  {s.text}")
    elif args.command == "download":
        for lang in args.lang:
            _download(lang)
    elif args.command == "languages":
        here, there = installed(), published()
        rows = [("language", "model", "layouts")]
        for lang, ids in sorted({**{k: [] for k in here}, **languages()}.items()):
            state = "installed" if lang in here else "to download" if lang in there else "-"
            rows.append((lang, state, " ".join(ids)))
        _table(rows)
    elif args.command == "notices":
        _notices()
    elif args.command == "layouts":
        used: dict = {}
        for lang, ids in languages().items():
            for id_ in ids:
                used.setdefault(id_, []).append(lang)
        rows = [("layout", "name", "languages")]
        rows += [(i, n, " ".join(used.get(i, []))) for i, n in sorted(layouts().items())]
        _table(rows)


def _notices() -> None:
    shared: dict[str, list[str]] = {}
    for lang, path in sorted(installed().items()):
        shared.setdefault(model_notice(path.read_bytes()).strip(), []).append(lang)
    for notice, langs in shared.items():
        print(f"{' '.join(langs)}\n\n{notice or '(no notice)'}\n")


def main(argv: Optional[list[str]] = None) -> int:
    # Windows pipes default to a code page that cannot hold most languages.
    for stream in (sys.stdin, sys.stdout):
        if hasattr(stream, "reconfigure") and not stream.isatty():
            stream.reconfigure(encoding="utf-8")
    args = _parser().parse_args(argv)
    try:
        _run(args)
    except BrokenPipeError:
        # The reader of our output has had enough: `keystroke layouts | head`.
        os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
        return 1
    except KeyboardInterrupt:
        return 130
    except (OSError, ValueError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    return 0
