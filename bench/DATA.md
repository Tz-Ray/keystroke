# Benchmark data

`get_data.py` downloads public sources and writes `bench/data/<set>.<split>.jsonl`.
`synth.py` mistypes the clean sentences with a simulated pair of hands.

    python3.11 -m venv bench/.venv-data
    bench/.venv-data/bin/pip install wordfreq spylls
    bench/.venv-data/bin/python bench/get_data.py     # long downloads, an hour or more
    bench/.venv-data/bin/python bench/synth.py        # a few minutes

None of the data is in this repository, and none of it may be committed. The
sources keep their own terms, listed below.

One record per line:

```json
{"id": "...", "lang": "en", "layout": "us", "text": "as typed", "target": "as meant", "source": "..."}
```

Some sets add fields: `participant` (an opaque hash), `certain` (raw typing
sets, explained below), and for the simulated sets `wrong` (share of presses
that went wrong), `hands`, `shift` and `active`.

## Sets

| set | what | dev | test | train |
|---|---|---|---|---|
| `aalto-final` | typing, submitted text (desktop) | 2,876 | 4,495 | 148,650 |
| `aalto-raw` | typing, first pass (desktop) | 3,103 | 4,862 | 113,663 |
| `mobile-final` | typing, submitted text (phone) | 2,018 | 3,049 | 24,947 |
| `mobile-raw` | typing, first pass (phone) | 2,037 | 3,087 | 24,331 |
| `github` | typo fixes in public repositories, in context | 2,893 | 4,517 | 10,856 |
| `github-real` | the same, where the typo is a real word | 1,491 | 1,875 | 1,126 |
| `wikipedia` | lists of common misspellings | 2,836 | 4,391 | 0 |
| `birkbeck` | misspellings, mostly by poor spellers | 2,000 | 3,000 | 9,308 |
| `aspell` | hard misspellings | 193 | 302 | 0 |
| `holbrook` | schoolchildren's misspellings, in context | 282 | 345 | 0 |
| `clean` | text without mistakes | 11,815 | 17,705 |  |
| `synth-05` | simulated typist, 5% wrong presses | 3,000 | 4,500 |  |
| `synth-15` | 15% | 3,000 | 4,500 |  |
| `synth-30` | 30% | 3,000 | 4,500 |  |
| `synth-50` | 50% | 3,000 | 4,500 |  |
| `synth-shift` | simulated, hand one column off | 3,000 | 4,500 |  |
| `synth-layout` | simulated, wrong layout active | 2,870 | 4,334 |  |

"Typing" sets are English only. `github` is mostly English; the other
languages have between 1 and 93 dev records, so read them together and not
one by one. `wikipedia` has English, German, Spanish, Dutch, Portuguese and
Turkish. `clean` and `synth-*` have English, German, French, Spanish,
Portuguese, Italian, Russian, Dutch, Polish, Turkish, Greek, Ukrainian,
Swedish, Korean and Vietnamese.

Records per language, dev and test:

- `github` dev: en 2,500, ru 93, fr 72, pt 50, ko 37, de 36, es 31, uk 14, cs 12, pl 9, sv 7, ca 5, el 5, hu 4, fi 3, nl 3, tr 3, da 2, nb 2, ro 2, vi 2, it 1
- `github` test: en 4,000, ru 161, fr 70, de 61, es 53, pt 44, ko 36, pl 20, tr 20, it 15, nl 12, cs 4, nb 4, el 3, ro 3, sv 3, ca 2, fi 2, hu 2, da 1, uk 1
- `wikipedia` dev: en 821, nl 730, pt 652, de 391, es 138, tr 104
- `wikipedia` test: en 1,207, nl 1,187, pt 957, de 669, es 232, tr 139
- `clean` dev: ko 800, pl 796, pt 794, es 792, de 791, uk 791, nl 790, vi 790, en 788, tr 788, fr 787, sv 786, ru 780, el 777, it 765
- `clean` test: ko 1,200, nl 1,192, de 1,191, pt 1,191, pl 1,191, en 1,188, uk 1,188, vi 1,185, es 1,179, ru 1,175, tr 1,173, fr 1,172, sv 1,169, el 1,166, it 1,145
- `synth-layout` dev: en 392, fr 200, ru 200, tr 200, el 200, uk 200, ko 200, vi 199, pl 193, sv 192, es 182, de 174, pt 169, it 142, nl 27
- `synth-layout` test: en 592, fr 300, ru 300, tr 300, el 300, uk 300, ko 300, vi 300, sv 289, pl 288, pt 264, de 260, es 255, it 220, nl 66
- the other `synth-*` sets: 200 dev and 300 test per language
- `github.train` is English only.

### Splits

The split is a hash of a grouping key: 40% dev, 60% test. Everything with the
same key lands on the same side.

| set | key |
|---|---|
| `aalto-*`, `mobile-*` | the participant and the sentence shown; both must fall on the same side, other records are dropped |
| `github*` | the repository |
| `wikipedia`, `birkbeck`, `aspell` | the correct word, across all three lists |
| `holbrook` | the writer |
| `clean`, `synth-*` | the sentence or document, across all languages |

Desktop and mobile typists saw the same pool of 1,525 sentences, and the two
share one sentence split.

`train` files come from the dev side only and hold what the size cap left out
of dev. For `aalto` they also draw on up to 36,000 more participants from the
dev side. Unlike dev and test, the typing `train` files keep sentences typed
without a mistake, and `aalto-raw.train` and `mobile-raw.train` keep mistakes
that were never repaired, so error rates can be read off them. The files are
empty for `wikipedia`, `aspell` and `holbrook`, because dev already holds the
whole dev side.

## Sources and terms

"Learned numbers" means error rates, confusion tables or weights computed from
the data and shipped with an MIT licensed product.

| source | licence or terms | redistribute the data | ship learned numbers |
|---|---|---|---|
| Aalto 136M Keystrokes | research and non-commercial use, with attribution | not granted | **no** |
| Aalto mobile typing (37k) | "openly available", no licence stated | unclear | **unclear, so no** |
| GitHub Typo Corpus | each text keeps the licence of its repository | not as a whole | **unclear, so no** |
| Birkbeck list | reported as CC BY-NC-SA 3.0 | non-commercial only | **no** |
| Holbrook | used with the publisher's permission, no reuse licence | not granted | **unclear, so no** |
| Aspell test list | copyright notice, verbatim copies only | verbatim only | **unclear, so no** |
| Wikipedia misspelling lists | CC BY-SA 4.0 | yes, same licence and attribution | yes, with attribution |
| FLORES-200 | CC BY-SA 4.0 | yes, same licence and attribution | yes, with attribution; it is an evaluation set, so better not |
| WMT24++ | Apache 2.0 | yes | allowed, but it is an evaluation set and carries a canary string: do not train on it |

This table is our reading of the terms, not legal advice. We found nothing in
them against reporting benchmark scores with attribution.

**Aalto 136M Keystrokes** (`aalto-*`).
<https://userinterfaces.aalto.fi/136Mkeystrokes/>. The page says: "This data is
free to use for research and non-commercial use with attribution to the
authors." The readme says the same for "your own research or projects". Numbers
learned from it and shipped under MIT could be used commercially, which goes
beyond that. Cite: V. Dhakal, A. Feit, P. O. Kristensson, A. Oulasvirta,
"Observations on Typing from 136 Million Keystrokes", CHI 2018,
doi:10.1145/3173574.3174220.

**Aalto mobile typing** (`mobile-*`).
<https://userinterfaces.aalto.fi/typing37k/>. The abstract says "we make the
code and dataset openly available". We found no licence for the data; only the
test software is marked MIT. Cite: K. Palin, A. Feit, S. Kim, P. O.
Kristensson, A. Oulasvirta, "How do People Type on Mobile Devices?",
MobileHCI 2019.

**GitHub Typo Corpus** (`github`, `github-real`).
<https://github.com/mhagiwara/github-typo-corpus>. "The copyright and license
terms of the individual commits and texts contained in the dataset follow the
terms of the repositories they belong to." It says nothing about statistics.
The original download is gone, so the script takes the Internet Archive's copy
and checks its hash. Cite: M. Hagiwara, M. Mita, "GitHub Typo Corpus: A
Large-Scale Multilingual Dataset of Misspellings and Grammatical Errors",
LREC 2020.

**Birkbeck, Aspell and Holbrook** (`birkbeck`, `aspell`, `holbrook`), from
Roger Mitton's page, <https://titan.dcs.bbk.ac.uk/~ROGER/corpora.html>, which
states no licence.
Birkbeck is also deposited in the Oxford Text Archive (item 0643). Search
results show it there as CC BY-NC-SA 3.0; the record page refused automated
access, so we could not confirm that. Holbrook comes from D. Holbrook, "English
for the Rejected", Cambridge University Press, 1964. The Aspell list is Kevin
Atkinson's test data. Its page (<http://aspell.net/test/orig/>) says "Verbatim
copying and distribution of this entire article is permitted in any medium,
provided this notice is preserved."

**Wikipedia misspelling lists** (`wikipedia`). English: "Lists of common
misspellings" as distributed on Mitton's page. German, Spanish, Dutch,
Portuguese and Turkish: the lists that editors keep on each Wikipedia, at
fixed revisions named in `get_data.py`. Text by Wikipedia contributors,
CC BY-SA 4.0.

**FLORES-200 and WMT24++** (`clean`, and through it `synth-*`).
<https://github.com/facebookresearch/flores>, NLLB Team, "No Language Left
Behind", 2022. <https://huggingface.co/datasets/google/wmt24pp>, D. Deutsch et
al., "WMT24++: Expanding the Language Coverage of WMT24 to 55 Languages &
Dialects", 2025.

wordfreq and the Hunspell dictionaries (from
<https://github.com/wooorm/dictionaries>, fixed commit) only decide which
records to drop. Nothing from them ends up in the data.

## How the typing sets are made

The volunteers copied a sentence shown to them. Every key press was logged.

- `*-final` is the text they submitted: mistakes nobody noticed.
- `*-raw` is the first pass: what stood there before the typist went back.

**Rebuilding the first pass.** Key presses are sorted by time. A log is used
for raw only if replaying it gives exactly the submitted text. That removes 22%
of the desktop sentences: logs with lost keys, arrow keys, or a moved cursor.
When the typist deletes and retypes, the deleted text is kept and the retyped
text is skipped, until typing passes the furthest point reached before.

A mistake repaired at once leaves a gap in what we know. Take `wod<` typed for
`wonder`, where `<` is backspace. The typist may have hit D instead of N, or
skipped N and gone on with D. We decide without looking at the keyboard: if the
deleted letter is the one that belongs one place further on, a letter was
skipped; if it repeats the letter before, a key was pressed twice; otherwise it
replaced the right letter. Records that rest on such a guess have
`"certain": false`. That is 81% of `aalto-raw` dev and 75% of `mobile-raw` dev.
Use the certain records when the exact error matters.

**Dropping other sentences.** Some people typed something else, or gave up.
Text and target are aligned word by word, ignoring case and punctuation. A
sentence is dropped when a word is missing or extra, when a word's length is
off by more than two letters and more than 40%, or when real words stand there
that share less than half their letters with the target. Badly mangled
non-words stay in, however little they resemble the target.

**What is not a mistake.** Case and punctuation do not count; a record needs
another difference to get into dev or test. They are still kept in the text as
typed. Records are dropped when the difference is a British or American
spelling, when the sentence shown had a mistake itself (about ten sentences,
for example with "fuschia"), and when the text contains U+FFFD. Phones insert a
curly apostrophe that the mobile database lost, so this last rule removes many
sentences with "I'll" or "don't" from `mobile-*`.

**Layout.** What participants reported is often wrong. On desktop we use the
key codes of `'` and `?`, which differ between US, British, German, French and
Hungarian keyboards. Belgian is French evidence plus the country. People whose
codes do not settle it are left out. For `mobile-*` nothing proves the layout:
`us` means a QWERTY arrangement on a touch screen, `de` and `fr` also need a
browser in that language, and the row stagger of a real keyboard does not
apply.

No typist has more than 3 records in a dev or test file, and no sentence more
than 15 per layout.

## The other sets

**`github`** keeps edits that change up to three places in a line slightly,
where the old word is not a word. `github-real` holds English edits where the
old word is a real one, one letter off (`form` for `from`). Inflections, tense
changes, code identifiers, spelling variants and lines with another known typo
left in them are dropped. Each correction appears at most three times in dev
and in test. The layout is the usual one of the language's country, which is an
assumption: many of these writers use a US keyboard.

**Word lists** drop entries where the "misspelling" is itself a word, where
one misspelling stands for several words, and where more than half the letters
differ. These are spelling mistakes more than typing mistakes. Birkbeck in
particular comes from poor spellers and is very hard.

**`clean`** has no mistakes on purpose. Any change a corrector makes there is
a false alarm. Half is FLORES-200, half the social, speech and literary parts
of WMT24++ with its casual text, names, prices and jargon. A record is dropped
if it contains a lower-case word that Hunspell does not know and that is one
edit away from a word at least 100 times as frequent. One rule, applied to dev
and test unseen:

| | en | de | fr | es | pt | it | ru | nl | pl | tr | el | uk | sv | vi |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| dropped from 800 dev | 12 | 9 | 13 | 8 | 6 | 35 | 20 | 10 | 4 | 12 | 23 | 9 | 14 | 10 |
| dropped from 1,200 test | 12 | 9 | 28 | 21 | 9 | 55 | 25 | 8 | 9 | 27 | 34 | 12 | 31 | 15 |

Korean has no such filter, because the frequency list has no whole Korean
words. The rule also costs some good records with rare words. The English
FLORES sentences come from Wikinews, Wikibooks and Wikivoyage, so they may
occur in web crawls that language models are built from.

**`synth-*`** come from `synth.py`. Each finger aims at the middle of a key and
lands somewhere near it; whatever is under it goes down, sometimes with a
neighbour. Each hand also drifts slowly, some presses are too soft, some keys
bounce, and hasty presses arrive in the wrong order. There is no table of
likely errors. The spread is tuned on dev sentences until 5, 15, 30 or 50% of
the presses go wrong. Sentences that happen to come out right are kept: 190 of
the 3,000 in `synth-05` dev.

**These sets favour Keystroke.** Its settings were tuned on other sentences
mistyped by the same simulator (`tools/practice.py`), and both assume the same
key positions, layouts and a finger that misses at random around a key. The
other correctors have never seen such text. Read the results as what the
approach can do when people err the way it assumes, and judge the systems by the
sets of real typos.

- `synth-shift`: one or both hands rest a column off (`hands`, `shift`), with
  2% ordinary mistakes on top.
- `synth-layout`: the right keys with another layout active (`active`). Other
  languages are typed on a US layout, English on Russian, Ukrainian, Greek,
  Korean, German, French and Turkish. Sentences that come out unchanged are
  left out, which is why Dutch has few.

Sentences that the layout cannot type are skipped. That affects Russian,
Greek, Ukrainian and Korean text with Latin words in it, and Vietnamese text
with foreign words, which Telex input would garble. Curly quotes and long
dashes are replaced by the ones on the keyboard, so targets differ slightly
from `clean`. Vietnamese and Korean text goes through a small imitation of the
input method, which can differ from a real one on garbled input.

## Noise

Estimated by reading random dev records. Test files were not read. These are
one reader's impressions, not measurements.

| set | read | not a real typo, or a wrong target |
|---|---|---|
| `aalto-final` | 105 | about 1%. Another 10 to 15% are word slips such as "then" for "than" or a missing plural: real errors, but not of the fingers |
| `aalto-raw` | 100 | about 3% odd reconstructions |
| `mobile-final` | 70 | about 3%; word slips as above |
| `mobile-raw` | 75 | about 3% |
| `github` | 70 English, 100 other | 2% English, 3% other |
| `github-real` | 50 | about 5%, mostly style or a wrong "fix" |
| `wikipedia` | 40 per language | English 2%, German 2%, Turkish 3%, Spanish 5 to 8%, Dutch and Portuguese about 10%, mostly old spellings |
| `birkbeck`, `aspell` | 60, 50 | no wrong targets seen beyond a few oddities |
| `holbrook` | 55 | about 15% grammar rather than spelling |
| `clean` | 10 or more in most languages | about 1% still has a slip. Some lines are fragments or contain links |
| `synth-*` | about 100 | none; at 50% many sentences are beyond saving |

## Known gaps

- Real typing data exists here only for English, mostly on US keyboards.
- The desktop logs lose keys. A key lost inside text that was later deleted
  cannot be noticed; we guess that this touches less than 3% of the repairs.
- A layout that the key codes cannot prove, such as Dvorak or AZERTY variants,
  is not covered.
