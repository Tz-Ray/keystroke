"""Per-language settings for the language-model build."""

FINEWEB = ("HuggingFaceFW/fineweb", "9bb295ddab0e05d785b879661af7260fed5140fc")
FINEWEB2 = ("HuggingFaceFW/fineweb-2", "af9c13333eb981300149d5ca60a8e9d659b276b9")
DICT_REV = "79195b017e6d70151337856c59e7d13d311d6630"

# fw2: FineWeb-2 subset, tat: Tatoeba code, gb: web text to sample (GB of UTF-8),
# tokens: training tokens to keep (millions), dicts: Hunspell files in
# LibreOffice/dictionaries, script: letters a word may use, vocab: size cap,
# ngrams: total n-grams in the pruned model, wide: candidate words checked
# against Hunspell, as a multiple of vocab (default 2).
LANGS = {
    "en": dict(fw2=None, tat="eng", gb=6.0, tokens=450, script="latin", vocab=250_000, ngrams=3_700_000, wide=3,
               dicts=["en/en_US", "en/en_GB"]),
    "de": dict(fw2="deu_Latn", tat="deu", gb=1.6, tokens=150, script="latin", vocab=350_000, ngrams=2_800_000, wide=3,
               dicts=["de/de_DE_frami", "de/de_CH_frami"]),
    "fr": dict(fw2="fra_Latn", tat="fra", gb=1.5, tokens=150, script="latin", vocab=250_000, ngrams=2_800_000,
               dicts=["fr_FR/dictionaries/fr"]),
    "es": dict(fw2="spa_Latn", tat="spa", gb=1.5, tokens=150, script="latin", vocab=250_000, ngrams=2_800_000,
               dicts=["es/es_ES", "es/es_MX", "es/es_AR"]),
    "pt": dict(fw2="por_Latn", tat="por", gb=1.5, tokens=150, script="latin", vocab=250_000, ngrams=2_800_000,
               dicts=["pt_BR/pt_BR", "pt_PT/pt_PT"]),
    "it": dict(fw2="ita_Latn", tat="ita", gb=1.5, tokens=150, script="latin", vocab=250_000, ngrams=2_800_000,
               dicts=["it_IT/it_IT"]),
    "ru": dict(fw2="rus_Cyrl", tat="rus", gb=3.0, tokens=150, script="cyrillic", vocab=400_000, ngrams=2_800_000,
               dicts=["ru_RU/ru_RU"]),
    "nl": dict(fw2="nld_Latn", tat="nld", gb=1.5, tokens=150, script="latin", vocab=250_000, ngrams=2_800_000,
               dicts=["nl_NL/nl_NL"]),
    "pl": dict(fw2="pol_Latn", tat="pol", gb=1.7, tokens=150, script="latin", vocab=400_000, ngrams=2_800_000,
               dicts=["pl_PL/pl_PL"]),
    "tr": dict(fw2="tur_Latn", tat="tur", gb=1.8, tokens=150, script="latin", vocab=400_000, ngrams=2_800_000,
               dicts=["tr_TR/tr_TR"]),
    "el": dict(fw2="ell_Grek", tat="ell", gb=2.8, tokens=150, script="greek", vocab=350_000, ngrams=2_800_000,
               dicts=["el_GR/el_GR"]),
    "uk": dict(fw2="ukr_Cyrl", tat="ukr", gb=3.0, tokens=150, script="cyrillic", vocab=400_000, ngrams=2_800_000,
               dicts=["uk_UA/uk_UA"]),
    "sv": dict(fw2="swe_Latn", tat="swe", gb=1.5, tokens=150, script="latin", vocab=300_000, ngrams=2_800_000,
               dicts=["sv_SE/dictionaries/sv_SE"]),
    "ko": dict(fw2="kor_Hang", tat="kor", gb=2.4, tokens=150, script="hangul", vocab=400_000, ngrams=2_800_000,
               dicts=["ko_KR/ko_KR"]),
    "vi": dict(fw2="vie_Latn", tat="vie", gb=1.6, tokens=150, script="latin", vocab=60_000, ngrams=2_800_000,
               dicts=["vi/vi_VN"]),
}
