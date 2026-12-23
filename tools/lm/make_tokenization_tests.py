"""Writes data/tokenization_tests.json: the tokenizer's word lists and test vectors."""

import json
from pathlib import Path

W = str.split
RULES = {
    "en": dict(leading_apostrophe=W("em til tis twas cause bout"),
               abbreviations=W("mr mrs ms dr prof st vs jr sr inc ltd dept est fig vol pp gen sen rep rev hon capt sgt lt col ave blvd approx govt")),
    "de": dict(leading_apostrophe=W("s n ne nen nem ner"),
               abbreviations=W("bzw ca nr str dr prof evtl ggf inkl exkl vgl max min mind sog bzgl st hr fr hl jh mio mrd abs art dipl ing")),
    "fr": dict(elisions=W("l d j m t s c n qu jusqu lorsqu puisqu quoiqu"), trailing_apostrophe=W("l d j m t s c n qu jusqu lorsqu puisqu quoiqu"),
               abbreviations=W("mme mlle dr mr st ste env av art vol prof")),
    "es": dict(abbreviations=W("sr sra srta dr dra ud uds vd vds prof lic ing núm pág av aprox art")),
    "pt": dict(abbreviations=W("sr sra dr dra prof profa av art pág núm aprox eng")),
    "it": dict(split_after_apostrophe=True, trailing_apostrophe=W("po mo be va fa da di sta to l un d c dell all dall nell sull"),
               abbreviations=W("sig sigg dott dr prof ing avv arch art pag geom")),
    "ru": dict(strip_stress=True, abbreviations=W("гг ул им руб тыс млн млрд стр рис проф св см мин чел")),
    "nl": dict(leading_apostrophe=W("s t n m k r ns"),
               abbreviations=W("dhr mevr mw dr drs ir ing prof nr blz ca bijv evt incl excl max min st jl")),
    "pl": dict(abbreviations=W("np ok godz ul tzw dr prof mgr inż nr św ks tys mln mld al os str")),
    "tr": dict(split_before_apostrophe=True, turkish_case=True, abbreviations=W("dr prof doç av sn yrd uzm bkz ort")),
    "el": dict(elisions=W("σ απ γι μ τ θ ν κατ μετ παρ υπ αφ εφ αλλ αντ επ δι καθ κι"),
               trailing_apostrophe=W("σ απ γι μ τ θ ν κατ μετ παρ υπ αφ εφ αλλ αντ επ δι καθ κι"), semicolon_ends_sentence=True,
               abbreviations=W("δρ αρ σελ περ κα κος")),
    "uk": dict(strip_stress=True, abbreviations=W("рр вул ім тис млн млрд грн св стор див проф обл")),
    "sv": dict(abbreviations=W("ca dr nr kl st tel resp inkl exkl max min ev prof")),
    "ko": dict(split_scripts=True),
    "vi": dict(abbreviations=W("ts ths pgs gs bs tp")),
}

TESTS = [
    ("en", "Don’t worry, it's FINE!  See you at 10:30.", ["don't worry it's fine", "see you at <num>"]),
    ("en", "well-known e-mail; and/or rock'n'roll", ["well known e mail and or rock'n'roll"]),
    ("en", "go to https://example.com/a?b=c or mail me@example.com now", ["go to <unk> or mail <unk> now"]),
    ("en", "see example.com. Then ask @someone about #coding", ["see <unk> then ask <unk> about coding"]),
    ("en", "Mr. Smith met J. Doe. They left.", ["mr smith met j doe", "they left"]),
    ("en", "it broke.Then it worked", ["it broke", "then it worked"]),
    ("en", "wait... what?! ok", ["wait what", "ok"]),
    ("en", "He said \"stop.\" (Really.) Done", ["he said stop", "really", "done"]),
    ("en", "e.g. 3.5 km, 1,000 people, 10 000 more, the 2nd mp3", ["<unk> <num> km <num> people <num> more the <num>"]),
    ("en", "the dogs' bowls, 'quoted words' and get 'em", ["the dogs bowls quoted words and get 'em"]),
    ("en", "lol :D that's so <3 good :)", ["lol that's so good"]),
    ("en", "what the f*** and foo_bar", ["what the f and <unk>"]),
    ("en", "line one\nline two", ["line one", "line two"]),
    ("en", "co\u00adoperate zero\u200bwidth cafe\u0301", ["cooperate zerowidth café"]),
    ("de", "Das kostet z.B. 3,50 € bzw. mehr. Geht's dir gut?", ["das kostet <unk> <num> bzw mehr", "geht's dir gut"]),
    ("de", "Am 3. Mai: Straße, STRASSE und Online-Shop", ["am <num> mai straße strasse und online shop"]),
    ("fr", "L’homme qu'il a vu aujourd'hui, c'est lui ! Jusqu'à l'école", ["l' homme qu' il a vu aujourd'hui c' est lui", "jusqu' à l' école"]),
    ("fr", "Est-ce que quelqu'un vient ? Peut-être.", ["est ce que quelqu'un vient", "peut être"]),
    ("es", "¿Qué tal? ¡Muy bien! El Sr. Pérez llegó", ["qué tal", "muy bien", "el sr pérez llegó"]),
    ("pt", "Dá-me um copo d'água, por favor.", ["dá me um copo d'água por favor"]),
    ("it", "L'amico dell'Anna ha un po' di tempo. C’è!", ["l' amico dell' anna ha un po' di tempo", "c' è"]),
    ("ru", "Кто-то сказа́л: «Привет!» Ещё 5 мин. и всё", ["кто то сказал привет", "ещё <num> мин и всё"]),
    ("nl", "'s Avonds zo'n foto's in 't dorp", ["'s avonds zo'n foto's in 't dorp"]),
    ("pl", "Np. w Łodzi, ok. 20 zł. Dobrze?", ["np w łodzi ok <num> zł", "dobrze"]),
    ("tr", "İstanbul'da IŞIK var, 2019'da Ankara’ya gittim.", ["istanbul 'da ışık var <num> 'da ankara 'ya gittim"]),
    ("el", "Απ' το σπίτι σ'αγαπώ; Ναι. ΦΩΣ ΚΑΛΟΣ", ["απ' το σπίτι σ' αγαπώ", "ναι", "φως καλος"]),
    ("uk", "П’ять об'єктів у м. Києві. Їжа", ["п'ять об'єктів у м києві", "їжа"]),
    ("sv", "Vi ses kl. 8, t.ex. på IKEA:s café.", ["vi ses kl <num> <unk> på ikea s café"]),
    ("ko", "3월 10일에 PC방에서 만나요! ㅋㅋㅋ", ["<num> +월 <num> +일에 pc +방에서 만나요", "ㅋㅋㅋ"]),
    ("ko", "사람들이 iPhone을 샀다.", ["사람들이 iphone +을 샀다"]),
    ("vi", "Tôi không biết. Anh ấy ở TP. Hồ Chí Minh", ["tôi không biết", "anh ấy ở tp hồ chí minh"]),
]


def main() -> None:
    dump = lambda o: json.dumps(o, ensure_ascii=False)  # noqa: E731
    rules = ",\n".join(f"  {dump(k)}: {dump(v)}" for k, v in RULES.items())
    tests = ",\n".join("  " + dump({"lang": a, "text": b, "sentences": [s.split() for s in c]}) for a, b, c in TESTS)
    out = Path(__file__).resolve().parents[2] / "data" / "tokenization_tests.json"
    out.write_text('{\n"version": 1,\n"rules": {\n' + rules + '\n},\n"tests": [\n' + tests + "\n]\n}\n", encoding="utf-8")


if __name__ == "__main__":
    main()
