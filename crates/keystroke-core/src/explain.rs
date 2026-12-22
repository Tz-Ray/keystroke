//! Why a word was read the way it was: which press was meant for which key.

use serde::Serialize;

use crate::channel::{Channel, Tables};
use crate::corrector::{reread, Corrector, Reading};
use crate::decode::{Change, Engine};
use crate::layout::{err, key_of, strip_marks, Geometry, Hand, Layout, Result, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// The press landed on the key it was meant for.
    Hit,
    /// The press landed on another key.
    Slip,
    /// A key that should have been pressed and was not.
    Skip,
    /// A press that was not meant at all.
    Extra,
    /// Two keys pressed in the wrong order. Comes as two steps in a row.
    Swap,
}

/// One press, one missing press, or one half of a swap. Keys are named by
/// their W3C `KeyboardEvent.code`, as in `data/geometry.json`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    pub kind: StepKind,
    /// The key that went down. `None` for a skipped key, and for a character
    /// that the layout cannot type.
    pub pressed: Option<String>,
    /// The key that was meant. `None` for an extra press.
    pub meant: Option<String>,
    /// Whether it belongs to a common misspelling rather than to a miss.
    pub habit: bool,
    /// What the step costs, in nats.
    pub cost: f32,
}

/// Lines up `typed`, written with the layout `typed_on` switched on, with the
/// presses that `meant` takes on the engine's layout.
pub fn explain(
    engine: &Engine,
    geometry: &Geometry,
    typed_on: &Layout,
    typed: &str,
    meant: &str,
) -> Vec<Step> {
    let got = typed_on.strokes(&engine.rules.normal(typed));
    let meant = engine.rules.normal(meant);
    let accented = engine.layout.strokes(&meant);
    let plain = engine.layout.strokes(&strip_marks(&meant));
    let mut readings = vec![(accented, 0.0)];
    if plain != readings[0].0 {
        readings.push((plain, engine.options.lazy));
    }
    let channel = &engine.channel;
    let mut best: Option<(f32, Vec<Aligned>)> = None;
    for (want, extra) in &readings {
        for (tables, regime) in channel.regimes.iter().zip(&channel.params.regimes) {
            let (cost, steps) = align(channel, tables, want, &got);
            let cost = cost + extra + regime.prior;
            if best.as_ref().map_or(true, |b| cost < b.0) {
                best = Some((cost, steps));
            }
        }
    }
    let name = |s: Option<Stroke>| s.and_then(|s| geometry.names.get(key_of(s)).cloned());
    best.map_or(vec![], |b| b.1)
        .into_iter()
        .map(|a| Step {
            kind: a.kind,
            pressed: name(a.got),
            meant: name(a.want),
            habit: a.habit,
            cost: a.cost,
        })
        .collect()
}

struct Aligned {
    kind: StepKind,
    want: Option<Stroke>,
    got: Option<Stroke>,
    habit: bool,
    cost: f32,
}

/// The path behind [`Channel::cost`].
fn align(ch: &Channel, t: &Tables, want: &[Stroke], got: &[Stroke]) -> (f32, Vec<Aligned>) {
    let (n, m) = (want.len(), got.len());
    let w = m + 1;
    let edge = |i: usize| i == 0 || i >= n || want[i - 1] == ch.space || want[i] == ch.space;
    // The cost of every state, and the last move to it: its kind (none for a
    // habit), and how many keys and presses it takes.
    let mut table = vec![(f32::INFINITY, None, 0, 0); (n + 1) * w];
    table[0].0 = 0.0;
    for i in 0..=n {
        for j in 0..=m {
            let mut best = table[i * w + j];
            let mut offer = |c: f32, kind, di: usize, dj: usize| {
                let c = table[(i - di) * w + j - dj].0 + c;
                if c < best.0 {
                    best = (c, Some(kind), di, dj);
                }
            };
            if i > 0 && j > 0 {
                let kind = if key_of(want[i - 1]) == key_of(got[j - 1]) {
                    StepKind::Hit
                } else {
                    StepKind::Slip
                };
                offer(ch.sub(t, want[i - 1], got[j - 1]), kind, 1, 1);
            }
            if i > 1 && j > 1 && want[i - 1] == got[j - 2] && want[i - 2] == got[j - 1] {
                offer(ch.swap(t, want[i - 2], want[i - 1]), StepKind::Swap, 2, 2);
            }
            if i > 0 {
                let prev = (i > 1).then(|| want[i - 2]);
                offer(ch.del(t, prev, want[i - 1]), StepKind::Skip, 1, 0);
            }
            if j > 0 {
                let prev = (i > 0).then(|| want[i - 1]);
                let next = (i < n).then(|| want[i]);
                offer(ch.ins(t, prev, next, got[j - 1]), StepKind::Extra, 0, 1);
            }
            table[i * w + j] = best;
            for h in ch.rewrites(got, j) {
                let (di, dj) = (h.want.len(), h.got.len());
                if want[i..].starts_with(&h.want)
                    && (!h.at_start || edge(i))
                    && (!h.at_end || edge(i + di))
                {
                    let to = &mut table[(i + di) * w + j + dj];
                    let cost = best.0 + t.habit + h.cost;
                    if cost < to.0 {
                        *to = (cost, None, di, dj);
                    }
                }
            }
        }
    }
    let mut moves = vec![];
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        let (cost, kind, di, dj) = table[i * w + j];
        i -= di;
        j -= dj;
        let cost = cost - table[i * w + j].0;
        moves.push((kind, cost, &want[i..i + di], &got[j..j + dj]));
    }
    let mut steps = vec![];
    for (kind, cost, want, got) in moves.into_iter().rev() {
        match kind {
            Some(kind) => {
                let each = cost / want.len().max(got.len()) as f32;
                steps.extend((0..want.len().max(got.len())).map(|k| Aligned {
                    kind,
                    want: want.get(k).copied(),
                    got: got.get(k).copied(),
                    habit: false,
                    cost: each,
                }));
            }
            None => steps.extend(habit(cost, want, got)),
        }
    }
    (table[n * w + m].0, steps)
}

/// Takes a misspelling apart into single presses.
fn habit(cost: f32, want: &[Stroke], got: &[Stroke]) -> Vec<Aligned> {
    let shorter = want.len().min(got.len());
    let same = |(a, b): &(&Stroke, &Stroke)| a == b;
    let before = want.iter().zip(got).take_while(same).count();
    let ends = want.iter().rev().zip(got.iter().rev());
    let after = ends.take(shorter - before).take_while(same).count();
    // What differs stands between what both sides share.
    let (a, b) = (want.len() - after, got.len() - after);
    let step = |kind, want, got, cost| Aligned {
        kind,
        want,
        got,
        habit: true,
        cost,
    };
    let hit = |&s: &Stroke| step(StepKind::Hit, Some(s), Some(s), 0.0);
    let swapped =
        matches!((&want[before..a], &got[before..b]), ([x, y], [z, w]) if x == w && y == z);
    let each = cost / (a.max(b) - before).max(1) as f32;
    let mut out: Vec<Aligned> = want[..before].iter().map(hit).collect();
    out.extend((before..a.max(b)).map(|k| {
        let (want, got) = (want[..a].get(k).copied(), got[..b].get(k).copied());
        let kind = match (want, got) {
            _ if swapped => StepKind::Swap,
            (Some(x), Some(y)) if x == y => StepKind::Hit,
            (_, None) => StepKind::Skip,
            (None, _) => StepKind::Extra,
            _ => StepKind::Slip,
        };
        step(kind, want, got, each)
    }));
    out.extend(want[a..].iter().map(hit));
    out
}

/// One change per word, for a change that covers a whole line. Comes back
/// whole when the two sides do not have the same number of words.
pub fn by_word(change: &Change) -> Vec<Change> {
    let words = |s: &str| -> Vec<(usize, usize)> {
        s.split_whitespace()
            .map(|w| {
                let start = w.as_ptr() as usize - s.as_ptr() as usize;
                (start, start + w.len())
            })
            .collect()
    };
    let (from, to) = (words(&change.from), words(&change.to));
    if from.len() != to.len() || from.len() < 2 {
        return vec![change.clone()];
    }
    from.into_iter()
        .zip(to)
        .map(|((a, b), (c, d))| Change {
            start: change.start + a,
            end: change.start + b,
            from: change.from[a..b].to_owned(),
            to: change.to[c..d].to_owned(),
        })
        .filter(|c| c.from != c.to)
        .collect()
}

impl Corrector {
    /// [`explain`] by name: `typed_on` is the layout that was switched on,
    /// `layout` the one the typist had in mind.
    pub fn explain(
        &self,
        typed: &str,
        meant: &str,
        typed_on: &str,
        lang: &str,
        layout: &str,
    ) -> Result<Vec<Step>> {
        let engine = self.engine(lang, layout)?;
        let Some(on) = self.layouts.get(typed_on) else {
            return err(format!("no layout {typed_on:?} loaded"));
        };
        Ok(explain(&engine, &self.geometry, on, typed, meant))
    }

    /// `text` with the hands or the layout put right, the way `reading` takes
    /// it. `layout` is the one the typist had in mind.
    pub fn undo(&self, text: &str, reading: &Reading, layout: &str) -> Option<String> {
        let to = self.layouts.get(layout)?;
        match reading {
            Reading::Direct => Some(text.to_owned()),
            Reading::WrongLayout { active } => reread(text, self.layouts.get(active)?, to),
            Reading::ShiftedHands { hand, columns } => {
                let hand = match *hand {
                    "left" => Hand::Left,
                    "right" => Hand::Right,
                    _ => Hand::Both,
                };
                self.unshift(text, to, hand, *columns)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Habit;
    use crate::{Model, Options};

    fn corrector() -> Corrector {
        let data = |p: &str| {
            std::fs::read_to_string(format!("{}/../../data/{p}", env!("CARGO_MANIFEST_DIR")))
                .unwrap()
        };
        let mut c = Corrector::new(&data("geometry.json"), Options::default()).unwrap();
        for id in ["us", "ru", "es"] {
            c.add_layout(&data(&format!("layouts/{id}.json"))).unwrap();
        }
        let mut english = Model::from_counts("en", &[("character", 1.0)]);
        english.habits = [("ar$", "er$"), ("ll", "l"), ("^kn", "^n"), ("ei", "ie")]
            .map(|(want, got)| Habit {
                want: want.into(),
                got: got.into(),
                cost: -2.5,
            })
            .to_vec();
        c.add(english).unwrap();
        c.add(Model::from_counts("ru", &[("привет", 1.0)])).unwrap();
        c.add(Model::from_counts("es", &[("mañana", 1.0)])).unwrap();
        c
    }

    /// `v>c` a slip, `h` a hit, `-t` a skipped key, `+t` an extra press,
    /// `a~b` a swap; keys without their `Key`.
    fn show(typed: &str, meant: &str, on: &str, lang: &str, layout: &str) -> String {
        let steps = corrector().explain(typed, meant, on, lang, layout).unwrap();
        let key = |k: &Option<String>| {
            let k = k.as_deref().unwrap_or("?");
            k.strip_prefix("Key").unwrap_or(k).to_lowercase()
        };
        let one = |s: &Step| match s.kind {
            StepKind::Slip if s.habit => format!("{}:{}", key(&s.pressed), key(&s.meant)),
            StepKind::Hit => key(&s.meant),
            StepKind::Slip => format!("{}>{}", key(&s.pressed), key(&s.meant)),
            StepKind::Skip => format!("-{}", key(&s.meant)),
            StepKind::Extra => format!("+{}", key(&s.pressed)),
            StepKind::Swap => format!("{}~{}", key(&s.pressed), key(&s.meant)),
        };
        steps.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn every_press_finds_its_key() {
        let en = |typed, meant| show(typed, meant, "us", "en", "us");
        assert_eq!(
            en("vhatixyrt", "character"),
            "v>c h a t>r i>a x>c y>t r>e t>r"
        );
        assert_eq!(en("Hello", "hello"), "h e l l o");
        assert_eq!(en("teh", "the"), "t e~h h~e");
        assert_eq!(en("wrld", "world"), "w -o r l d");
        assert_eq!(en("hellko", "hello"), "h e l l +k o");
        assert_eq!(en("thecat", "the cat"), "t h e -space c a t");
        assert_eq!(en("", "a"), "-a");
        assert_eq!(en("a", ""), "+a");
        assert_eq!(en("", ""), "");
    }

    #[test]
    fn misspelling_is_not_missing() {
        let en = |typed, meant| show(typed, meant, "us", "en", "us");
        assert_eq!(en("calender", "calendar"), "c a l e n d e:a r");
        assert_eq!(en("balon", "balloon"), "b a l -l o -o n");
        assert_eq!(en("nee", "knee"), "-k n e e");
        assert_eq!(en("wierd", "weird"), "w i~e e~i r d");
        // Only at the end of a word.
        assert_eq!(en("cert", "cart"), "c e>a r t");
    }

    /// The path must cost what the search thinks it costs.
    #[test]
    fn agrees_with_the_channel() {
        let engine = corrector().engine("en", "us").unwrap();
        let ch = &engine.channel;
        for (typed, meant) in [
            ("vhatixyrt", "character"),
            ("calender", "calendar"),
            ("balon", "balloon"),
            ("nees calender", "knees calendar"),
            ("teh", "the"),
            ("thecat", "the cat"),
            ("", "a"),
            ("xx", ""),
        ] {
            let (want, got) = (engine.layout.strokes(meant), engine.layout.strokes(typed));
            for (r, t) in ch.regimes.iter().enumerate() {
                let (cost, steps) = align(ch, t, &want, &got);
                assert!((cost - ch.costs(&want, &ch.typed(&got))[r]).abs() < 1e-3);
                assert!((cost - steps.iter().map(|s| s.cost).sum::<f32>()).abs() < 1e-3);
                assert_eq!(
                    steps.iter().filter_map(|s| s.want).collect::<Vec<_>>(),
                    want
                );
                assert_eq!(steps.iter().filter_map(|s| s.got).collect::<Vec<_>>(), got);
            }
        }
    }

    #[test]
    fn other_layouts_and_accents() {
        assert_eq!(show("ghbdtn", "привет", "us", "ru", "ru"), "g h b d t n");
        // Left-out accents are not slips.
        assert_eq!(show("manana", "mañana", "es", "es", "es"), "m a n a n a");
    }

    #[test]
    fn changes_word_by_word() {
        let change = |from: &str, to: &str| Change {
            start: 3,
            end: 3 + from.len(),
            from: from.into(),
            to: to.into(),
        };
        let got = by_word(&change("yjod  is s", "this  is a"));
        let got: Vec<_> = got
            .iter()
            .map(|c| (c.start, c.end, c.to.as_str()))
            .collect();
        assert_eq!(got, [(3, 7, "this"), (12, 13, "a")]);
        assert_eq!(by_word(&change("th ecat", "thecat")).len(), 1);
    }

    #[test]
    fn undoing_a_reading() {
        let c = corrector();
        let shifted = Reading::ShiftedHands {
            hand: "both",
            columns: 1,
        };
        assert_eq!(c.undo("yjod", &shifted, "us").unwrap(), "this");
        let wrong = Reading::WrongLayout {
            active: "us".into(),
        };
        assert_eq!(c.undo("ghbdtn", &wrong, "ru").unwrap(), "привет");
    }
}
