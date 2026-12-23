//! One language in one file: vocabulary, language model, character model.
//!
//! Layout: magic, then sections of varints and byte arrays. Word lists are
//! sorted and front-coded; ids inside each context are stored as gaps.

use rustc_hash::FxHashMap;

use crate::channel::Habit;
use crate::endings::Endings;
use crate::layout::{err, Result};
use crate::lm::{pack_backoff, pack_cost, CharLm, Lm, WordId, STEP};

const MAGIC: &[u8; 8] = b"KSMODEL1";

pub const UNK: WordId = 0;
pub const BOS: WordId = 1;
pub const EOS: WordId = 2;
pub const NUM: WordId = 3;
pub const SPECIALS: [&str; 4] = ["<unk>", "<s>", "</s>", "<num>"];

/// Cost of a word the typist added: that of a word used 20 times in a million.
const PERSONAL: f32 = 10.8;

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub lang: String,
    /// Attribution and provenance, shown by `keystroke notices`.
    pub notice: String,
    /// Lowercase words by id, specials first, then by falling count.
    pub words: Vec<String>,
    /// Usual casing where it is not all lowercase: `london` to `London`.
    pub surface: FxHashMap<WordId, String>,
    /// Whether an independent word list has the word too.
    pub trusted: Vec<bool>,
    pub lm: Lm,
    pub chars: CharLm,
    /// How people misspell this language.
    pub habits: Vec<Habit>,
    /// Which endings go together.
    pub endings: Endings,
    pub ids: FxHashMap<String, WordId>,
}

fn put(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        match self
            .at
            .checked_add(n)
            .and_then(|end| self.data.get(self.at..end))
        {
            Some(b) => {
                self.at += n;
                Ok(b)
            }
            None => err("model: file is cut short"),
        }
    }

    fn int(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.bytes(1)?[0];
            v |= ((b & 0x7F) as u64) << shift;
            if b < 0x80 {
                return Ok(v);
            }
        }
        err("model: bad number")
    }

    /// A length, checked against what is left so that a bad file cannot ask
    /// for absurd amounts of memory.
    fn count(&mut self) -> Result<usize> {
        let n = self.int()? as usize;
        if n > (self.data.len() - self.at).saturating_mul(8) {
            return err("model: bad length");
        }
        Ok(n)
    }

    fn string(&mut self) -> Result<String> {
        let n = self.count()?;
        match std::str::from_utf8(self.bytes(n)?) {
            Ok(s) => Ok(s.to_owned()),
            Err(_) => err("model: bad text"),
        }
    }
}

/// Group sizes, then the ids of each group as gaps.
fn put_groups(out: &mut Vec<u8>, start: &[u32], words: &[WordId]) {
    put(out, start.len() as u64 - 1);
    put(out, words.len() as u64);
    for g in start.windows(2) {
        put(out, (g[1] - g[0]) as u64);
    }
    for g in start.windows(2) {
        let mut last = 0;
        for &w in &words[g[0] as usize..g[1] as usize] {
            put(out, (w - last) as u64);
            last = w;
        }
    }
}

fn read_groups(r: &mut Reader, limit: usize) -> Result<(Vec<u32>, Vec<WordId>)> {
    let groups = r.count()?;
    let total = r.count()?;
    let mut start = Vec::with_capacity(groups + 1);
    let mut at = 0u64;
    start.push(0);
    for _ in 0..groups {
        at = at.saturating_add(r.int()?);
        if at > total as u64 {
            return err("model: groups do not add up");
        }
        start.push(at as u32);
    }
    if at != total as u64 {
        return err("model: groups do not add up");
    }
    let mut words = Vec::with_capacity(total);
    for g in 0..groups {
        let mut last = 0u64;
        for _ in start[g]..start[g + 1] {
            last = last.saturating_add(r.int()?);
            if last >= limit as u64 {
                return err("model: unknown word id");
            }
            words.push(last as u32);
        }
    }
    Ok((start, words))
}

impl Model {
    /// A model without context, from word counts alone.
    pub fn from_counts(lang: &str, counts: &[(&str, f32)]) -> Self {
        let mut m = Model {
            lang: lang.into(),
            ..Model::default()
        };
        let total: f32 = counts.iter().map(|c| c.1).sum::<f32>() * 1.1;
        let special = [0.01, 1e-6, 0.05, 0.01];
        m.words = SPECIALS.iter().map(|s| s.to_string()).collect();
        m.words.extend(counts.iter().map(|c| c.0.to_owned()));
        let p = special
            .into_iter()
            .chain(counts.iter().map(|c| c.1 / total));
        m.lm.uni = p.map(|p| pack_cost(-p.ln())).collect();
        let n = m.words.len();
        m.trusted = vec![true; n];
        m.lm.uni_backoff = vec![pack_backoff(0.0); n];
        m.lm.bi_start = vec![0; n + 1];
        m.lm.tri_start = vec![0];
        m.chars = CharLm::train(counts.iter().map(|c| (c.0, (c.1 + 1.0).ln().max(1.0))));
        m.index();
        m
    }

    pub fn index(&mut self) {
        self.ids = self
            .words
            .iter()
            .enumerate()
            .map(|(i, w)| (w.clone(), i as u32))
            .collect();
    }

    pub fn id(&self, word: &str) -> Option<WordId> {
        self.ids
            .get(word)
            .copied()
            .filter(|&w| w as usize >= SPECIALS.len())
    }

    /// Adds a word that the typist uses, or stands by one that is already
    /// there. `written` is the word with its usual capitals.
    pub fn learn(&mut self, word: &str, written: &str) {
        let cost = pack_cost(PERSONAL);
        let w = self.id(word).unwrap_or_else(|| {
            let w = self.words.len() as WordId;
            self.words.push(word.into());
            self.ids.insert(word.into(), w);
            self.trusted.push(true);
            self.lm.uni.push(cost);
            self.lm.uni_backoff.push(pack_backoff(0.0));
            // Nothing is known about what follows it.
            let end = self.lm.bi_start.last().copied().unwrap_or(0);
            self.lm.bi_start.push(end);
            w
        });
        self.trusted[w as usize] = true;
        let known = &mut self.lm.uni[w as usize];
        *known = cost.min(*known);
        if written != word {
            self.surface.insert(w, written.into());
        }
    }

    /// What it costs to take an unknown word for a form that is missing here.
    pub fn form(&self, word: &str) -> Option<f32> {
        let known = |w: &str| self.id(w).is_some_and(|w| self.trusted[w as usize]);
        self.endings.form(word, known)
    }

    pub fn word(&self, w: WordId) -> &str {
        &self.words[w as usize]
    }

    /// How the word is usually written.
    pub fn usual(&self, w: WordId) -> &str {
        self.surface.get(&w).map_or(&self.words[w as usize], |s| s)
    }

    /// The word as it appears in text: Korean endings lose their `+`.
    pub fn spelled(&self, w: WordId) -> &str {
        let s = self.word(w);
        s.strip_prefix('+').unwrap_or(s)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        put_str(&mut out, &self.lang);
        put_str(&mut out, &self.notice);
        // Words in alphabetical order, each with its id: shared prefixes once.
        let mut order: Vec<WordId> = (0..self.words.len() as u32).collect();
        order.sort_unstable_by(|&a, &b| self.word(a).cmp(self.word(b)));
        put(&mut out, order.len() as u64);
        let mut last = "";
        for &w in &order {
            let s = self.word(w);
            let mut same = last
                .bytes()
                .zip(s.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            while !s.is_char_boundary(same) {
                same -= 1;
            }
            put(&mut out, same as u64);
            put_str(&mut out, &s[same..]);
            put(
                &mut out,
                (w as u64) << 1 | u64::from(self.trusted[w as usize]),
            );
            last = s;
        }
        let mut surface: Vec<_> = self.surface.iter().collect();
        surface.sort_unstable();
        put(&mut out, surface.len() as u64);
        for (&w, s) in surface {
            put(&mut out, w as u64);
            put_str(&mut out, s);
        }
        let lm = &self.lm;
        out.extend_from_slice(&lm.uni);
        out.extend_from_slice(&lm.uni_backoff);
        put_groups(&mut out, &lm.bi_start, &lm.bi_word);
        out.extend_from_slice(&lm.bi);
        out.extend_from_slice(&lm.bi_backoff);
        put_groups(&mut out, &lm.tri_start, &lm.tri_word);
        out.extend_from_slice(&lm.tri);
        let alphabet: String = self.chars.alphabet.iter().collect();
        put_str(&mut out, &alphabet);
        let mut grams: Vec<_> = self.chars.grams.iter().map(|(&k, &v)| (k, v)).collect();
        grams.sort_unstable();
        put(&mut out, grams.len() as u64);
        let mut last = 0;
        for (k, (c, b)) in grams {
            put(&mut out, (k - last) as u64);
            out.extend_from_slice(&[c, b]);
            last = k;
        }
        put(&mut out, self.habits.len() as u64);
        for h in &self.habits {
            put_str(&mut out, &h.want);
            put_str(&mut out, &h.got);
            out.push(pack_cost(h.cost));
        }
        put(&mut out, self.endings.list.len() as u64);
        for e in &self.endings.list {
            put_str(&mut out, e);
        }
        out.extend_from_slice(&self.endings.cost);
        out.push(self.endings.stem);
        out
    }

    /// What a model file says about its sources, without loading it.
    pub fn notice_of(data: &[u8]) -> Result<String> {
        let mut r = Reader { data, at: 0 };
        if r.bytes(8).ok() != Some(MAGIC) {
            return err("not a Keystroke model file");
        }
        r.string()?;
        r.string()
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        let mut r = Reader { data, at: 0 };
        if r.bytes(8).ok() != Some(MAGIC) {
            return err("not a Keystroke model file");
        }
        let mut m = Model {
            lang: r.string()?,
            notice: r.string()?,
            ..Model::default()
        };
        let n = r.count()?;
        m.words = vec![String::new(); n];
        m.trusted = vec![false; n];
        let mut last = String::new();
        for _ in 0..n {
            let same = r.int()? as usize;
            if !last.is_char_boundary(same) {
                return err("model: bad word list");
            }
            last.truncate(same);
            last.push_str(&r.string()?);
            let v = r.int()?;
            let w = (v >> 1) as usize;
            if w >= n {
                return err("model: unknown word id");
            }
            m.words[w] = last.clone();
            m.trusted[w] = v & 1 == 1;
        }
        if n < SPECIALS.len() || m.words[..SPECIALS.len()] != SPECIALS {
            return err("model: the special words are missing");
        }
        for _ in 0..r.count()? {
            let w = r.int()? as u32;
            m.surface.insert(w, r.string()?);
        }
        let lm = &mut m.lm;
        lm.uni = r.bytes(n)?.to_vec();
        lm.uni_backoff = r.bytes(n)?.to_vec();
        (lm.bi_start, lm.bi_word) = read_groups(&mut r, n)?;
        let bi = lm.bi_word.len();
        lm.bi = r.bytes(bi)?.to_vec();
        lm.bi_backoff = r.bytes(bi)?.to_vec();
        (lm.tri_start, lm.tri_word) = read_groups(&mut r, n)?;
        lm.tri = r.bytes(lm.tri_word.len())?.to_vec();
        if lm.bi_start.len() != n + 1 || lm.tri_start.len() != bi + 1 {
            return err("model: tables do not match");
        }
        m.chars.alphabet = r.string()?.chars().collect();
        let mut key = 0u64;
        for _ in 0..r.count()? {
            key = key.saturating_add(r.int()?);
            let v = r.bytes(2)?;
            m.chars.grams.insert(key as u32, (v[0], v[1]));
        }
        for _ in 0..r.count()? {
            let (want, got) = (r.string()?, r.string()?);
            m.habits.push(Habit {
                want,
                got,
                cost: f32::from(r.bytes(1)?[0]) * STEP,
            });
        }
        let kinds = r.count()?;
        for _ in 0..kinds {
            m.endings.list.push(r.string()?);
        }
        m.endings.cost = r.bytes(kinds.saturating_mul(kinds))?.to_vec();
        m.endings.stem = r.bytes(1)?[0];
        m.index();
        Ok(m)
    }
}
