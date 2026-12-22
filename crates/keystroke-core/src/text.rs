//! Cutting text into stretches of typing, and putting the case back.

use unicode_normalization::UnicodeNormalization;

use crate::layout::is_mark;
use crate::lm::WordId;
use crate::model::Model;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Word,
    Number,
    /// Addresses, handles and the like: never touched.
    Skip,
    /// Punctuation only.
    None,
}

/// What stands between two spaces, with the punctuation at its edges apart.
#[derive(Clone, Debug)]
pub struct Chunk {
    pub kind: Kind,
    pub core_start: usize,
    pub core_end: usize,
    /// The core in lowercase NFC with straight apostrophes.
    pub core: String,
    pub lead: String,
    pub trail: String,
    pub ends_sentence: bool,
}

pub fn is_letter(c: char) -> bool {
    c.is_alphabetic() || is_mark(c)
}

pub fn lower(s: &str, lang: &str) -> String {
    let turkic = matches!(lang, "tr" | "az");
    let mut out = String::with_capacity(s.len());
    for c in s.nfc() {
        match c {
            '\u{2019}' | '\u{2018}' | '\u{02BC}' => out.push('\''),
            'I' if turkic => out.push('ı'),
            'İ' if turkic => out.push('i'),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn kind_of(core: &str) -> Kind {
    if core.is_empty() {
        return Kind::None;
    }
    if core.contains("://") || core.contains('@') || core.contains('_') || core.starts_with("www.")
    {
        return Kind::Skip;
    }
    let letters = core.chars().filter(|&c| is_letter(c)).count();
    let digits = core.chars().filter(char::is_ascii_digit).count();
    if letters == 0 {
        return if digits > 0 { Kind::Number } else { Kind::None };
    }
    // A name of a file or a site: letters on both sides of a dot.
    let c: Vec<char> = core.chars().collect();
    let dotted = c
        .windows(3)
        .any(|w| w[1] == '.' && is_letter(w[0]) && is_letter(w[2]));
    if dotted || digits > letters {
        return Kind::Skip;
    }
    Kind::Word
}

pub fn chunks(input: &str, lang: &str) -> Vec<Chunk> {
    let mut out = vec![];
    let mut start = None;
    let ends = input
        .char_indices()
        .chain(std::iter::once((input.len(), ' ')));
    for (i, c) in ends {
        if !c.is_whitespace() {
            start = start.or(Some(i));
            continue;
        }
        if let Some(s) = start.take() {
            out.push(chunk(input, s, i, lang));
        }
        if c == '\n' {
            if let Some(last) = out.last_mut() {
                last.ends_sentence = true;
            }
        }
    }
    out
}

fn chunk(input: &str, start: usize, end: usize, lang: &str) -> Chunk {
    let raw = &input[start..end];
    let inner = |c: char| is_letter(c) || c.is_numeric();
    let first = raw.char_indices().find(|&(_, c)| inner(c)).map(|(i, _)| i);
    let last = raw
        .char_indices()
        .rev()
        .find(|&(_, c)| inner(c))
        .map(|(i, c)| i + c.len_utf8());
    let (a, b) = match (first, last) {
        (Some(a), Some(b)) => (a, b),
        _ => (raw.len(), raw.len()),
    };
    let (mut a, mut b) = (a, b);
    if raw.contains('@') || raw.contains("://") || raw.starts_with('#') {
        (a, b) = (0, raw.len());
    }
    let core = lower(&raw[a..b], lang);
    let kind = if raw.starts_with('#') && !core.is_empty() {
        Kind::Skip
    } else {
        kind_of(&core)
    };
    let trail = &raw[b..];
    Chunk {
        kind,
        core_start: start + a,
        core_end: start + b,
        core,
        lead: raw[..a].to_owned(),
        trail: trail.to_owned(),
        ends_sentence: trail.contains(['.', '!', '?', '…', ';', '。']) && !trail.starts_with(".,"),
    }
}

/// A single word, taken whole whatever it contains.
pub fn whole_word(word: &str, lang: &str) -> Chunk {
    Chunk {
        kind: Kind::Word,
        core_start: 0,
        core_end: word.len(),
        core: lower(word, lang),
        lead: String::new(),
        trail: String::new(),
        ends_sentence: false,
    }
}

/// The language model's words inside a chunk: runs of letters with inner
/// apostrophes.
pub fn words(core: &str) -> impl Iterator<Item = &str> {
    core.split(|c: char| !is_letter(c) && c != '\'')
        .map(|w| w.trim_matches('\''))
        .filter(|w| !w.is_empty())
}

/// Writes `word` the way the typist was writing: capitals, or a capital first.
pub fn match_case(typed: &str, word: &str, ids: &[WordId], model: &Model) -> String {
    let letters: Vec<char> = typed.chars().filter(|&c| is_letter(c)).collect();
    let upper = letters.iter().filter(|c| c.is_uppercase()).count();
    if letters.len() > 1 && upper == letters.len() {
        return word.to_uppercase();
    }
    let mut out = String::with_capacity(word.len());
    for (i, w) in word.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let usual = ids.get(i).map_or(w, |&id| model.usual(id));
        let first_up = letters.first().is_some_and(|c| c.is_uppercase());
        if i == 0 && first_up {
            // `iPhone` and `NASA` keep their own shape after a capital.
            let base = if usual.chars().skip(1).any(char::is_uppercase) {
                usual
            } else {
                w
            };
            let mut c = base.chars();
            if let Some(f) = c.next() {
                out.extend(f.to_uppercase());
            }
            out.push_str(c.as_str());
        } else if upper > 0 && usual.to_lowercase() == w {
            out.push_str(usual);
        } else {
            out.push_str(w);
        }
    }
    out
}
