//! Which endings the words of a language take. No vocabulary holds every form
//! of every word. If it has `boynuzları`, `boynuzlarını` and `boynuzlarından`,
//! then `boynuzlarında` is one more form and not a slip.

use rustc_hash::FxHashMap;

use crate::lm::{pack_cost, STEP};

const LONGEST: usize = 6;
const SHORTEST_STEM: usize = 3;
/// How many endings are kept.
const KEPT: usize = 400;
/// A stem with more endings than this is just how many words begin.
const TOO_MANY: usize = 60;
/// Other forms of the word that must be known.
const EVIDENCE: usize = 2;

#[derive(Clone, Debug, Default)]
pub struct Endings {
    /// Commonest first. The empty one is among them.
    pub list: Vec<String>,
    /// `cost[a * n + b]`: how surprising ending `b` is on a stem that takes `a`.
    pub cost: Vec<u8>,
    /// Cost of picking one stem among all.
    pub stem: u8,
}

/// Every way to cut a word into a stem and an ending.
fn cuts(word: &str) -> impl Iterator<Item = (&str, &str)> {
    let n = word.chars().count();
    let ends = word
        .char_indices()
        .map(|(i, _)| i)
        .chain([word.len()])
        .enumerate()
        .filter(move |&(k, _)| k >= SHORTEST_STEM && n - k <= LONGEST);
    ends.map(|(_, i)| word.split_at(i))
}

impl Endings {
    pub fn learn<'a>(words: impl Iterator<Item = &'a str>) -> Self {
        let mut stems: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
        for w in words.filter(|w| w.chars().all(char::is_alphabetic)) {
            for (stem, ending) in cuts(w) {
                stems.entry(stem).or_default().push(ending);
            }
        }
        stems.retain(|_, e| e.len() > 1 && e.len() <= TOO_MANY);
        let mut count: FxHashMap<&str, usize> = FxHashMap::default();
        for e in stems.values().flatten() {
            *count.entry(e).or_default() += 1;
        }
        let mut list: Vec<(&str, usize)> = count.into_iter().collect();
        list.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        list.truncate(KEPT);
        let n = list.len();
        let place: FxHashMap<&str, usize> =
            list.iter().enumerate().map(|(i, e)| (e.0, i)).collect();
        let mut both = vec![0u32; n * n];
        let mut used = 0usize;
        for e in stems.values() {
            let ids: Vec<usize> = e.iter().filter_map(|x| place.get(x).copied()).collect();
            if ids.len() > 1 {
                used += 1;
                for &a in &ids {
                    for &b in &ids {
                        both[a * n + b] += 1;
                    }
                }
            }
        }
        let cost = (0..n * n)
            .map(|i| {
                let of = both[i / n * (n + 1)]; // stems that take the first one
                pack_cost(-((both[i] as f32 + 0.02) / (of as f32 + 1.0)).ln())
            })
            .collect();
        Endings {
            list: list.into_iter().map(|e| e.0.to_owned()).collect(),
            cost,
            stem: pack_cost((used.max(1) as f32).ln()),
        }
    }

    /// What it costs to take `word` for a form that the vocabulary lacks, if
    /// enough other forms of it are `known`.
    pub fn form(&self, word: &str, known: impl Fn(&str) -> bool) -> Option<f32> {
        let n = self.list.len();
        let mut best: Option<f32> = None;
        let mut other = String::new();
        for (stem, ending) in cuts(word) {
            let Some(b) = self.list.iter().position(|e| e == ending) else {
                continue;
            };
            let (mut seen, mut sum) = (0, 0.0);
            for (a, e) in self.list.iter().enumerate().filter(|&(a, _)| a != b) {
                other.clear();
                other.push_str(stem);
                other.push_str(e);
                if known(&other) {
                    seen += 1;
                    sum += f32::from(self.cost[a * n + b]) * STEP;
                }
            }
            if seen >= EVIDENCE {
                let c = f32::from(self.stem) * STEP + sum / seen as f32;
                best = Some(best.map_or(c, |x| x.min(c)));
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_form_is_not_a_slip() {
        let stems = [
            "walk", "talk", "jump", "play", "rain", "look", "turn", "help",
        ];
        let mut words: Vec<String> = vec![];
        for s in stems {
            words.extend(["", "s", "ed", "ing", "er"].map(|e| format!("{s}{e}")));
        }
        words.retain(|w| w != "walked");
        let e = Endings::learn(words.iter().map(String::as_str));
        let known = |w: &str| words.iter().any(|x| x == w);
        let right = e.form("walked", known).unwrap();
        assert!(e.form("walkng", known).map_or(true, |c| c > right + 2.0));
        assert!(e.form("wlaked", known).is_none());
    }
}
