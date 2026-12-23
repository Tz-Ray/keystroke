//! Reading raw text (documents separated by NUL), word counts and encoding.

use crate::ads::is_ad;
use crate::tokenize::{split_eojeol, tokenize, Kind, Rules, Tok};
use memmap2::Mmap;
use rustc_hash::{FxHashMap, FxHashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

pub const EOS: u32 = 0;
pub const UNK: u32 = 1;
pub const NUM: u32 = 2;
pub const FIRST: u32 = 3;

pub struct Source {
    map: Mmap,
    parts: Vec<(usize, usize)>,
    pub tatoeba: bool,
    /// Held-out share, in thousandths of the documents.
    heldout: u64,
}

pub fn hash(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for c in bytes.chunks(8) {
        let mut b = [0u8; 8];
        b[..c.len()].copy_from_slice(c);
        h = (h ^ u64::from_le_bytes(b)).wrapping_mul(0x9e3779b97f4a7c15);
        h ^= h >> 29;
    }
    h = (h ^ (h >> 32)).wrapping_mul(0xd6e8feb86659fd93);
    h ^ (h >> 32)
}

impl Source {
    pub fn open(path: &str) -> Source {
        let map = unsafe { Mmap::map(&File::open(path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap() };
        let tatoeba = path.contains("tatoeba");
        let mut parts = Vec::new();
        let (mut a, n) = (0, map.len());
        while a < n {
            let mut b = (a + (4 << 20)).min(n);
            while b < n && map[b - 1] != 0 {
                b += 1;
            }
            parts.push((a, b));
            a = b;
        }
        let heldout = if tatoeba {
            let docs = map.iter().filter(|&&b| b == 0).count() as u64;
            (5_000_000 / docs.max(1)).clamp(5, 200)
        } else {
            2
        };
        Source { map, parts, tatoeba, heldout }
    }

    fn docs(&self, part: usize) -> impl Iterator<Item = (&str, u64)> {
        let (a, b) = self.parts[part];
        self.map[a..b].split(|&b| b == 0).filter(|d| !d.is_empty())
            .filter_map(|d| std::str::from_utf8(d).ok())
            .filter(|s| self.tatoeba || !is_ad(s))
            .map(|s| (s, hash(s.as_bytes())))
    }

    fn is_heldout(&self, h: u64) -> bool {
        h % 1000 < self.heldout
    }
}

/// Runs `f(worker, source, part)` over all parts of all sources.
fn for_parts(sources: &[Source], threads: usize, f: impl Fn(usize, &Source, usize) + Sync) {
    let jobs: Vec<(usize, usize)> = sources.iter().enumerate().flat_map(|(s, x)| (0..x.parts.len()).map(move |p| (s, p))).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for w in 0..threads {
            let (jobs, next, f) = (&jobs, &next, &f);
            sc.spawn(move || loop {
                let i = next.fetch_add(1, Relaxed);
                let Some(&(s, p)) = jobs.get(i) else { break };
                f(w, &sources[s], p);
            });
        }
    });
}

/// Tatoeba uses the names Tom and Mary in a fifth of its sentences. Nine in
/// ten of those are left out so the names keep a realistic frequency.
fn stock_name(sents: &[Vec<Tok>]) -> bool {
    const NAMES: &[&str] = &["tom", "tom's", "toms", "toma", "tomowi", "tomem", "tomie", "tomu", "tomás", "mary", "mary's",
        "marys", "maria", "marie", "marii", "том", "тома", "тому", "томом", "томе", "томові", "мэри", "мері", "мария", "марія", "τομ", "μαίρη", "μαρία"];
    sents.iter().flatten().any(|t| t.kind == Kind::Word && (NAMES.contains(&t.low.as_str()) || t.low.starts_with("톰") || t.low.starts_with("메리")))
}

fn sentence_hash(s: &[Tok]) -> u64 {
    let mut h = 17u64;
    for t in s {
        h = h.rotate_left(5) ^ hash(t.text().as_bytes());
        h = h.wrapping_mul(0x9e3779b97f4a7c15);
    }
    h ^ (h >> 31)
}

#[derive(Default)]
struct Entry {
    web: u32,
    tat: u32,
    df: u32,
    last: u32,
    /// Occurrences where casing is informative, and how many were lowercase.
    seen: u32,
    lower: u32,
    forms: Vec<(Box<str>, u32)>,
}

/// Casing is informative away from the sentence start, in sentences that are
/// mostly lowercase (not headlines).
fn casing_ok(s: &[Tok]) -> bool {
    let words = s.iter().filter(|t| t.kind == Kind::Word);
    let (mut n, mut low) = (0, 0);
    for t in words {
        n += 1;
        low += t.surf.starts_with(|c: char| !c.is_uppercase()) as usize;
    }
    n >= 3 && low * 2 >= n
}

/// `words`: counts of every word type.
pub fn words(lang: &str, raw: &[String], out: &Path, min: u64, threads: usize) {
    let sources: Vec<Source> = raw.iter().map(|p| Source::open(p)).collect();
    let rules = Rules::new(lang);
    let locals: Vec<Mutex<FxHashMap<Box<str>, Entry>>> = (0..threads).map(|_| Mutex::new(FxHashMap::default())).collect();
    let (tokens, docs) = (AtomicU64::new(0), AtomicU64::new(0));
    for_parts(&sources, threads, |w, src, part| {
        let mut map = locals[w].lock().unwrap();
        let mut sents = Vec::new();
        for (doc, h) in src.docs(part) {
            if src.is_heldout(h) {
                continue;
            }
            sents.clear();
            tokenize(doc, &rules, &mut sents);
            if src.tatoeba && stock_name(&sents) && h / 1000 % 10 != 0 {
                continue;
            }
            docs.fetch_add(1, Relaxed);
            for s in &sents {
                tokens.fetch_add(s.len() as u64, Relaxed);
                let casing = casing_ok(s);
                for (i, t) in s.iter().enumerate() {
                    if t.kind != Kind::Word {
                        continue;
                    }
                    if !map.contains_key(t.low.as_str()) {
                        map.insert(t.low.as_str().into(), Entry::default());
                    }
                    let e = map.get_mut(t.low.as_str()).unwrap();
                    if src.tatoeba { e.tat += 1 } else { e.web += 1 }
                    if e.last != h as u32 {
                        e.last = h as u32;
                        e.df += 1;
                    }
                    if i > 0 && casing {
                        e.seen += 1;
                        if t.surf == t.low {
                            e.lower += 1;
                        } else if let Some(f) = e.forms.iter_mut().find(|f| *f.0 == *t.surf) {
                            f.1 += 1;
                        } else if e.forms.len() < 12 {
                            e.forms.push((t.surf.as_str().into(), 1));
                        }
                    }
                }
            }
        }
        // Keep memory bounded: words seen once by this thread are forgotten
        // when the table gets large. They are far below every threshold.
        if map.len() > 6_000_000 {
            map.retain(|_, e| e.web + e.tat > 1);
        }
    });
    let mut maps = locals.into_iter().map(|m| m.into_inner().unwrap());
    let mut all = maps.next().unwrap();
    for m in maps {
        for (k, v) in m {
            let e = all.entry(k).or_default();
            e.web = e.web.saturating_add(v.web);
            e.tat = e.tat.saturating_add(v.tat);
            e.df += v.df;
            e.seen += v.seen;
            e.lower += v.lower;
            for (f, n) in v.forms {
                if let Some(x) = e.forms.iter_mut().find(|x| x.0 == f) { x.1 += n } else { e.forms.push((f, n)) }
            }
        }
    }
    let types = all.len();
    let mut rows: Vec<(Box<str>, Entry)> = all.into_iter().filter(|(_, e)| (e.web + e.tat) as u64 >= min).collect();
    rows.sort_unstable_by(|a, b| (b.1.web + b.1.tat).cmp(&(a.1.web + a.1.tat)).then(a.0.cmp(&b.0)));
    let mut f = BufWriter::new(File::create(out).unwrap());
    for (w, e) in &rows {
        // The commonest casing, or the lowercase form when casing was never informative.
        let best = e.forms.iter().max_by_key(|f| (f.1, std::cmp::Reverse(&f.0)));
        let (surf, n) = match best {
            Some((s, n)) if *n > e.lower => (&**s, *n),
            _ => (&**w, e.lower),
        };
        writeln!(f, "{w}\t{}\t{}\t{}\t{}\t{}\t{surf}\t{n}", e.web, e.tat, e.df, e.seen, e.lower).unwrap();
    }
    println!("{{\"documents\": {}, \"tokens\": {}, \"types\": {types}, \"types_kept\": {}}}", docs.into_inner(), tokens.into_inner(), rows.len());
}

/// First column of a TSV file, numbered from `FIRST`.
pub fn read_vocab(path: &Path) -> Vec<String> {
    BufReader::new(File::open(path).unwrap()).lines().map(|l| l.unwrap().split('\t').next().unwrap().to_string()).collect()
}

pub fn index(words: &[String]) -> FxHashMap<&str, u32> {
    words.iter().enumerate().map(|(i, w)| (w.as_str(), i as u32 + FIRST)).collect()
}

/// `encode`: the training text as word numbers, plus held-out sentences.
///
/// Documents that read like conversation are preferred: a document's score is
/// the mean log ratio of its words' frequencies in Tatoeba and in web text.
/// `casual` of the wanted tokens come from the top-scoring documents, the rest
/// from a random sample of the others.
pub fn encode(lang: &str, raw: &[String], words_tsv: &Path, dir: &Path, target: u64, casual: f64, threads: usize) {
    let sources: Vec<Source> = raw.iter().map(|p| Source::open(p)).collect();
    let rules = Rules::new(lang);
    let mut vocab = Vec::new();
    let mut counts = Vec::new();
    for l in BufReader::new(File::open(words_tsv).unwrap()).lines() {
        let l = l.unwrap();
        let mut c = l.split('\t');
        vocab.push(c.next().unwrap().to_string());
        counts.push((c.next().unwrap().parse::<f64>().unwrap(), c.next().unwrap().parse::<f64>().unwrap()));
    }
    let ids = index(&vocab);
    let split = |w: &str| if rules.splits_eojeol() { split_eojeol(w, |x| ids.get(x).copied()) } else { None };
    // A token as written to the held-out file: unknown Korean eojeol split.
    let render = |t: &Tok| -> String {
        if t.kind == Kind::Word && !ids.contains_key(t.low.as_str()) {
            if let Some((a, b)) = split(&t.low) {
                return format!("{} {}", vocab[(a - FIRST) as usize], vocab[(b - FIRST) as usize]);
            }
        }
        t.text().to_string()
    };
    let (web, tat) = counts.iter().fold((0.0, 0.0), |a, c| (a.0 + c.0, a.1 + c.1));
    // Smoothed towards the web frequency; clipped so that no word decides alone.
    let ratio: Vec<f32> = counts.iter().map(|&(w, t)| {
        let pw = (w + 1.0) / web;
        let pt = (t + 200.0 * pw) / (tat + 200.0);
        (pt / pw).ln().clamp(-1.5, 1.5) as f32
    }).collect();
    let score = |sents: &[Vec<Tok>]| -> (f32, u64) {
        let (mut s, mut n) = (0.0, 0u64);
        for t in sents.iter().flatten() {
            n += 1;
            if let Some(&i) = ids.get(t.low.as_str()) {
                s += ratio[(i - FIRST) as usize];
            }
        }
        (s / (n as f32 + 20.0), n)
    };

    // Held-out sentences first: they must not appear in training.
    let held = Mutex::new((Vec::new(), Vec::new(), FxHashSet::default()));
    let sample = Mutex::new(Vec::new());
    for_parts(&sources, threads, |_, src, part| {
        let mut sents = Vec::new();
        for (k, (doc, h)) in src.docs(part).enumerate() {
            let test = src.is_heldout(h);
            let probe = !src.tatoeba && (part * 7 + k) % 25 == 0;
            if !test && !probe {
                continue;
            }
            sents.clear();
            tokenize(doc, &rules, &mut sents);
            if probe {
                sample.lock().unwrap().push(score(&sents));
            }
            if test && !(src.tatoeba && stock_name(&sents) && h / 1000 % 10 != 0) {
                let sc = score(&sents).0;
                let mut g = held.lock().unwrap();
                for s in &sents {
                    if s.len() >= 4 {
                        g.2.insert(sentence_hash(s));
                    }
                    let line = s.iter().map(render).collect::<Vec<_>>().join(" ");
                    if src.tatoeba { g.1.push((h, line)) } else { g.0.push((h, sc, line)) }
                }
            }
        }
    });
    let mut sample = sample.into_inner().unwrap();
    sample.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let probed: u64 = sample.iter().map(|s| s.1).sum();
    let web_tokens = web + web * 0.02;
    let want = (target as f64 / web_tokens).min(1.0);
    let (mut cut, mut acc) = (f32::MIN, 0u64);
    if want < 1.0 {
        for s in &sample {
            acc += s.1;
            if acc as f64 >= probed as f64 * want * casual {
                cut = s.0;
                break;
            }
        }
    }
    let rest = if want < 1.0 { want * (1.0 - casual) / (1.0 - want * casual) } else { 1.0 };
    // The median score splits the held-out web text into a casual and a formal half.
    let median = sample.get(sample.len() / 2).map_or(0.0, |x| x.0);

    let (mut hw, mut ht, seen) = held.into_inner().unwrap();
    hw.sort_by(|a, b| a.0.cmp(&b.0));
    ht.sort_by(|a, b| a.0.cmp(&b.0));
    let mut f = BufWriter::new(File::create(dir.join("heldout_all.tsv")).unwrap());
    for (_, s, line) in &hw {
        writeln!(f, "{}\t{line}", if *s >= median { "web-casual" } else { "web-formal" }).unwrap();
    }
    for (_, line) in &ht {
        writeln!(f, "tatoeba\t{line}").unwrap();
    }

    // Sentences of 8 or more tokens are used at most three times (boilerplate).
    let repeats: Vec<AtomicU8> = (0..1usize << 28).map(|_| AtomicU8::new(0)).collect();
    let outs: Vec<Mutex<BufWriter<File>>> = (0..threads)
        .map(|i| Mutex::new(BufWriter::with_capacity(1 << 20, File::create(dir.join(format!("ids.{i}.bin"))).unwrap()))).collect();
    let stats: Vec<AtomicU64> = (0..6).map(|_| AtomicU64::new(0)).collect();
    for_parts(&sources, threads, |w, src, part| {
        let mut out = outs[w].lock().unwrap();
        let mut sents = Vec::new();
        for (doc, h) in src.docs(part) {
            if src.is_heldout(h) {
                continue;
            }
            sents.clear();
            tokenize(doc, &rules, &mut sents);
            if src.tatoeba {
                if stock_name(&sents) && h / 1000 % 10 != 0 {
                    continue;
                }
            } else if want < 1.0 && score(&sents).0 < cut && (h >> 12) % 100_000 >= (rest * 1e5) as u64 {
                continue;
            }
            stats[0].fetch_add(1, Relaxed);
            for s in &sents {
                if s.len() >= 4 {
                    let sh = sentence_hash(s);
                    if seen.contains(&sh) {
                        stats[4].fetch_add(1, Relaxed);
                        continue;
                    }
                    if s.len() >= 8 {
                        let r = &repeats[(sh >> 7) as usize & ((1 << 28) - 1)];
                        if r.load(Relaxed) >= 3 {
                            stats[5].fetch_add(1, Relaxed);
                            continue;
                        }
                        r.fetch_add(1, Relaxed);
                    }
                }
                stats[1].fetch_add(1, Relaxed);
                let mut n = 0;
                for t in s {
                    let id = match t.kind {
                        Kind::Num => NUM,
                        Kind::Skip => UNK,
                        Kind::Word => match ids.get(t.low.as_str()) {
                            Some(&i) => i,
                            None => match split(&t.low) {
                                Some((a, b)) => {
                                    out.write_all(&a.to_le_bytes()).unwrap();
                                    n += 1;
                                    b
                                }
                                None => UNK,
                            },
                        },
                    };
                    out.write_all(&id.to_le_bytes()).unwrap();
                    n += 1;
                }
                stats[if src.tatoeba { 3 } else { 2 }].fetch_add(n, Relaxed);
                out.write_all(&EOS.to_le_bytes()).unwrap();
            }
        }
    });
    let s: Vec<u64> = stats.iter().map(|x| x.load(Relaxed)).collect();
    println!("{{\"documents\": {}, \"sentences\": {}, \"web_tokens\": {}, \"tatoeba_tokens\": {}, \"heldout_duplicates_removed\": {}, \"repeated_sentences_removed\": {}, \"casual_share\": {casual}, \"casual_cut\": {cut}, \"other_rate\": {rest:.4}, \"heldout_sentences\": {}}}",
        s[0], s[1], s[2], s[3], s[4], s[5], hw.len() + ht.len());
}
