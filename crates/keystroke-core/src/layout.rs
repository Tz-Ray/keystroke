//! Physical keys and keyboard layouts: turning text into key presses.

use std::collections::BTreeMap;

use rustc_hash::FxHashMap;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::compose;

/// One key press: the physical key in the low 6 bits, the level (plain,
/// Shift, AltGr, Shift+AltGr) in the high 2 bits.
pub type Stroke = u8;

/// Stands for a character that the layout cannot type at all.
pub const FOREIGN: Stroke = 0x3F;
pub const MAX_KEYS: usize = 64;

#[inline]
pub fn key_of(s: Stroke) -> usize {
    (s & 0x3F) as usize
}

#[inline]
pub fn level_of(s: Stroke) -> u8 {
    s >> 6
}

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error(msg.into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    Left,
    Right,
    Both,
}

/// Where the keys are, in key widths.
#[derive(Clone, Debug)]
pub struct Geometry {
    pub names: Vec<String>,
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub hand: Vec<Hand>,
    pub finger: Vec<u8>,
    index: FxHashMap<String, u8>,
    pub space: Option<u8>,
}

#[derive(Deserialize)]
struct RawKey {
    x: f32,
    y: f32,
    hand: String,
    finger: u8,
}

#[derive(Deserialize)]
struct RawGeometry {
    keys: BTreeMap<String, RawKey>,
}

impl Geometry {
    pub fn from_json(text: &str) -> Result<Self> {
        let raw: RawGeometry =
            serde_json::from_str(text).map_err(|e| Error(format!("geometry: {e}")))?;
        if raw.keys.len() >= MAX_KEYS {
            return err("geometry: too many keys");
        }
        let mut g = Geometry {
            names: vec![],
            x: vec![],
            y: vec![],
            hand: vec![],
            finger: vec![],
            index: FxHashMap::default(),
            space: None,
        };
        for (i, (name, k)) in raw.keys.into_iter().enumerate() {
            if name == "Space" {
                g.space = Some(i as u8);
            }
            g.index.insert(name.clone(), i as u8);
            g.names.push(name);
            g.x.push(k.x);
            g.y.push(k.y);
            g.finger.push(k.finger);
            g.hand.push(match k.hand.as_str() {
                "L" => Hand::Left,
                "R" => Hand::Right,
                _ => Hand::Both,
            });
        }
        Ok(g)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn key(&self, code: &str) -> Option<u8> {
        self.index.get(code).copied()
    }

    /// The key whose centre is nearest to (x, y), if within `max` widths.
    pub fn nearest(&self, x: f32, y: f32, max: f32) -> Option<u8> {
        let mut best = None;
        let mut best_d = max * max;
        for i in 0..self.len() {
            if Some(i as u8) == self.space {
                continue;
            }
            let (dx, dy) = (self.x[i] - x, self.y[i] - y);
            let d = dx * dx + dy * dy;
            if d <= best_d {
                best_d = d;
                best = Some(i as u8);
            }
        }
        best
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compose {
    None,
    Hangul,
    Telex,
}

/// What each key types on one layout, and which presses type a character.
#[derive(Clone, Debug)]
pub struct Layout {
    pub id: String,
    pub name: String,
    pub compose: Compose,
    by_char: FxHashMap<char, Vec<Stroke>>,
    by_stroke: Vec<Option<char>>,
    dead: FxHashMap<(char, char), char>,
}

#[derive(Deserialize)]
struct RawLayout {
    id: String,
    name: String,
    keys: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    dead: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    compose: Option<String>,
}

fn single(s: &str) -> Option<char> {
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

impl Layout {
    pub fn from_json(text: &str, geometry: &Geometry) -> Result<Self> {
        let raw: RawLayout =
            serde_json::from_str(text).map_err(|e| Error(format!("layout: {e}")))?;
        let mut by_char: FxHashMap<char, Vec<Stroke>> = FxHashMap::default();
        let mut by_stroke = vec![None; 256];
        let mut marks: FxHashMap<char, Stroke> = FxHashMap::default();
        // Lower levels first, so a character on two keys keeps its easiest press.
        for level in 0..4u8 {
            for (code, chars) in &raw.keys {
                let Some(key) = geometry.key(code) else {
                    continue;
                };
                let Some(c) = chars.get(level as usize).and_then(|s| single(s)) else {
                    continue;
                };
                let stroke = key | (level << 6);
                by_stroke[stroke as usize] = Some(c);
                if raw.dead.contains_key(c.encode_utf8(&mut [0; 4]) as &str) {
                    marks.entry(c).or_insert(stroke);
                } else {
                    by_char.entry(c).or_insert_with(|| vec![stroke]);
                }
            }
        }
        if let Some(space) = geometry.space {
            by_char.insert(' ', vec![space]);
            by_stroke[space as usize] = Some(' ');
        }
        let mut dead = FxHashMap::default();
        for (mark, results) in &raw.dead {
            let Some(mark) = single(mark) else { continue };
            for (next, result) in results {
                if let (Some(n), Some(r)) = (single(next), single(result)) {
                    dead.insert((mark, n), r);
                }
            }
        }
        let mut pairs: Vec<_> = dead.iter().map(|(&(m, n), &r)| (r, m, n)).collect();
        pairs.sort_unstable();
        for (r, m, n) in pairs {
            if by_char.contains_key(&r) {
                continue;
            }
            if let (Some(&ms), Some(ns)) = (marks.get(&m), by_char.get(&n)) {
                if ns.len() == 1 {
                    let strokes = vec![ms, ns[0]];
                    by_char.insert(r, strokes);
                }
            }
        }
        Ok(Layout {
            id: raw.id,
            name: raw.name,
            compose: match raw.compose.as_deref() {
                Some("hangul") => Compose::Hangul,
                Some("telex") => Compose::Telex,
                _ => Compose::None,
            },
            by_char,
            by_stroke,
            dead,
        })
    }

    /// The character one press types on its own.
    pub fn char_of(&self, stroke: Stroke) -> Option<char> {
        self.by_stroke[stroke as usize]
    }

    /// Whether the layout types this character without folding it.
    pub fn types(&self, c: char) -> bool {
        self.by_char.contains_key(&c)
            || (self.compose == Compose::Hangul && compose::is_syllable(c))
            || (self.compose == Compose::Telex && compose::telex(c).is_some())
    }

    /// The presses that type `word`. Characters missing from the layout fall
    /// back to their base letter (`é` to `e` on a US keyboard), then to
    /// [`FOREIGN`].
    pub fn strokes(&self, word: &str) -> Vec<Stroke> {
        let mut out = Vec::with_capacity(word.len());
        match self.compose {
            Compose::Hangul => compose::hangul_jamo(word, |j| self.push(j, &mut out)),
            Compose::Telex => {
                let mut tone = None;
                for c in word.chars() {
                    match compose::telex(c) {
                        Some((letters, t)) => {
                            for l in letters.chars() {
                                self.push(l, &mut out);
                            }
                            tone = tone.or(t);
                        }
                        None => self.push(c, &mut out),
                    }
                }
                if let Some(t) = tone {
                    self.push(t, &mut out);
                }
            }
            Compose::None => {
                for c in word.chars() {
                    self.push(c, &mut out);
                }
            }
        }
        out
    }

    fn push(&self, c: char, out: &mut Vec<Stroke>) {
        if let Some(s) = self.by_char.get(&c) {
            out.extend_from_slice(s);
            return;
        }
        if let Some(f) = fold(c) {
            for b in f.chars() {
                match self.by_char.get(&b) {
                    Some(s) => out.extend_from_slice(s),
                    None => out.push(FOREIGN),
                }
            }
            return;
        }
        let mut any = false;
        for b in std::iter::once(c).nfd().filter(|&b| !is_mark(b)) {
            any = true;
            match self.by_char.get(&b) {
                Some(s) if b != c => out.extend_from_slice(s),
                _ => out.push(FOREIGN),
            }
        }
        if !any && !is_mark(c) {
            out.push(FOREIGN);
        }
    }

    /// The text these presses produce with this layout switched on.
    pub fn render(&self, strokes: &[Stroke]) -> String {
        let mut out = String::new();
        let mut pending: Option<char> = None;
        for &s in strokes {
            let Some(c) = self.char_of(s) else { continue };
            if let Some(m) = pending.take() {
                match self.dead.get(&(m, c)) {
                    Some(&r) => out.push(r),
                    None => {
                        out.push(m);
                        out.push(c);
                    }
                }
            } else if self.dead.keys().any(|&(m, _)| m == c) {
                pending = Some(c);
            } else {
                out.push(c);
            }
        }
        if let Some(m) = pending {
            out.push(m);
        }
        if self.compose == Compose::Hangul {
            out = compose::compose_hangul(&out);
        }
        out
    }
}

pub fn is_mark(c: char) -> bool {
    unicode_normalization::char::is_combining_mark(c)
}

/// Letters that NFD does not take apart.
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'ß' => "ss",
        'ø' => "o",
        'æ' => "ae",
        'œ' => "oe",
        'ł' => "l",
        'đ' | 'ð' => "d",
        'ı' => "i",
        'þ' => "th",
        'ħ' => "h",
        '\u{2019}' | '\u{2018}' | '\u{02BC}' => "'",
        _ => return None,
    })
}

/// `word` without its diacritics: what is left when nobody bothers to type them.
pub fn strip_marks(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.nfd() {
        if is_mark(c) {
            continue;
        }
        match fold(c) {
            Some(f) => out.push_str(f),
            None => out.push(c),
        }
    }
    out.nfc().collect()
}
