use std::sync::Arc;

use keystroke_core::layout::FOREIGN;
use keystroke_core::{Context, Corrector, Engine, Geometry, Layout, Model, Options, Reading};

fn data(path: &str) -> String {
    std::fs::read_to_string(format!("{}/../../data/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn layout(id: &str) -> (Geometry, Layout) {
    let g = Geometry::from_json(&data("geometry.json")).unwrap();
    let l = Layout::from_json(&data(&format!("layouts/{id}.json")), &g).unwrap();
    (g, l)
}

fn engine(lang: &str, id: &str, words: &[(&str, f32)]) -> Engine {
    let (g, l) = layout(id);
    Engine::new(
        Arc::new(Model::from_counts(lang, words)),
        &g,
        l,
        Options::default(),
    )
}

const ENGLISH: [(&str, f32); 20] = [
    ("the", 5000.0),
    ("a", 2000.0),
    ("i", 2000.0),
    ("is", 1500.0),
    ("this", 900.0),
    ("main", 90.0),
    ("character", 60.0),
    ("characters", 40.0),
    ("charter", 20.0),
    ("chapter", 50.0),
    ("cat", 60.0),
    ("hello", 80.0),
    ("world", 90.0),
    ("don't", 300.0),
    ("people", 200.0),
    ("because", 250.0),
    ("were", 400.0),
    ("where", 300.0),
    ("there", 500.0),
    ("three", 100.0),
];

#[test]
fn the_example_that_started_it() {
    let e = engine("en", "us", &ENGLISH);
    assert_eq!(
        e.suggest("vhatixyrt", &Context::default(), 3)[0].text,
        "character"
    );
    assert_eq!(e.correct("the main vhatixyrt").text, "the main character");
}

#[test]
fn everyday_slips() {
    let e = engine("en", "us", &ENGLISH);
    for (typed, meant) in [
        ("teh cat", "the cat"),
        ("thecat", "the cat"),
        ("th ecat", "the cat"),
        ("hel lo world", "hello world"),
        ("peop;e", "people"),
        ("becuase", "because"),
        ("Hrllo Worls", "Hello World"),
        ("HRLLO", "HELLO"),
        ("dont", "don't"),
    ] {
        assert_eq!(e.correct(typed).text, meant, "{typed}");
    }
}

#[test]
fn leaves_good_text_alone() {
    let e = engine("en", "us", &ENGLISH);
    for text in [
        "the cat is there.",
        "",
        "   ",
        "42 < 43!",
        "the https://example.org/teh cat",
        "a@b.cd",
    ] {
        let c = e.correct(text);
        assert_eq!(c.text, text);
        assert!(c.changes.is_empty());
    }
}

#[test]
fn changes_point_into_the_text() {
    let e = engine("en", "us", &ENGLISH);
    let text = "«teh» cat, hrllo";
    for c in e.correct(text).changes {
        assert_eq!(&text[c.start..c.end], c.from);
    }
}

#[test]
fn the_layout_decides() {
    // `qnd` is a slip for `and` on AZERTY, where q sits below a.
    let words = [("and", 100.0), ("end", 100.0), ("the", 100.0)];
    assert_eq!(
        engine("en", "fr", &words).suggest("qnd", &Context::default(), 1)[0].text,
        "and"
    );
    // On QWERTZ `y` and `z` trade places.
    let words = [("zeit", 100.0), ("weit", 100.0)];
    assert_eq!(
        engine("de", "de", &words).suggest("teit", &Context::default(), 1)[0].text,
        "zeit"
    );
}

#[test]
fn keys_and_text() {
    let (_, us) = layout("us");
    let (_, ru) = layout("ru");
    let (_, kr) = layout("kr");
    let (_, de) = layout("de");
    let (_, vn) = layout("vn");
    assert_eq!(ru.render(&us.strokes("ghbdtn")), "привет");
    assert_eq!(us.render(&ru.strokes("привет")), "ghbdtn");
    assert_eq!(kr.render(&us.strokes("dkssudgktpdy")), "안녕하세요");
    assert_eq!(us.render(&kr.strokes("안녕하세요")), "dkssudgktpdy");
    assert_eq!(us.render(&vn.strokes("việt")), "vieetj");
    assert_eq!(us.strokes("café"), us.strokes("cafe"));
    assert_eq!(de.render(&de.strokes("é")), "é");
    assert!(us.strokes("привет").iter().all(|&s| s == FOREIGN));
}

#[test]
fn accents_come_back() {
    let words = [
        ("mañana", 50.0),
        ("está", 90.0),
        ("esta", 100.0),
        ("casa", 90.0),
    ];
    let e = engine("es", "es", &words);
    assert_eq!(e.correct("manana").text, "mañana");
}

#[test]
fn model_file_round_trip() {
    let m = Model::from_counts("en", &ENGLISH);
    let bytes = m.to_bytes();
    let back = Model::from_bytes(&bytes).unwrap();
    assert_eq!(back.words, m.words);
    assert_eq!(back.lm.uni, m.lm.uni);
    assert_eq!(back.chars.grams, m.chars.grams);
    // A damaged file is an error, never a crash.
    for cut in 0..bytes.len() {
        assert!(Model::from_bytes(&bytes[..cut]).is_err());
    }
    for i in 0..bytes.len() {
        let mut b = bytes.clone();
        b[i] ^= 0xFF;
        let _ = Model::from_bytes(&b);
    }
}

fn corrector() -> Corrector {
    let mut c = Corrector::new(&data("geometry.json"), Options::default()).unwrap();
    for id in ["us", "ru"] {
        c.add_layout(&data(&format!("layouts/{id}.json"))).unwrap();
    }
    c.add(Model::from_counts("en", &ENGLISH)).unwrap();
    let russian = [
        ("привет", 100.0),
        ("мир", 100.0),
        ("как", 200.0),
        ("дела", 90.0),
    ];
    c.add(Model::from_counts("ru", &russian)).unwrap();
    c
}

#[test]
fn wrong_layout() {
    let c = corrector();
    let ru = [("ru".to_string(), "ru".to_string())];
    let o = c.correct("ghbdtn vbh", "en", "us", &ru).unwrap();
    assert_eq!((o.text.as_str(), o.lang.as_str()), ("привет мир", "ru"));
    // Still readable with a slip on top.
    assert_eq!(
        c.correct("ghbdtn rfr ltkf", "en", "us", &ru).unwrap().text,
        "привет как дела"
    );
    assert_eq!(
        c.correct("ghbltn vbh", "en", "us", &ru).unwrap().text,
        "привет мир"
    );
    assert_eq!(
        c.correct("hello world", "en", "us", &ru).unwrap().text,
        "hello world"
    );
    let en = [("en".to_string(), "us".to_string())];
    assert_eq!(
        c.correct("руддщ цщкдв", "ru", "ru", &en).unwrap().text,
        "hello world"
    );
    // The same for somebody who mostly writes English.
    let o = c.correct("руддщ цщкдв", "en", "us", &ru).unwrap();
    assert_eq!((o.text.as_str(), o.lang.as_str()), ("hello world", "en"));
    assert_eq!(
        c.correct("привет мир", "en", "us", &ru).unwrap().text,
        "привет мир"
    );
}

#[test]
fn shifted_hands() {
    let c = corrector();
    // Both hands one key to the right of home.
    let o = c.correct("yjod od s vjstsvyrt", "en", "us", &[]).unwrap();
    assert_eq!(o.text, "this is a character");
    assert_eq!(
        o.reading,
        Reading::ShiftedHands {
            hand: "both",
            columns: 1
        }
    );
}

#[test]
fn spaces_that_are_no_plain_space_stay() {
    let e = engine("en", "us", &ENGLISH);
    for (typed, meant) in [
        ("10\u{a0}people", "10\u{a0}people"),
        ("the\u{3000}cat", "the\u{3000}cat"),
        ("«\u{a0}teh cat\u{a0}»", "«\u{a0}the cat\u{a0}»"),
        ("10\u{202f}000 people", "10\u{202f}000 people"),
        ("\u{feff}teh cat", "\u{feff}the cat"),
    ] {
        assert_eq!(e.correct(typed).text, meant, "{typed:?}");
    }
    for space in ['\t', '\r', '\n', '\u{a0}', '\u{2028}'] {
        for (a, b) in [("hel", "lo world"), ("th", "ecat"), ("teh", "cta")] {
            let text = e.correct(&format!("{a}{space}{b}")).text;
            assert_eq!(text.matches(space).count(), 1, "{a}{space:?}{b}: {text:?}");
        }
    }
}

#[test]
fn numbers_with_letters_are_no_slips() {
    let e = engine("en", "us", &ENGLISH);
    for text in [
        "the 2nd character is the 3rd",
        "the 21st character",
        "the cat is there 5pm",
        "10kg",
        "the 1980s",
        "a&i",
        "the&nbsp;cat",
        "the main&#x27;cat",
    ] {
        assert_eq!(e.correct(text).text, text);
    }
    assert_eq!(e.correct("5he cat").text, "the cat");
    assert_eq!(
        engine("tr", "tr-q", &[("yedinci", 90.0), ("ve", 900.0)])
            .correct("5'inci")
            .text,
        "5'inci"
    );
}

#[test]
fn links_survive_a_wrong_layout() {
    let ru = [("ru".to_string(), "ru".to_string())];
    let fix = |text: &str| corrector().correct(text, "en", "us", &ru).unwrap().text;
    assert_eq!(
        fix("ghbdtn rfr ltkf https://example.com/page?id=3"),
        "привет как дела https://example.com/page?id=3"
    );
    assert_eq!(
        fix("ghbdtn rfr ltkf me@example.com"),
        "привет как дела me@example.com"
    );
}

#[test]
fn text_in_another_language_changes_word_by_word() {
    let ru = [("ru".to_string(), "ru".to_string())];
    let text = "привет мри как дела";
    let o = corrector().correct(text, "en", "us", &ru).unwrap();
    assert_eq!(o.text, "привет мир как дела");
    let [c] = &o.changes[..] else {
        panic!("{:?}", o.changes)
    };
    assert_eq!((c.from.as_str(), c.to.as_str()), ("мри", "мир"));
    assert_eq!(&text[c.start..c.end], "мри");
}

#[test]
fn unusable_models_and_options_are_errors() {
    let mut m = Model::from_counts("en", &ENGLISH);
    m.words[0] = "unk".into();
    assert!(Model::from_bytes(&m.to_bytes()).is_err());
    let mut o = Options::default();
    o.params.regimes.clear();
    assert!(Corrector::new(&data("geometry.json"), o).is_err());
}

#[test]
fn text_without_spaces_does_not_take_forever() {
    let e = engine("en", "us", &ENGLISH);
    let text = "12,".repeat(40_000);
    let began = std::time::Instant::now();
    assert_eq!(e.correct(&text).text, text);
    // Rescanning the text for every number took minutes.
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
}

#[test]
fn unknown_language_is_an_error() {
    assert!(corrector().correct("x", "xx", "us", &[]).is_err());
    assert!(corrector().correct("x", "en", "nope", &[]).is_err());
}

#[test]
fn long_and_repetitive_text_is_read_as_it_stands() {
    let c = corrector();
    let ru = [("ru".to_string(), "ru".to_string())];
    let typed = "teh cat is there becuase the people were there. ";
    let meant = "the cat is there because the people were there. ";
    for times in [1, 4, 12, 40] {
        let o = c.correct(&typed.repeat(times), "en", "us", &ru).unwrap();
        assert_eq!(o.reading, Reading::Direct, "{times} times");
        assert_eq!(o.text, meant.repeat(times), "{times} times");
    }
}

#[test]
fn a_name_that_comes_back_is_probably_right() {
    let e = engine("en", "us", &ENGLISH);
    assert_eq!(
        e.correct("the cat Hrllo is there").text,
        "the cat Hello is there"
    );
    let text = "the cat Hrllo is there. a cat Hrllo is a cat. this Hrllo is a character.";
    assert_eq!(e.correct(text).text, text);
}

#[test]
fn words_in_another_script_are_left_alone() {
    let e = engine("en", "us", &ENGLISH);
    assert_eq!(e.correct("привет, teh cat").text, "привет, the cat");
    assert_eq!(e.correct("the Иван there").text, "the Иван there");
}

#[test]
fn the_chosen_word_tops_its_own_suggestions() {
    let e = engine("en", "us", &ENGLISH);
    for text in [
        "the main vhatixyrt is there",
        "hrllo wprld",
        "teh peopke wete here",
        "this os a cst",
        "wherr is yhe chspter",
    ] {
        let c = e.correct(text);
        assert!(!c.changes.is_empty());
        for x in &c.changes {
            let (left, right) = (&text[..x.start], &text[x.end..]);
            // The neighbours as corrected, which is how the page shows them.
            let left = e.correct(left).text;
            let s = e.suggest(
                &x.from,
                &Context {
                    left: &left,
                    right,
                    typing: Some(&c.typing),
                },
                5,
            );
            assert_eq!(s[0].text, x.to, "{text}: {s:?}");
            let total: f32 = s.iter().map(|s| s.probability).sum();
            assert!(total <= 1.001);
        }
    }
}

#[test]
fn stray_symbols_inside_a_word_are_presses() {
    let e = engine("en", "us", &ENGLISH);
    assert_eq!(
        e.correct("the main fha4[a]cter is there").text,
        "the main character is there"
    );
    assert_eq!(
        e.correct("the main vharact3r is there").text,
        "the main character is there"
    );
    for text in [
        "the main[a] is/were there",
        "the mp3 is there",
        "(the) \"cat\" is a-cat...",
    ] {
        assert_eq!(e.correct(text).text, text);
    }
}

#[test]
fn german_puts_words_together() {
    let words = [
        ("das", 9000.0),
        ("ist", 9000.0),
        ("die", 9000.0),
        ("und", 9000.0),
        ("neue", 300.0),
        ("schreib", 3.0),
        ("methoden", 9.0),
        ("mode", 9.0),
        ("hauptstadt", 9.0),
        ("stark", 200.0),
    ];
    let e = engine("de", "de", &words);
    for (typed, meant) in [
        ("neue Schreibmethoden", "neue Schreibmethoden"),
        ("die Modehauptstsdt", "die Modehauptstadt"),
        ("dasist die Hauptstadt", "das ist die Hauptstadt"),
    ] {
        assert_eq!(e.correct(typed).text, meant, "{typed}");
    }
    let e = engine("en", "us", &words);
    assert_eq!(e.correct("mode hauptstadt").text, "mode hauptstadt");
    assert_eq!(e.correct("modehauptstadt").text, "mode hauptstadt");
}

#[test]
fn words_of_your_own() {
    let mut c = corrector();
    let fix = |c: &Corrector, t: &str| c.correct(t, "en", "us", &[]).unwrap().text;
    assert_ne!(fix(&c, "hello Zhamna"), "hello Zhanna");
    c.add_words("en", &["Zhanna", "cat"]).unwrap();
    assert_eq!(fix(&c, "hello Zhamna"), "hello Zhanna");
    assert_eq!(fix(&c, "the cst"), "the cat");
    assert!(c.add_words("en", &["two words"]).is_err());
    assert!(c.add_words("en", &[""]).is_err());
    assert!(c.add_words("xx", &["word"]).is_err());
}

#[test]
fn british_and_american_are_both_right() {
    let words = [
        ("the", 900.0),
        ("sing", 90.0),
        ("center", 50.0),
        ("realize", 50.0),
        ("real", 90.0),
    ];
    let e = engine("en", "us", &words);
    for text in ["the centre", "realise", "the center", "realize"] {
        assert_eq!(e.correct(text).text, text);
    }
    assert_eq!(e.correct("the cemter").text, "the center");
}
