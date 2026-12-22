//! The engine for the browser. Structured values cross the border as JSON,
//! and positions in text are counted the way JavaScript counts them.

use keystroke_core::explain::{by_word, Step};
use keystroke_core::layout::{key_of, level_of, FOREIGN};
use keystroke_core::{Change, Context, Corrector, Geometry, Layout, Options, Reading, Suggestion};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

type Js<T> = Result<T, JsError>;

fn bad(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn json(value: &impl Serialize) -> Js<String> {
    serde_json::to_string(value).map_err(bad)
}

#[wasm_bindgen]
pub struct Keystroke {
    corrector: Corrector,
    geometry: Geometry,
}

#[derive(Serialize)]
struct Corrected {
    text: String,
    changes: Vec<Change>,
    lang: String,
    layout: String,
    typing: String,
    reading: Reading,
}

/// A word somebody asks about, and how its line was read.
#[derive(Deserialize)]
struct Question {
    typed: String,
    meant: String,
    left: String,
    right: String,
    lang: String,
    /// The layout the typist had in mind.
    layout: String,
    reading: RawReading,
    /// How `correct` said the line was typed.
    #[serde(default)]
    typing: Option<String>,
    count: usize,
}

#[derive(Deserialize)]
struct RawReading {
    kind: String,
    #[serde(default)]
    hand: String,
    #[serde(default)]
    columns: i8,
    #[serde(default)]
    active: String,
}

impl RawReading {
    fn read(&self) -> Reading {
        match self.kind.as_str() {
            "shifted_hands" => Reading::ShiftedHands {
                hand: match self.hand.as_str() {
                    "left" => "left",
                    "right" => "right",
                    _ => "both",
                },
                columns: self.columns,
            },
            "wrong_layout" => Reading::WrongLayout {
                active: self.active.clone(),
            },
            _ => Reading::Direct,
        }
    }
}

#[derive(Serialize)]
struct Answer {
    steps: Vec<Step>,
    alternatives: Vec<Suggestion>,
}

#[derive(Serialize)]
struct Slipped {
    text: String,
    presses: usize,
    missed: usize,
}

#[wasm_bindgen]
impl Keystroke {
    /// `geometry` is the text of `data/geometry.json`.
    #[wasm_bindgen(constructor)]
    pub fn new(geometry: &str) -> Js<Keystroke> {
        Ok(Keystroke {
            corrector: Corrector::new(geometry, Options::default()).map_err(bad)?,
            geometry: Geometry::from_json(geometry).map_err(bad)?,
        })
    }

    /// Adds a layout from its JSON and returns its id.
    #[wasm_bindgen(js_name = addLayout)]
    pub fn add_layout(&mut self, text: &str) -> Js<String> {
        self.corrector.add_layout(text).map_err(bad)
    }

    /// Adds the model of a language and returns the language.
    #[wasm_bindgen(js_name = addModel)]
    pub fn add_model(&mut self, bytes: &[u8]) -> Js<String> {
        self.corrector.add_model(bytes).map_err(bad)
    }

    /// Makes words known that the typist uses: names, jargon, slang.
    #[wasm_bindgen(js_name = addWords)]
    pub fn add_words(&mut self, lang: &str, words: Vec<String>) -> Js<()> {
        self.corrector.add_words(lang, &words).map_err(bad)
    }

    /// Builds what corrections in this language on this layout need, which
    /// would otherwise make the first one slow.
    pub fn prepare(&self, lang: &str, layout: &str) -> Js<()> {
        self.corrector.engine(lang, layout).map_err(bad)?;
        Ok(())
    }

    /// `also` is JSON: `[["ru", "ru"]]`.
    pub fn correct(&self, text: &str, lang: &str, layout: &str, also: &str) -> Js<String> {
        let also: Vec<(String, String)> = serde_json::from_str(also).map_err(bad)?;
        let o = self
            .corrector
            .correct(text, lang, layout, &also)
            .map_err(bad)?;
        let changes = match o.reading {
            Reading::Direct => o.changes,
            // These readings change the line as a whole.
            _ => o.changes.iter().flat_map(by_word).collect(),
        };
        json(&Corrected {
            changes: in_utf16(text, changes),
            text: o.text,
            lang: o.lang,
            layout: o.layout,
            typing: o.typing,
            reading: o.reading,
        })
    }

    /// Which press was meant for which key, and what else the word may have been.
    pub fn ask(&self, question: &str) -> Js<String> {
        let q: Question = serde_json::from_str(question).map_err(bad)?;
        let reading = q.reading.read();
        let typed_on = match &reading {
            Reading::WrongLayout { active } => active,
            _ => &q.layout,
        };
        let steps = self
            .corrector
            .explain(&q.typed, &q.meant, typed_on, &q.lang, &q.layout)
            .map_err(bad)?;
        let word = self.corrector.undo(&q.typed, &reading, &q.layout);
        let word = word.as_deref().unwrap_or(&q.typed);
        let alternatives = self
            .corrector
            .suggest(
                word,
                &q.lang,
                &q.layout,
                &Context {
                    left: &q.left,
                    right: &q.right,
                    typing: q.typing.as_deref(),
                },
                q.count,
            )
            .map_err(bad)?;
        json(&Answer {
            steps,
            alternatives,
        })
    }

    /// `text` as typed by fingers that scatter `spread` key widths around the
    /// keys. The same `seed` misses in the same directions, so that more spread
    /// moves the same presses further out.
    pub fn slip(&self, text: &str, lang: &str, layout: &str, spread: f32, seed: u32) -> Js<String> {
        let engine = self.corrector.engine(lang, layout).map_err(bad)?;
        let mut hands = Hands {
            geometry: &self.geometry,
            layout: &engine.layout,
            spread,
            random: Random(seed as u64),
            presses: 0,
            missed: 0,
        };
        let mut out = String::with_capacity(text.len());
        for piece in text.split_inclusive(char::is_whitespace) {
            let word = piece.trim_end();
            out.push_str(&hands.press(word));
            out.push_str(&piece[word.len()..]);
        }
        json(&Slipped {
            text: out,
            presses: hands.presses,
            missed: hands.missed,
        })
    }
}

fn in_utf16(text: &str, mut changes: Vec<Change>) -> Vec<Change> {
    let (mut byte, mut units) = (0, 0);
    for c in &mut changes {
        for at in [&mut c.start, &mut c.end] {
            units += text[byte..*at].encode_utf16().count();
            byte = *at;
            *at = units;
        }
    }
    changes
}

struct Hands<'a> {
    geometry: &'a Geometry,
    layout: &'a Layout,
    spread: f32,
    random: Random,
    presses: usize,
    missed: usize,
}

impl Hands<'_> {
    fn press(&mut self, word: &str) -> String {
        let g = self.geometry;
        let mut strokes = self.layout.strokes(word);
        if strokes.contains(&FOREIGN) {
            return word.to_owned();
        }
        for s in &mut strokes {
            let (dx, dy) = self.random.normal_pair();
            let key = key_of(*s);
            let (x, y) = (g.x[key] + dx * self.spread, g.y[key] + dy * self.spread);
            self.presses += 1;
            let hit = g.nearest(x, y, 1.0).map(|k| k | (level_of(*s) << 6));
            if let Some(hit) = hit.filter(|&h| h != *s && self.layout.char_of(h).is_some()) {
                self.missed += 1;
                *s = hit;
            }
        }
        self.layout.render(&strokes)
    }
}

/// SplitMix64.
struct Random(u64);

impl Random {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u32 << 24) as f32
    }

    fn normal_pair(&mut self) -> (f32, f32) {
        let r = (-2.0 * (1.0 - self.unit()).ln()).sqrt();
        let a = self.unit() * std::f32::consts::TAU;
        (r * a.cos(), r * a.sin())
    }
}
