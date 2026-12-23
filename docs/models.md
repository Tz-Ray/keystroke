# Language models

One trigram model per language, over the tokens described in
[tokenization.md](tokenization.md). `tools/build_lm.py` builds them into
`build/lm/<lang>/`; each `meta.json` there records the exact sources, counts,
settings and commands.

## Sources

- **FineWeb** (English) and **FineWeb-2** (all other languages) by Hugging Face,
  under the ODC Attribution License (ODC-By) v1.0. Both are filtered Common
  Crawl text, so the Common Crawl terms of use apply as well. Revisions used:
  `9bb295ddab0e05d785b879661af7260fed5140fc` and `af9c13333eb981300149d5ca60a8e9d659b276b9`. Each model samples whole Parquet row groups from shards spread over
  the dataset.
- **Tatoeba** sentences, under CC BY 2.0 FR. Export dated Sat, 19 Dec 2026 06:35:38 GMT.

Pages that advertise sex or gambling are left out (`tools/lm/src/ads.rs`).
Without that, such words were among the commonest in Swedish and Dutch.

No Wikipedia text is used, so the models carry no share-alike terms from the
training text.

## Attribution to ship with the models

```
The Keystroke language models contain word and n-gram statistics derived from:

- FineWeb and FineWeb-2 by Hugging Face
  (https://huggingface.co/datasets/HuggingFaceFW/fineweb,
  https://huggingface.co/datasets/HuggingFaceFW/fineweb-2), available under the
  Open Data Commons Attribution License (ODC-By) v1.0. These datasets are built
  from Common Crawl data, whose use is also subject to the Common Crawl Terms of
  Use (https://commoncrawl.org/terms-of-use).
- Sentences from Tatoeba (https://tatoeba.org), licensed under CC BY 2.0 FR.
```

The English model also has spelling rules learned from the
[CMU Pronouncing Dictionary](https://github.com/cmusphinx/cmudict), Copyright (C)
1993-2015 Carnegie Mellon University. Its BSD-style licence has to come along, so
the text is in the model file, as the notice above is in every one. `keystroke
notices` prints them.

## Lists used only at build time

Two kinds of word lists are read during the build to decide which words count
as known (the `trusted` column of `vocab.tsv`) and to spot misspellings. No
words, affix rules or frequencies from them are copied into the models; the
only trace is that yes or no per word.

- [wordfreq](https://github.com/rspeer/wordfreq) 3.1.1: code MIT, data CC BY-SA 4.0.
- Hunspell dictionaries from
  [LibreOffice/dictionaries](https://github.com/LibreOffice/dictionaries) at
  revision `79195b017e6d70151337856c59e7d13d311d6630`:

| dictionary | licence |
|---|---|
| `en/en_US` | SCOWL licence (BSD-style) |
| `en/en_GB` | LGPL 3 |
| `de/de_DE_frami` | GPL 2 or 3 |
| `de/de_CH_frami` | GPL 2 or 3 |
| `fr_FR/dictionaries/fr` | MPL 2.0 |
| `es/es_ES` | GPL 3, LGPL 3 or MPL 1.1 |
| `es/es_MX` | GPL 3, LGPL 3 or MPL 1.1 |
| `es/es_AR` | GPL 3, LGPL 3 or MPL 1.1 |
| `pt_BR/pt_BR` | LGPL 3 or MPL |
| `pt_PT/pt_PT` | GPL 2 or later |
| `it_IT/it_IT` | GPL 3 |
| `ru_RU/ru_RU` | BSD-style |
| `nl_NL/nl_NL` | BSD 3-clause or CC BY 3.0 |
| `pl_PL/pl_PL` | GPL 2, LGPL 2.1, MPL 1.1, Apache 2.0 or CC BY 4.0 |
| `tr_TR/tr_TR` | MPL 2.0 |
| `el_GR/el_GR` | MPL 1.1, GPL 2 or LGPL 2.1 |
| `uk_UA/uk_UA` | MPL 1.1 |
| `sv_SE/dictionaries/sv_SE` | LGPL 3 |
| `ko_KR/ko_KR` | GPL 3 |
| `vi/vi_VN` | GPL 2 |

## How words are chosen

A word enters `vocab.tsv` when the training text gives enough evidence for it.
Words a Hunspell dictionary accepts need only a few uses. Other words need more
uses, spread over many web documents (Tatoeba alone is not enough), and must not
look like a misspelling: a word is dropped when a much more common word one edit
away (or the same word with an apostrophe, or two words written together) is
used in the same contexts. So `teh`, `recieve`, `alot` and `dont` go, while
`lol`, `gonna`, `lookin` and `kubernetes` stay. Text with broken encoding and
HTML entity names is dropped too. `meta.json` lists every threshold.

## How the models are built

Counts come from the training sentences, each wrapped in `<s>` and `</s>`.
Probabilities use interpolated modified Kneser-Ney smoothing with three
discounts per order, and continuation counts for the lower orders. Bigrams and
trigrams are then pruned by relative entropy (Stolcke 1998) down to the size
target, and the lower orders are re-estimated from what is kept (Siivola et al.
2007), which lowered held-out perplexity by about 5% for English compared with
plain pruning. Backoff weights are recomputed from the written values, so every
history sums to 1.

## Built models

Perplexity is measured on the held-out sentences in `heldout.txt` (never used
for training), per block, with the pruned model as written.

"Trusted" is the share of words that this step vouches for.
`tools/build_model.py` then doubts more of them, rare lower-case words that no
dictionary has: 92% stay trusted in the finished English model.

| lang | training tokens | vocabulary | trusted | n-grams (1 / 2 / 3) | ppl Tatoeba | ppl casual web | ppl other web |
|---|---|---|---|---|---|---|---|
| en | 467M | 225,651 | 99.8% | 225,655 / 1,960,128 / 1,513,277 | 125 | 288 | 423 |
| de | 157M | 350,000 | 98.2% | 350,004 / 1,527,377 / 920,617 | 239 | 482 | 667 |
| fr | 156M | 203,827 | 98.3% | 203,831 / 1,357,789 / 1,234,298 | 97 | 205 | 200 |
| es | 155M | 234,448 | 98.5% | 234,452 / 1,425,988 / 1,138,887 | 199 | 257 | 323 |
| pt | 153M | 225,541 | 96.9% | 225,545 / 1,461,278 / 1,108,188 | 178 | 316 | 317 |
| it | 155M | 250,000 | 97.8% | 250,004 / 1,460,392 / 1,084,613 | 115 | 327 | 319 |
| ru | 156M | 400,000 | 98.4% | 400,004 / 1,723,127 / 670,304 | 292 | 900 | 862 |
| nl | 152M | 250,000 | 96.9% | 250,004 / 1,458,326 / 1,087,620 | 175 | 303 | 289 |
| pl | 151M | 400,000 | 98.3% | 400,004 / 1,683,233 / 707,526 | 515 | 954 | 812 |
| tr | 153M | 400,000 | 86.9% | 400,004 / 1,777,076 / 616,045 | 595 | 1309 | 1021 |
| el | 150M | 268,241 | 85.2% | 268,245 / 1,522,690 / 1,001,867 | 229 | 305 | 313 |
| uk | 152M | 400,000 | 98.5% | 400,004 / 1,748,908 / 650,030 | 344 | 850 | 807 |
| sv | 151M | 300,000 | 97.0% | 300,004 / 1,505,237 / 989,378 | 162 | 261 | 390 |
| ko | 168M | 395,665 | 67.8% | 395,669 / 1,990,556 / 407,198 | 1656 | 3064 | 2300 |
| vi | 149M | 34,785 | 35.1% | 34,789 / 1,131,716 / 1,631,720 | 75 | 106 | 71 |

The same held-out text scored by the shipped trigram model, an unpruned bigram
model and a unigram model, plus the largest error found when summing the
shipped model's probabilities over the vocabulary for about 120 histories:

| lang | Tatoeba (3 / 2 / 1) | casual web (3 / 2 / 1) | other web (3 / 2 / 1) | sum error |
|---|---|---|---|---|
| en | 125 / 171 / 819 | 288 / 346 / 1238 | 423 / 490 / 1865 | 1e-06 |
| de | 239 / 289 / 1252 | 482 / 536 / 1900 | 667 / 693 / 2733 | 1e-06 |
| fr | 97 / 145 / 915 | 205 / 268 / 1299 | 200 / 273 / 1458 | 1e-06 |
| es | 199 / 240 / 1178 | 257 / 312 / 1328 | 323 / 367 / 1588 | 1e-06 |
| pt | 178 / 232 / 1131 | 316 / 389 / 1640 | 317 / 391 / 1775 | 9e-07 |
| it | 115 / 165 / 1160 | 327 / 400 / 1987 | 319 / 402 / 2229 | 1e-06 |
| ru | 292 / 297 / 2015 | 900 / 813 / 4745 | 862 / 775 / 5865 | 1e-06 |
| nl | 175 / 222 / 758 | 303 / 369 / 1197 | 289 / 366 / 1506 | 1e-06 |
| pl | 515 / 481 / 2474 | 954 / 890 / 4654 | 812 / 770 / 5927 | 1e-06 |
| tr | 595 / 469 / 3550 | 1309 / 1090 / 6385 | 1021 / 865 / 7546 | 1e-06 |
| el | 229 / 250 / 1403 | 305 / 339 / 1872 | 313 / 340 / 2367 | 2e-06 |
| uk | 344 / 327 / 2022 | 850 / 774 / 4647 | 807 / 737 / 6205 | 8e-07 |
| sv | 162 / 210 / 802 | 261 / 320 / 1173 | 390 / 449 / 2014 | 1e-06 |
| ko | 1656 / 1035 / 7323 | 3064 / 1975 / 13456 | 2300 / 1508 / 13137 | 1e-06 |
| vi | 75 / 115 / 600 | 106 / 172 / 992 | 71 / 127 / 1034 | 9e-07 |
