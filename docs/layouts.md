# Keyboard layouts

`data/layouts/<id>.json` says what each key types. `data/geometry.json` says
where each key is. The formats are described in
[architecture.md](architecture.md).

## Source and licence

The layouts are generated from the symbols files of
[xkeyboard-config](https://gitlab.freedesktop.org/xkeyboard-config/xkeyboard-config)
2.47. Keysym names are turned into characters with `keysymdef.h` from
xorgproto 2024.1. Both downloads are pinned by sha256 in
`tools/build_layouts.py`.

The layout files are derived from xkeyboard-config, so its copyright and
permission notices must stay with them. The full text is in
[`data/layouts/LICENSE-xkeyboard-config`](../data/layouts/LICENSE-xkeyboard-config).

## Where we differ from xkeyboard-config

The goal is what most people have on their keyboard, which is often the
Windows behaviour:

- `ru`, `ua`: the `winkeys` variant.
- `us-intl`: dead acute then `c` gives `ç`, and dead keys then Space give
  the plain ASCII mark.
- `fr`: AltGr+KeyO gives `œ` and Shift+AltGr+Digit9 gives `Ç`, as in the
  `fr(oss)` section.
- `gb`: AltGr with a vowel gives the acute accent.
- `gr`: Shift+KeyW is the dead dialytika tonos (for `ΐ` and `ΰ`).
- `kr`: the Dubeolsik jamo, which xkeyboard-config leaves to the input method.
- `vn`: plain US keys with `"compose": "telex"`.

Each file's `source` field names the section it came from.

Dead key results are the Unicode NFC composition of the next character and
the mark. Stroke letters (`ł`, `đ`, `ø`) are listed by hand.

## Building

    python3 tools/build_layouts.py

The first run downloads the sources into `build/raw/xkb`. Do not edit the
generated files by hand.

## Adding a layout

1. Add a line to `LAYOUTS` in `tools/build_layouts.py`: the id, the symbols
   file and section, a name, the language codes and an optional note.
2. Add the id to `LANGUAGES`, keeping the most common layout first.
3. Put any difference from xkeyboard-config in `adjust()`.
4. Build, then run `python3 -m pytest tests/test_layout_data.py`. If the
   language is new, add its alphabet to the test.
