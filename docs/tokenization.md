# Tokenisation

The language models are built over tokens made by the rules below. The engine
must apply exactly the same rules to text before it asks the model anything.

The per-language word lists and flags live in
[`data/tokenization_tests.json`](../data/tokenization_tests.json) under
`rules`, next to the test vectors under `tests`. The reference code is
`tools/lm/src/tokenize.rs`; `kslm test` runs the vectors and
`kslm tokenize <lang>` tokenises standard input, one document per line.

## Output

A document becomes a list of sentences. A sentence is a list of tokens:

- a **word**: lowercase NFC letters, possibly with apostrophes;
- `<num>`: anything with a digit in it;
- `<unk>`: a URL, e-mail address, handle, file name, dotted abbreviation or
  similar string that is not prose.

The model adds `<s>` and `</s>` around each sentence. Punctuation is not
kept: apart from ending sentences it is dropped.

## Steps

1. **Normalise.** Convert to NFC. Delete soft hyphens (U+00AD), zero-width
   and direction marks (U+200B to U+200F, U+202A to U+202E, U+2060, U+FEFF)
   and U+FE0F. Turn ’ ‘ ‛ ʼ ʹ ′ ＇ \` ´ into `'` and U+2010, U+2011 into `-`.
   Russian and Ukrainian also delete the stress marks U+0300 and U+0301.
2. **Lines.** Split on `\n`, `\r`, U+2028 and U+2029. A line break always ends
   the sentence.
3. **Chunks.** Split each line on Unicode white space.
4. **Emoticons.** A chunk of two or three characters starting with `:` `;` or
   `=`, and the chunk `<3`, is ignored.
5. **Strings that are not prose.** Look at the core of the chunk, from its
   first to its last letter or digit. The chunk becomes one `<unk>` when:
   - an `@` comes before the core (`@someone`), or the core contains `@`,
     `*`, `_`, `\` or `=`;
   - the core contains `://`, or starts with `www.`;
   - the core is letters separated by single dots (`e.g`, `u.s`, `z.B`);
   - the core has a dot between two letters or digits, not both digits, and
     the character after the dot is not upper case (`example.com`, `v1.2`,
     but not `3.5` and not `broke.Then`).

   Whatever follows the core can still end the sentence (`see example.com.`).
6. **Runs.** Otherwise the chunk is cut into runs of word characters (letters,
   combining marks U+0300 to U+036F, digits, `'`) and runs of anything else.
   Hyphens, slashes and all other punctuation separate words: `well-known`
   gives `well known`.
7. **Separator runs** end the sentence when they contain `!` `?` `。` `！`
   `？` `|` or `•`, or, for Greek, `;`. A run with exactly one `.` (counting
   `…` as three) ends it when the token before is a word of two or more
   letters that is not in the language's `abbreviations` list. So `Mr.`,
   `J.`, `3.` and `wait...` do not end a sentence; `broke.` does.
8. **Word runs.** Leading and trailing apostrophes are removed and repeated
   inner apostrophes collapse to one. Then, by language:
   - `leading_apostrophe`: if a leading apostrophe was removed and the word
     is in this list, it is put back (`'em`, Dutch `'s`, `'t`).
   - `elisions` (French, Greek): while the part before the first apostrophe
     is in the list, that part with its apostrophe becomes a token of its own:
     `l'homme` gives `l'` `homme`, `qu'il` gives `qu'` `il`. Other words keep
     their apostrophe: `aujourd'hui`, `quelqu'un`.
   - `split_after_apostrophe` (Italian): every inner apostrophe splits after
     it: `dell'anna` gives `dell'` `anna`.
   - `split_before_apostrophe` (Turkish): the suffix after the first
     apostrophe becomes its own token with the apostrophe: `İstanbul'da` gives
     `istanbul` `'da`.
   - `trailing_apostrophe`: if a trailing apostrophe was removed and the word
     is in this list, it is put back (Italian `po'`, French `l'` before a
     space).
   - Everything else keeps inner apostrophes: English `don't`, `john's` and
     `rock'n'roll` are one token each.
9. **Digits.** A piece that contains a digit becomes `<num>`. Neighbouring
   `<num>` tokens always merge into one, whatever was between them: `10 000`,
   `1,000`, `10:30`, `2nd mp3` and `3 4` each give a single `<num>`.
10. **Words.** A piece with no letter is dropped. A word longer than 40
    characters becomes `<unk>`. Words are lowercased with Unicode rules
    (final sigma included); Turkish first maps `I` to `ı` and `İ` to `i`.

Hyphenated words are split because people type the parts with and without
the hyphen, and the parts are ordinary words the model already knows.

## Korean

Korean (`split_scripts`) cuts each piece where it changes between digits,
Hangul and other letters. Digits become `<num>`. A Hangul run that follows
something else in the same piece gets a `+` in front, marking it as an
attached ending: `3월` gives `<num> +월`, `PC방에서` gives `pc +방에서`,
`iPhone을` gives `iphone +을`.

Eojeol (the space-separated units) are otherwise kept whole. They are
sparse, so the vocabulary holds the common eojeol plus a set of common endings
written with `+` (`+을`, `+에서`, `+들이`). An eojeol that is not in the
vocabulary is split into a stem and an ending when both are in it: the cut
nearest the start of the word that gives a known stem and a known `+ending`
wins (`사람들이` gives `사람 +들이` if `사람들이` itself is not known). If no
cut works the eojeol is `<unk>`. An unknown `+ending` token is split the
same way, its stem keeping the `+`. The held-out file has this split applied.
This second step depends on the vocabulary, so the engine applies it with the
`vocab.tsv` of the same model.

## Vietnamese

Vietnamese words are written as space-separated syllables, so the tokens are
syllables and the trigram model works over syllables.

## Unknown words

Any word that is not in the model's `vocab.tsv` is looked up as `<unk>`.

## Test vectors

`data/tokenization_tests.json` has `version`, `rules` (per-language lists and
flags, as used above) and `tests`: each test has `lang`, `text` and the
expected `sentences` as lists of tokens.
