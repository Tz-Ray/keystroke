# Keystroke

An autocorrect engine that thinks in key presses instead of spellings.

```
$ keystroke fix "the main vhatixyrt of this stpry"
the main character of this story
```

**[Try it in your browser](https://tz-ray.github.io/keystroke/)**. The text stays on your
computer; a language is a download of 9 to 17 MB.

`vhatixyrt` shares two letters in place with `character`, so a spelling
corrector cannot connect them. On a keyboard, almost every one of those presses
landed next to the key it was aimed at. Keystroke models the hands on the
keyboard and the sentence around the word, and works out what was meant.

| typed | read as | what happened |
|---|---|---|
| `can yuo ,eet me at teh statoin tomorow` | can you meet me at the station tomorrow | slips of all kinds |
| `yjod od s vjstsvyrt` | this is a character | both hands one key too far right |
| `руддщ цщкдв` | hello world | the Russian layout was on (with `also=["ru"]`) |
| `she is taller then me` | she is taller than me | a real word, but the wrong one |
| `Mpodehauptstdt` | Modehauptstadt | a German compound that is in no word list |

- **15 languages, 55 keyboard layouts.** Dutch, English, French, German, Greek,
  Italian, Korean, Polish, Portuguese, Russian, Spanish, Swedish, Turkish,
  Ukrainian and Vietnamese. A layout is a small data file.
- **Small and offline.** A language is one file of 9 to 17 MB. No network, no
  neural network, no GPU. It also runs in a browser tab.
- **Careful.** The text as typed is always one of the readings. Of 1,000 correct
  English words it changes about 3.

## How good is it?

The share of errors removed, on test texts that were scored once, after the
engine, its settings and the models were final. The real typos in them were
never used to tune anything.

|  | Keystroke | JamSpell | Aspell | SymSpell | Hunspell | autocorrect |
|---|--:|--:|--:|--:|--:|--:|
| Typing on a computer, before any fixing | **72%** | 54% | 35% | 40% | 32% | 33% |
| The same people's text as handed in | **67%** | 50% | 37% | 32% | 32% | 24% |
| Typing on a phone, before any fixing | **70%** | 51% | 35% | 44% | 33% | 35% |
| The same people's text as handed in | **65%** | 47% | 33% | 34% | 29% | 27% |
| Typos in documentation and code comments | **73%** | 61% | 46% | 23% | 34% | 35% |
| Typos that are real words (*form* for *from*) | **24%** | 6% | -31% | -39% | -33% | -37% |
| Schoolchildren's writing | **48%** | 19% | 16% | 5% | 7% | 3% |
| Common misspellings, single words | 82% | 73% | **88%** | 79% | 84% | 77% |
| Poor spellers, single words | **50%** | 42% | 46% | 16% | 40% | 41% |
| Hard misspellings, single words | **53%** | 44% | **53%** | 32% | 51% | 47% |
| *Right words changed, of 1,000* | **2.7** | 8.8 | 20.7 | 30.1 | 21.7 | 41.9 |

1,000 texts of each kind where there are that many. A minus means that a corrector
added more errors than it removed.

Aspell is better at common misspellings when the word stands alone, and as good at
the hard ones. pyspellchecker, TextBlob and a neural model (BART) are slow and were
scored on 100 English texts of each kind. Keystroke was ahead of all three, except on
common misspellings, where pyspellchecker did as well.

### Other languages

There are few collections of real typos. These are the ones with at least 20 texts:

|  | typos on GitHub | Keystroke | best other | single words | Keystroke | best other |
|---|--:|--:|--:|--:|--:|--:|
| Dutch |  |  |  | 200 | 46% | **74%** (Hunspell) |
| French | 70 | **58%** | 21% (JamSpell) |  |  |  |
| German | 61 | **63%** | -6% (Aspell) | 200 | 60% | **80%** (Aspell) |
| Korean | 36 | **5%** | -138% (Hunspell) |  |  |  |
| Polish | 20 | **77%** | 32% (autocorrect) |  |  |  |
| Portuguese | 44 | **57%** | -15% (Hunspell) | 200 | **73%** | 64% (Aspell) |
| Russian | 161 | **72%** | 55% (JamSpell) |  |  |  |
| Spanish | 53 | **75%** | 24% (autocorrect) | 200 | 72% | **81%** (Aspell) |
| Turkish | 20 | **44%** | 4% (Hunspell) | 139 | 55% | **60%** (Aspell) |

The samples are small, and for single misspelt words Aspell or Hunspell is often
better.

The next table is simulated typing in which 15% of the key presses go wrong, and
correct text that should stay as it is, 200 texts of each. **The simulated typing
favours Keystroke**, whose settings were tuned with the same simulator on other
sentences:

|  | errors removed | best other | right words changed, of 1,000 | best other |
|---|--:|--:|--:|--:|
| Dutch | **83%** | 32% (Aspell) | **11.9** | 16.0 (Hunspell) |
| French | **85%** | 40% (JamSpell) | **3.5** | 7.7 (JamSpell) |
| German | **81%** | 34% (Aspell) | **4.5** | 25.5 (Hunspell) |
| Greek | **85%** | 33% (autocorrect) | **12.5** | 14.2 (Hunspell) |
| Italian | **85%** | 39% (SymSpell) | **4.1** | 26.0 (Aspell) |
| Korean | **72%** | 15% (Hunspell) | **16.4** | 70.2 (Hunspell) |
| Polish | **80%** | 45% (autocorrect)* | **5.4** | 9.9 (Hunspell) |
| Portuguese | **83%** | 30% (autocorrect) | **4.6** | 19.3 (Hunspell) |
| Russian | **81%** | 40% (JamSpell) | **6.4** | 14.3 (autocorrect)* |
| Spanish | **87%** | 40% (SymSpell) | **3.8** | 24.8 (autocorrect) |
| Swedish | **80%** | 28% (Hunspell) | **6.0** | 13.0 (Hunspell) |
| Turkish | **79%** | 38% (autocorrect)* | **16.0** | 17.5 (Hunspell) |
| Ukrainian | **81%** | 36% (Aspell) | **8.1** | 16.3 (Hunspell) |
| Vietnamese | **86%** | 17% (Hunspell) | **6.3** | 20.2 (Hunspell) |

\* Compared on 40 texts, because that corrector is too slow for more.

### What is it made of?

What the parts are worth: the share of errors removed when one of them is taken
out, on 200 English development texts of each kind. The last column counts the
words changed in 4,181 that were right.

| | keyboard | phone | GitHub | misspelt words | 15% of keys wrong | 50% of keys wrong | right words changed |
|---|--:|--:|--:|--:|--:|--:|--:|
| everything | 74% | 68% | 78% | 54% | 84% | 43% | 4 |
| without the keyboard | 72% | 65% | 77% | 53% | 76% | 18% | 6 |
| without the sentence | 46% | 42% | 69% | 56% | 65% | 27% | 12 |
| one way of typing instead of five | 78% | 72% | 75% | 52% | 84% | 32% | 11 |
| without typical misspellings | 74% | 70% | 77% | 37% | 85% | 45% | 2 |

For ordinary typos the sentence around the word does most of the work, and knowing
the keyboard adds three points at most. When half of the keys are wrong it more than
doubles what is recovered. Telling five ways of typing apart costs a few points on
ordinary typos. It is there for badly garbled text, and to leave right words alone.

### What it is bad at

- **Single words.** Without a sentence around it, a common misspelling is better left
  to Aspell or Hunspell: see the tables above.
- **Names and foreign words.** In Dutch, Greek, Korean and Turkish it changes 12 to
  16 of 1,000 right words. In Turkish and Korean they are mostly foreign names.
- **Wrong words that exist.** It finds *then* for *than*, but only about a quarter of
  such typos in the test. Real typos in Korean are hardly fixed at all.
- **Speed.** Correct text takes about 2 ms of processor time per word, ordinary typos
  5 ms, badly garbled text 15 to 40 ms. JamSpell and Aspell need less than 1 ms for
  ordinary typos.

The goal set at the start was absurd on purpose: recover 90% of the words when
*half of all key presses* land on the wrong key. It gets 44% of the
words right in English, and from 22% (Korean) to 50% (Spanish) in other languages.
The second goal was to leave half as many errors as the best other corrector on
real typos. In English sentences it leaves about two thirds as many.

How this was measured, and how the other correctors were set up:
[`bench/BASELINES.md`](bench/BASELINES.md), [`bench/DATA.md`](bench/DATA.md). All
numbers with confidence intervals: [`bench/results/test.md`](bench/results/test.md),
and for the slow English systems [`bench/results/test-slow.md`](bench/results/test-slow.md).

## Install

The engine is written in Rust with a Python package on top. You need Python 3.10
or later and a [Rust toolchain](https://rustup.rs).

```sh
pip install git+https://github.com/Tz-Ray/keystroke
keystroke download en
```

## Use

```python
from keystroke import Corrector

c = Corrector("en")
c.correct("the main vhatixyrt").text        # 'the main character'
c.suggest("vhatixyrt", left="the main")     # ranked, with probabilities

# Another layout, a second language, and words of your own
c = Corrector("de", layout="ch-de", also=["en"], words=["Keystroke", "kubectl"])
```

`correct()` also reports every change with its position, how the text seems to
have been typed (`careful`, `hasty`, `sloppy`, `wild`, `by ear`) and whether the
hands were shifted or the wrong layout was on.

On the command line:

```sh
keystroke fix "teh cat"
keystroke fix --lang fr < letter.txt
keystroke suggest vhatixyrt --left "the main"
keystroke languages
keystroke layouts
```

Somebody who types two languages should say so. Then text typed with the wrong
layout switched on is recognised too:

```sh
$ keystroke fix --also ru "ghbdtn rfr ltkf"
привет как дела
```

In a browser: `crates/keystroke-wasm` is the same engine as WebAssembly, and
`demo/` is [the page that uses it](https://tz-ray.github.io/keystroke/).
`tools/build_demo.sh` builds both.

## How it works

It looks for the sentence that best explains the keys that were pressed:

    best sentence = argmax  P(sentence) x P(keys pressed | sentence)

The second part knows where the keys are and what hands do: near misses, double
hits, swapped and skipped keys, a missed space bar, and typical misspellings. The
first is a trigram model of the language. [`docs/architecture.md`](docs/architecture.md)
has the rest, [`docs/layouts.md`](docs/layouts.md) and
[`docs/models.md`](docs/models.md) say where the data comes from.

To build the model of a language yourself (about 6 GB of memory, 5 GB of disk and
an hour):

```sh
git clone --single-branch https://github.com/Tz-Ray/keystroke && cd keystroke
python3.11 -m venv tools/.venv-lm
tools/.venv-lm/bin/pip install -r tools/lm/requirements.txt
cargo build --release -p keystroke-build
tools/.venv-lm/bin/python tools/build_lm.py sv
tools/.venv-lm/bin/python tools/build_model.py sv
```

## Licence

The code is MIT ([`LICENSE`](LICENSE)). The keyboard layouts are derived from
xkeyboard-config ([licence](data/layouts/LICENSE-xkeyboard-config)). The language
models are statistics of FineWeb and FineWeb-2 (ODC-By 1.0) and Tatoeba (CC BY
2.0 FR); the English one also uses the CMU Pronouncing Dictionary. Every model
file carries its own notice.
