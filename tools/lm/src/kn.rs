//! Interpolated modified Kneser-Ney trigram model, entropy pruning, ARPA output
//! and an independent check of the written file.
//!
//! The training stream is split by the middle word of each trigram, so every
//! partition holds all the counts for its bigram and trigram histories.

use crate::corpus::{read_vocab, EOS, FIRST, NUM, UNK};
use crate::typos::{as_ids, open_ids};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use memmap2::Mmap;
use rustc_hash::{FxHashMap, FxHashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

const M: u32 = (1 << 21) - 1;
pub fn key(u: u32, v: u32, w: u32) -> u64 {
    ((v as u64) << 42) | ((u as u64) << 21) | w as u64
}
pub fn key2(v: u32, w: u32) -> u64 {
    ((v as u64) << 21) | w as u64
}
fn kv(k: u64) -> u32 {
    (k >> 42) as u32
}
fn ku(k: u64) -> u32 {
    (k >> 21) as u32 & M
}
fn kw(k: u64) -> u32 {
    k as u32 & M
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Rec {
    key: u64,
    lp: f32,
    d: f32,
}

fn write_pod<T: Copy>(path: &Path, v: &[T]) {
    let b = unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) };
    std::fs::write(path, b).unwrap();
}

fn read_pod<T: Copy + Default>(path: &Path) -> Vec<T> {
    let b = std::fs::read(path).unwrap();
    let mut v = vec![T::default(); b.len() / std::mem::size_of::<T>()];
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), v.as_mut_ptr() as *mut u8, v.len() * std::mem::size_of::<T>()) };
    v
}

fn par<T: Send>(n: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Relaxed);
                if i >= n {
                    break;
                }
                let r = f(i);
                out.lock().unwrap().push((i, r));
            });
        }
    });
    let mut v = out.into_inner().unwrap();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

/// Modified Kneser-Ney discounts D1, D2, D3+ from counts of counts.
#[derive(Clone, Copy, Debug)]
struct Disc([f64; 3]);

impl Disc {
    fn new(n: &[u64; 5]) -> Disc {
        let f = |i: usize| n[i].max(1) as f64;
        let y = f(1) / (f(1) + 2.0 * f(2));
        Disc([
            (1.0 - 2.0 * y * f(2) / f(1)).clamp(0.05, 0.95),
            (2.0 - 3.0 * y * f(3) / f(2)).clamp(0.05, 1.95),
            (3.0 - 4.0 * y * f(4) / f(3)).clamp(0.05, 2.95),
        ])
    }
    fn of(&self, c: u64) -> f64 {
        match c {
            0 => 0.0,
            1 => self.0[0],
            2 => self.0[1],
            _ => self.0[2],
        }
    }
    /// Interpolation weight: discounted mass over the history's total.
    fn gamma(&self, n: &[u64; 4], total: f64) -> f64 {
        (self.0[0] * n[1] as f64 + self.0[1] * n[2] as f64 + self.0[2] * n[3] as f64) / total
    }
}

fn coc(n: &mut [u64; 5], c: u64) {
    if (1..=4).contains(&c) {
        n[c as usize] += 1;
    }
}
fn cls(n: &mut [u64; 4], c: u64) {
    n[c.min(3) as usize] += 1;
}

/// (word, adjusted count, raw count) for one history word, from its sorted
/// (word, trigram count) list. Adjusted = distinct left words, or the raw
/// count after `<s>`.
fn bigrams(ws: &[(u32, u32)], bos: bool) -> Vec<(u32, u64, u64)> {
    let mut out = Vec::new();
    let mut a = 0;
    while a < ws.len() {
        let w = ws[a].0;
        let (mut b, mut raw) = (a, 0u64);
        while b < ws.len() && ws[b].0 == w {
            raw += ws[b].1 as u64;
            b += 1;
        }
        out.push((w, if bos { raw } else { (b - a) as u64 }, raw));
        a = b;
    }
    out
}

/// Stolcke's relative entropy change from removing one n-gram, with the other
/// n-grams of the history kept. `ph`: history probability, `p`: the n-gram's
/// probability, `lo`: the lower-order probability, `one`: 1 - sum of the
/// history's explicit probabilities, `lone`: 1 - the same sum at the lower
/// order, `alpha`: the backoff weight.
fn prune_score(ph: f64, p: f64, lo: f64, one: f64, lone: f64, alpha: f64) -> f64 {
    let ap = (one + p) / (lone.max(1e-15) + lo);
    -ph * (p * ((ap * lo).ln() - p.ln()) + one * (ap.ln() - alpha.ln()))
}

const HB: usize = 40_000;
fn hbin(d: f64) -> usize {
    if d <= 0.0 {
        0
    } else {
        (((d.log10() + 35.0) * 1000.0) as isize).clamp(1, HB as isize - 1) as usize
    }
}

struct P1 {
    t3: [u64; 5],
    b2: [u64; 5],
    braw: [u64; 5],
    cont: Vec<u32>,
    uni: Vec<u64>,
    ntri: u64,
    nbi: u64,
}

struct Global {
    p1: Vec<f64>,
    d2: Disc,
    d3: Disc,
    db: Disc,
    n: f64,
}

struct P2 {
    hist: Vec<u64>,
    eval: Vec<(usize, f64, f64)>,
}

struct Build {
    keep_counts: bool,
    tmp: PathBuf,
    maps: Vec<Mmap>,
    remap: Vec<u32>,
    part: Vec<u16>,
    bos: u32,
    pad: u32,
}

impl Build {
    /// Collects the trigrams of partitions `ps` in one scan of the stream.
    fn pass1_group(&self, ps: std::ops::Range<usize>) -> Vec<P1> {
        let mut bufs: Vec<Vec<u64>> = ps.clone().map(|_| Vec::new()).collect();
        for m in &self.maps {
            let (mut u, mut v) = (self.pad, self.bos);
            for &x in as_ids(m) {
                let w = if x == EOS { EOS } else { self.remap[x as usize] };
                let p = self.part[v as usize] as usize;
                if ps.contains(&p) {
                    bufs[p - ps.start].push(key(u, v, w));
                }
                if x == EOS {
                    u = self.pad;
                    v = self.bos;
                } else {
                    u = v;
                    v = w;
                }
            }
        }
        ps.zip(bufs).map(|(p, keys)| self.pass1(p, keys)).collect()
    }

    fn pass1(&self, p: usize, mut keys: Vec<u64>) -> P1 {
        keys.sort_unstable();
        let (mut k, mut c) = (Vec::<u64>::new(), Vec::<u32>::new());
        for x in keys {
            if k.last() == Some(&x) {
                *c.last_mut().unwrap() += 1;
            } else {
                k.push(x);
                c.push(1);
            }
        }
        let n = self.pad as usize + 1;
        let mut r = P1 { t3: [0; 5], b2: [0; 5], braw: [0; 5], cont: vec![0; n], uni: vec![0; n], ntri: 0, nbi: 0 };
        let mut ws = Vec::new();
        let mut i = 0;
        while i < k.len() {
            let v = kv(k[i]);
            let mut j = i;
            while j < k.len() && kv(k[j]) == v {
                j += 1;
            }
            ws.clear();
            for t in i..j {
                let (u, w, n) = (ku(k[t]), kw(k[t]), c[t]);
                if u != self.pad {
                    coc(&mut r.t3, n as u64);
                    r.ntri += 1;
                }
                r.uni[w as usize] += n as u64;
                ws.push((w, n));
            }
            ws.sort_unstable();
            for (w, a, raw) in bigrams(&ws, v == self.bos) {
                coc(&mut r.b2, a);
                coc(&mut r.braw, raw);
                r.cont[w as usize] += 1;
                r.nbi += 1;
            }
            i = j;
        }
        write_pod(&self.tmp.join(format!("p{p}.k")), &k);
        write_pod(&self.tmp.join(format!("p{p}.c")), &c);
        r
    }

    fn pass2(&self, p: usize, g: &Global, qs: &[(u64, usize)]) -> P2 {
        let k: Vec<u64> = read_pod(&self.tmp.join(format!("p{p}.k")));
        let c: Vec<u32> = read_pod(&self.tmp.join(format!("p{p}.c")));
        let (mut tri, mut bi) = (Vec::with_capacity(k.len()), Vec::new());
        let mut hist = vec![0u64; HB];
        let mut out = Vec::new();
        let mut q = 0;
        let mut ws = Vec::new();
        let stats = |cs: &[u32]| {
            let mut nn = [0u64; 4];
            let mut s = 0.0;
            for &x in cs {
                s += x as f64;
                cls(&mut nn, x as u64);
            }
            (s, g.d3.gamma(&nn, s))
        };
        let mut i = 0;
        while i < k.len() {
            let v = kv(k[i]);
            let mut j = i;
            while j < k.len() && kv(k[j]) == v {
                j += 1;
            }
            while q < qs.len() && kv(qs[q].0) < v {
                let p = g.p1[kw(qs[q].0) as usize];
                out.push((qs[q].1, p, p));
                q += 1;
            }
            ws.clear();
            ws.extend((i..j).map(|t| (kw(k[t]), c[t])));
            ws.sort_unstable();
            let bt = bigrams(&ws, v == self.bos);
            let (mut sa, mut na, mut sr, mut nr) = (0.0, [0u64; 4], 0.0, [0u64; 4]);
            for &(_, a, r) in &bt {
                sa += a as f64;
                cls(&mut na, a);
                sr += r as f64;
                cls(&mut nr, r);
            }
            let (g2, gb) = (g.d2.gamma(&na, sa), g.db.gamma(&nr, sr));
            let p2: Vec<f64> = bt.iter().map(|&(w, a, _)| (a as f64 - g.d2.of(a)) / sa + g2 * g.p1[w as usize]).collect();
            let lone = 1.0 - bt.iter().map(|x| g.p1[x.0 as usize]).sum::<f64>();
            for (e, &(w, _, _)) in bt.iter().enumerate() {
                let d = prune_score(sr / g.n, p2[e], g.p1[w as usize], g2 * lone, lone, g2);
                bi.push(Rec { key: key2(v, w), lp: p2[e].log10() as f32, d: d as f32 });
            }
            let find = |w: u32| bt.binary_search_by_key(&w, |x| x.0).ok();
            let p2of = |w: u32| match find(w) {
                Some(e) => p2[e],
                None => g2 * g.p1[w as usize],
            };
            let mut t = i;
            while t < j {
                let u = ku(k[t]);
                let mut e = t;
                while e < j && ku(k[e]) == u {
                    e += 1;
                }
                if u != self.pad {
                    let (cuv, g3) = stats(&c[t..e]);
                    let lo: Vec<f64> = (t..e).map(|x| p2of(kw(k[x]))).collect();
                    let lone = 1.0 - lo.iter().sum::<f64>();
                    for x in t..e {
                        let n = c[x] as u64;
                        let p3 = (n as f64 - g.d3.of(n)) / cuv + g3 * lo[x - t];
                        let d = prune_score(cuv / g.n, p3, lo[x - t], g3 * lone, lone, g3);
                        hist[hbin(d)] += 1;
                        tri.push(Rec { key: k[x], lp: p3.log10() as f32, d: d as f32 });
                    }
                }
                t = e;
            }
            while q < qs.len() && kv(qs[q].0) == v {
                let (kk, idx) = qs[q];
                q += 1;
                let (u, w) = (ku(kk), kw(kk));
                let lo = p2of(w);
                let base = match find(w) {
                    Some(e) => (bt[e].2 as f64 - g.db.of(bt[e].2)) / sr + gb * g.p1[w as usize],
                    None => gb * g.p1[w as usize],
                };
                let full = if u == self.pad {
                    lo
                } else {
                    let a = i + k[i..j].partition_point(|&x| x < key(u, v, 0));
                    let b = i + k[i..j].partition_point(|&x| x <= key(u, v, M));
                    if a == b {
                        lo
                    } else {
                        let (cuv, g3) = stats(&c[a..b]);
                        let n = k[a..b].binary_search(&kk).map(|x| c[a + x] as u64).unwrap_or(0);
                        (n as f64 - g.d3.of(n)) / cuv + g3 * lo
                    }
                };
                out.push((idx, full, base));
            }
            i = j;
        }
        while q < qs.len() {
            let p = g.p1[kw(qs[q].0) as usize];
            out.push((qs[q].1, p, p));
            q += 1;
        }
        write_pod(&self.tmp.join(format!("p{p}.tri")), &tri);
        write_pod(&self.tmp.join(format!("p{p}.bi")), &bi);
        if !self.keep_counts {
            let _ = std::fs::remove_file(self.tmp.join(format!("p{p}.k")));
            let _ = std::fs::remove_file(self.tmp.join(format!("p{p}.c")));
        }
        P2 { hist, eval: out }
    }
}

/// Results of the pruning-aware pass for one partition.
struct Adapted {
    coc: [u64; 5],
    /// Unigram counts: 1 per kept bigram (v, w), the bigram's count when pruned.
    uni: Vec<u64>,
    tri: Vec<(u64, f32)>,
    bi: Vec<(u64, f32)>,
}

impl Build {
    /// Pruning-aware bigram level (Siivola et al. 2007): the bigram (v, w)
    /// counts 1 for each kept trigram (u, v, w), as in Kneser-Ney, plus the full
    /// count of each pruned one, whose context the model no longer sees.
    /// With `d2` unset only the counts of counts are returned.
    fn adapt(&self, p: usize, kept: &[u64], g: &Global, d2: Option<Disc>, p1: &[f64], keep_bi: &FxHashSet<u64>) -> Adapted {
        let k: Vec<u64> = read_pod(&self.tmp.join(format!("p{p}.k")));
        let c: Vec<u32> = read_pod(&self.tmp.join(format!("p{p}.c")));
        let mut r = Adapted { coc: [0; 5], uni: vec![0; self.pad as usize + 1], tri: Vec::new(), bi: Vec::new() };
        let mut q = 0;
        let mut ws: Vec<(u32, u64)> = Vec::new();
        let mut is_kept = vec![false; k.len()];
        for (i, &x) in k.iter().enumerate() {
            while q < kept.len() && kept[q] < x {
                q += 1;
            }
            is_kept[i] = q < kept.len() && kept[q] == x;
        }
        let mut i = 0;
        while i < k.len() {
            let v = kv(k[i]);
            let mut j = i;
            while j < k.len() && kv(k[j]) == v {
                j += 1;
            }
            ws.clear();
            for t in i..j {
                let n = c[t] as u64;
                ws.push((kw(k[t]), if v == self.bos || !is_kept[t] { n } else { 1 }));
            }
            ws.sort_unstable();
            let mut bt: Vec<(u32, u64)> = Vec::new();
            for &(w, n) in &ws {
                match bt.last_mut() {
                    Some(x) if x.0 == w => x.1 += n,
                    _ => bt.push((w, n)),
                }
            }
            for x in &bt {
                coc(&mut r.coc, x.1);
                r.uni[x.0 as usize] += if keep_bi.contains(&key2(v, x.0)) { 1 } else { x.1 };
            }
            if let Some(d2) = d2 {
                let (mut sa, mut na) = (0.0, [0u64; 4]);
                for x in &bt {
                    sa += x.1 as f64;
                    cls(&mut na, x.1);
                }
                let g2 = d2.gamma(&na, sa);
                let p2: Vec<f64> = bt.iter().map(|&(w, a)| (a as f64 - d2.of(a)) / sa + g2 * p1[w as usize]).collect();
                for (e, &(w, _)) in bt.iter().enumerate() {
                    if keep_bi.contains(&key2(v, w)) {
                        r.bi.push((key2(v, w), p2[e].log10() as f32));
                    }
                }
                let mut t = i;
                while t < j {
                    let u = ku(k[t]);
                    let mut e = t;
                    while e < j && ku(k[e]) == u {
                        e += 1;
                    }
                    if u != self.pad && is_kept[t..e].iter().any(|&x| x) {
                        let mut nn = [0u64; 4];
                        let mut cuv = 0.0;
                        for &x in &c[t..e] {
                            cuv += x as f64;
                            cls(&mut nn, x as u64);
                        }
                        let g3 = g.d3.gamma(&nn, cuv);
                        for x in t..e {
                            if is_kept[x] {
                                let n = c[x] as u64;
                                let lo = p2[bt.binary_search_by_key(&kw(k[x]), |y| y.0).unwrap()];
                                r.tri.push((k[x], ((n as f64 - g.d3.of(n)) / cuv + g3 * lo).log10() as f32));
                            }
                        }
                    }
                    t = e;
                }
            }
            i = j;
        }
        r
    }
}

fn r6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

struct Eval {
    /// (key, position), one per predicted token.
    qs: Vec<(u64, usize)>,
    cat_of: Vec<usize>,
    cats: Vec<String>,
    oov: Vec<u64>,
}

/// Eval file: `category <TAB> tokens` per line.
fn eval_queries(path: &Path, idx: &FxHashMap<&str, u32>, bos: u32, pad: u32) -> Eval {
    let mut e = Eval { qs: Vec::new(), cat_of: Vec::new(), cats: Vec::new(), oov: Vec::new() };
    for line in BufReader::new(File::open(path).unwrap()).lines() {
        let line = line.unwrap();
        let (cat, text) = line.split_once('\t').unwrap();
        let ci = match e.cats.iter().position(|c| c == cat) {
            Some(i) => i,
            None => {
                e.cats.push(cat.to_string());
                e.oov.push(0);
                e.cats.len() - 1
            }
        };
        let (mut u, mut v) = (pad, bos);
        for t in text.split(' ').filter(|t| !t.is_empty()).chain(["</s>"]) {
            let w = match t {
                "</s>" => EOS,
                "<num>" => NUM,
                "<unk>" => UNK,
                t => match idx.get(t) {
                    Some(&i) => i,
                    None => {
                        e.oov[ci] += 1;
                        UNK
                    }
                },
            };
            e.qs.push((key(u, v, w), e.qs.len()));
            e.cat_of.push(ci);
            u = v;
            v = w;
        }
    }
    e
}

/// Builds the model. `dir` holds ids.*.bin over the wide vocabulary `wide`;
/// `vocab` is the final word list. Prints statistics as JSON.
#[allow(clippy::too_many_arguments)]
pub fn build(dir: &Path, wide: &Path, vocab: &Path, eval: &Path, out: &Path, target: usize, nparts: usize, threads: usize, adapt: bool) {
    let wide = read_vocab(wide);
    let words: Vec<String> = ["</s>", "<unk>", "<num>"].iter().map(|s| s.to_string()).chain(read_vocab(vocab)).collect();
    let bos = words.len() as u32;
    let pad = bos + 1;
    assert!(pad < M);
    let idx: FxHashMap<&str, u32> = words.iter().enumerate().map(|(i, w)| (w.as_str(), i as u32)).collect();
    let mut remap: Vec<u32> = vec![EOS, UNK, NUM];
    remap.extend(wide.iter().map(|w| idx.get(w.as_str()).copied().filter(|&i| i >= FIRST).unwrap_or(UNK)));
    let part: Vec<u16> = (0..=pad as u64).map(|i| ((i.wrapping_mul(0x9e3779b97f4a7c15) >> 20) % nparts as u64) as u16).collect();
    let tmp = dir.join("kn");
    std::fs::create_dir_all(&tmp).unwrap();
    let b = Build { keep_counts: adapt, tmp: tmp.clone(), maps: open_ids(dir), remap, part, bos, pad };
    let t0 = std::time::Instant::now();

    const GROUP: usize = 4;
    let p1s: Vec<P1> = par(nparts.div_ceil(GROUP), threads, |g| b.pass1_group(g * GROUP..((g + 1) * GROUP).min(nparts)))
        .into_iter()
        .flatten()
        .collect();
    let (mut t3, mut b2, mut braw) = ([0u64; 5], [0u64; 5], [0u64; 5]);
    let (mut cont, mut uni) = (vec![0u64; pad as usize + 1], vec![0u64; pad as usize + 1]);
    let (mut ntri, mut nbi) = (0, 0);
    for r in &p1s {
        for i in 1..5 {
            t3[i] += r.t3[i];
            b2[i] += r.b2[i];
            braw[i] += r.braw[i];
        }
        for (a, x) in cont.iter_mut().zip(&r.cont) {
            *a += *x as u64;
        }
        for (a, x) in uni.iter_mut().zip(&r.uni) {
            *a += x;
        }
        ntri += r.ntri;
        nbi += r.nbi;
    }
    drop(p1s);
    let nv = bos as usize; // words that can be predicted: everything but <s>
    let mut u1 = [0u64; 5];
    let mut n1 = [0u64; 4];
    for &a in &cont[..nv] {
        coc(&mut u1, a);
        cls(&mut n1, a);
    }
    let d1 = Disc::new(&u1);
    let total: f64 = cont[..nv].iter().sum::<u64>() as f64;
    let g0 = d1.gamma(&n1, total);
    let p1: Vec<f64> = (0..=pad as usize)
        .map(|w| if w < nv { (cont[w] as f64 - d1.of(cont[w])) / total + g0 / nv as f64 } else { 0.0 })
        .collect();
    let n: f64 = uni.iter().sum::<u64>() as f64;
    let g = Global { p1, d2: Disc::new(&b2), d3: Disc::new(&t3), db: Disc::new(&braw), n };
    eprintln!("pass 1 done in {:?}: {ntri} trigrams, {nbi} bigrams", t0.elapsed());

    let mut ev_in = eval_queries(eval, &idx, bos, pad);
    ev_in.qs.sort_unstable();
    let mut byp: Vec<Vec<(u64, usize)>> = vec![Vec::new(); nparts];
    for &q in &ev_in.qs {
        byp[b.part[kv(q.0) as usize] as usize].push(q);
    }
    let p2s = par(nparts, threads, |p| b.pass2(p, &g, &byp[p]));
    let mut hist = vec![0u64; HB];
    let mut ev = vec![(0.0, 0.0); ev_in.qs.len()];
    for r in p2s {
        for (a, x) in hist.iter_mut().zip(&r.hist) {
            *a += x;
        }
        for (i, f, bb) in r.eval {
            ev[i] = (f, bb);
        }
    }
    eprintln!("pass 2 done in {:?}", t0.elapsed());

    // Perplexity of the unpruned models.
    let nc = ev_in.cats.len();
    let mut sums = vec![[0f64; 4]; nc];
    let mut cnt = vec![0u64; nc];
    for &(k, i) in &ev_in.qs {
        let (ci, w) = (ev_in.cat_of[i], kw(k) as usize);
        let s = &mut sums[ci];
        s[0] += ev[i].0.ln();
        s[1] += ev[i].1.ln();
        s[2] += g.p1[w].ln();
        s[3] += ((uni[w] as f64).max(0.5) / n).ln();
        cnt[ci] += 1;
    }
    let ppl: Vec<String> = (0..nc)
        .map(|ci| {
            let e = |j: usize| (-sums[ci][j] / cnt[ci] as f64).exp();
            format!(
                "\"{}\": {{\"tokens\": {}, \"oov_words\": {}, \"trigram_unpruned\": {:.2}, \"bigram_unpruned\": {:.2}, \"unigram_kn\": {:.2}, \"unigram_mle\": {:.2}}}",
                ev_in.cats[ci], cnt[ci], ev_in.oov[ci], e(0), e(1), e(2), e(3)
            )
        })
        .collect();

    // Pruning: one threshold on the entropy score for bigrams and trigrams.
    let nuni = bos as usize + 1;
    let mut bis: Vec<Rec> = (0..nparts).flat_map(|p| read_pod::<Rec>(&tmp.join(format!("p{p}.bi")))).collect();
    bis.sort_unstable_by_key(|r| r.key);
    let mut bd: Vec<f32> = bis.iter().map(|r| r.d).collect();
    bd.sort_unstable_by(|a, b| b.total_cmp(a));
    let (mut low, mut acc) = (0usize, 0u64);
    for i in (0..HB).rev() {
        acc += hist[i];
        if acc as f64 >= 2.5 * target as f64 {
            low = i;
            break;
        }
    }
    let theta_low = if low == 0 { f32::MIN } else { 10f64.powf(low as f64 / 1000.0 - 35.0) as f32 };
    let mut cand: Vec<Rec> = par(nparts, threads, |p| {
        let v: Vec<Rec> = read_pod(&tmp.join(format!("p{p}.tri")));
        v.into_iter().filter(|r| theta_low == f32::MIN || r.d > theta_low).collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect();
    cand.sort_unstable_by(|a, b| b.d.total_cmp(&a.d).then(a.key.cmp(&b.key)));
    let bfind = |k: u64| bis.binary_search_by_key(&k, |r| r.key).expect("bigram of a trigram");
    let need = |nt: usize| -> Vec<u64> {
        let mut v: Vec<u64> = cand[..nt].iter().flat_map(|r| [key2(ku(r.key), kv(r.key)), key2(kv(r.key), kw(r.key))]).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let size = |nt: usize| -> usize {
        if nt == 0 {
            return nuni;
        }
        let th = cand[nt - 1].d;
        let above = bd.partition_point(|&d| d >= th);
        let extra = need(nt).into_iter().filter(|&k| bis[bfind(k)].d < th).count();
        nuni + nt + above + extra
    };
    let (mut lo, mut hi) = (0usize, cand.len());
    if size(hi) > target {
        while hi - lo > (target / 500).max(1) {
            let mid = (lo + hi) / 2;
            if size(mid) <= target {
                lo = mid
            } else {
                hi = mid
            }
        }
    } else {
        lo = hi;
    }
    let nt = lo;
    let theta = if nt > 0 { cand[nt - 1].d } else { f32::INFINITY };
    let mut tri: Vec<Rec> = cand[..nt].to_vec();
    drop(cand);
    tri.sort_unstable_by_key(|r| r.key);
    let mut keep: FxHashSet<u64> = bis.iter().filter(|r| r.d >= theta).map(|r| r.key).collect();
    for r in &tri {
        keep.insert(key2(ku(r.key), kv(r.key)));
        keep.insert(key2(kv(r.key), kw(r.key)));
    }
    let mut bi: Vec<Rec> = bis.into_iter().filter(|r| keep.contains(&r.key)).collect();
    let mut p1_out: Vec<f64> = g.p1.clone();
    if adapt {
        let mut kept_by: Vec<Vec<u64>> = vec![Vec::new(); nparts];
        for r in &tri {
            kept_by[b.part[kv(r.key) as usize] as usize].push(r.key);
        }
        let mut coc2 = [0u64; 5];
        let mut a1 = vec![0u64; pad as usize + 1];
        for a in par(nparts, threads, |p| b.adapt(p, &kept_by[p], &g, None, &g.p1, &keep)) {
            for i in 1..5 {
                coc2[i] += a.coc[i];
            }
            for (x, y) in a1.iter_mut().zip(&a.uni) {
                *x += y;
            }
        }
        let d2a = Disc::new(&coc2);
        let (mut u1, mut n1) = ([0u64; 5], [0u64; 4]);
        for &a in &a1[..nv] {
            coc(&mut u1, a);
            cls(&mut n1, a);
        }
        let d1a = Disc::new(&u1);
        let total: f64 = a1[..nv].iter().sum::<u64>() as f64;
        let g0 = d1a.gamma(&n1, total);
        p1_out = (0..=pad as usize)
            .map(|w| if w < nv { (a1[w] as f64 - d1a.of(a1[w])) / total + g0 / nv as f64 } else { 0.0 })
            .collect();
        let (mut nt, mut nb): (Vec<(u64, f32)>, Vec<(u64, f32)>) = (Vec::new(), Vec::new());
        for a in par(nparts, threads, |p| b.adapt(p, &kept_by[p], &g, Some(d2a), &p1_out, &keep)) {
            nt.extend(a.tri);
            nb.extend(a.bi);
        }
        nt.sort_unstable_by_key(|x| x.0);
        nb.sort_unstable_by_key(|x| x.0);
        assert_eq!((nt.len(), nb.len()), (tri.len(), bi.len()));
        for (r, x) in tri.iter_mut().zip(&nt) {
            r.lp = x.1;
        }
        for (r, x) in bi.iter_mut().zip(&nb) {
            r.lp = x.1;
        }
        eprintln!("pruning-aware lower orders: discounts 1 {:?}, 2 {:?}", d1a.0, d2a.0);
        for p in 0..nparts {
            let _ = std::fs::remove_file(tmp.join(format!("p{p}.k")));
            let _ = std::fs::remove_file(tmp.join(format!("p{p}.c")));
        }
    }
    drop(keep);
    let bl: FxHashMap<u64, f64> = bi.iter().map(|r| (r.key, r6(r.lp as f64))).collect();

    // Backoff weights, from the rounded probabilities that are written.
    let p1r: Vec<f64> = p1_out.iter().map(|&p| if p > 0.0 { r6(p.log10()) } else { -99.0 }).collect();
    let mut bow1 = vec![0.0f64; nuni];
    let mut i = 0;
    while i < bi.len() {
        let v = (bi[i].key >> 21) as u32;
        let (mut sp, mut sl) = (0.0, 0.0);
        while i < bi.len() && (bi[i].key >> 21) as u32 == v {
            sp += 10f64.powf(r6(bi[i].lp as f64));
            sl += 10f64.powf(p1r[(bi[i].key as u32 & M) as usize]);
            i += 1;
        }
        bow1[v as usize] = r6(((1.0 - sp).max(1e-12) / (1.0 - sl).max(1e-12)).log10());
    }
    let mut bow2: FxHashMap<u64, f64> = FxHashMap::default();
    let mut i = 0;
    while i < tri.len() {
        let h = tri[i].key >> 21;
        let (mut sp, mut sl) = (0.0, 0.0);
        while i < tri.len() && tri[i].key >> 21 == h {
            sp += 10f64.powf(r6(tri[i].lp as f64));
            sl += 10f64.powf(bl[&key2(kv(tri[i].key), kw(tri[i].key))]);
            i += 1;
        }
        let (u, v) = ((h & M as u64) as u32, (h >> 21) as u32);
        bow2.insert(key2(u, v), r6(((1.0 - sp).max(1e-12) / (1.0 - sl).max(1e-12)).log10()));
    }

    let name = |i: u32| if i == bos { "<s>" } else { words[i as usize].as_str() };
    let mut f = BufWriter::with_capacity(1 << 20, GzEncoder::new(File::create(out).unwrap(), Compression::new(6)));
    writeln!(f, "\\data\\\nngram 1={nuni}\nngram 2={}\nngram 3={}\n\n\\1-grams:", bi.len(), tri.len()).unwrap();
    for w in 0..nuni as u32 {
        let lp = if w == bos { -99.0 } else { p1r[w as usize] };
        writeln!(f, "{lp:.6}\t{}\t{:.6}", name(w), bow1[w as usize]).unwrap();
    }
    writeln!(f, "\n\\2-grams:").unwrap();
    for r in &bi {
        let (v, w) = ((r.key >> 21) as u32, r.key as u32 & M);
        match bow2.get(&r.key) {
            Some(b) => writeln!(f, "{:.6}\t{} {}\t{b:.6}", r6(r.lp as f64), name(v), name(w)),
            None => writeln!(f, "{:.6}\t{} {}", r6(r.lp as f64), name(v), name(w)),
        }
        .unwrap();
    }
    writeln!(f, "\n\\3-grams:").unwrap();
    for r in &tri {
        writeln!(f, "{:.6}\t{} {} {}", r6(r.lp as f64), name(ku(r.key)), name(kv(r.key)), name(kw(r.key))).unwrap();
    }
    writeln!(f, "\n\\end\\").unwrap();
    f.into_inner().ok().unwrap().finish().unwrap();
    for p in 0..nparts {
        let _ = std::fs::remove_file(tmp.join(format!("p{p}.tri")));
        let _ = std::fs::remove_file(tmp.join(format!("p{p}.bi")));
    }
    let _ = std::fs::remove_dir(&tmp);
    println!(
        "{{\"training_tokens\": {}, \"vocabulary\": {}, \"pruning_aware\": {adapt}, \"unpruned\": [{nuni}, {nbi}, {ntri}], \"ngrams\": [{nuni}, {}, {}], \"theta\": {theta:e}, \
         \"discounts\": {{\"1\": {:?}, \"2\": {:?}, \"3\": {:?}}}, \"perplexity\": {{{}}}, \"seconds\": {}}}",
        n as u64, nv, bi.len(), tri.len(), d1.0, g.d2.0, g.d3.0, ppl.join(", "), t0.elapsed().as_secs()
    );
}

/// Counts of each id in the encoded stream.
pub fn idcount(dir: &Path, n: usize, out: &Path) {
    let mut c = vec![0u64; n];
    for m in open_ids(dir) {
        for &x in as_ids(&m) {
            c[x as usize] += 1;
        }
    }
    std::fs::write(out, c.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
}

/// Reads an ARPA trigram file and reports held-out perplexity and how far the
/// probabilities after sampled histories are from summing to 1.
pub fn check(arpa: &Path, eval: &Path) {
    let mut words: Vec<String> = Vec::new();
    let mut idx: FxHashMap<String, u32> = FxHashMap::default();
    let mut uni: Vec<(f64, f64)> = Vec::new();
    let mut bi: FxHashMap<u64, (f64, f64)> = FxHashMap::default();
    let mut tri: FxHashMap<u64, f64> = FxHashMap::default();
    let mut order = 0;
    let mut counts = [0usize; 4];
    for line in BufReader::new(GzDecoder::new(File::open(arpa).unwrap())).lines() {
        let line = line.unwrap();
        if line.is_empty() || line == "\\data\\" || line == "\\end\\" {
            continue;
        }
        if let Some(c) = line.strip_prefix("ngram ") {
            let (o, n) = c.split_once('=').unwrap();
            counts[o.parse::<usize>().unwrap()] = n.parse().unwrap();
            continue;
        }
        if line.starts_with('\\') {
            order = line[1..2].parse().unwrap();
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let lp: f64 = f[0].parse().unwrap();
        let bow: f64 = f.get(2).map(|b| b.parse().unwrap()).unwrap_or(0.0);
        match order {
            1 => {
                idx.insert(f[1].to_string(), words.len() as u32);
                words.push(f[1].to_string());
                uni.push((lp, bow));
            }
            2 => {
                let (a, b) = f[1].split_once(' ').unwrap();
                bi.insert(key2(idx[a], idx[b]), (lp, bow));
            }
            _ => {
                let w: Vec<&str> = f[1].split(' ').collect();
                tri.insert(key(idx[w[0]], idx[w[1]], idx[w[2]]), lp);
            }
        }
    }
    assert_eq!([uni.len(), bi.len(), tri.len()], [counts[1], counts[2], counts[3]], "section sizes");
    let bos = idx["<s>"];
    let unk = idx["<unk>"];
    // log10 p(w | u v), or p(w | v) when the history is just v.
    let logp = |h: Option<u32>, v: u32, w: u32| -> f64 {
        let mut bo = 0.0;
        if let Some(u) = h {
            if let Some(p) = tri.get(&key(u, v, w)) {
                return *p;
            }
            bo = bi.get(&key2(u, v)).map(|x| x.1).unwrap_or(0.0);
        }
        bo + match bi.get(&key2(v, w)) {
            Some(x) => x.0,
            None => uni[v as usize].1 + uni[w as usize].0,
        }
    };
    let mut res: Vec<(String, f64, u64)> = Vec::new();
    for line in BufReader::new(File::open(eval).unwrap()).lines() {
        let line = line.unwrap();
        let (cat, text) = line.split_once('\t').unwrap();
        let ci = match res.iter().position(|r| r.0 == cat) {
            Some(i) => i,
            None => {
                res.push((cat.to_string(), 0.0, 0));
                res.len() - 1
            }
        };
        let (mut h, mut v) = (None, bos);
        for t in text.split(' ').filter(|t| !t.is_empty()).chain(["</s>"]) {
            let w = idx.get(t).copied().unwrap_or(unk);
            res[ci].1 += logp(h, v, w);
            res[ci].2 += 1;
            h = Some(v);
            v = w;
        }
    }
    // Sums over the whole vocabulary for sampled histories.
    let mut rng = 0x2545f4914f6cdd1du64;
    let mut next = |n: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng % n as u64) as usize
    };
    let mut ctx: Vec<u64> = bi.iter().filter(|x| x.1 .1 != 0.0).map(|x| *x.0).collect();
    ctx.sort_unstable();
    let mut all: Vec<u64> = bi.keys().copied().collect();
    all.sort_unstable();
    let mut hs: Vec<(Option<u32>, u32)> = vec![(None, bos)];
    for _ in 0..if ctx.is_empty() { 0 } else { 60 } {
        let k = ctx[next(ctx.len())];
        hs.push((Some((k >> 21) as u32), k as u32 & M));
    }
    for _ in 0..if all.is_empty() { 0 } else { 20 } {
        let k = all[next(all.len())];
        hs.push((Some((k >> 21) as u32), k as u32 & M));
    }
    for _ in 0..20 {
        let (a, b) = (next(words.len()) as u32, next(words.len()) as u32);
        if b != bos {
            hs.push((Some(a), b));
            hs.push((None, b));
        }
    }
    let uni_sum: f64 = (0..words.len()).filter(|&w| w as u32 != bos).map(|w| 10f64.powf(uni[w].0)).sum();
    let sums: Vec<f64> = par(hs.len(), 3, |i| {
        let (h, v) = hs[i];
        (0..words.len() as u32).filter(|&w| w != bos).map(|w| 10f64.powf(logp(h, v, w))).sum()
    });
    let worst = sums.iter().fold(0.0f64, |a, s| a.max((s - 1.0).abs()));
    let ppl: Vec<String> = res.iter().map(|r| format!("\"{}\": {:.2}", r.0, 10f64.powf(-r.1 / r.2 as f64))).collect();
    println!(
        "{{\"ngrams\": [{}, {}, {}], \"perplexity\": {{{}}}, \"sum_check\": {{\"histories\": {}, \"unigram_sum\": {uni_sum:.8}, \"max_abs_error\": {worst:.3e}}}}}",
        uni.len(), bi.len(), tri.len(), ppl.join(", "), sums.len()
    );
}
