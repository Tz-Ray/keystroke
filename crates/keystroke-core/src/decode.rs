//! From typed text to intended text: candidates for every stretch of typing,
//! then the likeliest path through them under the language model.

use std::cell::RefCell;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::channel::{Channel, Params};
use crate::layout::{strip_marks, Geometry, Layout, Stroke, FOREIGN};
use crate::lm::{State, WordId};
use crate::model::{Model, BOS, EOS, NUM, SPECIALS, UNK};
use crate::text::{self, Chunk, Kind, Rules, Shape};
use crate::trie::{Scratch, SearchOptions, Trie, ENDING, LAZY};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub params: Params,
    /// Weight of the language model against the key presses.
    pub lm_weight: f32,
    /// Extra cost of changing a word, and more for one that is a known word.
    pub caution: f32,
    pub caution_known: f32,
    /// Extra cost of changing what looks like a name, or an acronym or coinage.
    pub caution_name: f32,
    pub caution_coined: f32,
    /// Cost of typing a word without its accents.
    pub lazy: f32,
    /// Extra cost of a word that no independent list has.
    pub untrusted: f32,
    /// Cost per character of an unknown word, on top of the character model.
    pub unknown: f32,
    /// Cost of putting words together, in languages that write them as one.
    pub compound: f32,
    /// Cost of taking an unknown word for a missing form of a known one.
    pub form: f32,
    /// Cost of `'s` on a word that is rarely seen with it.
    pub possessive: f32,
    /// What every repetition of an unknown name takes off its cost.
    pub repeated: f32,
    /// Cost per letter of a word with digits in it.
    pub mixed: f32,
    /// Weight of the cost of odd punctuation.
    pub punctuation: f32,
    pub beam: usize,
    pub width: f32,
    pub prior: f32,
    pub split: f32,
    pub keep: usize,
    /// The same three for words that make no sense as they stand.
    pub wide_beam: usize,
    pub wide_width: f32,
    pub wide_keep: usize,
    /// Sentence hypotheses kept at every word.
    pub paths: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            params: Params::default(),
            lm_weight: 1.0,
            caution: 0.65,
            caution_known: 1.0,
            caution_name: 7.1,
            caution_coined: 7.0,
            lazy: 1.5,
            untrusted: 3.9,
            unknown: 0.03,
            compound: 2.0,
            form: 3.0,
            possessive: 4.0,
            repeated: 5.0,
            mixed: 3.0,
            punctuation: 0.77,
            beam: 80,
            width: 10.0,
            prior: 0.6,
            split: 4.0,
            keep: 20,
            wide_beam: 300,
            wide_width: 14.0,
            wide_keep: 40,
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

/// Where a word stands, for [`Engine::suggest`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Context<'a> {
    pub left: &'a str,
    pub right: &'a str,
    /// The way of typing that [`Engine::correct`] settled on. With it, the
    /// sentence is taken as finished and the word that `correct` chose comes
    /// first.
    pub typing: Option<&'a str>,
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
    /// Byte range of the typed text it explains.
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
struct Hyp {
    cost: f32,
    state: State,
    back: u32,
    arc: u32,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

pub struct Engine {
    pub model: Arc<Model>,
    pub layout: Layout,
    pub options: Options,
    pub rules: Rules,
    pub(crate) channel: Channel,
    trie: Arc<Trie>,
}

impl Engine {
    pub fn new(model: Arc<Model>, geometry: &Geometry, layout: Layout, options: Options) -> Self {
        let channel = Channel::new(options.params.clone(), geometry, &layout, &model.habits);
        let rules = Rules::new(&model.lang);
        let mut entries: Vec<(Vec<Stroke>, WordId)> = Vec::with_capacity(model.words.len());
        let mut glue = FxHashSet::default();
        for (i, w) in model.words.iter().enumerate().skip(SPECIALS.len()) {
            let id = i as WordId;
            let first = if rules.glues_before(w) {
                vec![ENDING]
            } else {
                vec![]
            };
            if rules.glues_next(w) {
                glue.insert(id);
            }
            let path = |w: &str| [first.clone(), layout.strokes(w)].concat();
            let spelled = model.spelled(id);
            let s = path(spelled);
            if !w.is_ascii() {
                let p = path(&strip_marks(spelled));
                if p != s {
                    entries.push((p, id | LAZY));
                }
            }
            entries.push((s, id));
        }
        let trie = Trie::build(entries, |w| model.lm.unigram(w & !LAZY), glue);
        Engine {
            model,
            layout,
            options,
            rules,
            channel,
            trie: Arc::new(trie),
        }
    }

    /// The same engine with other options, sharing the big tables.
    pub fn with_options(&self, geometry: &Geometry, options: Options) -> Self {
        Engine {
            model: self.model.clone(),
            layout: self.layout.clone(),
            channel: Channel::new(
                options.params.clone(),
                geometry,
                &self.layout,
                &self.model.habits,
            ),
            options,
            rules: self.rules.clone(),
            trie: self.trie.clone(),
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

    /// The language model's ids for a chunk taken at face value, and what its
    /// unknown words cost.
    fn read(&self, chunk: &Chunk) -> (Vec<WordId>, f32) {
        let o = &self.options;
        let mut ids = vec![];
        let mut cost = 0.0;
        for t in &chunk.tokens {
            if t == text::NUMBER && chunk.kind != Kind::Mixed {
                ids.push(NUM);
            } else if t == text::NUMBER {
                ids.push(NUM);
                let letters = chunk.core.chars().filter(|&c| text::is_letter(c)).count();
                // `mp3` is a name, `r9fblejs` hardly.
                let kind: Vec<bool> = chunk.core.chars().map(text::is_letter).collect();
                let switches = kind.windows(2).filter(|w| w[0] != w[1]).count();
                cost += o.mixed * (letters + switches) as f32;
            } else if chunk.kind == Kind::Skip {
                ids.push(UNK);
            } else if let Some(w) = self.word_of(t) {
                ids.push(w);
                if !self.model.trusted[w as usize] {
                    cost += o.untrusted;
                }
            } else if let Some((stem, ending)) = text::split_stem(t, &self.model) {
                ids.extend([stem, ending]);
            } else {
                let new =
                    o.lm_weight * self.model.chars.cost(t) + o.unknown * t.chars().count() as f32;
                let form = self.model.form(t).map(|c| o.lm_weight * c + o.form);
                let new = form.map_or(new, |c| c.min(new));
                match self.compound(t) {
                    Some((last, rest))
                        if rest + self.word_cost(last) < new + self.word_cost(UNK) =>
                    {
                        ids.push(last);
                        cost += rest;
                    }
                    _ => {
                        ids.push(UNK);
                        cost += new;
                    }
                }
            }
        }
        (ids, cost)
    }

    /// Whether compounds are made with this word. Little words are not, or
    /// every missing space would look like one.
    fn combines(&self, w: WordId) -> bool {
        let id = w & !LAZY;
        let word = self.model.word(id);
        let noun = self.model.usual(id).starts_with(char::is_uppercase);
        let long = if noun { 3 } else { 4 };
        self.model.trusted[id as usize]
            && word.chars().count() >= long
            && (noun || self.model.lm.unigram(id) > 8.0)
    }

    /// An unknown word as a compound of known ones: the last, which decides
    /// how it fits the sentence, and the cost of those before it.
    fn compound(&self, word: &str) -> Option<(WordId, f32)> {
        if !self.rules.compounds {
            return None;
        }
        let cuts: Vec<usize> = word
            .char_indices()
            .map(|(i, _)| i)
            .chain([word.len()])
            .collect();
        // For every cut: the cheapest way there, its last word and what came before.
        let mut best: Vec<Option<(f32, WordId, f32)>> = vec![None; cuts.len()];
        for j in 3..cuts.len() {
            for i in 0..=j - 3 {
                let before = match best[i] {
                    _ if i == 0 => 0.0,
                    Some((cost, _, _)) => cost + self.options.compound,
                    None => continue,
                };
                let part = &word[cuts[i]..cuts[j]];
                let Some(w) = self.model.id(part).filter(|&w| self.combines(w)) else {
                    continue;
                };
                let cost = before + self.word_cost(w);
                if best[j].map_or(true, |b| cost < b.0) {
                    best[j] = Some((cost, w, before));
                }
            }
        }
        best.pop()?.map(|(_, last, before)| (last, before))
    }

    /// A word of the vocabulary, as written here or in another region.
    fn word_of(&self, token: &str) -> Option<WordId> {
        let same = self.model.id(token);
        same.or_else(|| self.rules.twin(token, &self.model))
    }

    fn is_known(&self, chunk: &Chunk) -> bool {
        chunk.tokens.iter().all(|t| {
            self.word_of(t).is_some()
                || text::split_stem(t, &self.model).is_some()
                || self.compound(t).is_some()
                || self
                    .rules
                    .owner(t)
                    .is_some_and(|w| self.model.id(w).is_some())
        })
    }

    fn literal(&self, chunk: &Chunk, to: usize) -> Arc_ {
        let n = match chunk.kind {
            Kind::Skip | Kind::Number => 0.0,
            _ => self.strokes_of(&chunk.core).len() as f32,
        };
        let (words, fixed) = self.read(chunk);
        let typing = self.channel.regimes.iter().map(|t| t.hit * n).collect();
        Arc_ {
            to,
            words,
            fixed,
            typing,
            text: None,
            start: chunk.start,
            end: chunk.end,
        }
    }

    /// How surprising punctuation is where it stands.
    fn punctuation(&self, gap: &str) -> f32 {
        let cost = |c: char| match c {
            ' ' | '\n' | '\t' | '\r' => 0.0,
            ',' | '.' | '?' | '!' | ':' | '…' => 1.0,
            '"' | '(' | ')' | '-' | '\'' | '’' | '‘' | '“' | '”' | '«' | '»' | '–' | '—' => {
                2.0
            }
            ';' | '/' => 4.0,
            _ => 6.0,
        };
        // A comma or a stop belongs to the word before it, not the one after.
        let stop = |c: char| matches!(c, ',' | '.' | ';' | ':');
        let marks = gap.trim_start();
        let misplaced = marks.len() < gap.len() && !marks.is_empty() && marks.chars().all(stop);
        let extra = if misplaced { 4.0 } else { 0.0 };
        self.options.punctuation * (gap.chars().map(cost).sum::<f32>() + extra)
    }

    /// Everything that `input[start..end]`, which covers chunks `i..j`, could
    /// have been meant as.
    #[allow(clippy::too_many_arguments)]
    fn candidates(
        &self,
        input: &str,
        chunks: &[Chunk],
        (i, j): (usize, usize),
        (start, end): (usize, usize),
        regime: usize,
        out: &mut Vec<Arc_>,
    ) {
        let o = &self.options;
        let typed = self.rules.normal(&input[start..end]);
        let got = self.strokes_of(&typed);
        // Letters that this layout does not have, like the `á` of `Payaguá` on a
        // US keyboard, were put there on purpose: hands off.
        let foreign = typed
            .chars()
            .any(|c| text::is_letter(c) && !self.layout.types(c));
        if got.is_empty() || got.len() > 48 || foreign {
            return;
        }
        let presses = self.channel.typed(&got);
        let known = chunks[i..j].iter().all(|c| self.is_known(c));
        // Pairs gain next to nothing from a wide search and cost the most.
        let (beam, width, keep) = if known || j - i > 1 {
            (o.beam, o.width, o.keep)
        } else {
            (o.wide_beam, o.wide_width, o.wide_keep)
        };
        let search = SearchOptions {
            beam,
            width,
            prior: o.prior,
            split: o.split,
            keep,
            regime,
            max_words: (j - i) as u8
                + chunks[i..j]
                    .iter()
                    .map(|c| c.tokens.len())
                    .max()
                    .unwrap_or(1) as u8,
        };
        let found = SCRATCH.with_borrow_mut(|scratch| {
            self.trie
                .search(&self.channel, &got, |w| self.word_cost(w), &search, scratch)
        });
        // Punctuation that turns out to be letters no longer costs anything.
        let before = if i > 0 { chunks[i - 1].end } else { 0 };
        let after = chunks.get(j).map_or(input.len(), |c| c.start);
        let mut absorbed = self.punctuation(&input[before..chunks[i].start])
            - self.punctuation(&input[before..start])
            + self.punctuation(&input[chunks[j - 1].end..after])
            - self.punctuation(&input[end..after]);
        for pair in chunks[i..j].windows(2) {
            absorbed += self.punctuation(&input[pair[0].end..pair[1].start]);
        }
        let shy = |c: &Chunk| match c.shape {
            Shape::Plain => 0.0,
            Shape::First if known => 0.0,
            Shape::First => 0.5 * o.caution_name,
            Shape::Name => o.caution_name,
            Shape::Coined => o.caution_coined,
        };
        let shy = chunks[i..j].iter().map(shy).fold(0.0, f32::max);
        let cores: Vec<&str> = chunks[i..j].iter().map(|c| c.core.as_str()).collect();
        let apart = cores.join(" ");
        // Two words found where one was typed may be a compound as well.
        let both = found.iter().flat_map(|f| {
            let compound = self.rules.compounds
                && j - i == 1
                && f.words.len() > 1
                && f.words.iter().all(|&w| self.combines(w));
            [Some((f, false)), compound.then_some((f, true))]
        });
        for (f, joined) in both.flatten() {
            let mut want: Vec<Stroke> = vec![];
            let mut fixed = -absorbed;
            let mut spelled = String::new();
            let mut glued = true;
            for &w in &f.words {
                let id = w & !LAZY;
                let word = self.model.word(id);
                if !(glued || joined || self.rules.glues_before(word)) {
                    want.push(self.channel.space);
                    spelled.push(' ');
                }
                glued = self.rules.glues_next(word);
                let word = self.model.spelled(id);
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
            if spelled == typed || self.rules.is_regional(&typed, &spelled, known) {
                continue; // the literal reading covers it
            }
            // A pair is only worth an arc if the space moved; otherwise each
            // chunk has its own arcs already.
            if j - i > 1 && !moved_space(&apart, &spelled) {
                continue;
            }
            fixed += shy + o.caution + if known { o.caution_known } else { 0.0 };
            let typing = self.channel.costs(&want, &presses);
            let mut words: Vec<WordId> = f.words.iter().map(|w| w & !LAZY).collect();
            if joined {
                let last = words.pop().unwrap_or(UNK);
                let rest = words.iter().map(|&w| self.word_cost(w) + o.compound);
                fixed += rest.sum::<f32>();
                words = vec![last];
            }
            out.push(Arc_ {
                to: j,
                words,
                fixed,
                typing,
                text: Some(spelled),
                start,
                end,
            });
        }
    }

    fn lattice(&self, input: &str, chunks: &[Chunk]) -> Vec<Vec<Arc_>> {
        let hard = self.channel.regimes.len() - 1;
        let middle = hard.saturating_sub(1);
        let mut out: Vec<Vec<Arc_>> = vec![];
        // Keys next to the letters that rarely stand at the edge of a word.
        let odd = |c: char| matches!(c, ';' | '[' | ']' | '\\' | '/' | '=' | '\'' | '`' | '-');
        let mut names: FxHashMap<&str, usize> = FxHashMap::default();
        for c in chunks.iter().filter(|c| c.shape == Shape::Name) {
            *names.entry(&c.core).or_default() += 1;
        }
        for (i, c) in chunks.iter().enumerate() {
            let mut arcs = vec![self.literal(c, i + 1)];
            // An unknown name that keeps coming back is probably right. Only
            // names: people do repeat `teh`.
            if matches!(c.shape, Shape::Name | Shape::First) && !self.is_known(c) {
                let same = names.get(c.core.as_str()).copied().unwrap_or(0);
                let again = same - usize::from(c.shape == Shape::Name);
                let most = 0.5 * self.options.lm_weight * self.model.chars.cost(&c.core);
                arcs[0].fixed -= (self.options.repeated * again as f32).min(most);
            }
            if matches!(c.kind, Kind::Word | Kind::Mixed) {
                let one = (i, i + 1);
                self.candidates(input, chunks, one, (c.start, c.end), middle, &mut arcs);
                let known = c.kind == Kind::Word && self.is_known(c);
                if !known {
                    let mut more = vec![];
                    self.candidates(input, chunks, one, (c.start, c.end), hard, &mut more);
                    more.retain(|m| !arcs.iter().any(|a| a.text == m.text));
                    arcs.append(&mut more);
                }
                let mark =
                    |k: Option<char>| k.filter(|&k| odd(k) || !known && matches!(k, ',' | '.'));
                // Only a mark with nothing but space beyond it: `wil; go`.
                let edge = |beyond: Option<char>| beyond.map_or(true, char::is_whitespace);
                let mut left = input[..c.start].chars().rev();
                // No comma or stop starts a word, so there it may always be a slip.
                let before = left.next().filter(|&k| odd(k) || matches!(k, ',' | '.'));
                let before = before.filter(|_| edge(left.next()));
                let mut right = input[c.end..].chars();
                let after = mark(right.next()).filter(|_| edge(right.next()));
                let from = c.start - before.map_or(0, char::len_utf8);
                let upto = c.end + after.map_or(0, char::len_utf8);
                if before.is_some() {
                    self.candidates(input, chunks, one, (from, c.end), middle, &mut arcs);
                }
                if after.is_some() {
                    self.candidates(input, chunks, one, (c.start, upto), middle, &mut arcs);
                }
                if let Some(d) = chunks.get(i + 1) {
                    let gap = &input[c.end..d.start];
                    let near = gap.trim().chars().count() <= 1 && gap.chars().count() <= 2;
                    // Tabs, line breaks and fixed spaces are there on purpose.
                    let typed = |k: char| match k.is_whitespace() {
                        true => k == ' ',
                        false => !self.deliberate(k),
                    };
                    let joinable = matches!(d.kind, Kind::Word | Kind::Mixed)
                        && near
                        && gap.chars().all(typed);
                    let suspect = |c: &Chunk| c.core.chars().count() < 2 || !self.is_known(c);
                    let joined = format!("{}{}", c.core, d.core);
                    if joinable && (suspect(c) || suspect(d) || self.model.id(&joined).is_some()) {
                        self.candidates(
                            input,
                            chunks,
                            (i, i + 2),
                            (c.start, d.end),
                            middle,
                            &mut arcs,
                        );
                    }
                }
            }
            self.stretch(input, chunks, i, &mut arcs);
            out.push(arcs);
        }
        out
    }

    /// Whether a mark takes Shift, as in `Q&A`. No slip on the way to a letter
    /// adds that.
    fn deliberate(&self, mark: char) -> bool {
        let shifted = |s: &Stroke| s & 0xC0 != 0;
        !text::is_letter(mark)
            && self
                .strokes_of(mark.encode_utf8(&mut [0; 4]))
                .iter()
                .any(shifted)
    }

    /// Reads all that stands between two spaces as one run of presses, if chunk
    /// `i` is the first of several there: `fom[;exitu` for `complexity`.
    fn stretch(&self, input: &str, chunks: &[Chunk], i: usize, arcs: &mut Vec<Arc_>) {
        let c = &chunks[i];
        let last = if i > 0 { chunks[i - 1].end } else { 0 };
        let gap = input[last..c.start].char_indices();
        let from = match gap.rev().find(|x| x.1.is_whitespace()) {
            Some((k, space)) => last + k + space.len_utf8(),
            None if i > 0 => return,
            None => 0,
        };
        let upto = input[c.end..]
            .find(char::is_whitespace)
            .map_or(input.len(), |k| c.end + k);
        let j = i + chunks[i..].iter().take_while(|d| d.start < upto).count();
        let last = chunks[j - 1].end;
        // Marks that a sentence may well have at the edge of a word.
        let plain = |c: char| {
            matches!(
                c,
                '.' | ',' | '?' | '!' | ':' | '(' | ')' | '"' | '\'' | '…'
            ) || matches!(c, '‘' | '’' | '“' | '”' | '«' | '»' | '„' | '*' | '_')
                || text::is_invisible(c)
        };
        let start = c.start - input[from..c.start].trim_start_matches(plain).len();
        let end = last + input[last..upto].trim_end_matches(plain).len();
        let one_gap = chunks[i..j].windows(2).map(|w| w[1].start - w[0].end);
        let covered = j - i <= 2 && one_gap.max().unwrap_or(0) <= 1;
        let edges = c.start - start + end - last;
        let odd = chunks[i..j].iter().any(|c| {
            c.kind == Kind::Mixed
                || c.kind == Kind::Word && (c.core.chars().count() < 2 || !self.is_known(c))
        });
        let words = chunks[i..j].iter().all(|c| c.kind != Kind::Skip);
        if !words || !odd || covered && edges < 2 || end - start > 48 {
            return;
        }
        if input[start..end].chars().any(|k| self.deliberate(k)) {
            return;
        }
        let hard = self.channel.regimes.len() - 1;
        self.candidates(input, chunks, (i, j), (start, end), hard, arcs);
    }

    /// The best path under one way of typing: its cost and its arcs.
    fn best_path(
        &self,
        chunks: &[Chunk],
        arcs: &[Vec<Arc_>],
        (first_gap, gaps): (f32, &[f32]),
        regime: usize,
    ) -> (f32, Vec<(usize, usize)>) {
        let o = &self.options;
        let lm = &self.model.lm;
        let n = chunks.len();
        let mut all: Vec<Hyp> = vec![];
        let mut at: Vec<Vec<u32>> = vec![vec![]; n + 1];
        all.push(Hyp {
            cost: first_gap,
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
                    let mut cost = hyp.cost + a.fixed + a.typing[regime] + gaps[a.to - 1];
                    for &w in &a.words {
                        if w == NUM && state.last == NUM {
                            continue; // numbers in a row count as one
                        }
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
        let chunks = self.rules.chunks(input);
        let arcs = self.lattice(input, &chunks);
        let next = |i: usize| chunks.get(i + 1).map_or(input.len(), |c| c.start);
        let gaps: Vec<f32> = chunks
            .iter()
            .enumerate()
            .map(|(i, c)| self.punctuation(&input[c.end..next(i)]))
            .collect();
        let first = chunks
            .first()
            .map_or(0.0, |c| self.punctuation(&input[..c.start]));
        let gaps = (first, &gaps[..]);
        let mut best = (f32::INFINITY, vec![], 0);
        for (r, regime) in self.options.params.regimes.iter().enumerate() {
            let (cost, path) = self.best_path(&chunks, &arcs, gaps, r);
            if cost + regime.prior < best.0 {
                best = (cost + regime.prior, path, r);
            }
        }
        let only_literal: Vec<Vec<Arc_>> = chunks
            .iter()
            .enumerate()
            .map(|(i, c)| vec![self.literal(c, i + 1)])
            .collect();
        let literal_cost = self.best_path(&chunks, &only_literal, gaps, 0).0
            + self.options.params.regimes[0].prior;

        let mut text = String::with_capacity(input.len() + 8);
        let mut changes = vec![];
        let mut done = 0;
        for (i, k) in best.1 {
            let arc = &arcs[i][k];
            let Some(word) = &arc.text else { continue };
            let (start, end) = (arc.start, arc.end);
            let from = &input[start..end];
            let to = self.rules.match_case(from, word, &arc.words, &self.model);
            // Two neighbours cannot both claim the mark between them.
            if to == from || start < done {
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

    /// The likeliest meanings of `word` where it stands.
    pub fn suggest(&self, word: &str, context: &Context, count: usize) -> Vec<Suggestion> {
        let Context {
            left,
            right,
            typing,
        } = *context;
        let lm = &self.model.lm;
        let o = &self.options;
        let space = |a: &str, b: &str| {
            let apart = a.is_empty()
                || a.ends_with(char::is_whitespace)
                || b.starts_with(char::is_whitespace);
            if apart {
                ""
            } else {
                " "
            }
        };
        let start = left.len() + space(left, word).len();
        let end = start + word.len();
        let next = if right.is_empty() || right.starts_with(|c: char| !text::is_letter(c)) {
            ""
        } else {
            " "
        };
        let input = format!("{left}{}{word}{next}{right}", space(left, word));
        let mut chunks = self.rules.chunks(&input);
        let mut i = chunks.iter().take_while(|c| c.end <= start).count();
        let mut j = chunks.iter().take_while(|c| c.start < end).count();
        if i >= j || chunks[i].start < start || chunks[j - 1].end > end {
            // Not a word by the rules of the language: take it whole.
            let mut whole = self.rules.whole(word);
            (whole.start, whole.end) = (start, end);
            let after = chunks
                .iter()
                .filter(|c| c.start >= end)
                .cloned()
                .collect::<Vec<_>>();
            chunks.retain(|c| c.end <= start);
            (i, j) = (chunks.len(), chunks.len() + 1);
            chunks.push(whole);
            chunks.extend(after);
        }
        let known = chunks[i..j]
            .iter()
            .all(|c| c.kind == Kind::Word && self.is_known(c));
        let hard = self.channel.regimes.len() - 1;
        let mut arcs = vec![];
        let mut literal = self.literal(&chunks[i], j);
        for c in &chunks[i + 1..j] {
            let more = self.literal(c, j);
            literal.fixed += more.fixed;
            literal.words.extend(more.words);
            literal
                .typing
                .iter_mut()
                .zip(more.typing)
                .for_each(|(a, b)| *a += b);
        }
        arcs.push(literal);
        self.candidates(
            &input,
            &chunks,
            (i, j),
            (start, end),
            hard.saturating_sub(1),
            &mut arcs,
        );
        if !known {
            let mut more = vec![];
            self.candidates(&input, &chunks, (i, j), (start, end), hard, &mut more);
            more.retain(|m| !arcs.iter().any(|a| a.text == m.text));
            arcs.append(&mut more);
        }

        let mut before = lm.start(BOS);
        for c in &chunks[..i] {
            for w in self.read(c).0 {
                before = lm.step(before, w).1;
            }
            if c.ends_sentence {
                before = lm.start(BOS);
            }
        }
        // A trigram model sees two words ahead.
        let mut after: Vec<WordId> = vec![];
        let mut open = !chunks[j - 1].ends_sentence;
        for c in &chunks[j..] {
            if !open || after.len() >= 2 {
                break;
            }
            after.extend(self.read(c).0);
            open = !c.ends_sentence;
        }
        if after.len() < 2 && (!open || typing.is_some()) {
            after.push(EOS);
        }
        after.truncate(2);

        let mut scored: Vec<(f32, String)> = vec![];
        for a in &arcs {
            let mut state = before;
            let mut cost = a.fixed;
            for &w in a.words.iter().chain(&after) {
                let (c, s) = lm.step(state, w);
                cost += o.lm_weight * c;
                state = s;
            }
            let ways = o.params.regimes.iter().zip(&a.typing);
            let ways = ways.filter(|(r, _)| typing.map_or(true, |t| t == r.name));
            let ways: Vec<f32> = ways.map(|(r, t)| cost + t + r.prior).collect();
            let least = ways.iter().copied().fold(f32::INFINITY, f32::min);
            let cost = least - ways.iter().map(|c| (least - c).exp()).sum::<f32>().ln();
            let text = match &a.text {
                Some(t) => self.rules.match_case(word, t, &a.words, &self.model),
                None => word.to_owned(),
            };
            scored.push((cost, text));
        }
        scored.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(top) = scored.first().map(|s| s.0) else {
            return vec![];
        };
        let total: f32 = scored.iter().map(|s| (top - s.0).exp()).sum();
        let mut out: Vec<Suggestion> = vec![];
        for (c, text) in scored {
            let probability = (top - c).exp() / total;
            match out.iter_mut().find(|s| s.text == text) {
                Some(s) => s.probability += probability,
                None => out.push(Suggestion { text, probability }),
            }
        }
        out.truncate(count);
        out
    }

    /// The share of words that the vocabulary does not have.
    pub fn unknown_share(&self, input: &str) -> f32 {
        let chunks = self.rules.chunks(input);
        let words = chunks
            .iter()
            .filter(|c| matches!(c.kind, Kind::Word | Kind::Mixed))
            .count();
        self.unknown_words(input) as f32 / words.max(1) as f32
    }

    /// The share of a text that is no plain known word. Read with the wrong
    /// keys, a word may come out as what looks like a path or a file name.
    pub fn nonsense_share(&self, input: &str) -> f32 {
        let chunks = self.rules.chunks(input);
        let odd = |c: &&Chunk| match c.kind {
            Kind::Word => !self.is_known(c),
            Kind::Mixed | Kind::Skip => true,
            Kind::Number => false,
        };
        chunks.iter().filter(odd).count() as f32 / chunks.len().max(1) as f32
    }

    /// How many words of the text the vocabulary does not have.
    pub fn unknown_words(&self, input: &str) -> usize {
        let chunks = self.rules.chunks(input);
        chunks
            .iter()
            .filter(|c| c.kind == Kind::Word && !self.is_known(c))
            .count()
    }

    /// Whether every word of the text can be typed on this layout.
    pub fn can_type(&self, input: &str) -> bool {
        let chunks = self.rules.chunks(input);
        chunks
            .iter()
            .all(|c| c.kind != Kind::Word || !self.strokes_of(&c.core).contains(&FOREIGN))
    }
}

/// Whether the words of `b` start elsewhere than those of `a`.
fn moved_space(a: &str, b: &str) -> bool {
    let at = |s: &str| s.split(' ').next().map_or(0, |w| w.chars().count());
    at(a) != at(b)
}
