"""Checks on data/geometry.json and data/layouts/."""

import json
import math
import unicodedata
from pathlib import Path

import pytest

DATA = Path(__file__).resolve().parent.parent / "data"


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


GEOMETRY = read(DATA / "geometry.json")["keys"]
INDEX = read(DATA / "layouts" / "index.json")["languages"]
LAYOUTS = {
    p.stem: read(p)
    for p in sorted((DATA / "layouts").glob("*.json"))
    if p.stem != "index"
}

LATIN = "abcdefghijklmnopqrstuvwxyz"
ALPHABETS = {
    "en": LATIN,
    "de": LATIN + "äöüß",
    "fr": LATIN + "àâæçéèêëîïôœùûüÿ",
    "es": LATIN + "áéíñóúü",
    "pt": LATIN + "áàâãçéêíóôõú",
    "it": LATIN + "àèéìòù",
    "nl": LATIN + "áéíóúëïöü",
    "pl": LATIN + "ąćęłńóśźż",
    "cs": LATIN + "áčďéěíňóřšťúůýž",
    "sk": LATIN + "áäčďéíĺľňóôŕšťúýž",
    "hu": LATIN + "áéíóöőúüű",
    "ro": LATIN + "ăâîșț",
    "hr": "abcčćdđefghijklmnoprsštuvzž",
    "tr": "abcçdefgğhıijklmnoöprsştuüvyz",
    "sv": LATIN + "åäö",
    "no": LATIN + "æøå",
    "da": LATIN + "æøå",
    "fi": LATIN + "åäö",
    "ru": "абвгдеёжзийклмнопрстуфхцчшщъыьэюя",
    "uk": "абвгґдеєжзиіїйклмнопрстуфхцчшщьюя",
    "bg": "абвгдежзийклмнопрстуфхцчшщъьюя",
    "sr": "абвгдђежзијклљмнњопрстћуфхцчџш",
    "el": "αβγδεζηθικλμνξοπρσςτυφχψωάέήίόύώϊϋΐΰ",
    "he": "אבגדהוזחטיךכלםמןנסעףפץצקרשת",
    # Compatibility jamo on the Dubeolsik keys; the engine composes syllables.
    "ko": "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎㅏㅐㅑㅒㅓㅔㅕㅖㅗㅛㅜㅠㅡㅣ",
    # Plain letters; Telex composes the rest.
    "vi": "abcdeghiklmnopqrstuvxyfjwz",
}
# Few layouts have a key for the capital of these. The Bulgarian ь never
# starts a word, and the phonetic layout puts another letter on its Shift level.
NO_CAPITAL = "ßΐΰь"


def typeable(layout):
    dead = layout["dead"]
    direct = {c for levels in layout["keys"].values() for c in levels if c}
    out = direct - set(dead)
    for table in dead.values():
        out.update(table.values())
    return out


def press(layout_id, keys, level=0):
    """What the keys type, naming each key by its US letter."""
    table = LAYOUTS[layout_id]["keys"]
    us = {levels[0]: code for code, levels in LAYOUTS["us"]["keys"].items()}
    return "".join(table[us[k]][level] for k in keys)


@pytest.mark.parametrize("key", sorted(GEOMETRY))
def test_geometry_entry(key):
    entry = GEOMETRY[key]
    assert entry["x"] >= 0 and 0 <= entry["y"] <= 4
    assert entry["hand"] in ("L", "R")
    assert entry["finger"] in (1, 2, 3, 4, 5)


def test_geometry_stagger():
    x = {k: v["x"] for k, v in GEOMETRY.items()}
    assert x["KeyQ"] == x["Digit1"] + 0.5
    assert x["KeyA"] == x["KeyQ"] + 0.25
    assert x["KeyZ"] == x["KeyA"] + 0.5
    assert GEOMETRY["Backslash"]["iso"]["y"] == GEOMETRY["KeyA"]["y"]
    assert GEOMETRY["Space"]["width"] > 4


def test_neighbours_of_g():
    g = GEOMETRY["KeyG"]

    def distance(code):
        return math.hypot(GEOMETRY[code]["x"] - g["x"], GEOMETRY[code]["y"] - g["y"])

    nearest = sorted((c for c in GEOMETRY if c != "KeyG"), key=distance)[:6]
    assert set(nearest) == {"Key" + c for c in "FHTYVB"}


@pytest.mark.parametrize("layout_id", sorted(LAYOUTS))
def test_layout_schema(layout_id):
    layout = LAYOUTS[layout_id]
    assert layout["id"] == layout_id
    assert layout["name"] and layout["source"] and layout["languages"]
    assert layout.get("compose") in (None, "hangul", "telex")
    assert layout["keys"]["Space"][0] == " "
    for code, levels in layout["keys"].items():
        assert code in GEOMETRY
        assert 1 <= len(levels) <= 4
        for char in levels:
            assert len(char) <= 1, (code, char)
            assert char == "" or unicodedata.category(char) not in ("Cc", "Co", "Cn")
    direct = {c for levels in layout["keys"].values() for c in levels}
    for mark, table in layout["dead"].items():
        assert unicodedata.combining(mark), mark
        assert mark in direct, "dead key with no key"
        assert table
        for base, result in table.items():
            assert len(base) == 1 and len(result) == 1
            assert base == " " or base in direct


def test_index_matches_layouts():
    listed = set()
    for language, layouts in INDEX.items():
        assert layouts and len(layouts) == len(set(layouts))
        for layout_id in layouts:
            assert language in LAYOUTS[layout_id]["languages"], (language, layout_id)
        listed.update(layouts)
    assert listed == set(LAYOUTS)


@pytest.mark.parametrize("language", sorted(ALPHABETS))
def test_alphabet_typeable_on_first_layout(language):
    chars = typeable(LAYOUTS[INDEX[language][0]])
    wanted = set(ALPHABETS[language])
    if language not in ("ko", "he"):
        wanted |= {c.upper() for c in wanted if c not in NO_CAPITAL}
    assert not wanted - chars, sorted(wanted - chars)


# Well-known facts, written down independently of the source files.
@pytest.mark.parametrize(
    "layout_id, keys, expected",
    [
        ("ru", "ghbdtn", "привет"),
        ("ua", "ghbdsn", "привіт"),
        ("il", "akuo", "שלום"),
        ("th", "l;ylfu", "สวัสดี"),
        ("ara", "lvpfh", "مرحبا"),
        ("gr", "q", ";"),
        ("gr", "kalhmera", "καλημερα"),
        ("kr", "dkssud", "ㅇㅏㄴㄴㅕㅇ"),
        ("fr", "qwaz;m", "azqw" + "m" + ","),
        ("de", "yz", "zy"),
        ("us-dvorak", "sdfjkl", "oeuhtn"),
        ("us-colemak", "sdfjkl", "rstnei"),
        ("tr-q", "i'", "ıi"),
        ("es", ";", "ñ"),
        ("se", ";'[", "öäå"),
        ("dk", ";'[", "æøå"),
        ("no", ";'[", "øæå"),
        ("pl", "asd", "asd"),
    ],
)
def test_known_keys(layout_id, keys, expected):
    assert press(layout_id, keys) == expected


def test_known_shift_and_altgr():
    assert press("kr", "qwertop", 1) == "ㅃㅉㄸㄲㅆㅒㅖ"
    assert press("pl", "acelnosxz", 2) == "ąćęłńóśźż"
    assert press("de", "qe", 2) == "@€"
    assert press("gb", "3", 1) == "£"
    assert LAYOUTS["jp"]["keys"]["Digit2"][1] == '"'
    assert LAYOUTS["br"]["keys"]["IntlRo"][0] == "/"


def test_known_dead_keys():
    assert LAYOUTS["us-intl"]["dead"]["\u0301"]["e"] == "é"
    assert LAYOUTS["us-intl"]["dead"]["\u0301"]["c"] == "ç"
    assert LAYOUTS["us-intl"]["dead"]["\u0301"][" "] == "'"
    assert LAYOUTS["es"]["dead"]["\u0301"]["a"] == "á"
    assert LAYOUTS["fr"]["dead"]["\u0302"]["e"] == "ê"
    assert LAYOUTS["gr"]["dead"]["\u0301"]["α"] == "ά"


def test_compose_flags():
    assert LAYOUTS["kr"]["compose"] == "hangul"
    assert LAYOUTS["vn"]["compose"] == "telex"
