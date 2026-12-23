# Architecture

## The idea

Most spelling correctors compare *spellings*. `vhatixyrt` and `character`
share two letters in place, so an edit-distance corrector never connects
them. Keystroke compares *key presses*. It asks which sentence the typist's
fingers were most likely aiming for:

    best sentence = argmax  P(sentence) x P(keys pressed | sentence)

- `P(sentence)` is a language model: the context.
- `P(keys pressed | sentence)` is a model of hands on a keyboard: near
  misses, double hits, skipped and swapped keys, a missed space bar.

Text is converted to physical keys before anything else happens, so the same
engine serves every layout and every script that is typed on keys.

## What the engine weighs

**How the presses came about.** For every press the engine knows how likely
each other key was the target. That depends on the distance between the keys,
on whether they mirror each other on the other hand, and on whether they sound
alike. On top come presses that are missing, extra, doubled or swapped, and
spaces in the wrong place. How likely all this is depends on how somebody is
typing, so there are five ways of typing: *careful*, *hasty*, *sloppy*, *wild*
and *by ear* (steady fingers, shaky spelling). Each text is scored under all
five and the evidence decides.

**How people misspell.** Some slips are in the head, not in the fingers:
`definately`, `recieve`. Each language model carries rewrites with a price,
such as `ie` for `ei`. They are learned from misspellings mined from web
text and, for English, from a pronouncing dictionary.

**What makes sense.** A trigram model scores the sentence. Unknown words get
their cost from a character model, so names and jargon can win against a
"correction". German, Dutch, Swedish and other languages that write compounds
as one word may put known words together (`Schreibmethoden`).

No vocabulary has every form of every word. If Turkish `boynuzları`,
`boynuzlarını` and `boynuzlarından` are known, then `boynuzlarında` is most
likely one more form and not a slip. Each model carries a small table of which
endings go together on one stem, and an unknown word that completes such a set
costs less.

**That nothing is wrong.** The text as typed is always one of the readings.
Changing a word costs something by itself, more if the word exists, and a good
deal more if it looks like a name or an acronym.

**Rarer accidents.** If much of the text makes no sense as it stands, two more
readings are tried: one or both hands rested a key too far to the side
(`yjod od` for `this is`), or the wrong layout was switched on (`ghbdtn` for
`привет`). The second needs to know which other layouts the person uses.

## The search

The vocabulary is a trie over key presses, not letters. For every typed word,
and for pairs of neighbours in case a space went astray, a beam search walks
the trie and the presses side by side. A path may finish one word and start
the next without a space having been typed. Words that make no sense as they
stand get a wider search.

The candidates are then scored exactly and form a lattice over the sentence.
A second search finds the best path through it with the trigram model, once for
every way of typing.

## Where the numbers come from

The settings in `Options` and `Params` were tuned on *practice text*: held-out
web sentences, mistyped by simulated hands (`bench/synth.py`) or given mined
misspellings (`tools/practice.py`). The benchmark sets of real typos took no
part in that. Most of them have licences that forbid it or leave it unclear,
and a score on data that a system was tuned on says little anyway. One setting
was chosen by hand: practice text has no numbers in it, so `mixed`, which guards
words like `log4j`, comes from raw web lines.

## Parts

| path | what |
|---|---|
| `crates/keystroke-core` | the engine (Rust, no I/O): layouts, trie, key-press model, language model, decoder |
| `crates/keystroke-py`, `python/keystroke` | Python package and command line |
| `crates/keystroke-wasm`, `demo/` | the browser build and demo page |
| `data/geometry.json`, `data/layouts/*.json` | where the keys are, and what they type |
| `models/` | one compact model per language |
| `tools/` | builds layouts and language models from their sources |
| `bench/` | benchmark data scripts, baselines and the evaluation harness |

## File formats

### `data/geometry.json`

Physical keys, named by their W3C `KeyboardEvent.code`.

```json
{"unit": "key widths", "keys": {"KeyQ": {"x": 1.5, "y": 1.0, "hand": "L", "finger": 1}}}
```

`x`, `y` are key centres with the usual row stagger, in key widths, with
`y` growing downwards (digit row 0, `KeyQ` row 1, `KeyA` row 2, `KeyZ` row 3,
`Space` row 4). `finger`: 1 little finger to 4 index, 5 thumb. Both ANSI and
ISO keys are listed (`IntlBackslash`, `IntlRo`, `IntlYen` included).

### `data/layouts/<id>.json`

```json
{
  "id": "de", "name": "German (QWERTZ)", "languages": ["de"],
  "source": "xkeyboard-config 2.4x symbols/de basic",
  "keys": {"KeyQ": ["q", "Q", "@", ""], "Equal": ["\u0301", "\u0300", "", ""]},
  "dead": {"\u0301": {"e": "é"}}
}
```

`keys[code]` holds up to four levels: plain, Shift, AltGr, Shift+AltGr; `""`
for none. A dead key is written as its combining mark and has an entry in
`dead` mapping the next character to the result. Input methods that compose
from plain keys (Korean, Vietnamese) use `"compose": "hangul"` or
`"compose": "telex"`, implemented in the engine.

### Language model inputs: `build/lm/<lang>/` (not committed)

- `vocab.tsv`: `word <TAB> count <TAB> surface <TAB> trusted`. `word` is
  lowercase NFC; `surface` is its commonest casing in running text (sentence
  starts excluded); `trusted` is 1 when an independent word list (a Hunspell
  dictionary or wordfreq) also has it. Sorted by count, descending.
- `lm.arpa.gz`: a trigram model in ARPA format over `word`, modified
  Kneser-Ney, with `<s>`, `</s>` and `<unk>`.
- `meta.json`: sources, licences, token counts, pruning, commands.

### Benchmark records: `bench/data/<set>.<split>.jsonl` (not committed)

```json
{"id": "...", "lang": "en", "layout": "us", "text": "typed text", "target": "intended text", "source": "..."}
```

Sets typed with the wrong layout switched on name it in `active`.

`split` is `dev` or `test`. Work on the engine looks at `dev` only; `test` is
for the final evaluation. A set of single words
has one word in `text`. Clean sets (`text == target`) measure false alarms.

### Correctors, as the harness sees them

```python
class System:
    name: str
    def correct(self, text: str, lang: str, layout: str) -> str: ...
    def suggest(self, word: str, lang: str, layout: str, left: str = "", right: str = "") -> list[str]: ...
```
