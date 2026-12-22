# Keystroke

An autocorrect engine that thinks in key presses instead of spellings.

`vhatixyrt` shares two letters in place with `character`, so ordinary
spelling correctors cannot connect them. On a keyboard, though, almost every
one of those presses landed right next to the key it was aimed at. Keystroke
models the hands on the keyboard and the sentence around the word, and works
out what was meant.

**Status: under construction.** The design is in
[`docs/architecture.md`](docs/architecture.md). Benchmarks against existing
correctors, wins and losses alike, will be published here.

## License

Code: MIT ([`LICENSE`](LICENSE)). Language models derived from open corpora
carry their sources' attribution.
