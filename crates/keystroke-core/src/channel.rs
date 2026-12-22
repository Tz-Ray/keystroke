//! The key-press model: how likely are these presses, given those intentions?
//!
//! Every cost is a negative natural log probability, so smaller is likelier.

use serde::{Deserialize, Serialize};

use crate::layout::{key_of, level_of, Geometry, Hand, Layout, Stroke, FOREIGN, MAX_KEYS};

const BIG: f32 = 1e9;

/// One way of typing, from careful to wild.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Regime {
    pub name: String,
    /// Negative log prior of a sentence being typed this way.
    pub prior: f32,
    /// Chance that a press lands on another key.
    pub sub: f32,
    /// Chance of an extra press after a key.
    pub ins: f32,
    /// Chance of skipping a key.
    pub del: f32,
    /// Chance of swapping a key with the next one.
    pub swap: f32,
    /// Chance of leaving out the space, or of a stray one.
    pub space: f32,
    /// Spread of the presses, in key widths, along and across the rows.
    pub sigma_x: f32,
    pub sigma_y: f32,
}

/// The mixture that says which wrong key a wrong press hits.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Params {
    pub regimes: Vec<Regime>,
    /// Weights of the reasons for a wrong key. They need not sum to one.
    pub near: f32,
    pub mirror: f32,
    pub sound: f32,
    pub any: f32,
    /// How much likelier a letter next to its double is skipped or repeated.
    pub double: f32,
    /// How much likelier two hands swap than two fingers of one hand.
    pub cross_hand_swap: f32,
    /// Cost of pressing the right key on the wrong level.
    pub level: f32,
    /// Chance of leaving out an apostrophe, which many people do on purpose.
    pub apostrophe: f32,
}

impl Default for Params {
    fn default() -> Self {
        let r = |name: &str, prior, sub, ins, del, swap, space, sx, sy| Regime {
            name: name.into(),
            prior,
            sub,
            ins,
            del,
            swap,
            space,
            sigma_x: sx,
            sigma_y: sy,
        };
        Params {
            regimes: vec![
                r(
                    "careful", 0.2, 0.006, 0.004, 0.006, 0.003, 0.004, 0.55, 0.45,
                ),
                r("hasty", 2.0, 0.03, 0.015, 0.02, 0.012, 0.015, 0.6, 0.5),
                r("sloppy", 4.0, 0.14, 0.03, 0.03, 0.02, 0.03, 0.7, 0.6),
                r("wild", 6.0, 0.45, 0.04, 0.04, 0.02, 0.04, 0.85, 0.75),
            ],
            near: 0.72,
            mirror: 0.03,
            sound: 0.17,
            any: 0.08,
            double: 4.0,
            cross_hand_swap: 2.0,
            level: 2.0,
            apostrophe: 0.12,
        }
    }
}

/// Letters that people confuse by ear or by habit rather than by finger.
const SOUND: [&str; 12] = [
    "aeiouy", "ckq", "sz", "cs", "gj", "td", "bpv", "fv", "mn", "vw", "xz", "ао",
];

/// The key-press model for one layout, as lookup tables.
pub struct Channel {
    pub params: Params,
    pub regimes: Vec<Tables>,
    hand: Vec<Hand>,
    /// The press that types a space.
    pub space: Stroke,
}

pub struct Tables {
    pub hit: f32,
    sub: Vec<f32>,
    ins: Vec<f32>,
    del: Vec<f32>,
    del_double: f32,
    ins_double: f32,
    swap: f32,
    swap_cross: f32,
}

impl Channel {
    pub fn new(params: Params, geometry: &Geometry, layout: &Layout) -> Self {
        let regimes = params
            .regimes
            .iter()
            .map(|r| tables(&params, r, geometry, layout))
            .collect();
        Channel {
            params,
            regimes,
            hand: geometry.hand.clone(),
            space: geometry.space.unwrap_or(FOREIGN),
        }
    }

    #[inline]
    pub fn sub(&self, t: &Tables, want: Stroke, got: Stroke) -> f32 {
        if want == got && want != FOREIGN {
            return t.hit;
        }
        let (a, b) = (key_of(want), key_of(got));
        if a == b && want != FOREIGN {
            return t.hit + self.params.level;
        }
        let c = t.sub[a * MAX_KEYS + b];
        if level_of(want) == level_of(got) {
            c
        } else {
            c + 0.5
        }
    }

    /// An extra press `got` after the intended key `prev`, before `next`.
    #[inline]
    pub fn ins(&self, t: &Tables, prev: Option<Stroke>, next: Option<Stroke>, got: Stroke) -> f32 {
        let g = key_of(got);
        let mut c = t.ins[(MAX_KEYS - 1) * MAX_KEYS + g];
        for s in [prev, next].into_iter().flatten() {
            c = c.min(if s == got {
                t.ins_double
            } else {
                t.ins[key_of(s) * MAX_KEYS + g]
            });
        }
        c
    }

    #[inline]
    pub fn del(&self, t: &Tables, prev: Option<Stroke>, want: Stroke) -> f32 {
        if prev == Some(want) {
            t.del_double
        } else {
            t.del[key_of(want)]
        }
    }

    #[inline]
    pub fn swap(&self, t: &Tables, a: Stroke, b: Stroke) -> f32 {
        if a == b || a == FOREIGN || b == FOREIGN {
            return BIG;
        }
        let cross = self.hand[key_of(a)] != self.hand[key_of(b)];
        2.0 * t.hit + if cross { t.swap_cross } else { t.swap }
    }

    /// Cost of typing `got` when `want` was meant, under regime `r`: the
    /// cheapest way to explain every press.
    pub fn cost(&self, r: usize, want: &[Stroke], got: &[Stroke]) -> f32 {
        let t = &self.regimes[r];
        let (n, m) = (want.len(), got.len());
        let w = m + 1;
        let mut d = vec![BIG; (n + 1) * w];
        d[0] = 0.0;
        for i in 0..=n {
            for j in 0..=m {
                let mut c = d[i * w + j];
                if i > 0 {
                    let prev = (i > 1).then(|| want[i - 2]);
                    c = c.min(d[(i - 1) * w + j] + self.del(t, prev, want[i - 1]));
                }
                if j > 0 {
                    let prev = (i > 0).then(|| want[i - 1]);
                    let next = (i < n).then(|| want[i]);
                    c = c.min(d[i * w + j - 1] + self.ins(t, prev, next, got[j - 1]));
                }
                if i > 0 && j > 0 {
                    c = c.min(d[(i - 1) * w + j - 1] + self.sub(t, want[i - 1], got[j - 1]));
                }
                if i > 1 && j > 1 && want[i - 1] == got[j - 2] && want[i - 2] == got[j - 1] {
                    c = c.min(d[(i - 2) * w + j - 2] + self.swap(t, want[i - 2], want[i - 1]));
                }
                d[i * w + j] = c;
            }
        }
        d[n * w + m]
    }
}

fn tables(p: &Params, r: &Regime, g: &Geometry, layout: &Layout) -> Tables {
    let n = g.len();
    let nl = |x: f32| -x.max(1e-12).ln();
    let space = g.space.map(|s| s as usize);
    // near[a][b]: chance that a wrong press aimed at `a` lands on `b`.
    let mut sound = vec![0f32; MAX_KEYS * MAX_KEYS];
    for group in SOUND {
        let keys: Vec<usize> = group
            .chars()
            .filter(|&c| layout.types(c))
            .map(|c| key_of(layout.strokes(c.encode_utf8(&mut [0; 4]))[0]))
            .collect();
        for &a in &keys {
            for &b in keys.iter().filter(|&&b| b != a) {
                sound[a * MAX_KEYS + b] = 1.0;
            }
        }
    }
    let mut near = vec![0f32; MAX_KEYS * MAX_KEYS];
    let mut which = vec![0f32; MAX_KEYS * MAX_KEYS];
    let max_x = g.x.iter().cloned().fold(0.0, f32::max);
    for a in 0..n {
        let (mut near_sum, mut sound_sum) = (0f32, 0f32);
        for b in (0..n).filter(|&b| b != a && Some(b) != space) {
            let dx = (g.x[a] - g.x[b]) / r.sigma_x;
            let dy = (g.y[a] - g.y[b]) / r.sigma_y;
            // A press only counts as a miss once it leaves its own key.
            let v = (-0.5 * (dx * dx + dy * dy)).exp().max(0.0);
            near[a * MAX_KEYS + b] = v;
            near_sum += v;
            sound_sum += sound[a * MAX_KEYS + b];
        }
        let mirror_x = max_x - g.x[a];
        let mirror = g.nearest(mirror_x, g.y[a], 0.8).map(|k| k as usize);
        for b in 0..n {
            near[a * MAX_KEYS + b] /= near_sum.max(1e-9);
            let mut q = p.near * near[a * MAX_KEYS + b] + p.any / n as f32;
            if sound_sum > 0.0 {
                q += p.sound * sound[a * MAX_KEYS + b] / sound_sum;
            }
            if mirror == Some(b) && b != a {
                q += p.mirror;
            }
            which[a * MAX_KEYS + b] = q;
        }
    }
    let mut sub = vec![nl(r.sub * 0.1 / MAX_KEYS as f32); MAX_KEYS * MAX_KEYS];
    let mut ins = vec![nl(r.ins * 0.25 / n as f32); MAX_KEYS * MAX_KEYS];
    for a in 0..n {
        for b in 0..n {
            sub[a * MAX_KEYS + b] = nl(r.sub * which[a * MAX_KEYS + b]);
            ins[a * MAX_KEYS + b] = nl(r.ins * (0.6 * near[a * MAX_KEYS + b] + 0.25 / n as f32));
        }
    }
    let mut del = vec![nl(r.del); MAX_KEYS];
    if layout.types('\'') {
        del[key_of(layout.strokes("'")[0])] = nl(p.apostrophe.max(r.del));
    }
    if let Some(s) = space {
        del[s] = nl(r.space);
        for a in 0..MAX_KEYS {
            ins[a * MAX_KEYS + s] = nl(r.space * 0.5);
        }
        for b in (0..n).filter(|&b| b != s) {
            // The bar is wide: only the distance from its row matters, within reach.
            let dy = (g.y[s] - g.y[b]) / r.sigma_y;
            let dx = ((g.x[s] - g.x[b]).abs() - 2.6).max(0.0) / r.sigma_x;
            let v = (-0.5 * (dx * dx + dy * dy)).exp() / 6.0;
            let c = nl(r.space * (0.5 * v + 0.02 / n as f32));
            sub[s * MAX_KEYS + b] = c;
            sub[b * MAX_KEYS + s] = c;
        }
    }
    let keep = 1.0 - (r.sub + r.ins + r.del + r.swap).min(0.95);
    Tables {
        hit: nl(keep),
        sub,
        ins,
        del,
        del_double: nl((r.del * p.double).min(0.5)),
        ins_double: nl((r.ins * 0.15 * p.double).min(0.5)),
        swap: nl(r.swap),
        swap_cross: nl((r.swap * p.cross_hand_swap).min(0.5)),
    }
}
