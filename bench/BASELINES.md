# Baselines

The correctors Keystroke is compared with, and how each one is set up. All of
them live behind the interface in `bench/systems.py`. Downloads, builds and
cached outputs go to `bench/cache/`, which is not committed.

## Common rules

- Word-level correctors (hunspell, aspell, norvig, autocorrect, textblob) share
  one tokenizer. They are given bare words; punctuation, spacing and the casing
  pattern are put back afterwards. Numbers, words starting with a digit, URLs,
  e-mail addresses and identifiers with underscores are left alone.
- French and Italian elisions (`l'homme`) are split for norvig and autocorrect,
  whose word lists do not contain them.
- A word-level corrector takes its first suggestion for a word it rejects.
- For single-word sets, a system's ranked list starts with what `correct()`
  returns, followed by its other candidates.
- Systems are run with default or author-recommended settings. None is tuned on
  benchmark data. Keystroke's settings were tuned on simulated typing, so the
  `synth-*` sets favour it (see [`DATA.md`](DATA.md)).
- Scores compare words. Case, punctuation around words, and symbols and emoji
  that stand alone are not counted, so a system that loses one is not charged
  for it. `--strict` counts them.

## Systems

| name | version | settings | code licence |
|---|---|---|---|
| noop | | returns the input | |
| symspell | symspellpy 6.10.2 | `lookup_compound` on each stretch of words between punctuation, edit distance 2, prefix length 7; English with bigrams | MIT |
| hunspell | Hunspell 1.7.6, built from the release tarball | first suggestion for rejected words | GPL 2.0 / LGPL 2.1 / MPL 1.1 |
| aspell | GNU Aspell 0.60.8.3, built from the GNU tarball | suggestion mode `normal` | LGPL 2.1 |
| norvig | pyspellchecker 0.9.1 | edit distance 2 (1 for words over 12 letters, as its documentation advises), most frequent candidate | MIT |
| autocorrect | autocorrect 2.6.1 | defaults | LGPL 3.0 |
| textblob | textblob 0.20.1 | `Word.spellcheck()` | MIT |
| jamspell | JamSpell 0.0.12 | `FixFragment` on the whole record | MIT |
| neural | `oliverguhr/spelling-correction-english-base` (BART), revision `0e395835`, transformers 5.27.1, torch 2.16.0 CPU | the model's generation settings, one thread | MIT |

JamSpell's `setup.py` insists on SWIG 3. It builds with SWIG 4 once that version
check is relaxed; nothing else is changed. It stops the whole process when the locale
`en_US.UTF-8` is missing. Without root, `localedef -i en_US -f UTF-8 DIR/en_US.utf8`
and `LOCPATH=DIR` are enough.

## Languages

| system | languages |
|---|---|
| symspell | en de es fr it ru |
| hunspell | en de fr es pt it ru nl pl tr el uk sv ko vi |
| aspell | en de fr es pt it ru nl pl tr el uk sv vi (no Korean dictionary exists) |
| norvig | en de es fr it nl pt ru (too slow to measure in all; the tables have English only) |
| autocorrect | en es pt it ru pl tr el uk |
| textblob | en |
| jamspell | en fr ru |
| neural | en |

autocorrect also lists French and Vietnamese, but their dictionaries could not
be downloaded from the addresses in the package.

## Dictionaries and models

**symspell.** English: the unigram and bigram files shipped with symspellpy.
Others: `SymSpell.FrequencyDictionary/{de,es,fr,it,ru}-100k` (the Spanish file
is named `es-100l`) from `wolfgarbe/SymSpell`, MIT. These have no bigrams.

**hunspell.** `LibreOffice/dictionaries`, master branch, downloaded December
2026. Portuguese is `pt_BR`, German `de_DE_frami`.

| lang | licence |
|---|---|
| en | SCOWL terms (BSD-like) |
| de | GPL 2 or 3 |
| fr | MPL 2.0 |
| es | GPL 3, LGPL 3 or MPL 1.1 |
| pt | LGPL 3 and MPL |
| it | GPL 3 |
| ru | BSD-style |
| nl | revised BSD or CC BY 3.0 |
| pl | GPL, LGPL, MPL, Apache 2.0 or CC SA |
| tr | MPL 2.0 |
| el | MPL 1.1, GPL 2.0 or LGPL 2.1 |
| uk | MPL 1.1 |
| sv | LGPL 3 |
| ko | GPL 3 |
| vi | GPL 2 |

**aspell.** Dictionaries from `ftp.gnu.org/gnu/aspell/dict/`.

| lang | package | terms stated in the package |
|---|---|---|
| en | aspell6-en-2026.02.25-0 | SCOWL terms |
| de | aspell6-de-20161207-7-0 | see its Copyright file (igerman98) |
| fr | aspell-fr-0.50-3 | GPL |
| es | aspell6-es-1.11-2 | GPL 2 |
| pt | aspell-pt-0.50-2 | GPL |
| it | aspell6-it-2.2_20050523-0 | GPL |
| ru | aspell6-ru-0.99f7-1 | see its Copyright file |
| nl | aspell-nl-0.50-2 | unclear; ships the GPL text |
| pl | aspell6-pl-6.0_20061121-0 | GPL, LGPL, MPL or CC SA |
| tr | aspell-tr-0.50-0 | GPL |
| el | aspell6-el-0.08-0 | GPL 2 |
| uk | aspell6-uk-1.4.0-0 | see its Copyright file |
| sv | aspell-sv-0.51-0 | LGPL |
| vi | aspell6-vi-0.01.1-1 | GPL |

Several of these are old. The Turkish word list is small and rejects many
correctly inflected words, so aspell changes a large share of correct Turkish.
That is the dictionary, not the setup. The dictionary builds need Aspell's `bin` directory on
`PATH`; without it they finish without an error and produce empty dictionaries.

**norvig** and **textblob** use the word lists inside their packages.
**autocorrect** ships English and downloads the others from its author's links.

**jamspell.** `en`, `fr` and `ru` models from `bakwc/JamSpell-models`. That
repository states no licence. The Russian model is the small one it publishes. On first load JamSpell builds a
`.spell` file next to each model, which can take several minutes.

## Sampling

Records are shuffled by a hash of their id, so every system sees the same ones.
The published table (`bench/results/test.md`) uses 1,000 test records per set
for English and 200 per set for each other language, or all there are if there
are fewer. autocorrect is slow in Polish, Russian, Turkish and Ukrainian and
runs on the first 40 there. norvig, textblob and neural are slow everywhere, so
the tables have them in English only, on the first 100 (`bench/results/test-slow.md`). The
"subset" rows score every system on exactly the records that the slow ones got.

The test records were scored once, after the engine, its settings and the models
were final. Until then only dev records were looked at, to find faults and to
choose between designs. The numeric settings were tuned on neither, but on
practice text made for the purpose (`tools/practice.py`).

## Keystroke

The harness passes no options. For records typed with the wrong layout switched
on (`synth-layout`), which name that layout, the engine is also told about it
with `also=[(language, layout)]`, as somebody who types both would configure it.
No other system has such a setting.

That setting costs next to nothing on other text. On the clean development
sentences in English, German, French, Spanish and Portuguese (35,000 words),
naming a second layout changed at most 0.4 more of every 1,000 right words.

## Running

    python -m venv bench/.venv-base && . bench/.venv-base/bin/activate
    pip install numpy regex pytest symspellpy pyspellchecker autocorrect textblob transformers torch swig
    pip install jamspell   # see the SWIG note above
    python bench/run.py --systems noop,symspell,hunspell --sets name.dev --out bench/results/name.json
    python bench/run.py --systems keystroke,noop,jamspell,aspell,symspell,hunspell,autocorrect \
        --sets clean.test,github.test,... --final --limit 1000 --limit-other 200 \
        --slow-limit-other 40 --jobs 2 --out bench/results/test.json

Hunspell and Aspell are built with `./configure --prefix=$PWD/bench/cache/prefix`.
Dictionaries are expected under `bench/cache/dict/{libreoffice,symspell,jamspell}`,
with LibreOffice files renamed to `<lang>.aff` and `<lang>.dic`. If the Hunspell
library is missing, the `spylls` package is used instead.

Latency depends on the machine and on what else it is doing. The published
table was measured on a busy shared machine, so its times are too high and only
roughly comparable between systems.
