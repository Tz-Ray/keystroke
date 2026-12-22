//! Every known word as a path of key presses, and the search through them.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::channel::{Channel, Rewrite, MAX_GOT};
use crate::layout::{key_of, Stroke, FOREIGN};
use crate::lm::WordId;

/// Nodes in breadth-first order, so the children of a node are neighbours.
#[derive(Clone, Debug, Default)]
pub struct Trie {
    stroke: Vec<Stroke>,
    first_child: Vec<u32>,
    first_word: Vec<u32>,
    /// Cost of the commonest word at or below each node.
    best: Vec<f32>,
    words: Vec<WordId>,
    /// Where words that follow another without a space begin, if there are any.
    endings: Option<u32>,
    /// Words that the next one follows without a space.
    glue: FxHashSet<WordId>,
}

/// Starts the path of every word that follows another without a space.
pub const ENDING: Stroke = 0x7F;

impl Trie {
    /// `entries` are (presses, word); `cost` is each word's unigram cost.
    pub fn build(
        mut entries: Vec<(Vec<Stroke>, WordId)>,
        cost: impl Fn(WordId) -> f32,
        glue: FxHashSet<WordId>,
    ) -> Self {
        entries.retain(|(s, _)| !matches!(s[..], [] | [ENDING]) && !s.contains(&FOREIGN));
        entries.sort_unstable();
        let mut t = Trie {
            stroke: vec![0],
            ..Trie::default()
        };
        let mut ranges = vec![(0usize, entries.len())];
        let mut depth = 0;
        let mut node = 0;
        while node < ranges.len() {
            let level_end = ranges.len();
            while node < level_end {
                let (lo, hi) = ranges[node];
                t.first_word.push(lo as u32);
                t.first_child.push(ranges.len() as u32);
                let mut i = lo;
                while i < hi && entries[i].0.len() == depth {
                    i += 1;
                }
                while i < hi {
                    let s = entries[i].0[depth];
                    let j = i + entries[i..hi].partition_point(|e| e.0[depth] == s);
                    t.stroke.push(s);
                    ranges.push((i, j));
                    i = j;
                }
                node += 1;
            }
            depth += 1;
        }
        let n = ranges.len();
        t.first_child.push(n as u32);
        // Words that end at a node come first in its range.
        t.best = vec![f32::INFINITY; n];
        let mut ends = vec![0u32; n];
        for i in (0..n).rev() {
            let (lo, hi) = ranges[i];
            let kids = t.children(i as u32);
            let end = if kids.is_empty() {
                hi
            } else {
                ranges[kids.start as usize].0
            };
            ends[i] = end as u32;
            let mut b = f32::INFINITY;
            for e in &entries[lo..end] {
                b = b.min(cost(e.1));
            }
            for k in kids {
                b = b.min(t.best[k as usize]);
            }
            t.best[i] = b;
        }
        t.words = entries.iter().map(|e| e.1).collect();
        // Interleave starts and ends so that one array serves both.
        t.first_word = t
            .first_word
            .iter()
            .zip(&ends)
            .flat_map(|(&a, &b)| [a, b])
            .collect();
        t.endings = t.child(0, ENDING);
        t.glue = glue;
        t
    }

    pub fn len(&self) -> usize {
        self.stroke.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    #[inline]
    fn children(&self, node: u32) -> std::ops::Range<u32> {
        self.first_child[node as usize]..self.first_child[node as usize + 1]
    }

    #[inline]
    fn child(&self, node: u32, s: Stroke) -> Option<u32> {
        let r = self.children(node);
        let kids = &self.stroke[r.start as usize..r.end as usize];
        kids.binary_search(&s).ok().map(|i| r.start + i as u32)
    }

    #[inline]
    fn words_at(&self, node: u32) -> &[WordId] {
        let i = node as usize * 2;
        &self.words[self.first_word[i] as usize..self.first_word[i + 1] as usize]
    }

    /// The words typed by exactly these presses.
    pub fn exact(&self, strokes: &[Stroke]) -> &[WordId] {
        let mut node = 0;
        for &s in strokes {
            match self.child(node, s) {
                Some(c) => node = c,
                None => return &[],
            }
        }
        self.words_at(node)
    }
}

/// Set on a word reached by a path that leaves its accents out.
pub const LAZY: WordId = 1 << 31;

#[derive(Clone, Debug)]
pub struct SearchOptions {
    /// Partial words kept after each press.
    pub beam: usize,
    /// Partial words this much worse than the best are dropped.
    pub width: f32,
    /// How much a common word counts while its end is still unknown.
    pub prior: f32,
    /// Allowance for every finished word, which has paid in full for what
    /// others still have ahead of them. It only guides the search.
    pub split: f32,
    /// Results returned.
    pub keep: usize,
    /// Which way of typing to search under.
    pub regime: usize,
    /// Most words one search may find in a row, when spaces went missing.
    pub max_words: u8,
}

/// Words the presses may have been aimed at, and the search's rough cost.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub words: Vec<WordId>,
    pub cost: f32,
}

#[derive(Clone, Copy)]
struct Partial {
    node: u32,
    /// Finished words before this one: an index into `Scratch::chains`.
    chain: u32,
    /// How many finished words that is.
    done: u8,
    cost: f32,
    rank: f32,
}

impl Partial {
    #[inline]
    fn key(&self) -> u64 {
        (self.chain as u64) << 32 | self.node as u64
    }
}

#[derive(Clone, Copy)]
struct Chain {
    word: WordId,
    before: u32,
    length: u8,
}

struct Layer {
    items: Vec<Partial>,
    at: FxHashMap<u64, u32>,
    best: f32,
}

impl Default for Layer {
    fn default() -> Self {
        Layer {
            items: vec![],
            at: FxHashMap::default(),
            best: f32::INFINITY,
        }
    }
}

impl Layer {
    fn reset(&mut self) {
        self.items.clear();
        self.at.clear();
        self.best = f32::INFINITY;
    }

    /// Adds to a layer still ahead, twins and all.
    #[inline]
    fn push(&mut self, p: Partial, width: f32) {
        if p.rank <= self.best + width {
            self.items.push(p);
            self.best = self.best.min(p.rank);
        }
    }

    /// Keeps the `beam` best and one of every set of twins. Nothing worse than
    /// what is returned may join the layer later.
    fn settle(&mut self, beam: usize, width: f32) -> f32 {
        let mut limit = self.best + width;
        self.items.retain(|p| p.rank <= limit);
        // Few have more than two twins that are any good.
        if self.items.len() > 3 * beam {
            let order = |a: &Partial, b: &Partial| a.rank.total_cmp(&b.rank);
            self.items.select_nth_unstable_by(3 * beam, order);
            self.items.truncate(3 * beam);
        }
        self.items
            .sort_unstable_by(|a, b| a.rank.total_cmp(&b.rank));
        self.at.clear();
        let mut kept = 0;
        for k in 0..self.items.len() {
            let p = self.items[k];
            if let std::collections::hash_map::Entry::Vacant(e) = self.at.entry(p.key()) {
                if kept == beam {
                    limit = limit.min(p.rank);
                    break;
                }
                e.insert(kept as u32);
                self.items[kept] = p;
                kept += 1;
            }
        }
        self.items.truncate(kept);
        limit
    }

    #[inline]
    fn add(&mut self, p: Partial, limit: f32) {
        if p.rank > limit {
            return;
        }
        match self.at.entry(p.key()) {
            std::collections::hash_map::Entry::Occupied(e) => {
                let old = &mut self.items[*e.get() as usize];
                if p.cost < old.cost {
                    *old = p;
                }
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(self.items.len() as u32);
                self.items.push(p);
            }
        }
    }
}

/// Layers in use at once: the current press and as far as one step reaches.
const RING: usize = MAX_GOT + 1;

/// Reusable buffers for [`Trie::search`].
#[derive(Default)]
pub struct Scratch {
    layers: [Layer; RING],
    chains: Vec<Chain>,
    chain_at: FxHashMap<(u32, WordId), u32>,
    found: FxHashMap<u32, f32>,
}

impl Scratch {
    fn chain(&mut self, before: u32, word: WordId) -> u32 {
        if let Some(&c) = self.chain_at.get(&(before, word)) {
            return c;
        }
        let c = self.chains.len() as u32;
        let length = self.chains[before as usize].length + 1;
        self.chains.push(Chain {
            word,
            before,
            length,
        });
        self.chain_at.insert((before, word), c);
        c
    }

    fn words(&self, mut c: u32) -> Vec<WordId> {
        let mut out = vec![];
        while c != 0 {
            out.push(self.chains[c as usize].word);
            c = self.chains[c as usize].before;
        }
        out.reverse();
        out
    }
}

impl Trie {
    /// What these presses were most likely aimed at, best first. Presses may
    /// include spaces; a result may have more or fewer words than that.
    /// `unigram` is the cost of a word on its own.
    pub fn search(
        &self,
        channel: &Channel,
        got: &[Stroke],
        unigram: impl Fn(WordId) -> f32,
        o: &SearchOptions,
        scratch: &mut Scratch,
    ) -> Vec<Found> {
        let t = &channel.regimes[o.regime];
        let space = channel.space;
        let n = got.len();
        let new = |node: u32, (chain, done): (u32, u8), cost: f32| Partial {
            node,
            chain,
            done,
            cost,
            rank: cost + o.prior * self.best[node as usize] - o.split * done as f32,
        };
        for l in &mut scratch.layers {
            l.reset();
        }
        scratch.found.clear();
        scratch.chain_at.clear();
        scratch.chains.clear();
        scratch.chains.push(Chain {
            word: 0,
            before: 0,
            length: 0,
        });
        scratch.layers[0].push(new(0, (0, 0), 0.0), o.width);
        for i in 0..=n {
            let mut here = std::mem::take(&mut scratch.layers[i % RING]);
            let limit = here.settle(o.beam, o.width);
            let habits: Vec<&Rewrite> = channel.rewrites(got, i).collect();
            // Skipped keys stay at the same press, so the list grows as we go.
            let mut k = 0;
            while k < here.items.len() {
                let p = here.items[k];
                k += 1;
                if p.rank > limit {
                    continue;
                }
                let inside = p.node != 0 && Some(p.node) != self.endings;
                let prev = inside.then(|| self.stroke[p.node as usize]);
                let mut keys = 0u64;
                for c in self.children(p.node) {
                    let s = self.stroke[c as usize];
                    if s == ENDING {
                        continue;
                    }
                    keys |= 1 << key_of(s);
                    here.add(
                        new(c, (p.chain, p.done), p.cost + channel.del(t, prev, s)),
                        limit,
                    );
                    if i < n {
                        let cost = p.cost + channel.sub(t, s, got[i]);
                        scratch.layers[(i + 1) % RING]
                            .push(new(c, (p.chain, p.done), cost), o.width);
                    }
                    if i + 1 < n && s == got[i + 1] {
                        if let Some(d) = self.child(c, got[i]) {
                            let cost = p.cost + channel.swap(t, s, got[i]);
                            scratch.layers[(i + 2) % RING]
                                .push(new(d, (p.chain, p.done), cost), o.width);
                        }
                    }
                }
                if i < n {
                    let cost = p.cost + channel.ins(t, prev, None, got[i]);
                    scratch.layers[(i + 1) % RING]
                        .push(new(p.node, (p.chain, p.done), cost), o.width);
                }
                for h in &habits {
                    let next = &mut scratch.layers[(i + h.got.len()) % RING];
                    // The rank can only get worse further down the trie.
                    let cost = channel.least_habit + h.cost;
                    if keys >> key_of(h.want[0]) & 1 == 0
                        || p.rank + cost > next.best + o.width
                        || h.at_start && inside
                    {
                        continue;
                    }
                    let path = h
                        .want
                        .iter()
                        .try_fold(p.node, |node, &s| self.child(node, s));
                    if let Some(c) = path {
                        next.push(new(c, (p.chain, p.done), p.cost + cost), o.width);
                    }
                }
                // The word may end here.
                let ends = self.words_at(p.node);
                if ends.is_empty() || p.cost > limit {
                    continue;
                }
                let more =
                    i > 0 && i < n && scratch.chains[p.chain as usize].length + 1 < o.max_words;
                for &w in ends {
                    let cost = p.cost + unigram(w);
                    if i == n {
                        let c = scratch.chain(p.chain, w);
                        let e = scratch.found.entry(c).or_insert(f32::INFINITY);
                        *e = e.min(cost);
                    } else if more {
                        let missing = cost + channel.del(t, None, space);
                        let typed = cost + channel.sub(t, space, got[i]);
                        let root = o.prior * self.best[0] - o.split * (p.done + 1) as f32;
                        let next = &scratch.layers[(i + 1) % RING];
                        let stay = got[i] != space && missing + root <= limit;
                        let go = typed + root <= next.best + o.width;
                        let glued = self.glue.contains(&(w & !LAZY));
                        if stay || go || glued || self.endings.is_some() {
                            let c = scratch.chain(p.chain, w);
                            if glued {
                                here.add(new(0, (c, p.done + 1), cost), limit);
                            }
                            if let Some(e) = self.endings {
                                here.add(new(e, (c, p.done + 1), cost), limit);
                            }
                            if stay {
                                here.add(new(0, (c, p.done + 1), missing), limit);
                            }
                            if go {
                                scratch.layers[(i + 1) % RING]
                                    .push(new(0, (c, p.done + 1), typed), o.width);
                            }
                        }
                    }
                }
            }
            here.reset();
            scratch.layers[i % RING] = here;
        }
        let mut out: Vec<(u32, f32)> = scratch.found.iter().map(|(&c, &x)| (c, x)).collect();
        out.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        out.truncate(o.keep);
        out.into_iter()
            .map(|(c, cost)| Found {
                words: scratch.words(c),
                cost,
            })
            .collect()
    }
}
