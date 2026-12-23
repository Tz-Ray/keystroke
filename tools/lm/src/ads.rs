//! Leaves out web pages that advertise sex or gambling. Such pages repeat a
//! few words so often that, in some languages, those words end up among the
//! commonest ones, and a corrector would then prefer them.

/// Words that count when they start like this.
const STARTS: &[&str] = &[
    "porno", "pornô", "pornst", "pornhub", "pornf", "porrfilm", "xxx", "escort", "eskort", "erotic", "erotik", "erotis",
    "erótic", "érotiq", "sexcam", "sexchat", "sexdat", "sexfilm", "sexkontakt", "blowjob", "dildo", "hentai", "swinger",
    "viagra", "cialis", "casino", "kasino", "kasyn", "cazino", "bahis", "thaimassage", "порн", "эскорт", "ескорт",
    "казино", "эротич", "еротич", "проститут", "πορν", "καζίνο", "카지노", "바카라", "야동", "출장안마", "출장마사지",
    "출장샵", "토토사이트", "먹튀",
];
/// Words that count only as they are: a longer word may be a leek or a town.
const WHOLE: &[&str] = &["porn", "porr", "milf", "milfs"];
/// Pairs of words (Vietnamese writes a space between syllables).
const PAIRS: &[(&str, &str)] = &[("nhà", "cái"), ("cá", "cược"), ("cá", "độ")];

/// At least this many such words, and one in this many words of the page.
const FEWEST: usize = 3;
const ONE_IN: usize = 200;

pub fn is_ad(page: &str) -> bool {
    let (mut hits, mut words) = (0, 0);
    let mut before = String::new();
    let mut word = String::new();
    for w in page.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        words += 1;
        word.clear();
        // Longer than any entry above is long enough.
        word.extend(w.chars().take(12).flat_map(char::to_lowercase));
        hits += (STARTS.iter().any(|s| word.starts_with(s))
            || WHOLE.contains(&word.as_str())
            || PAIRS.iter().any(|(a, b)| *b == word && *a == before)) as usize;
        std::mem::swap(&mut before, &mut word);
    }
    hits >= FEWEST && hits * ONE_IN >= words
}

#[cfg(test)]
mod tests {
    use super::is_ad;

    #[test]
    fn drops_advertising_and_keeps_the_rest() {
        assert!(is_ad("Porno, porno och porr på Escort.example"));
        assert!(is_ad("Nhà cái uy tín, cá cược bóng đá, nhà cái mới"));
        assert!(!is_ad("The casino closed in 1990. The town is quieter now."));
        assert!(!is_ad("Porri, porri e ancora porri: la zuppa di porri"));
        assert!(!is_ad("Pornic, Pornic et Pornichet sont sur la côte. Milford, Milford, Milford."));
        let essay = "casino ".repeat(3) + &"word ".repeat(600);
        assert!(!is_ad(&essay));
    }
}
