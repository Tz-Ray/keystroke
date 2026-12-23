//! Finds misspellings in the word list by comparing the contexts of a word
//! with those of a similar, much more frequent word.

use crate::corpus::{index, read_vocab, EOS, FIRST};
use memmap2::Mmap;
use rustc_hash::FxHashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use unicode_normalization::UnicodeNormalization;

pub fn open_ids(dir: &Path) -> Vec<Mmap> {
    let mut v = Vec::new();
    while let Ok(f) = File::open(dir.join(format!("ids.{}.bin", v.len()))) {
        v.push(unsafe { Mmap::map(&f).unwrap() });
    }
    v
}

pub fn as_ids(m: &Mmap) -> &[u32] {
    assert!(m.len() % 4 == 0 && m.as_ptr() as usize % 4 == 0);
    unsafe { std::slice::from_raw_parts(m.as_ptr() as *const u32, m.len() / 4) }
}

fn deletes(w: &str) -> Vec<String> {
    let c: Vec<char> = w.chars().collect();
    let mut v = vec![w.to_string()];
    for i in 0..c.len() {
        if i > 0 && c[i] == c[i - 1] {
            continue;
        }
        v.push(c.iter().enumerate().filter(|x| x.0 != i).map(|x| *x.1).collect());
    }
    v
}

fn fold(w: &str) -> String {
    w.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).map(|c| match c { 'ł' => 'l', 'đ' => 'd', 'ı' => 'i', 'ø' => 'o', c => c }).collect()
}

const K: usize = 300;

/// `list`: word, web count, Tatoeba count, status (`good` or `check`) for each wide-vocabulary word.
/// Writes: word, intended word(s), count, intended count, context score, kind, the intended word's own score.
pub fn typos(list: &Path, dir: &Path, out: &Path, threads: usize) {
    let words = read_vocab(list);
    let ids = index(&words);
    let (mut count, mut status) = (Vec::new(), Vec::new());
    for l in std::fs::read_to_string(list).unwrap().lines() {
        let c: Vec<&str> = l.split('\t').collect();
        count.push(c[1].parse::<u64>().unwrap() + c[2].parse::<u64>().unwrap());
        status.push(c[3].as_bytes()[0]);
    }
    // Index of the good words by their one-letter deletions and unaccented form.
    let mut del: FxHashMap<String, Vec<u32>> = FxHashMap::default();
    let mut plain: FxHashMap<String, Vec<u32>> = FxHashMap::default();
    let floor = count.iter().zip(&status).filter(|x| *x.1 == b'c').map(|x| *x.0).min().unwrap_or(1) * 8;
    for (i, w) in words.iter().enumerate() {
        if status[i] == b'g' && count[i] >= floor {
            if w.chars().count() >= 2 {
                for d in deletes(w) {
                    del.entry(d).or_default().push(i as u32);
                }
            }
            let f = fold(w);
            if f != *w {
                plain.entry(f).or_default().push(i as u32);
            }
        }
    }
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut joins: Vec<(u32, u32, u32)> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if status[i] != b'c' {
            continue;
        }
        let n = w.chars().count();
        if n < 2 {
            continue;
        }
        let mut c: Vec<u32> = deletes(w).iter().filter_map(|d| del.get(d)).flatten().copied()
            .chain(plain.get(&fold(w)).into_iter().flatten().copied())
            .filter(|&v| v as usize != i && count[v as usize] >= count[i] * 8 && !words[v as usize].starts_with('+')).collect();
        c.sort_unstable_by_key(|&v| (std::cmp::Reverse(count[v as usize]), v));
        c.dedup();
        c.truncate(8);
        pairs.extend(c.iter().map(|&v| (i as u32, v)));
        for (k, _) in w.char_indices().skip(1) {
            if let (Some(&a), Some(&b)) = (ids.get(&w[..k]), ids.get(&w[k..])) {
                let (a, b) = (a - FIRST, b - FIRST);
                if status[a as usize] == b'g' && status[b as usize] == b'g' && count[a as usize].min(count[b as usize]) >= count[i] * 4 {
                    joins.push((i as u32, a, b));
                }
            }
        }
    }
    // Context profiles: how often each of the commonest words stands left and right.
    let mut slot = vec![u32::MAX; words.len()];
    let mut slots = 0;
    for &(a, b) in &pairs {
        for x in [a, b] {
            if slot[x as usize] == u32::MAX {
                slot[x as usize] = slots;
                slots += 1;
            }
        }
    }
    let prof: Vec<AtomicU32> = (0..slots as usize * 2 * K).map(|_| AtomicU32::new(0)).collect();
    let bg: Vec<AtomicU32> = (0..2 * K).map(|_| AtomicU32::new(0)).collect();
    let join_count: FxHashMap<(u32, u32), AtomicU32> = joins.iter().map(|j| ((j.1, j.2), AtomicU32::new(0))).collect();
    let first_of_join: Vec<bool> = {
        let mut v = vec![false; words.len()];
        joins.iter().for_each(|j| v[j.1 as usize] = true);
        v
    };
    let maps = open_ids(dir);
    let mut parts = Vec::new();
    for m in &maps {
        let s = as_ids(m);
        let step = s.len() / 16 + 1;
        parts.extend((0..s.len()).step_by(step).map(|a| &s[a..(a + step).min(s.len())]));
    }
    // Feature 0 is any other word; 1.. are </s>, <unk>, <num> and the commonest words.
    let feat = |x: u32| if (x as usize) < K - 1 { x as usize + 1 } else { 0 };
    let next = AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                while let Some(s) = parts.get(next.fetch_add(1, Relaxed)) {
                    let mut left = EOS;
                    for (i, &x) in s.iter().enumerate() {
                        let right = s.get(i + 1).copied().unwrap_or(EOS);
                        if x >= FIRST {
                            let w = (x - FIRST) as usize;
                            if i % 16 == 0 {
                                bg[feat(left)].fetch_add(1, Relaxed);
                                bg[K + feat(right)].fetch_add(1, Relaxed);
                            }
                            if slot[w] != u32::MAX {
                                let b = slot[w] as usize * 2 * K;
                                prof[b + feat(left)].fetch_add(1, Relaxed);
                                prof[b + K + feat(right)].fetch_add(1, Relaxed);
                            }
                            if first_of_join[w] && right >= FIRST {
                                if let Some(c) = join_count.get(&(x - FIRST, right - FIRST)) {
                                    c.fetch_add(1, Relaxed);
                                }
                            }
                        }
                        left = x;
                    }
                }
            });
        }
    });
    let bgt: f64 = bg[..K].iter().map(|x| x.load(Relaxed) as f64).sum();
    let bgp: Vec<f64> = bg.iter().map(|x| (x.load(Relaxed) as f64 + 0.5) / bgt).collect();
    let get = |w: u32| -> Vec<f64> {
        let b = slot[w as usize] as usize * 2 * K;
        prof[b..b + 2 * K].iter().map(|x| x.load(Relaxed) as f64).collect()
    };
    // Mean log ratio of w's contexts under v's (smoothed) context distribution
    // against the background. `selfv`, the same for v's own contexts, is the
    // most a word used exactly like v can reach.
    let llr_of = |pw: &[f64], pv: &[f64]| -> f64 {
        let nv: f64 = pv[..K].iter().sum();
        let nw: f64 = pw[..K].iter().sum();
        let mut s = 0.0;
        for k in 0..2 * K {
            if pw[k] > 0.0 {
                s += pw[k] * ((pv[k] + 100.0 * bgp[k]) / (nv + 100.0) / bgp[k]).ln();
            }
        }
        s / nw.max(1.0)
    };
    let mut selfv: FxHashMap<u32, f64> = FxHashMap::default();
    let mut f = BufWriter::new(File::create(out).unwrap());
    for &(w, v) in &pairs {
        let (pw, pv) = (get(w), get(v));
        let sv = *selfv.entry(v).or_insert_with(|| llr_of(&pv, &pv));
        writeln!(f, "{}\t{}\t{}\t{}\t{:.4}\tedit\t{:.4}", words[w as usize], words[v as usize], count[w as usize], count[v as usize], llr_of(&pw, &pv), sv).unwrap();
    }
    for &(w, a, b) in &joins {
        let c = join_count[&(a, b)].load(Relaxed) as u64;
        if c > count[w as usize] {
            writeln!(f, "{}\t{} {}\t{}\t{c}\t0\tjoin\t0", words[w as usize], words[a as usize], words[b as usize], count[w as usize]).unwrap();
        }
    }
    println!("{{\"pairs\": {}, \"joins\": {}}}", pairs.len(), joins.len());
}
