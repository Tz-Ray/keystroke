//! The tokenizer. `docs/tokenization.md` describes it; the per-language word
//! lists and the test vectors are in `data/tokenization_tests.json`.

use rustc_hash::FxHashSet;
use serde_json::Value;
use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};

const DATA: &str = include_str!("../../../data/tokenization_tests.json");
const MAX_WORD: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Word,
    /// Written `<num>`.
    Num,
    /// A URL, e-mail address, handle or other string that is not prose. Written `<unk>`.
    Skip,
}

#[derive(Clone, Debug)]
pub struct Tok {
    pub kind: Kind,
    /// Lowercase form, the key into the vocabulary.
    pub low: String,
    /// The form as written (NFC, straight apostrophes).
    pub surf: String,
}

impl Tok {
    pub fn text(&self) -> &str {
        match self.kind {
            Kind::Word => &self.low,
            Kind::Num => "<num>",
            Kind::Skip => "<unk>",
        }
    }
}

#[derive(Default)]
pub struct Rules {
    /// Words written with a leading apostrophe ('em, 't).
    lead: FxHashSet<String>,
    /// Words written with a trailing apostrophe (po').
    trail: FxHashSet<String>,
    /// Elided words split off after the apostrophe (l' + homme).
    elide: FxHashSet<String>,
    elide_all: bool,
    /// Split before the apostrophe (ankara + 'da).
    suffix: bool,
    /// Split at digit/letter and script changes (<num> + +월).
    script: bool,
    /// Remove stress accents (Cyrillic).
    stress: bool,
    turkish: bool,
    /// `;` ends a sentence (Greek question mark).
    semicolon: bool,
    abbrev: FxHashSet<String>,
}

impl Rules {
    pub fn new(lang: &str) -> Rules {
        let data: Value = serde_json::from_str(DATA).expect("tokenization_tests.json");
        let r = &data["rules"][lang];
        assert!(r.is_object(), "no tokenizer rules for {lang}");
        let set = |k: &str| -> FxHashSet<String> {
            r[k].as_array().map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect()).unwrap_or_default()
        };
        let flag = |k: &str| r[k].as_bool().unwrap_or(false);
        Rules {
            lead: set("leading_apostrophe"),
            trail: set("trailing_apostrophe"),
            elide: set("elisions"),
            elide_all: flag("split_after_apostrophe"),
            suffix: flag("split_before_apostrophe"),
            script: flag("split_scripts"),
            stress: flag("strip_stress"),
            turkish: flag("turkish_case"),
            semicolon: flag("semicolon_ends_sentence"),
            abbrev: set("abbreviations"),
        }
    }

    /// Korean: unknown eojeol are split into a known stem and ending.
    pub fn splits_eojeol(&self) -> bool {
        self.script
    }

    pub fn lower(&self, s: &str) -> String {
        if self.turkish {
            let t: String = s.chars().map(|c| match c { 'I' => 'ı', 'İ' => 'i', c => c }).collect();
            t.to_lowercase()
        } else {
            s.to_lowercase()
        }
    }
}

fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}
fn is_digit(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_digit() } else { c.is_numeric() }
}
fn is_letter(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_alphabetic() } else { (c.is_alphabetic() || is_mark(c)) && !c.is_numeric() }
}
fn is_word(c: char) -> bool {
    is_letter(c) || is_digit(c)
}
fn is_hangul(c: char) -> bool {
    matches!(c, '\u{ac00}'..='\u{d7a3}' | '\u{3131}'..='\u{318e}' | '\u{1100}'..='\u{11ff}')
}

fn special(c: char, rules: &Rules) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{feff}' | '\u{fe0f}'
        | '\u{2018}' | '\u{2019}' | '\u{201b}' | '\u{2bc}' | '\u{2b9}' | '\u{2032}' | '\u{ff07}' | '`' | '\u{b4}'
        | '\u{2010}' | '\u{2011}')
        || (rules.stress && matches!(c, '\u{300}' | '\u{301}'))
}

/// NFC, invisible characters removed, apostrophes and hyphens unified.
pub fn normalise<'t>(text: &'t str, rules: &Rules) -> std::borrow::Cow<'t, str> {
    use std::borrow::Cow;
    let nfc_ok = text.is_ascii() || is_nfc_quick(text.chars()) == IsNormalized::Yes;
    let text: Cow<str> = if nfc_ok { Cow::Borrowed(text) } else { Cow::Owned(text.nfc().collect()) };
    let clean = if text.is_ascii() { !text.as_bytes().contains(&b'`') } else { !text.chars().any(|c| special(c, rules)) };
    if clean {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{feff}' | '\u{fe0f}' => {}
            '\u{300}' | '\u{301}' if rules.stress => {}
            '\u{2018}' | '\u{2019}' | '\u{201b}' | '\u{2bc}' | '\u{2b9}' | '\u{2032}' | '\u{ff07}' | '`' | '\u{b4}' => out.push('\''),
            '\u{2010}' | '\u{2011}' => out.push('-'),
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

struct Out<'a> {
    sents: &'a mut Vec<Vec<Tok>>,
    cur: Vec<Tok>,
}

impl Out<'_> {
    fn end(&mut self) {
        if !self.cur.is_empty() {
            self.sents.push(std::mem::take(&mut self.cur));
        }
    }
    fn word(&mut self, surf: String, rules: &Rules) {
        if !surf.chars().any(|c| is_letter(c) && !is_mark(c)) {
            return;
        }
        if surf.chars().nth(MAX_WORD).is_some() {
            return self.skip();
        }
        let low = if surf.chars().any(|c| c.is_uppercase() || !c.is_ascii()) { rules.lower(&surf) } else { surf.clone() };
        self.cur.push(Tok { kind: Kind::Word, low, surf });
    }
    fn num(&mut self) {
        if self.cur.last().map(|t| t.kind) != Some(Kind::Num) {
            self.cur.push(Tok { kind: Kind::Num, low: String::new(), surf: String::new() });
        }
    }
    fn skip(&mut self) {
        self.cur.push(Tok { kind: Kind::Skip, low: String::new(), surf: String::new() });
    }
}

/// Not prose: URL, e-mail, handle, file name, dotted abbreviation, masked word.
fn is_skip(c: &[char]) -> bool {
    let Some(a) = c.iter().position(|&x| is_word(x)) else { return false };
    let b = c.iter().rposition(|&x| is_word(x)).unwrap() + 1;
    if c[..a].contains(&'@') {
        return true;
    }
    let core = &c[a..b];
    if core.iter().any(|&x| matches!(x, '@' | '*' | '_' | '\\' | '=')) {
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
    // u.s, e.g, z.b
    if core.len() >= 3 && core.iter().enumerate().all(|(i, &x)| if i % 2 == 0 { is_letter(x) } else { x == '.' }) {
        return true;
    }
    core.windows(3).any(|w| {
        w[1] == '.' && is_word(w[0]) && is_word(w[2]) && !(is_digit(w[0]) && is_digit(w[2])) && !w[2].is_uppercase()
    })
}

fn segments(piece: &[char], rules: &Rules, out: &mut Out) {
    if rules.script {
        let class = |c: char| if is_digit(c) { 0 } else if is_hangul(c) { 1 } else { 2 };
        let mut i = 0;
        while i < piece.len() {
            let k = class(piece[i]);
            let mut j = i + 1;
            while j < piece.len() && class(piece[j]) == k {
                j += 1;
            }
            if k == 0 {
                out.num();
            } else {
                let mut s = String::new();
                if k == 1 && i > 0 {
                    s.push('+');
                }
                s.extend(&piece[i..j]);
                let trimmed = s.trim_matches('\'').to_string();
                out.word(trimmed, rules);
            }
            i = j;
        }
    } else if piece.iter().any(|&c| is_digit(c)) {
        out.num();
    } else {
        out.word(piece.iter().collect(), rules);
    }
}

fn run(chars: &[char], rules: &Rules, out: &mut Out) {
    let Some(a) = chars.iter().position(|&c| c != '\'') else { return };
    let b = chars.iter().rposition(|&c| c != '\'').unwrap() + 1;
    // Collapse doubled apostrophes inside the word.
    let mut core: Vec<char> = Vec::with_capacity(b - a + 2);
    for &c in &chars[a..b] {
        if !(c == '\'' && core.last() == Some(&'\'')) {
            core.push(c);
        }
    }
    let key = |v: &[char]| rules.lower(&v.iter().collect::<String>());
    if a > 0 && !rules.lead.is_empty() && rules.lead.contains(&key(&core)) {
        core.insert(0, '\'');
        return segments(&core, rules, out);
    }
    let mut rest: &[char] = &core;
    if rules.elide_all || !rules.elide.is_empty() {
        while let Some(k) = rest.iter().position(|&c| c == '\'') {
            if !(rules.elide_all || rules.elide.contains(&key(&rest[..k]))) {
                break;
            }
            segments(&rest[..=k], rules, out);
            rest = &rest[k + 1..];
        }
    } else if rules.suffix {
        if let Some(k) = rest.iter().position(|&c| c == '\'') {
            segments(&rest[..k], rules, out);
            segments(&rest[k..], rules, out);
            return;
        }
    }
    if b < chars.len() && !rules.trail.is_empty() && rules.trail.contains(&key(rest)) {
        let mut v = rest.to_vec();
        v.push('\'');
        return segments(&v, rules, out);
    }
    segments(rest, rules, out);
}

fn separator(sep: &[char], rules: &Rules, out: &mut Out) {
    let mut dots = 0;
    for &c in sep {
        match c {
            '!' | '?' | '。' | '！' | '？' | '|' | '•' => return out.end(),
            ';' if rules.semicolon => return out.end(),
            '.' => dots += 1,
            '…' => dots += 3,
            _ => {}
        }
    }
    if dots == 1 {
        if let Some(t) = out.cur.last() {
            if t.kind == Kind::Word && t.low.chars().nth(1).is_some() && !rules.abbrev.contains(&t.low) {
                out.end();
            }
        }
    }
}

/// Byte length of the letters at the start of `chunk` when the chunk is just
/// letters followed by characters that are neither letters, digits nor
/// apostrophes. Such a chunk is one word and one separator run, exactly as the
/// general path would find. Korean pieces that mix Hangul with other letters
/// take the general path.
fn plain_word(chunk: &str, rules: &Rules) -> Option<usize> {
    let b = chunk.as_bytes();
    let mut k = 0;
    if b.iter().all(|x| x.is_ascii_alphabetic()) {
        k = b.len();
    } else {
        let mut hangul = None;
        for (i, ch) in chunk.char_indices() {
            if is_letter(ch) {
                if rules.script {
                    let h = is_hangul(ch);
                    if *hangul.get_or_insert(h) != h {
                        return None;
                    }
                }
                k = i + ch.len_utf8();
            } else {
                break;
            }
        }
        if k == 0 || chunk[k..].chars().any(|ch| is_word(ch) || ch == '\'') {
            return None;
        }
    }
    if k == 0 || !is_letter(chunk.chars().next()?) {
        return None;
    }
    Some(k)
}

/// Splits text into sentences of tokens.
pub fn tokenize(text: &str, rules: &Rules, sents: &mut Vec<Vec<Tok>>) {
    let text = normalise(text, rules);
    let mut out = Out { sents, cur: Vec::new() };
    let mut c: Vec<char> = Vec::new();
    for line in text.split(['\n', '\r', '\u{2028}', '\u{2029}']) {
        for chunk in line.split_whitespace() {
            if let Some(k) = plain_word(chunk, rules) {
                out.word(chunk[..k].to_string(), rules);
                if k < chunk.len() {
                    c.clear();
                    c.extend(chunk[k..].chars());
                    separator(&c, rules, &mut out);
                }
                continue;
            }
            c.clear();
            c.extend(chunk.chars());
            if c.len() <= 3 && (matches!(c[0], ':' | ';' | '=') && c.len() > 1 || c == ['<', '3']) {
                continue; // emoticons
            }
            let skip = is_skip(&c);
            if skip {
                out.skip();
                // Only what follows the string can still end the sentence.
                let b = c.iter().rposition(|&x| is_word(x)).unwrap() + 1;
                separator(&c[b..], rules, &mut out);
                continue;
            }
            let mut i = 0;
            while i < c.len() {
                let word = is_word(c[i]) || c[i] == '\'';
                let mut j = i + 1;
                while j < c.len() && (is_word(c[j]) || c[j] == '\'') == word {
                    j += 1;
                }
                if word {
                    run(&c[i..j], rules, &mut out);
                } else {
                    separator(&c[i..j], rules, &mut out);
                }
                i = j;
            }
        }
        out.end();
    }
}

/// Second stage for Korean: an eojeol missing from the vocabulary is split
/// into a known stem and a known `+ending`, taking the shortest stem that
/// works. A leading `+` stays with the stem.
pub fn split_eojeol<T>(word: &str, known: impl Fn(&str) -> Option<T>) -> Option<(T, T)> {
    let body = word.strip_prefix('+').unwrap_or(word);
    if body.is_empty() || !body.chars().all(is_hangul) {
        return None;
    }
    let skip = word.len() - body.len();
    for (i, _) in body.char_indices().skip(1) {
        if let Some(stem) = known(&word[..skip + i]) {
            if let Some(end) = known(&format!("+{}", &body[i..])) {
                return Some((stem, end));
            }
        }
    }
    None
}

pub fn check_tests() -> usize {
    let data: Value = serde_json::from_str(DATA).unwrap();
    let mut bad = 0;
    for t in data["tests"].as_array().unwrap() {
        let rules = Rules::new(t["lang"].as_str().unwrap());
        let mut sents = Vec::new();
        tokenize(t["text"].as_str().unwrap(), &rules, &mut sents);
        let got: Vec<Vec<&str>> = sents.iter().map(|s| s.iter().map(|t| t.text()).collect()).collect();
        let want: Vec<Vec<&str>> = t["sentences"].as_array().unwrap().iter()
            .map(|s| s.as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect()).collect();
        if got != want {
            bad += 1;
            println!("FAIL {} {:?}\n  got  {got:?}\n  want {want:?}", t["lang"], t["text"]);
        }
    }
    println!("{} tests, {bad} failed", data["tests"].as_array().unwrap().len());
    bad
}
