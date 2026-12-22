//! Input methods that build characters from plain keys: Hangul and Telex.

use unicode_normalization::UnicodeNormalization;

const CHO: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ',
    'ㅌ', 'ㅍ', 'ㅎ',
];
const JUNG: [&str; 21] = [
    "ㅏ", "ㅐ", "ㅑ", "ㅒ", "ㅓ", "ㅔ", "ㅕ", "ㅖ", "ㅗ", "ㅗㅏ", "ㅗㅐ", "ㅗㅣ", "ㅛ", "ㅜ",
    "ㅜㅓ", "ㅜㅔ", "ㅜㅣ", "ㅠ", "ㅡ", "ㅡㅣ", "ㅣ",
];
const JONG: [&str; 28] = [
    "", "ㄱ", "ㄲ", "ㄱㅅ", "ㄴ", "ㄴㅈ", "ㄴㅎ", "ㄷ", "ㄹ", "ㄹㄱ", "ㄹㅁ", "ㄹㅂ", "ㄹㅅ",
    "ㄹㅌ", "ㄹㅍ", "ㄹㅎ", "ㅁ", "ㅂ", "ㅂㅅ", "ㅅ", "ㅆ", "ㅇ", "ㅈ", "ㅊ", "ㅋ", "ㅌ", "ㅍ",
    "ㅎ",
];
/// Compatibility jamo that take two presses, when they stand alone.
const LONE: [(char, &str); 18] = [
    ('ㅘ', "ㅗㅏ"),
    ('ㅙ', "ㅗㅐ"),
    ('ㅚ', "ㅗㅣ"),
    ('ㅝ', "ㅜㅓ"),
    ('ㅞ', "ㅜㅔ"),
    ('ㅟ', "ㅜㅣ"),
    ('ㅢ', "ㅡㅣ"),
    ('ㄳ', "ㄱㅅ"),
    ('ㄵ', "ㄴㅈ"),
    ('ㄶ', "ㄴㅎ"),
    ('ㄺ', "ㄹㄱ"),
    ('ㄻ', "ㄹㅁ"),
    ('ㄼ', "ㄹㅂ"),
    ('ㄽ', "ㄹㅅ"),
    ('ㄾ', "ㄹㅌ"),
    ('ㄿ', "ㄹㅍ"),
    ('ㅀ', "ㄹㅎ"),
    ('ㅄ', "ㅂㅅ"),
];

pub fn is_syllable(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// Calls `push` with the jamo that type `word` on a two-set keyboard.
pub fn hangul_jamo(word: &str, mut push: impl FnMut(char)) {
    for c in word.chars() {
        if is_syllable(c) {
            let n = c as usize - '가' as usize;
            push(CHO[n / 588]);
            JUNG[n % 588 / 28].chars().for_each(&mut push);
            JONG[n % 28].chars().for_each(&mut push);
        } else if let Some((_, parts)) = LONE.iter().find(|(l, _)| *l == c) {
            parts.chars().for_each(&mut push);
        } else {
            push(c);
        }
    }
}

fn cho(c: char) -> Option<usize> {
    CHO.iter().position(|&x| x == c)
}

fn is_vowel(c: char) -> bool {
    ('ㅏ'..='ㅣ').contains(&c)
}

fn table(table: &[&str], s: &str) -> Option<usize> {
    table.iter().position(|x| *x == s)
}

/// What a two-set input method shows for this jamo stream.
pub fn compose_hangul(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let (Some(lead), true) = (cho(c[i]), i + 1 < c.len() && is_vowel(c[i + 1])) else {
            out.push(c[i]);
            i += 1;
            continue;
        };
        i += 1;
        let mut v = c[i].to_string();
        i += 1;
        if i < c.len() && is_vowel(c[i]) {
            let two = format!("{v}{}", c[i]);
            if table(&JUNG, &two).is_some() {
                v = two;
                i += 1;
            }
        }
        let Some(vowel) = table(&JUNG, &v) else {
            out.push(CHO[lead]);
            out.push_str(&v);
            continue;
        };
        // A consonant closes the syllable unless a vowel follows it.
        let starts_next = |k: usize| k + 1 < c.len() && is_vowel(c[k + 1]);
        let mut tail = String::new();
        while i < c.len() && tail.chars().count() < 2 && !starts_next(i) {
            let t = format!("{tail}{}", c[i]);
            if table(&JONG, &t).is_none() {
                break;
            }
            tail = t;
            i += 1;
        }
        let tail = table(&JONG, &tail).unwrap_or(0);
        let code = '가' as usize + lead * 588 + vowel * 28 + tail;
        out.extend(char::from_u32(code as u32));
    }
    out
}

/// The Telex letters for one Vietnamese character, and its tone key.
pub fn telex(c: char) -> Option<(&'static str, Option<char>)> {
    let mut base = None;
    let mut tone = None;
    let mut shape = None;
    for d in std::iter::once(c).nfd() {
        match d {
            '\u{0301}' => tone = Some('s'),
            '\u{0300}' => tone = Some('f'),
            '\u{0309}' => tone = Some('r'),
            '\u{0303}' => tone = Some('x'),
            '\u{0323}' => tone = Some('j'),
            '\u{0302}' | '\u{0306}' | '\u{031B}' => shape = Some(d),
            _ => base = Some(d),
        }
    }
    let letters = match (base?, shape) {
        ('đ', None) => "dd",
        ('a', Some('\u{0302}')) => "aa",
        ('e', Some('\u{0302}')) => "ee",
        ('o', Some('\u{0302}')) => "oo",
        ('a', Some('\u{0306}')) => "aw",
        ('o', Some('\u{031B}')) => "ow",
        ('u', Some('\u{031B}')) => "uw",
        ('a', None) if tone.is_some() => "a",
        ('e', None) if tone.is_some() => "e",
        ('i', None) if tone.is_some() => "i",
        ('o', None) if tone.is_some() => "o",
        ('u', None) if tone.is_some() => "u",
        ('y', None) if tone.is_some() => "y",
        _ => return None,
    };
    Some((letters, tone))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jamo(s: &str) -> String {
        let mut out = String::new();
        hangul_jamo(s, |c| out.push(c));
        out
    }

    #[test]
    fn hangul_round_trip() {
        for s in [
            "안녕하세요",
            "국가",
            "닭이",
            "없다",
            "과일",
            "의사",
            "값",
            "가",
        ] {
            assert_eq!(compose_hangul(&jamo(s)), s);
        }
        assert_eq!(jamo("닭"), "ㄷㅏㄹㄱ");
        assert_eq!(compose_hangul("ㅋㅋㅋ"), "ㅋㅋㅋ");
    }

    #[test]
    fn telex_letters() {
        assert_eq!(telex('ệ'), Some(("ee", Some('j'))));
        assert_eq!(telex('đ'), Some(("dd", None)));
        assert_eq!(telex('ư'), Some(("uw", None)));
        assert_eq!(telex('á'), Some(("a", Some('s'))));
        assert_eq!(telex('b'), None);
    }
}
