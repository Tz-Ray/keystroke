//! Cutting text into words exactly as the language models were trained, and
//! putting the case back. `docs/tokenization.md` has the rules.

use rustc_hash::FxHashSet;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::lm::WordId;
use crate::model::Model;

const RULES: &str = include_str!("../../../data/tokenization_tests.json");
const MAX_WORD: usize = 40;
pub const NUMBER: &str = "<num>";
pub const UNKNOWN: &str = "<unk>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Word,
    /// Digits only.
    Number,
    /// Letters and digits together: `2nd`, `mp3`, or a slip.
    Mixed,
    /// Addresses, handles and the like: never touched.
    Skip,
}

/// What the capitals say about a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Plain,
    /// No telling: a capital at the start of a sentence, where every word has
    /// one, or a script without capitals.
    First,
    /// A capital in the middle of a sentence: probably a name.
    Name,
    /// `NASA`, `iPhone`, `readLine`: written that way on purpose.
    Coined,
}

/// A run of letters, digits and apostrophes, or a whole address.
#[derive(Clone, Debug)]
pub struct Chunk {
    pub kind: Kind,
    /// Byte range in the text.
    pub start: usize,
    pub end: usize,
    /// The run in normal form and lowercase.
    pub core: String,
    /// The language model's words for it.
    pub tokens: Vec<String>,
    pub ends_sentence: bool,
    pub shape: Shape,
}

/// How a language writes its words.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    lang: String,
    lead: FxHashSet<String>,
    trail: FxHashSet<String>,
    elide: FxHashSet<String>,
    elide_all: bool,
    suffix: bool,
    script: bool,
    stress: bool,
    turkish: bool,
    semicolon: bool,
    abbreviations: FxHashSet<String>,
    /// Writes compounds as one word: `Schreibmethoden`.
    pub compounds: bool,
    /// Spellings that differ from place to place.
    regional: &'static [(&'static str, &'static str)],
}

/// British and American.
const ENGLISH: &[(&str, &str)] = &[
    ("ise", "ize"),
    ("isi", "izi"),
    ("isa", "iza"),
    ("yse", "yze"),
    ("ysi", "yzi"),
    ("our", "or"),
    ("tre", "ter"),
    ("ence", "ense"),
    ("ogue", "og"),
    ("lle", "le"),
    ("lli", "li"),
    ("ae", "e"),
    ("oe", "e"),
    ("gement", "gment"),
];

const COMPOUNDING: [&str; 10] = ["de", "nl", "sv", "da", "nb", "nn", "is", "fi", "et", "hu"];

pub fn is_digit(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_digit()
    } else {
        c.is_numeric()
    }
}

fn is_accent(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

pub fn is_letter(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphabetic()
    } else {
        (c.is_alphabetic() || is_accent(c)) && !c.is_numeric()
    }
}

fn is_word(c: char) -> bool {
    is_letter(c) || is_digit(c)
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{ac00}'..='\u{d7a3}' | '\u{3131}'..='\u{318e}' | '\u{1100}'..='\u{11ff}')
}

fn is_apostrophe(c: char) -> bool {
    matches!(
        c,
        '\'' | '\u{2018}'
            | '\u{2019}'
            | '\u{201b}'
            | '\u{2bc}'
            | '\u{2b9}'
            | '\u{2032}'
            | '\u{ff07}'
            | '`'
            | '\u{b4}'
    )
}

pub fn is_invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{feff}' | '\u{fe0f}')
}

/// Units and the like that are written against a number.
const UNITS: [&str; 74] = [
    "a", "b", "c", "d", "f", "g", "h", "i", "k", "l", "m", "p", "s", "t", "v", "w", "x", "bn",
    "am", "pm", "hr", "hrs", "min", "mins", "sec", "secs", "ms", "yr", "yrs", "km", "cm", "mm",
    "nm", "ft", "kg", "mg", "lb", "lbs", "oz", "ml", "cl", "kb", "mb", "gb", "tb", "kib", "mib",
    "gib", "hz", "khz", "mhz", "ghz", "kw", "mw", "kv", "mv", "mah", "wh", "kwh", "kcal", "px",
    "pt", "em", "rem", "dpi", "fps", "bps", "kbps", "mbps", "gbps", "mph", "kph", "kmh", "bit",
];

/// Endings that make a number an ordinal or a decade.
const ENDINGS: [(&str, &[&str]); 10] = [
    (
        "fr",
        &["er", "re", "e", "ère", "ème", "eme", "nd", "nde", "ième"],
    ),
    ("de", &["er", "ern", "ers", "mal", "fach"]),
    ("nl", &["e", "de", "ste", "er", "ers"]),
    ("sv", &["e", "or", "tal"]),
    ("es", &["er", "º", "ª", "o"]),
    ("pt", &["º", "ª", "o"]),
    ("it", &["º", "ª", "o"]),
    (
        "ru",
        &[
            "й", "я", "е", "го", "му", "м", "х", "ая", "ый", "ой", "ое", "мм", "см", "км", "кг",
            "г",
        ],
    ),
    (
        "uk",
        &[
            "й", "я", "е", "го", "му", "м", "х", "ті", "та", "те", "мм", "см", "км", "кг", "г",
        ],
    ),
    ("el", &["ος", "η", "ο", "ης", "ου", "ων"]),
];

impl Rules {
    pub fn new(lang: &str) -> Rules {
        let data: Value = serde_json::from_str(RULES).unwrap_or_default();
        let r = &data["rules"][lang];
        let set = |k: &str| -> FxHashSet<String> {
            let list = r[k].as_array().into_iter().flatten();
            list.filter_map(|v| v.as_str().map(str::to_owned)).collect()
        };
        let flag = |k: &str| r[k].as_bool().unwrap_or(false);
        Rules {
            lang: lang.to_owned(),
            lead: set("leading_apostrophe"),
            trail: set("trailing_apostrophe"),
            elide: set("elisions"),
            elide_all: flag("split_after_apostrophe"),
            suffix: flag("split_before_apostrophe"),
            script: flag("split_scripts"),
            stress: flag("strip_stress"),
            turkish: flag("turkish_case"),
            semicolon: flag("semicolon_ends_sentence"),
            abbreviations: set("abbreviations"),
            compounds: COMPOUNDING.contains(&lang),
            regional: if lang == "en" { ENGLISH } else { &[] },
        }
    }

    /// Whether `typed` is how another region writes `word`, not a slip.
    /// `known` says whether the vocabulary has `typed`.
    pub fn is_regional(&self, typed: &str, word: &str, known: bool) -> bool {
        // Short words differ by chance: `four` and `for`.
        if typed.len() < 5 || word.len() < 5 {
            return false;
        }
        let swapped = |a: &str, b: &str| {
            let mut at = typed.match_indices(a);
            at.any(|(i, _)| {
                word.strip_prefix(&typed[..i])
                    .and_then(|w| w.strip_prefix(b))
                    .is_some_and(|w| w == &typed[i + a.len()..])
            })
        };
        // Word lists lean towards American, so the British form may be missing.
        let mut pairs = self.regional.iter();
        pairs.any(|&(british, american)| {
            swapped(british, american) || known && swapped(american, british)
        })
    }

    /// The same word as another region writes it, if only that is known. Just
    /// for `-ise`, which any verb may have: other words that are common enough
    /// to matter are in the vocabulary, and `whoen` is not `when` with an `oe`.
    pub fn twin(&self, word: &str, model: &Model) -> Option<WordId> {
        if word.len() < 7 {
            return None;
        }
        let mut pairs = self.regional.iter().filter(|p| p.1.contains('z'));
        pairs.find_map(|&(british, american)| {
            word.match_indices(british).find_map(|(i, _)| {
                let end = &word[i + british.len()..];
                model.id(&format!("{}{american}{end}", &word[..i]))
            })
        })
    }

    /// Normal form: NFC, straight apostrophes, nothing invisible, lowercase.
    pub fn normal(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.nfc() {
            match c {
                c if is_invisible(c) => {}
                '\u{300}' | '\u{301}' if self.stress => {}
                c if is_apostrophe(c) => out.push('\''),
                'I' if self.turkish => out.push('ı'),
                'İ' if self.turkish => out.push('i'),
                c => out.push(c),
            }
        }
        out.to_lowercase()
    }

    pub fn upper(&self, s: &str) -> String {
        if self.turkish {
            s.replace('i', "İ").to_uppercase()
        } else {
            s.to_uppercase()
        }
    }

    /// A word that the next one follows without a space, like French `l'`.
    pub fn glues_next(&self, word: &str) -> bool {
        word.strip_suffix('\'')
            .is_some_and(|w| self.elide_all || self.elide.contains(w))
    }

    /// A word that follows the one before without a space, like Turkish `'da`
    /// or a Korean ending, which the models write with a `+`.
    pub fn glues_before(&self, word: &str) -> bool {
        (self.script && word.starts_with('+')) || (self.suffix && word.starts_with('\''))
    }

    fn segments(&self, piece: &str, out: &mut Vec<String>) {
        let word = |s: &str, out: &mut Vec<String>| {
            if s.chars().any(|c| is_letter(c) && !is_accent(c)) {
                let long = s.chars().count() > MAX_WORD;
                out.push(if long { UNKNOWN } else { s }.to_owned());
            }
        };
        if !self.script {
            if piece.chars().any(is_digit) {
                out.push(NUMBER.to_owned());
            } else {
                word(piece, out);
            }
            return;
        }
        let class = |c: char| {
            if is_digit(c) {
                0
            } else {
                1 + u8::from(!is_hangul(c))
            }
        };
        let mut part = String::new();
        let mut last = None;
        let mut flush = |part: &mut String, last: Option<u8>| {
            match last {
                Some(0) => out.push(NUMBER.to_owned()),
                Some(_) => word(part.trim_matches('\''), out),
                None => {}
            }
            part.clear();
        };
        for (i, c) in piece.chars().enumerate() {
            if last != Some(class(c)) {
                flush(&mut part, last);
                last = Some(class(c));
                if i > 0 && last == Some(1) {
                    part.push('+');
                }
            }
            part.push(c);
        }
        flush(&mut part, last);
    }

    /// Splits a normalised run into the models' words. Also says whether an
    /// apostrophe at either edge belongs to the word.
    fn split(&self, run: &str) -> (Vec<String>, bool, bool) {
        let mut out = vec![];
        let mut core = run.trim_matches('\'').to_owned();
        while core.contains("''") {
            core = core.replace("''", "'");
        }
        if core.is_empty() {
            return (out, false, false);
        }
        if run.starts_with('\'') && self.lead.contains(&core) {
            self.segments(&format!("'{core}"), &mut out);
            return (out, true, false);
        }
        let mut rest = core.as_str();
        if self.elide_all || !self.elide.is_empty() {
            while let Some(k) = rest.find('\'') {
                if !(self.elide_all || self.elide.contains(&rest[..k])) {
                    break;
                }
                self.segments(&rest[..=k], &mut out);
                rest = &rest[k + 1..];
            }
        } else if self.suffix {
            if let Some(k) = rest.find('\'') {
                self.segments(&rest[..k], &mut out);
                self.segments(&rest[k..], &mut out);
                return (out, false, false);
            }
        }
        let trail = run.ends_with('\'') && self.trail.contains(rest);
        if trail {
            self.segments(&format!("{rest}'"), &mut out);
        } else {
            self.segments(rest, &mut out);
        }
        (out, false, trail)
    }

    /// `cat` of `cat's`: any English noun can take the ending.
    pub fn owner<'a>(&self, word: &'a str) -> Option<&'a str> {
        word.strip_suffix("'s")
            .filter(|w| !self.suffix && !self.elide_all && !w.is_empty())
    }

    /// Whether the punctuation after the last word ends the sentence.
    fn ends(&self, sep: &str, last: Option<&Chunk>) -> bool {
        let mut dots = 0;
        for c in sep.chars() {
            match c {
                '!' | '?' | '。' | '！' | '？' | '|' | '•' => return true,
                ';' if self.semicolon => return true,
                '.' => dots += 1,
                '…' => dots += 3,
                _ => {}
            }
        }
        let Some(word) = last
            .filter(|c| c.kind != Kind::Skip)
            .and_then(|c| c.tokens.last())
        else {
            return false;
        };
        dots == 1
            && !word.starts_with('<')
            && word.chars().count() > 1
            && !self.abbreviations.contains(word)
    }

    pub fn chunks(&self, input: &str) -> Vec<Chunk> {
        let mut out: Vec<Chunk> = vec![];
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
                self.piece(input, s, i, &mut out);
            }
            if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                if let Some(last) = out.last_mut() {
                    last.ends_sentence = true;
                }
            }
        }
        shapes(input, &mut out);
        out
    }

    /// The runs of what stands between two spaces.
    fn piece(&self, input: &str, start: usize, end: usize, out: &mut Vec<Chunk>) {
        let raw = &input[start..end];
        let c: Vec<char> = raw.chars().filter(|&c| !is_invisible(c)).collect();
        if c.is_empty()
            || (c.len() == 2 || c.len() == 3) && matches!(c[0], ':' | ';' | '=')
            || c == ['<', '3']
        {
            return;
        }
        if is_skip(&c) {
            let last = raw.char_indices().rev().find(|x| is_word(x.1));
            let cut = last.map_or(end, |(i, c)| start + i + c.len_utf8());
            out.push(Chunk {
                kind: Kind::Skip,
                start,
                end: cut,
                core: String::new(),
                tokens: vec![UNKNOWN.to_owned()],
                ends_sentence: input[cut..end].contains(['!', '?']),
                shape: Shape::Plain,
            });
            return;
        }
        let wordy = |c: char| is_word(c) || is_apostrophe(c) || is_invisible(c);
        let mut at = start;
        while at < end {
            let word = wordy(input[at..].chars().next().unwrap_or(' '));
            let stop = input[at..end]
                .find(|c| wordy(c) != word)
                .map_or(end, |k| at + k);
            let entity =
                input[start..at].ends_with(['&', '#']) && input[stop..end].starts_with(';');
            if word && entity && input[start..at].contains('&') {
                // `&nbsp;`
                out.push(Chunk {
                    kind: Kind::Skip,
                    start: at,
                    end: stop,
                    core: String::new(),
                    tokens: vec![UNKNOWN.to_owned()],
                    ends_sentence: false,
                    shape: Shape::Plain,
                });
            } else if word {
                self.run(input, at, stop, out);
            } else if self.ends(&input[at..stop], out.last()) {
                if let Some(last) = out.last_mut() {
                    last.ends_sentence = true;
                }
            }
            at = stop;
        }
    }

    fn run(&self, input: &str, start: usize, end: usize, out: &mut Vec<Chunk>) {
        if !self.script {
            self.word(input, start, end, out);
            return;
        }
        // Korean writes `3월` and `PC방에서` without a space. Each part is a
        // chunk of its own, so that mending one leaves the others alone.
        let count = out.len();
        let mut part = |from: usize, to: usize| {
            let follows = out.len() > count;
            let n = out.len();
            self.word(input, from, to, out);
            if let (true, Some(token)) = (follows, out[n..].iter_mut().next()) {
                let token = &mut token.tokens[0];
                if token.starts_with(is_hangul) {
                    token.insert(0, '+');
                }
            }
        };
        let mut from = start;
        let mut last = None;
        for (i, c) in input[start..end].char_indices() {
            if is_invisible(c) {
                continue;
            }
            let class = (is_digit(c), is_hangul(c));
            if last.is_some_and(|l| l != class) {
                part(from, start + i);
                from = start + i;
            }
            last = Some(class);
        }
        part(from, end);
    }

    fn word(&self, input: &str, start: usize, end: usize, out: &mut Vec<Chunk>) {
        let raw = &input[start..end];
        let (tokens, lead, trail) = self.split(&self.normal(raw));
        if tokens.is_empty() {
            return;
        }
        // Apostrophes at the edges are quotes unless the word owns them.
        let quote = |c: char| is_apostrophe(c) || is_invisible(c);
        let a = start + raw.len() - raw.trim_start_matches(quote).len();
        let b = start + raw.trim_end_matches(quote).len();
        let before = input[start..a]
            .chars()
            .next_back()
            .map_or(0, char::len_utf8);
        let after = input[b..end].chars().next().map_or(0, char::len_utf8);
        let a = if lead { a - before } else { a };
        let b = if trail { b + after } else { b };
        let core = self.normal(&input[a..b]);
        let kind = if !core.chars().any(is_digit) {
            Kind::Word
        } else if core.chars().any(is_letter) && !self.is_counted(&core) {
            Kind::Mixed
        } else {
            Kind::Number
        };
        out.push(Chunk {
            kind,
            start: a,
            end: b,
            core,
            tokens,
            ends_sentence: false,
            shape: Shape::Plain,
        });
    }

    /// Whether `core` is a number with its unit or ending: `10kg`, `2nd`, `5'inci`.
    /// `5he` is not one, and neither is `3nd`.
    fn is_counted(&self, core: &str) -> bool {
        let rest = core.trim_start_matches(is_digit);
        let digits = &core[..core.len() - rest.len()];
        let Some(last) = digits.chars().next_back() else {
            return false;
        };
        let mut letters = rest.chars();
        match (letters.next(), letters.next()) {
            (Some('\''), Some(_)) => return true,
            // One of each may well be a slip: `9n`, `0f`.
            (Some(c), None) if digits.len() == last.len_utf8() => {
                return matches!(c, 'º' | 'ª') || last != '0' && matches!(c, 'k' | 'x' | 'g' | 'd')
            }
            _ => {}
        }
        let teen = digits.len() > 1 && digits.ends_with(['1', '2', '3']) && {
            digits[..digits.len() - 1].ends_with('1')
        };
        let english = match last {
            '1' if !teen => "st",
            '2' if !teen => "nd",
            '3' if !teen => "rd",
            _ => "th",
        };
        self.lang == "en" && rest == english
            || UNITS.contains(&rest)
            || ENDINGS
                .iter()
                .any(|(l, e)| *l == self.lang && e.contains(&rest))
    }

    /// A single word, taken whole whatever it contains.
    pub fn whole(&self, word: &str) -> Chunk {
        let core = self.normal(word);
        let mut tokens = self.split(&core).0;
        if tokens.is_empty() {
            tokens.push(UNKNOWN.to_owned());
        }
        let kind = if core.chars().any(is_digit) {
            Kind::Mixed
        } else {
            Kind::Word
        };
        Chunk {
            kind,
            start: 0,
            end: word.len(),
            core,
            tokens,
            ends_sentence: false,
            shape: Shape::Plain,
        }
    }

    /// Writes `word` the way the typist was writing: capitals, or a capital first.
    pub fn match_case(&self, typed: &str, word: &str, ids: &[WordId], model: &Model) -> String {
        let letters: Vec<char> = typed.chars().filter(|&c| is_letter(c)).collect();
        let upper = letters.iter().filter(|c| c.is_uppercase()).count();
        if letters.len() > 1 && upper == letters.len() {
            return self.upper(word);
        }
        let capital = |w: &str| {
            let mut c = w.chars();
            let first: String = c.next().into_iter().collect();
            self.upper(&first) + c.as_str()
        };
        // One word keeps the shape it usually has, once a capital was typed.
        if let ([id], true) = (ids, upper > 0) {
            let usual = model.usual(*id);
            let own_shape = usual.chars().skip(1).any(char::is_uppercase);
            if own_shape && self.normal(usual) == word {
                return usual.to_owned();
            }
        }
        if letters.first().is_some_and(|c| c.is_uppercase()) {
            return capital(word);
        }
        word.to_owned()
    }
}

fn shapes(input: &str, chunks: &mut [Chunk]) {
    let capitals = |c: &Chunk| {
        let mut letters = input[c.start..c.end]
            .chars()
            .filter(|&c| is_letter(c) && !is_accent(c));
        let first = letters.next().is_some_and(char::is_uppercase);
        let rest: Vec<bool> = letters.map(char::is_uppercase).collect();
        (first, rest)
    };
    let shouted = |c: &Chunk| {
        let (first, rest) = capitals(c);
        first && rest.iter().all(|&u| u)
    };
    // With caps lock on, capitals say nothing.
    let long: Vec<&Chunk> = chunks
        .iter()
        .filter(|c| c.core.chars().count() > 1)
        .collect();
    let loud = long.iter().filter(|c| shouted(c)).count();
    let caps_lock = loud * 2 > long.len();
    let title = chunks.len() > 2 && {
        let up = chunks.iter().filter(|c| capitals(c).0).count();
        up * 4 > chunks.len() * 3
    };
    let mut starts = true;
    for c in chunks {
        let (first, rest) = capitals(c);
        let ups = rest.iter().filter(|&&u| u).count();
        c.shape = if caps_lock {
            Shape::Plain
        } else if ups > 0 && !(first && ups == 1 && rest[0] && rest.len() > 1) {
            Shape::Coined // but `THe` is a slow finger on the Shift key
        } else if first && !title && !rest.is_empty() {
            if starts {
                Shape::First
            } else {
                Shape::Name
            }
        } else if c.core.starts_with(is_hangul) {
            Shape::First
        } else {
            Shape::Plain
        };
        starts = c.ends_sentence;
    }
}

/// Not prose: an address, a handle, a file name, a dotted abbreviation.
fn is_skip(c: &[char]) -> bool {
    let Some(a) = c.iter().position(|&x| is_word(x)) else {
        return false;
    };
    let b = c.iter().rposition(|&x| is_word(x)).map_or(a, |b| b + 1);
    if c[..a].contains(&'@') {
        return true;
    }
    let core = &c[a..b];
    if core
        .iter()
        .any(|&x| matches!(x, '@' | '*' | '_' | '\\' | '='))
    {
        return true;
    }
    if core.windows(3).any(|w| w == [':', '/', '/']) {
        return true;
    }
    if core.len() > 4 && core[..3].iter().all(|x| matches!(x, 'w' | 'W')) && core[3] == '.' {
        return true;
    }
    if !core.contains(&'.') {
        return false;
    }
    if core.len() >= 3
        && core
            .iter()
            .enumerate()
            .all(|(i, &x)| if i % 2 == 0 { is_letter(x) } else { x == '.' })
    {
        return true;
    }
    core.windows(3).any(|w| {
        w[1] == '.'
            && is_word(w[0])
            && is_word(w[2])
            && !(is_digit(w[0]) && is_digit(w[2]))
            && !w[2].is_uppercase()
    })
}

/// A Korean word missing from the vocabulary, as a known stem and the longest
/// known ending. What follows a number (`+개를`) is split in the same way.
pub fn split_stem(word: &str, model: &Model) -> Option<(WordId, WordId)> {
    let plus = usize::from(word.starts_with('+'));
    if !word[plus..].chars().all(is_hangul) {
        return None;
    }
    word.char_indices().skip(1 + plus).find_map(|(i, _)| {
        Some((
            model.id(&word[..i])?,
            model.id(&format!("+{}", &word[i..]))?,
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn korean_digits_stand_apart_from_the_word() {
        let text = "7월에 PC방";
        let chunks = Rules::new("ko").chunks(text);
        let parts: Vec<_> = chunks
            .iter()
            .map(|c| (c.kind, &text[c.start..c.end], c.tokens[0].as_str()))
            .collect();
        let want = [
            (Kind::Number, "7", NUMBER),
            (Kind::Word, "월에", "+월에"),
            (Kind::Word, "PC", "pc"),
            (Kind::Word, "방", "+방"),
        ];
        assert_eq!(parts, want);
    }

    #[test]
    fn cuts_text_like_the_model_builder() {
        let data: Value = serde_json::from_str(RULES).unwrap();
        let mut bad = vec![];
        for t in data["tests"].as_array().unwrap() {
            let text = t["text"].as_str().unwrap();
            let mut got: Vec<Vec<String>> = vec![vec![]];
            for c in Rules::new(t["lang"].as_str().unwrap()).chunks(text) {
                for w in c.tokens {
                    let last = got.last_mut().unwrap();
                    if w == NUMBER && last.last() == Some(&w) {
                        continue;
                    }
                    last.push(w);
                }
                if c.ends_sentence {
                    got.push(vec![]);
                }
            }
            got.retain(|s| !s.is_empty());
            let want: Vec<Vec<String>> = serde_json::from_value(t["sentences"].clone()).unwrap();
            if got != want {
                bad.push(format!(
                    "{} {text:?}\n  got  {got:?}\n  want {want:?}",
                    t["lang"]
                ));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn regions() {
        let r = Rules::new("en");
        for (typed, word, known, same) in [
            ("centre", "center", true, true),
            ("center", "centre", true, true),
            ("catastrophising", "catastrophizing", false, true),
            ("judgement", "judgment", true, true),
            ("travelled", "traveled", true, true),
            ("advize", "advise", false, false),
            ("four", "for", true, false),
            ("cemter", "center", false, false),
        ] {
            assert_eq!(r.is_regional(typed, word, known), same, "{typed} {word}");
        }
        assert!(!Rules::new("de").is_regional("centre", "center", true));
    }

    #[test]
    fn capitals() {
        let en = Rules::new("en");
        let shapes = |t: &str| en.chunks(t).iter().map(|c| c.shape).collect::<Vec<_>>();
        use Shape::*;
        assert_eq!(
            shapes("Add AWS to Zabbix. Then rest"),
            [First, Coined, Plain, Name, First, Plain]
        );
        assert_eq!(shapes("THE LOUD CAT"), [Plain; 3]);
        assert_eq!(shapes("THe iPhone and I"), [First, Coined, Plain, Plain]);
        assert_eq!(shapes("NASA"), [Plain]);
    }

    #[test]
    fn ranges_cover_the_words() {
        let en = Rules::new("en");
        let text = "‘Don’t’ stop, get 'em!";
        let got: Vec<&str> = en
            .chunks(text)
            .iter()
            .map(|c| &text[c.start..c.end])
            .collect();
        assert_eq!(got, ["Don’t", "stop", "get", "'em"]);
    }
}
