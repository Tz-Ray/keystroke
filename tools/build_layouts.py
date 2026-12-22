#!/usr/bin/env python3
"""Build data/layouts/*.json from xkeyboard-config.

Sources are downloaded once into build/raw/xkb and checked against pinned
sha256 sums. Only the standard library is used.

    python3 tools/build_layouts.py
"""

import hashlib
import json
import re
import sys
import tarfile
import unicodedata
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RAW = ROOT / "build" / "raw" / "xkb"
OUT = ROOT / "data" / "layouts"

XKB_VERSION = "2.47"
XKB = (
    "https://www.x.org/releases/individual/data/xkeyboard-config/"
    "xkeyboard-config-2.47.tar.xz",
    "e59984416a72d58b46a52bfec1b1361aa7d84354628227ee2783626c7a6db6b6",
)
# keysymdef.h, for the keysym name to Unicode table.
PROTO = (
    "https://www.x.org/releases/individual/proto/xorgproto-2024.1.tar.xz",
    "372225fd40815b8423547f5d890c5debc72e88b91088fbfb13158c20495ccb59",
)

# id: (symbols file, section, name, languages, note)
LAYOUTS = {
    "us": ("us", "basic", "English (US)", ["en"], ""),
    "us-intl": ("us", "intl", "English (US, international)", ["en", "nl", "pt"],
                "dead key results follow Windows US-International"),
    "us-dvorak": ("us", "dvorak", "English (Dvorak)", ["en"], ""),
    "us-colemak": ("us", "colemak", "English (Colemak)", ["en"], ""),
    "gb": ("gb", "basic", "English (UK)", ["en"],
           "AltGr vowels give acute accents, as on Windows"),
    "de": ("de", "basic", "German (QWERTZ)", ["de"], ""),
    "ch-de": ("ch", "basic", "German (Switzerland)", ["de"], ""),
    "ch-fr": ("ch", "fr", "French (Switzerland)", ["fr"], ""),
    "at": ("at", "basic", "German (Austria)", ["de"], ""),
    "fr": ("fr", "basic", "French (AZERTY)", ["fr"],
           "plus \u0153 and \u00c7 where fr(oss) has them"),
    "fr-bepo": ("fr", "bepo", "French (BEPO)", ["fr"], ""),
    "be": ("be", "basic", "Belgian", ["fr", "nl"], ""),
    "ca-fr": ("ca", "fr", "French (Canada)", ["fr"], ""),
    "es": ("es", "basic", "Spanish", ["es", "ca"], ""),
    "latam": ("latam", "basic", "Spanish (Latin America)", ["es"], ""),
    "pt": ("pt", "basic", "Portuguese", ["pt"], ""),
    "br": ("br", "abnt2", "Portuguese (Brazil, ABNT2)", ["pt"], ""),
    "it": ("it", "basic", "Italian", ["it"], ""),
    "nl": ("nl", "basic", "Dutch", ["nl"], ""),
    "pl": ("pl", "basic", "Polish (programmers)", ["pl"], ""),
    "cz": ("cz", "basic", "Czech (QWERTZ)", ["cs"], ""),
    "sk": ("sk", "basic", "Slovak (QWERTZ)", ["sk"], ""),
    "hu": ("hu", "basic", "Hungarian", ["hu"], ""),
    "ro": ("ro", "basic", "Romanian (programmers)", ["ro"], ""),
    "hr": ("hr", "basic", "Croatian", ["hr"], ""),
    "si": ("si", "basic", "Slovenian", ["sl"], ""),
    "tr-q": ("tr", "basic", "Turkish Q", ["tr"], ""),
    "tr-f": ("tr", "f", "Turkish F", ["tr"], ""),
    "se": ("se", "basic", "Swedish", ["sv"], ""),
    "no": ("no", "basic", "Norwegian", ["no", "nb"], ""),
    "dk": ("dk", "basic", "Danish", ["da"], ""),
    "fi": ("fi", "classic", "Finnish", ["fi"], ""),
    "is": ("is", "basic", "Icelandic", ["is"], ""),
    "ee": ("ee", "basic", "Estonian", ["et"], ""),
    "lt": ("lt", "basic", "Lithuanian", ["lt"], ""),
    "lv": ("lv", "basic", "Latvian", ["lv"], ""),
    "ru": ("ru", "winkeys", "Russian", ["ru"], "the Windows variant"),
    "ua": ("ua", "winkeys", "Ukrainian", ["uk"], "the Windows variant"),
    "by": ("by", "basic", "Belarusian", ["be"], ""),
    "bg-bds": ("bg", "bds", "Bulgarian (BDS)", ["bg"], ""),
    "bg-phonetic": ("bg", "phonetic", "Bulgarian (phonetic)", ["bg"], ""),
    "rs-cyrl": ("rs", "basic", "Serbian (Cyrillic)", ["sr"], ""),
    "rs-latn": ("rs", "latin", "Serbian (Latin)", ["sr"], ""),
    "mk": ("mk", "basic", "Macedonian", ["mk"], ""),
    "gr": ("gr", "basic", "Greek", ["el"],
           "Shift+KeyW is the dialytika-tonos dead key, as on Windows"),
    "il": ("il", "basic", "Hebrew", ["he"], ""),
    "ara": ("ara", "basic", "Arabic", ["ar"], ""),
    "ir": ("ir", "pes", "Persian", ["fa"], "ISIRI 9147"),
    "in-deva": ("in", "deva", "Devanagari (InScript)", ["hi", "mr", "ne"], ""),
    "th": ("th", "basic", "Thai (Kedmanee)", ["th"], ""),
    "kr": ("kr", "kr104", "Korean (Dubeolsik)", ["ko"],
           "jamo from the Dubeolsik standard (KS X 5002)"),
    "jp": ("jp", "106", "Japanese (JIS, romaji)", ["ja"], ""),
    "ge": ("ge", "basic", "Georgian", ["ka"], ""),
    "am": ("am", "phonetic", "Armenian (phonetic)", ["hy"],
           "the phonetic variant"),
    "vn": ("us", "basic", "Vietnamese (Telex)", ["vi"],
           "US keys; Telex is composed by the engine"),
}

# language: layouts, most common first.
LANGUAGES = {
    "en": ["us", "gb", "us-intl", "us-dvorak", "us-colemak"],
    "de": ["de", "ch-de", "at"],
    "fr": ["fr", "be", "ca-fr", "ch-fr", "fr-bepo"],
    "es": ["es", "latam"],
    "ca": ["es"],
    "pt": ["br", "pt", "us-intl"],
    "it": ["it"],
    "nl": ["us-intl", "be", "nl"],
    "pl": ["pl"],
    "cs": ["cz"],
    "sk": ["sk"],
    "hu": ["hu"],
    "ro": ["ro"],
    "hr": ["hr"],
    "sl": ["si"],
    "tr": ["tr-q", "tr-f"],
    "sv": ["se"],
    "no": ["no"],
    "nb": ["no"],
    "da": ["dk"],
    "fi": ["fi"],
    "is": ["is"],
    "et": ["ee"],
    "lt": ["lt"],
    "lv": ["lv"],
    "ru": ["ru"],
    "uk": ["ua"],
    "be": ["by"],
    "bg": ["bg-phonetic", "bg-bds"],
    "sr": ["rs-cyrl", "rs-latn"],
    "mk": ["mk"],
    "el": ["gr"],
    "he": ["il"],
    "ar": ["ara"],
    "fa": ["ir"],
    "hi": ["in-deva"],
    "mr": ["in-deva"],
    "ne": ["in-deva"],
    "th": ["th"],
    "ko": ["kr"],
    "ja": ["jp"],
    "ka": ["ge"],
    "hy": ["am"],
    "vi": ["vn"],
}

# XKB key name: W3C KeyboardEvent.code
CODES = {"TLDE": "Backquote"}
CODES.update({"AE%02d" % i: "Digit%d" % (i % 10) for i in range(1, 11)})
CODES.update({"AE11": "Minus", "AE12": "Equal", "AE13": "IntlYen"})
for _row, _letters in (("AD", "QWERTYUIOP"), ("AC", "ASDFGHJKL"), ("AB", "ZXCVBNM")):
    CODES.update({"%s%02d" % (_row, i + 1): "Key" + c for i, c in enumerate(_letters)})
CODES.update({
    "AD11": "BracketLeft", "AD12": "BracketRight", "BKSL": "Backslash",
    "AC10": "Semicolon", "AC11": "Quote", "AC12": "Backslash",
    "LSGT": "IntlBackslash", "AB08": "Comma", "AB09": "Period",
    "AB10": "Slash", "AB11": "IntlRo", "SPCE": "Space",
})
ORDER = list(dict.fromkeys(CODES.values()))
# Aliases that follow the letters of a QWERTY board.
ALIASES = {"Lat" + code[3:]: name for name, code in CODES.items() if code.startswith("Key")}

DEAD = {
    "grave": 0x300, "acute": 0x301, "circumflex": 0x302, "tilde": 0x303,
    "macron": 0x304, "breve": 0x306, "abovedot": 0x307, "diaeresis": 0x308,
    "hook": 0x309, "abovering": 0x30A, "doubleacute": 0x30B, "caron": 0x30C,
    "doublegrave": 0x30F, "invertedbreve": 0x311, "abovecomma": 0x313,
    "psili": 0x313, "abovereversedcomma": 0x314, "dasia": 0x314, "horn": 0x31B,
    "belowdot": 0x323, "belowcomma": 0x326, "cedilla": 0x327, "ogonek": 0x328,
    "belowcircumflex": 0x32D, "belowbreve": 0x32E, "belowtilde": 0x330,
    "belowmacron": 0x331, "stroke": 0x335, "iota": 0x345,
    "voiced_sound": 0x3099, "semivoiced_sound": 0x309A,
}
# What a dead key followed by Space types.
SPACING = {
    0x300: "`", 0x301: "´", 0x302: "^", 0x303: "~", 0x304: "¯", 0x306: "˘",
    0x307: "˙", 0x308: "¨", 0x30A: "˚", 0x30B: "˝", 0x30C: "ˇ", 0x327: "¸",
    0x328: "˛", 0x344: "΅",
}
# Letters with a stroke have no canonical decomposition.
STROKE = dict(zip("dDhHlLoOtT", "đĐħĦłŁøØŧŦ"))
# Where Windows US-International differs from plain composition.
US_INTL = {
    0x300: {" ": "`"},
    0x301: {" ": "'", "c": "ç", "C": "Ç"},
    0x302: {" ": "^"},
    0x303: {" ": "~"},
    0x308: {" ": '"'},
}

# Dubeolsik: key letter, plain jamo, shifted jamo (if different).
DUBEOLSIK = (
    "Qㅂㅃ Wㅈㅉ Eㄷㄸ Rㄱㄲ Tㅅㅆ Yㅛ Uㅕ Iㅑ Oㅐㅒ Pㅔㅖ "
    "Aㅁ Sㄴ Dㅇ Fㄹ Gㅎ Hㅗ Jㅓ Kㅏ Lㅣ Zㅋ Xㅌ Cㅊ Vㅍ Bㅠ Nㅜ Mㅡ"
)


def fetch(url, digest):
    path = RAW / url.rsplit("/", 1)[1]
    if not path.exists():
        RAW.mkdir(parents=True, exist_ok=True)
        print("downloading", url)
        with urllib.request.urlopen(url, timeout=120) as response:
            path.write_bytes(response.read())
    actual = hashlib.sha256(path.read_bytes()).hexdigest()
    if actual != digest:
        sys.exit("%s: sha256 is %s, expected %s" % (path.name, actual, digest))
    return tarfile.open(str(path))


def read_keysyms(header):
    """Return {name: value} and {value: character} from keysymdef.h."""
    names, chars = {}, {}
    line_re = re.compile(
        r"#define XK_(\w+)\s+0x([0-9a-fA-F]+)\s*(?:/\*[\s(<]*U\+([0-9A-Fa-f]{4,6}))?"
    )
    for line in header.splitlines():
        match = line_re.match(line)
        if match:
            name, value, code = match.groups()
            names[name] = int(value, 16)
            if code:
                chars.setdefault(int(value, 16), chr(int(code, 16)))
    return names, chars


class Keysyms:
    def __init__(self, header):
        self.names, self.chars = read_keysyms(header)
        self.unknown = set()

    def text(self, sym):
        """The character a keysym types, "" for none, None to keep the old one."""
        if sym in ("NoSymbol", "any"):
            return None
        if sym in ("VoidSymbol", "none"):
            return ""
        if sym.startswith("dead_"):
            mark = DEAD.get(sym[5:])
            return chr(mark) if mark else ""
        if re.fullmatch(r"U[0-9a-fA-F]{4,6}", sym):
            code = int(sym[1:], 16)
        else:
            if sym in self.names:
                value = self.names[sym]
            elif re.fullmatch(r"0x[0-9a-fA-F]+", sym):
                value = int(sym, 16)
            elif len(sym) == 1:
                value = ord(sym)
            else:
                self.unknown.add(sym)
                return ""
            if value in self.chars:
                return self.chars[value]
            if value & 0xFF000000 != 0x01000000:
                return ""
            code = value & 0xFFFFFF
        char = chr(code)
        return "" if unicodedata.category(char) == "Cc" else char


class Symbols:
    """Just enough of the XKB symbols format."""

    def __init__(self, archive, keysyms):
        self.archive = archive
        self.keysyms = keysyms
        self.files = {}
        self.cache = {}

    def sections(self, name):
        if name not in self.files:
            member = "xkeyboard-config-%s/symbols/%s" % (XKB_VERSION, name)
            text = self.archive.extractfile(member).read().decode("utf-8")
            text = re.sub(r"//[^\n]*|/\*.*?\*/", "", text, flags=re.S)
            found, default = {}, None
            head = re.compile(r'([\w \t\n]*)\bxkb_symbols\s+"([^"]+)"\s*\{')
            for match in head.finditer(text):
                depth, pos = 1, match.end()
                while depth:
                    depth += {"{": 1, "}": -1}.get(text[pos], 0)
                    pos += 1
                found[match.group(2)] = text[match.end():pos - 1]
                if default is None or "default" in match.group(1).split():
                    default = match.group(2)
            self.files[name] = (found, default)
        return self.files[name]

    def load(self, name, section=None):
        """{XKB key name: [level1..level4]}, None where nothing is defined."""
        sections, default = self.sections(name)
        section = section or default
        if (name, section) not in self.cache:
            keys = {}
            statement = re.compile(
                r'(?:(include|augment|override|replace)\s+)?"([^"]+)"'
                r"|(?:(augment|override|replace)\s+)?\bkey\s*<(\w+)>\s*\{(.*?)\}\s*;"
                r'|\bname\s*\[[^\]]*\]\s*=\s*"[^"]*"',
                re.S,
            )
            for match in statement.finditer(sections[section]):
                mode, target, key_mode, key, body = match.groups()
                if target:
                    if mode:
                        self.include(keys, target, mode)
                elif key:
                    key = ALIASES.get(key, key)
                    if key in CODES:
                        self.merge(keys, key, self.levels(body), key_mode)
            self.cache[(name, section)] = keys
        return self.cache[(name, section)]

    def include(self, keys, target, mode):
        for sep, name, section, group in re.findall(
            r"([+|]?)([\w/-]+)(?:\(([^)]*)\))?(?::(\d))?", target
        ):
            if group and group != "1":
                continue
            inner = "augment" if sep == "|" or mode == "augment" else "override"
            for key, levels in self.load(name, section or None).items():
                self.merge(keys, key, levels, inner)

    @staticmethod
    def merge(keys, key, levels, mode):
        if mode == "replace" or key not in keys:
            keys[key] = list(levels)
            return
        old = keys[key]
        for i, new in enumerate(levels):
            if new is not None and (mode != "augment" or old[i] is None):
                old[i] = new

    def levels(self, body):
        body = re.sub(r'\b(?:key\.)?type\s*(?:\[\s*\w+\s*\])?\s*=\s*"[^"]*"', "", body)
        body = re.sub(r"\bactions\s*\[\s*\w+\s*\]\s*=\s*\[[^\]]*\]", "", body)
        body = re.sub(r"\bsymbols\s*\[\s*\w+\s*\]\s*=", "", body)
        match = re.search(r"\[([^\]]*)\]", body)
        symbols = [s.strip() for s in match.group(1).split(",")] if match else []
        symbols = [s for s in symbols if s][:4]
        out = [self.keysyms.text(s) for s in symbols]
        return out + [None] * (4 - len(out))


def adjust(layout, keys):
    """Differences from xkeyboard-config."""
    if layout == "gb":
        for letter in "aeiou":
            accented = unicodedata.normalize("NFC", letter + "\u0301")
            keys["Key" + letter.upper()][2:] = [accented, accented.upper()]
    if layout == "fr":
        # As in fr(oss); the basic section has no way to type these.
        keys["KeyO"][2:] = ["œ", "Œ"]
        keys["Digit9"][3] = "Ç"
    if layout == "gr":
        keys["KeyW"][1] = "\u0344"
    if layout == "kr":
        for entry in DUBEOLSIK.split():
            plain = entry[1]
            keys["Key" + entry[0]][:2] = [plain, entry[2] if len(entry) > 2 else plain]


def dead_tables(layout, keys, dead_marks):
    typed = {c for levels in keys.values() for c in levels if c} - dead_marks
    bases = sorted(c for c in typed if unicodedata.category(c).startswith("L"))
    tables = {}
    for mark in sorted(dead_marks):
        table = {}
        for base in bases:
            if ord(mark) == 0x335:
                result = STROKE.get(base, "")
            else:
                result = unicodedata.normalize("NFC", base + mark)
            if len(result) == 1:
                table[base] = result
        if ord(mark) in SPACING:
            table[" "] = SPACING[ord(mark)]
        if layout == "us-intl":
            table.update(US_INTL.get(ord(mark), {}))
        if table:
            tables[mark] = table
    return tables


def build(layout, symbols):
    file, section, name, languages, note = LAYOUTS[layout]
    keys, dead_marks = {}, set()
    raw = symbols.load(file, section)
    for key, levels in raw.items():
        keys[CODES[key]] = [c or "" for c in levels]
    space = keys.setdefault("Space", ["", "", "", ""])
    space[0], space[1] = " ", space[1] or " "
    adjust(layout, keys)
    marks = {chr(m) for m in DEAD.values()} | {"\u0344"}
    for levels in keys.values():
        dead_marks.update(c for c in levels if c in marks)
    dead = dead_tables(layout, keys, dead_marks)
    # A mark with nothing to combine with cannot be a dead key here.
    for levels in keys.values():
        levels[:] = ["" if c in dead_marks and c not in dead else c for c in levels]

    source = "xkeyboard-config %s symbols/%s %s" % (XKB_VERSION, file, section)
    data = {
        "id": layout,
        "name": name,
        "languages": languages,
        "source": source + ("; " + note if note else ""),
        "keys": {code: keys[code] for code in ORDER if code in keys and any(keys[code])},
        "dead": dead,
    }
    if layout == "kr":
        data["compose"] = "hangul"
    if layout == "vn":
        data["compose"] = "telex"
    return data


def escape(text):
    """Keep letters readable; escape marks and invisible characters."""
    return "".join(
        "\\u%04x" % ord(c)
        if ord(c) > 127 and ord(c) <= 0xFFFF
        and (unicodedata.category(c)[0] in "MCZ")
        else c
        for c in text
    )


def dump(value):
    return escape(json.dumps(value, ensure_ascii=False))


def write_layout(data):
    lines = ["{"]
    for field in ("id", "name", "languages", "source", "compose"):
        if field in data:
            lines.append(' "%s": %s,' % (field, dump(data[field])))
    for field in ("keys", "dead"):
        rows = ["  %s: %s" % (dump(k), dump(v)) for k, v in data[field].items()]
        body = "{\n%s\n }" % ",\n".join(rows) if rows else "{}"
        lines.append(' "%s": %s%s' % (field, body, "," if field == "keys" else ""))
    lines.append("}")
    path = OUT / (data["id"] + ".json")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def main():
    with fetch(*PROTO) as proto:
        header = proto.extractfile("xorgproto-2024.1/include/X11/keysymdef.h")
        keysyms = Keysyms(header.read().decode("utf-8"))
    OUT.mkdir(parents=True, exist_ok=True)
    with fetch(*XKB) as archive:
        symbols = Symbols(archive, keysyms)
        for layout in LAYOUTS:
            write_layout(build(layout, symbols))
        licence = archive.extractfile("xkeyboard-config-%s/COPYING" % XKB_VERSION)
        (OUT / "LICENSE-xkeyboard-config").write_bytes(licence.read())
    rows = ["  %s: %s" % (dump(k), dump(v)) for k, v in LANGUAGES.items()]
    (OUT / "index.json").write_text(
        '{\n "languages": {\n%s\n }\n}\n' % ",\n".join(rows), encoding="utf-8"
    )
    print("wrote %d layouts" % len(LAYOUTS))
    if keysyms.unknown:
        print("keysyms without a character:", " ".join(sorted(keysyms.unknown)))


if __name__ == "__main__":
    main()
