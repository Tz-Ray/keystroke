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

## Hidden typing conditions

A typing error depends on how somebody is typing at that moment. The engine
scores a small set of hidden conditions and lets the evidence choose:

- **sloppiness**: how far presses scatter around the intended key;
- **hand shift**: one or both hands resting a column off (`yjod od` for
  `this is`);
- **active layout**: the right keys with the wrong layout switched on
  (`ghbdtn` for `привет`).

"No error at all" is always one of the hypotheses, scored by the same rule.
Unknown words get their probability from a character model, so names and
jargon can win against a "correction".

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

`split` is `dev` or `test`. Tuning reads `dev` only. A set of single words
has one word in `text`. Clean sets (`text == target`) measure false alarms.

### Correctors, as the harness sees them

```python
class System:
    name: str
    def correct(self, text: str, lang: str, layout: str) -> str: ...
    def suggest(self, word: str, lang: str, layout: str, left: str = "", right: str = "") -> list[str]: ...
```
