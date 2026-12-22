//! A trigram language model in compact sorted arrays, and a character model
//! for words outside its vocabulary. Costs are negative natural logs.

use rustc_hash::FxHashMap;

use crate::compose::hangul_jamo;

pub type WordId = u32;
const NONE: u32 = u32::MAX;

/// Costs are stored in bytes: `STEP` nats apart, starting at zero.
pub const STEP: f32 = 0.08;
/// Back-off weights can be above one, so their range starts below zero.
pub const BACKOFF_STEP: f32 = 0.025;
pub const BACKOFF_MIN: f32 = -1.5;

pub fn pack_cost(c: f32) -> u8 {
    (c / STEP).round().clamp(0.0, 255.0) as u8
}

pub fn pack_backoff(c: f32) -> u8 {
    ((c - BACKOFF_MIN) / BACKOFF_STEP).round().clamp(0.0, 255.0) as u8
}

#[inline]
fn cost(b: u8) -> f32 {
    b as f32 * STEP
}

#[inline]
fn backoff(b: u8) -> f32 {
    b as f32 * BACKOFF_STEP + BACKOFF_MIN
}

/// Words sorted within each context; `*_start` has one more entry than there
/// are contexts.
#[derive(Clone, Debug, Default)]
pub struct Lm {
    pub uni: Vec<u8>,
    pub uni_backoff: Vec<u8>,
    pub bi_start: Vec<u32>,
    pub bi_word: Vec<WordId>,
    pub bi: Vec<u8>,
    pub bi_backoff: Vec<u8>,
    pub tri_start: Vec<u32>,
    pub tri_word: Vec<WordId>,
    pub tri: Vec<u8>,
}

/// The last word, and where the last two words sit in the bigram table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub last: WordId,
    pair: u32,
}

fn find(words: &[WordId], start: u32, end: u32, w: WordId) -> Option<u32> {
    let slice = &words[start as usize..end as usize];
    slice.binary_search(&w).ok().map(|i| start + i as u32)
}

impl Lm {
    pub fn start(&self, bos: WordId) -> State {
        State {
            last: bos,
            pair: NONE,
        }
    }

    #[inline]
    pub fn unigram(&self, w: WordId) -> f32 {
        cost(self.uni[w as usize])
    }

    fn bigram_at(&self, a: WordId, b: WordId) -> Option<u32> {
        let a = a as usize;
        find(&self.bi_word, self.bi_start[a], self.bi_start[a + 1], b)
    }

    /// Cost of `w` after `s`, and the state that follows.
    pub fn step(&self, s: State, w: WordId) -> (f32, State) {
        let pair = self.bigram_at(s.last, w);
        let next = State {
            last: w,
            pair: pair.unwrap_or(NONE),
        };
        let mut extra = 0.0;
        if s.pair != NONE {
            let p = s.pair as usize;
            if let Some(t) = find(&self.tri_word, self.tri_start[p], self.tri_start[p + 1], w) {
                return (cost(self.tri[t as usize]), next);
            }
            extra = backoff(self.bi_backoff[p]);
        }
        let c = match pair {
            Some(b) => cost(self.bi[b as usize]),
            None => backoff(self.uni_backoff[s.last as usize]) + self.unigram(w),
        };
        (extra + c, next)
    }

    /// Words seen after this context, with their costs, likeliest context first.
    pub fn followers(&self, s: State, mut each: impl FnMut(WordId, f32)) {
        if s.pair != NONE {
            let p = s.pair as usize;
            for t in self.tri_start[p]..self.tri_start[p + 1] {
                each(self.tri_word[t as usize], cost(self.tri[t as usize]));
            }
        }
        let a = s.last as usize;
        for b in self.bi_start[a]..self.bi_start[a + 1] {
            each(self.bi_word[b as usize], cost(self.bi[b as usize]));
        }
    }
}

/// An interpolated character model of order four, trained on the vocabulary.
/// It says how word-like an unknown string is.
#[derive(Clone, Debug, Default)]
pub struct CharLm {
    pub alphabet: Vec<char>,
    /// (packed history and character) to (cost, back-off).
    pub grams: FxHashMap<u32, (u8, u8)>,
}

const EDGE: u32 = 1;
const OTHER: u32 = 2;
const FIRST: u32 = 3;
const UNSEEN: f32 = 9.0;

impl CharLm {
    fn code(&self, c: char) -> u32 {
        self.alphabet
            .binary_search(&c)
            .map_or(OTHER, |i| FIRST + i as u32)
    }

    /// The character codes of a word, with an edge mark at both ends.
    pub fn codes(&self, word: &str) -> Vec<u32> {
        let mut out = vec![EDGE];
        hangul_jamo(word, |c| out.push(self.code(c)));
        out.push(EDGE);
        out
    }

    pub fn key(gram: &[u32]) -> u32 {
        gram.iter().fold(0, |k, &c| (k << 8) | (c & 0xFF))
    }

    pub fn cost(&self, word: &str) -> f32 {
        let codes = self.codes(word);
        let mut total = 0.0;
        for i in 1..codes.len() {
            let mut from = i.saturating_sub(3);
            let mut extra = 0.0;
            loop {
                if let Some(&(c, _)) = self.grams.get(&Self::key(&codes[from..=i])) {
                    total += extra + cost(c);
                    break;
                }
                if from == i {
                    total += extra + UNSEEN;
                    break;
                }
                if let Some(&(_, b)) = self.grams.get(&Self::key(&codes[from..i])) {
                    extra += backoff(b);
                }
                from += 1;
            }
        }
        total
    }

    /// Trains on (word, weight) pairs with Witten-Bell smoothing.
    pub fn train<'a>(words: impl Iterator<Item = (&'a str, f32)> + Clone) -> Self {
        let mut seen: FxHashMap<char, f32> = FxHashMap::default();
        for (w, n) in words.clone() {
            hangul_jamo(w, |c| *seen.entry(c).or_default() += n);
        }
        let mut alphabet: Vec<(char, f32)> = seen.into_iter().collect();
        alphabet.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        alphabet.truncate(250);
        let mut alphabet: Vec<char> = alphabet.into_iter().map(|p| p.0).collect();
        alphabet.sort_unstable();
        let mut lm = CharLm {
            alphabet,
            grams: FxHashMap::default(),
        };

        // counts[gram], and for each history its total and number of successors
        let mut counts: Vec<FxHashMap<u32, f64>> = vec![FxHashMap::default(); 4];
        for (w, n) in words {
            let codes = lm.codes(w);
            for i in 1..codes.len() {
                for (len, table) in counts.iter_mut().enumerate() {
                    if i >= len {
                        *table.entry(Self::key(&codes[i - len..=i])).or_default() += n as f64;
                    }
                }
            }
        }
        let mut hist: Vec<FxHashMap<u32, (f64, f64)>> = vec![FxHashMap::default(); 4];
        for (len, table) in counts.iter().enumerate() {
            for (&g, &n) in table {
                let h = hist[len].entry(g >> 8).or_default();
                h.0 += n;
                h.1 += 1.0;
            }
        }
        // prob(gram) = (count + types * prob(shorter gram)) / (total + types)
        let mut probs: Vec<FxHashMap<u32, f64>> = vec![FxHashMap::default(); 4];
        let uniform = 1.0 / (lm.alphabet.len() as f64 + FIRST as f64);
        for len in 0..4 {
            let mask = (1u64 << (8 * len)) as u32 - u32::from(len > 0);
            let mask = if len == 0 { 0 } else { mask };
            let mut out = FxHashMap::default();
            for (&g, &n) in &counts[len] {
                let (total, types) = hist[len][&(g >> 8)];
                let lower = if len == 0 {
                    uniform
                } else {
                    probs[len - 1].get(&(g & mask)).copied().unwrap_or(uniform)
                };
                out.insert(g, (n + types * lower) / (total + types));
            }
            probs[len] = out;
        }
        let nl = |x: f64| -(x.max(1e-12).ln()) as f32;
        for (len, table) in probs.iter().enumerate() {
            for (&g, &p) in table {
                // Rare long grams cost space and say little.
                if len == 3 && counts[3][&g] < 6.0 {
                    continue;
                }
                let b = hist
                    .get(len + 1)
                    .and_then(|h| h.get(&g))
                    .map_or(0.0, |&(t, k)| nl(k / (t + k)));
                lm.grams.insert(g, (pack_cost(nl(p)), pack_backoff(b)));
            }
        }
        // Histories that end no gram of their own still need a back-off weight.
        for (len, table) in hist.iter().enumerate().skip(1) {
            for (&h, &(t, k)) in table {
                let _ = len;
                let b = pack_backoff(nl(k / (t + k)));
                lm.grams.entry(h).or_insert((pack_cost(UNSEEN), b));
            }
        }
        lm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_model_prefers_words() {
        let words = [
            "nation", "station", "ration", "action", "motion", "notion", "potion", "lotion",
        ];
        let lm = CharLm::train(words.iter().map(|w| (*w, 10.0)));
        assert!(lm.cost("lation") < lm.cost("qzxvkj"));
        assert!(lm.cost("station") < lm.cost("tstaion"));
    }

    #[test]
    fn backs_off() {
        // a -> b known, everything else backs off to the unigram
        let lm = Lm {
            uni: vec![pack_cost(2.0), pack_cost(1.0)],
            uni_backoff: vec![pack_backoff(0.5), pack_backoff(0.0)],
            bi_start: vec![0, 1, 1],
            bi_word: vec![1],
            bi: vec![pack_cost(0.4)],
            bi_backoff: vec![pack_backoff(0.25)],
            tri_start: vec![0, 1],
            tri_word: vec![0],
            tri: vec![pack_cost(0.16)],
        };
        let s = lm.start(0);
        let (c, s1) = lm.step(s, 1);
        assert!((c - 0.4).abs() < 0.05);
        assert!((lm.step(s1, 0).0 - 0.16).abs() < 0.05);
        assert!((lm.step(s1, 1).0 - 1.25).abs() < 0.06);
        assert!((lm.step(s, 0).0 - 2.5).abs() < 0.06);
    }
}
