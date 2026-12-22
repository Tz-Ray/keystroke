//! From typed text to intended text: candidates for every stretch of typing,
//! then the likeliest path through them under the language model.

use std::cell::RefCell;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::channel::{Channel, Params};
use crate::layout::{strip_marks, Geometry, Layout, Stroke, FOREIGN};
use crate::lm::{State, WordId};
use crate::model::{Model, BOS, EOS, NUM, SKIP, SPECIALS, UNK};
use crate::text::{self, Chunk, Kind};
use crate::trie::{Scratch, SearchOptions, Trie, LAZY};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub params: Params,
    /// Weight of the language model against the key presses.
    pub lm_weight: f32,
    /// Extra cost of changing a word, and more for one that is a known word.
    pub caution: f32,
    pub caution_known: f32,
    /// Cost of typing a word without its accents.
    pub lazy: f32,
    /// Extra cost of a word that no independent list has.
    pub untrusted: f32,
    /// Cost per character of an unknown word, on top of the character model.
    pub unknown: f32,
    pub beam: usize,
    pub width: f32,
    pub prior: f32,
    pub keep: usize,
    /// Sentence hypotheses kept at every word.
    pub paths: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            params: Params::default(),
            lm_weight: 1.0,
            caution: 0.5,
            caution_known: 1.0,
            lazy: 1.5,
            untrusted: 1.0,
            unknown: 0.0,
            beam: 250,
            width: 14.0,
            prior: 0.6,
            keep: 40,
            paths: 10,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    /// Byte range in the typed text.
    pub start: usize,
    pub end: usize,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Correction {
    pub text: String,
    pub changes: Vec<Change>,
    /// Name of the way of typing that explained the text best.
    pub typing: String,
    /// Total cost, and the cost of assuming that nothing was mistyped.
    pub cost: f32,
    pub literal_cost: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub text: String,
    pub probability: f32,
}

/// One explanation of chunks `from..to`.
struct Arc_ {
    to: usize,
    words: Vec<WordId>,
    /// Costs that do not depend on the way of typing.
    fixed: f32,
    /// Key-press cost under each regime.
    typing: Vec<f32>,
    text: Option<String>,
}

#[derive(Clone, Copy)]
struct Hyp {
    cost: f32,
    state: State,
    back: u32,
    arc: u32,
}

pub struct Engine {
    pub model: Arc<Model>,
    pub layout: Layout,
    pub options: Options,
    channel: Channel,
    trie: Trie,
    scratch: RefCell<Scratch>,
}

impl Engine {
    pub fn new(model: Arc<Model>, geometry: &Geometry, layout: Layout, options: Options) -> Self {
        let channel = Channel::new(options.params.clone(), geometry, &layout);
        let mut entries: Vec<(Vec<Stroke>, WordId)> = Vec::with_capacity(model.words.len());
        for (i, w) in model.words.iter().enumerate().skip(SPECIALS.len()) {
            let s = layout.strokes(w);
            if !w.is_ascii() {
                let plain = strip_marks(w);
                let p = layout.strokes(&plain);
                if p != s {
                    entries.push((p, i as WordId | LAZY));
                }
            }
            entries.push((s, i as WordId));
        }
        let trie = Trie::build(entries, |w| model.lm.unigram(w & !LAZY));
        Engine {
            model,
            layout,
            options,
            channel,
            trie,
            scratch: RefCell::default(),
        }
    }

    /// Cost of a word before its context is known.
    fn word_cost(&self, w: WordId) -> f32 {
        let id = w & !LAZY;
        let mut c = self.options.lm_weight * self.model.lm.unigram(id);
        if w & LAZY != 0 {
            c += self.options.lazy;
        }
        if !self.model.trusted[id as usize] {
            c += self.options.untrusted;
        }
        c
    }

    fn strokes_of(&self, text: &str) -> Vec<Stroke> {
        self.layout.strokes(text)
    }

    /// The typed text taken at face value.
    fn literal(&self, chunk: &Chunk, to: usize) -> Arc_ {
        let hit: Vec<f32> = self.channel.regimes.iter().map(|t| t.hit).collect();
        let n = match chunk.kind {
            Kind::Word => self.strokes_of(&chunk.core).len() as f32,
            _ => 0.0,
        };
        let mut fixed = 0.0;
        let mut words = vec![];
        match chunk.kind {
            Kind::Number => words.push(NUM),
            Kind::Skip => words.push(SKIP),
            Kind::None => {}
            Kind::Word => {
                for part in text::words(&chunk.core) {
                    match self.model.id(part) {
                        Some(w) => {
                            words.push(w);
                            if !self.model.trusted[w as usize] {
                                fixed += self.options.untrusted;
                            }
                        }
                        None => {
                            words.push(UNK);
                            fixed += self.options.lm_weight * self.model.chars.cost(part)
                                + self.options.unknown * part.chars().count() as f32;
                        }
                    }
                }
            }
        }
        Arc_ {
            to,
            words,
            fixed,
            typing: hit.iter().map(|h| h * n).collect(),
            text: None,
        }
    }

    /// Everything chunks `i..j` could have been meant as.
    fn candidates(&self, chunks: &[Chunk], i: usize, j: usize, regime: usize, out: &mut Vec<Arc_>) {
        let o = &self.options;
        let mut got: Vec<Stroke> = vec![];
        for (k, c) in chunks[i..j].iter().enumerate() {
            if k > 0 {
                got.push(self.channel.space);
            }
            got.extend(self.strokes_of(&c.core));
        }
        if got.is_empty() || got.len() > 40 {
            return;
        }
        let search = SearchOptions {
            beam: o.beam,
            width: o.width,
            prior: o.prior,
            keep: o.keep,
            regime,
            max_words: (j - i + 1) as u8,
        };
        let found = self.trie.search(
            &self.channel,
            &got,
            |w| self.word_cost(w),
            &search,
            &mut self.scratch.borrow_mut(),
        );
        let typed: Vec<&str> = chunks[i..j].iter().map(|c| c.core.as_str()).collect();
        let typed = typed.join(" ");
        let known = chunks[i..j]
            .iter()
            .all(|c| self.model.id(&c.core).is_some());
        for f in found {
            let mut want: Vec<Stroke> = vec![];
            let mut fixed = 0.0;
            let mut spelled = String::new();
            for (k, &w) in f.words.iter().enumerate() {
                let id = w & !LAZY;
                let word = self.model.word(id);
                if k > 0 {
                    want.push(self.channel.space);
                    spelled.push(' ');
                }
                spelled.push_str(word);
                if w & LAZY != 0 {
                    want.extend(self.strokes_of(&strip_marks(word)));
                    fixed += o.lazy;
                } else {
                    want.extend(self.strokes_of(word));
                }
                if !self.model.trusted[id as usize] {
                    fixed += o.untrusted;
                }
            }
            if spelled == typed {
                continue; // the literal reading covers it
            }
            // A pair is only worth an arc if the words do not line up one to one
            // with the chunks; otherwise each chunk has its own arcs already.
            if j - i > 1 && f.words.len() == j - i && !moved_space(&typed, &spelled) {
                continue;
            }
            fixed += o.caution + if known { o.caution_known } else { 0.0 };
            let typing = (0..self.channel.regimes.len())
                .map(|r| self.channel.cost(r, &want, &got))
                .collect();
            let words = f.words.iter().map(|w| w & !LAZY).collect();
            out.push(Arc_ {
                to: j,
                words,
                fixed,
                typing,
                text: Some(spelled),
            });
        }
    }

    fn lattice(&self, chunks: &[Chunk]) -> Vec<Vec<Arc_>> {
        let hard = self.channel.regimes.len() - 1;
        let middle = hard.saturating_sub(1);
        let mut out: Vec<Vec<Arc_>> = vec![];
        for (i, c) in chunks.iter().enumerate() {
            let mut arcs = vec![self.literal(c, i + 1)];
            if c.kind == Kind::Word {
                self.candidates(chunks, i, i + 1, middle, &mut arcs);
                if self.model.id(&c.core).is_none() {
                    let mut more = vec![];
                    self.candidates(chunks, i, i + 1, hard, &mut more);
                    more.retain(|m| !arcs.iter().any(|a| a.text == m.text));
                    arcs.append(&mut more);
                }
                if let Some(d) = chunks.get(i + 1) {
                    let joinable = d.kind == Kind::Word && c.trail.is_empty() && d.lead.is_empty();
                    let odd =
                        |c: &Chunk| c.core.chars().count() < 2 || self.model.id(&c.core).is_none();
                    let joined = format!("{}{}", c.core, d.core);
                    if joinable && (odd(c) || odd(d) || self.model.id(&joined).is_some()) {
                        self.candidates(chunks, i, i + 2, middle, &mut arcs);
                    }
                }
            }
            out.push(arcs);
        }
        out
    }

    /// The best path under one way of typing: its cost and its arcs.
    fn best_path(
        &self,
        chunks: &[Chunk],
        arcs: &[Vec<Arc_>],
        regime: usize,
    ) -> (f32, Vec<(usize, usize)>) {
        let o = &self.options;
        let lm = &self.model.lm;
        let n = chunks.len();
        let mut all: Vec<Hyp> = vec![];
        let mut at: Vec<Vec<u32>> = vec![vec![]; n + 1];
        all.push(Hyp {
            cost: 0.0,
            state: lm.start(BOS),
            back: u32::MAX,
            arc: 0,
        });
        at[0].push(0);
        for i in 0..n {
            let mut here = std::mem::take(&mut at[i]);
            here.sort_unstable_by(|&a, &b| all[a as usize].cost.total_cmp(&all[b as usize].cost));
            here.truncate(o.paths);
            for &h in &here {
                let hyp = all[h as usize];
                for (k, a) in arcs[i].iter().enumerate() {
                    let mut state = hyp.state;
                    let mut cost = hyp.cost + a.fixed + a.typing[regime];
                    for &w in &a.words {
                        let (c, s) = lm.step(state, w);
                        cost += o.lm_weight * c;
                        state = s;
                    }
                    if chunks[a.to - 1].ends_sentence || a.to == n {
                        cost += o.lm_weight * lm.step(state, EOS).0;
                        state = lm.start(BOS);
                    }
                    let next = &mut at[a.to];
                    match next.iter().position(|&x| all[x as usize].state == state) {
                        Some(p) => {
                            let x = next[p] as usize;
                            if cost < all[x].cost {
                                next[p] = all.len() as u32;
                                all.push(Hyp {
                                    cost,
                                    state,
                                    back: h,
                                    arc: k as u32,
                                });
                            }
                        }
                        None => {
                            next.push(all.len() as u32);
                            all.push(Hyp {
                                cost,
                                state,
                                back: h,
                                arc: k as u32,
                            });
                        }
                    }
                }
            }
            at[i] = here;
        }
        let end = at[n]
            .iter()
            .min_by(|&&a, &&b| all[a as usize].cost.total_cmp(&all[b as usize].cost));
        let Some(&end) = end else {
            return (f32::INFINITY, vec![]);
        };
        let cost = all[end as usize].cost;
        // Walk back: the start of each arc is where its predecessor ended.
        let mut ids = vec![];
        let mut h = end;
        while all[h as usize].back != u32::MAX {
            ids.push(all[h as usize].arc as usize);
            h = all[h as usize].back;
        }
        ids.reverse();
        let mut path = vec![];
        let mut i = 0;
        for k in ids {
            path.push((i, k));
            i = arcs[i][k].to;
        }
        (cost, path)
    }

    pub fn correct(&self, input: &str) -> Correction {
        let chunks = text::chunks(input, &self.model.lang);
        let arcs = self.lattice(&chunks);
        let mut best = (f32::INFINITY, vec![], 0);
        for (r, regime) in self.options.params.regimes.iter().enumerate() {
            let (cost, path) = self.best_path(&chunks, &arcs, r);
            if cost + regime.prior < best.0 {
                best = (cost + regime.prior, path, r);
            }
        }
        let only_literal: Vec<Vec<Arc_>> = chunks
            .iter()
            .enumerate()
            .map(|(i, c)| vec![self.literal(c, i + 1)])
            .collect();
        let literal_cost =
            self.best_path(&chunks, &only_literal, 0).0 + self.options.params.regimes[0].prior;

        let mut text = String::with_capacity(input.len() + 8);
        let mut changes = vec![];
        let mut done = 0;
        for (i, k) in best.1 {
            let arc = &arcs[i][k];
            let Some(word) = &arc.text else { continue };
            let (first, last) = (&chunks[i], &chunks[arc.to - 1]);
            let (start, end) = (first.core_start, last.core_end);
            let from = &input[start..end];
            let to = text::match_case(from, word, &arc.words, &self.model);
            if to == from {
                continue;
            }
            text.push_str(&input[done..start]);
            text.push_str(&to);
            done = end;
            changes.push(Change {
                start,
                end,
                from: from.to_owned(),
                to,
            });
        }
        text.push_str(&input[done..]);
        Correction {
            text,
            changes,
            typing: self
                .options
                .params
                .regimes
                .get(best.2)
                .map(|r| r.name.clone())
                .unwrap_or_default(),
            cost: best.0,
            literal_cost,
        }
    }

    /// The likeliest meanings of one word between `left` and `right`.
    pub fn suggest(&self, word: &str, left: &str, right: &str, count: usize) -> Vec<Suggestion> {
        let lang = &self.model.lang;
        let mut chunk = text::whole_word(word, lang);
        chunk.kind = Kind::Word;
        let chunks = [chunk];
        let arcs = self.lattice(&chunks);
        let lm = &self.model.lm;
        let ids = |t: &str| -> Vec<WordId> {
            text::chunks(t, lang)
                .iter()
                .flat_map(|c| self.literal(c, 1).words)
                .collect()
        };
        let mut before = lm.start(BOS);
        for w in ids(left) {
            before = lm.step(before, w).1;
        }
        let after: Vec<WordId> = ids(right).into_iter().take(2).collect();
        let mut scored: Vec<(f32, String)> = vec![];
        for a in &arcs[0] {
            let mut state = before;
            let mut cost = a.fixed;
            for &w in a.words.iter().chain(&after) {
                let (c, s) = lm.step(state, w);
                cost += self.options.lm_weight * c;
                state = s;
            }
            let regimes = self.options.params.regimes.iter().zip(&a.typing);
            let p: f32 = regimes
                .map(|(r, t)| (-(cost + t + r.prior) as f64).exp() as f32)
                .sum();
            let text = match &a.text {
                Some(t) => text::match_case(word, t, &a.words, &self.model),
                None => word.to_owned(),
            };
            scored.push((if p > 0.0 { -p.ln() } else { cost + 100.0 }, text));
        }
        scored.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(top) = scored.first().map(|s| s.0) else {
            return vec![];
        };
        let total: f32 = scored.iter().map(|s| (top - s.0).exp()).sum();
        let mut out: Vec<Suggestion> = vec![];
        for (c, text) in scored {
            if !out.iter().any(|s| s.text == text) {
                out.push(Suggestion {
                    text,
                    probability: (top - c).exp() / total,
                });
            }
            if out.len() == count {
                break;
            }
        }
        out
    }

    /// How many words of the text the vocabulary does not have.
    pub fn unknown_words(&self, input: &str) -> usize {
        let chunks = text::chunks(input, &self.model.lang);
        let words = chunks.iter().filter(|c| c.kind == Kind::Word);
        words
            .filter(|c| text::words(&c.core).any(|w| self.model.id(w).is_none()))
            .count()
    }

    /// Whether every character of the text can be typed on this layout.
    pub fn can_type(&self, input: &str) -> bool {
        text::chunks(input, &self.model.lang)
            .iter()
            .all(|c| c.kind != Kind::Word || !self.strokes_of(&c.core).contains(&FOREIGN))
    }
}

/// Whether the words of `b` start elsewhere than those of `a`.
fn moved_space(a: &str, b: &str) -> bool {
    let at = |s: &str| s.split(' ').next().map_or(0, |w| w.chars().count());
    at(a) != at(b)
}
