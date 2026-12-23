//! `keystroke-build pack <lang> <build/lm/lang> <model file>` packs a model.
//! `keystroke-build eval|tune <model file> <benchmark files...>` scores and tunes.
//! `keystroke-build try <model file> <layout> [text]` corrects text or stdin.

mod eval;

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::exit;
use std::sync::Arc;
use std::time::Instant;

use flate2::read::MultiGzDecoder;
use keystroke_core::channel::Habit;
use keystroke_core::endings::Endings;
use keystroke_core::lm::{pack_backoff, pack_cost, CharLm};
use keystroke_core::model::{Model, SPECIALS};
use keystroke_core::{Context, Engine, Geometry, Layout, Options};
use rustc_hash::FxHashMap;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const LN10: f32 = std::f32::consts::LN_10;

/// Languages whose endings tell a form that the vocabulary lacks from a
/// misspelling. In English they do not: `begining` looks like `begin` + `ing`.
const INFLECTED: [&str; 7] = ["el", "es", "it", "pl", "ru", "tr", "uk"];

fn pack(lang: &str, dir: &Path, out: &Path) -> Res<()> {
    let mut m = Model {
        lang: lang.into(),
        ..Model::default()
    };
    m.words = SPECIALS.iter().map(|s| s.to_string()).collect();
    m.trusted = vec![true; SPECIALS.len()];
    let mut counts = vec![0f32; SPECIALS.len()];
    for line in BufReader::new(File::open(dir.join("vocab.tsv"))?).lines() {
        let line = line?;
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 4 || f[0].starts_with('<') || f[0] == "word" {
            continue;
        }
        if f[2] != f[0] {
            m.surface.insert(m.words.len() as u32, f[2].into());
        }
        m.words.push(f[0].into());
        counts.push(f[1].parse()?);
        m.trusted.push(f[3] == "1");
    }
    m.index();
    if let Ok(text) = std::fs::read_to_string(dir.join("notice.txt")) {
        m.notice = text;
    }
    let n = m.words.len();
    let lm = &mut m.lm;
    lm.uni = vec![255; n];
    lm.uni_backoff = vec![pack_backoff(0.0); n];
    let mut bi: Vec<(u32, u32, u8, u8)> = vec![];
    let mut tri: Vec<(u32, u32, u32, u8)> = vec![];
    let mut order = 0;
    let mut missing = 0usize;
    let ids = &m.ids;
    let gz = MultiGzDecoder::new(File::open(dir.join("lm.arpa.gz"))?);
    for line in BufReader::with_capacity(1 << 20, gz).lines() {
        let line = line?;
        if let Some(rest) = line.strip_prefix('\\') {
            order = rest
                .chars()
                .next()
                .and_then(|c| c.to_digit(10))
                .unwrap_or(0);
            continue;
        }
        let mut f = line.split(['\t', ' ']);
        let (Some(p), true) = (f.next().and_then(|p| p.parse::<f32>().ok()), order > 0) else {
            continue;
        };
        let mut w = [0u32; 3];
        let mut known = true;
        for slot in w.iter_mut().take(order as usize) {
            match f.next().and_then(|x| ids.get(x)) {
                Some(&id) => *slot = id,
                None => known = false,
            }
        }
        if !known {
            missing += 1;
            continue;
        }
        let c = pack_cost(-p * LN10);
        let b = pack_backoff(-f.next().and_then(|b| b.parse::<f32>().ok()).unwrap_or(0.0) * LN10);
        match order {
            1 => {
                lm.uni[w[0] as usize] = c;
                lm.uni_backoff[w[0] as usize] = b;
            }
            2 => bi.push((w[0], w[1], c, b)),
            _ => tri.push((w[0], w[1], w[2], c)),
        }
    }
    bi.sort_unstable();
    tri.sort_unstable();
    let mut at: FxHashMap<(u32, u32), u32> = FxHashMap::default();
    lm.bi_start = vec![0; n + 1];
    for (i, &(a, b, c, back)) in bi.iter().enumerate() {
        at.insert((a, b), i as u32);
        lm.bi_start[a as usize + 1] += 1;
        lm.bi_word.push(b);
        lm.bi.push(c);
        lm.bi_backoff.push(back);
    }
    for i in 0..n {
        lm.bi_start[i + 1] += lm.bi_start[i];
    }
    lm.tri_start = vec![0; bi.len() + 1];
    let mut orphans = 0usize;
    for &(a, b, w, c) in &tri {
        match at.get(&(a, b)) {
            Some(&p) => {
                lm.tri_start[p as usize + 1] += 1;
                lm.tri_word.push(w);
                lm.tri.push(c);
            }
            None => orphans += 1,
        }
    }
    for i in 0..bi.len() {
        lm.tri_start[i + 1] += lm.tri_start[i];
    }
    // Every word counts, common ones a little more, so that rare word shapes
    // are learned as well.
    let words = m
        .words
        .iter()
        .zip(&counts)
        .zip(&m.trusted)
        .skip(SPECIALS.len());
    m.chars = CharLm::train(
        words
            .filter(|(_, &t)| t)
            .map(|((w, &c), _)| (w.as_str(), (c + 1.0).ln().max(1.0))),
    );
    if INFLECTED.contains(&lang) {
        let words = m.words.iter().zip(&m.trusted).skip(SPECIALS.len());
        m.endings = Endings::learn(words.filter(|(_, &t)| t).map(|(w, _)| w.as_str()));
    }
    if let Ok(text) = std::fs::read_to_string(dir.join("habits.tsv")) {
        for line in text.lines() {
            if let [want, got, cost] = line.split('\t').collect::<Vec<_>>()[..] {
                let cost = cost.parse()?;
                m.habits.push(Habit {
                    want: want.into(),
                    got: got.into(),
                    cost,
                });
            }
        }
    }
    let bytes = m.to_bytes();
    std::fs::write(out, &bytes)?;
    println!(
        "{lang}: {} words, {} bigrams, {} trigrams, {} character grams, {:.1} MB; skipped {missing} n-grams with unknown words, {orphans} without a context",
        n - SPECIALS.len(),
        bi.len(),
        tri.len() - orphans,
        m.chars.grams.len(),
        bytes.len() as f64 / 1e6
    );
    Ok(())
}

fn attempt(model: &Path, layout: &str, text: Option<&str>) -> Res<()> {
    let start = Instant::now();
    let model = Arc::new(Model::from_bytes(&std::fs::read(model)?)?);
    let loaded = start.elapsed();
    let geometry = Geometry::from_json(&std::fs::read_to_string("data/geometry.json")?)?;
    let path = format!("data/layouts/{layout}.json");
    let layout = Layout::from_json(&std::fs::read_to_string(path)?, &geometry)?;
    let options = match std::env::var("KEYSTROKE_OPTIONS") {
        Ok(p) => serde_json::from_str(&std::fs::read_to_string(p)?)?,
        Err(_) => Options::default(),
    };
    let engine = Engine::new(model, &geometry, layout, options);
    eprintln!("model {loaded:.0?}, ready after {:.0?}", start.elapsed());
    let mut input = String::new();
    match text {
        Some(t) => input.push_str(t),
        None => {
            std::io::stdin().read_to_string(&mut input)?;
        }
    }
    let start = Instant::now();
    let mut out = std::io::stdout().lock();
    for line in input.lines() {
        let c = engine.correct(line);
        writeln!(
            out,
            "{}\t[{} {:.1}, as typed {:.1}]",
            c.text, c.typing, c.cost, c.literal_cost
        )?;
        if text.is_some() {
            for s in engine.suggest(line, &Context::default(), 5) {
                writeln!(out, "    {:.3}  {}", s.probability, s.text)?;
            }
        }
    }
    let words = input.split_whitespace().count().max(1);
    eprintln!(
        "{:.2} ms per word",
        start.elapsed().as_secs_f64() * 1e3 / words as f64
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["pack", lang, dir, out] => pack(lang, Path::new(dir), Path::new(out)),
        ["eval", ref rest @ ..] if rest.len() > 1 => eval::main(false, rest),
        ["tune", ref rest @ ..] if rest.len() > 1 => eval::main(true, rest),
        ["try", model, layout] => attempt(Path::new(model), layout, None),
        ["try", model, layout, text] => attempt(Path::new(model), layout, Some(text)),
        _ => {
            eprintln!(
                "usage: keystroke-build pack <lang> <dir> <out> | try <model> <layout> [text]"
            );
            exit(2);
        }
    };
    if let Err(e) = done {
        eprintln!("error: {e}");
        exit(1);
    }
}
