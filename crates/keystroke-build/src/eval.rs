//! Scores the engine on benchmark files and tunes its options on them.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use keystroke_core::{Corrector, Model, Options};
use serde_json::{json, Value};

use crate::Res;

struct Item {
    layout: String,
    /// The layout that was switched on, if it was the wrong one.
    active: Option<String>,
    text: String,
    target: Vec<String>,
}

pub struct Set {
    name: String,
    items: Vec<Item>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Score {
    pub words: usize,
    pub before: usize,
    pub after: usize,
    /// Correct records that the engine spoiled.
    pub spoiled: usize,
    pub right: usize,
}

fn words(s: &str) -> Vec<String> {
    let clean = s.to_lowercase().replace('\u{2019}', "'");
    let edge = |c: char| !c.is_alphanumeric();
    clean
        .split_whitespace()
        .map(|w| w.trim_matches(edge).to_owned())
        .filter(|w| !w.is_empty())
        .collect()
}

fn distance(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (diagonal + usize::from(x != y))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

pub struct Bench {
    corrector: Corrector,
    lang: String,
    pub sets: Vec<Set>,
    threads: usize,
    /// How much a changed word in clean text weighs. At 40, one in 400 is as
    /// bad as leaving a tenth of the typos in.
    alarm: f64,
}

impl Bench {
    pub fn load(model: &Path, files: &[&str], limit: usize, threads: usize) -> Res<Self> {
        let model = Model::from_bytes(&std::fs::read(model)?)?;
        let lang = model.lang.clone();
        let geometry = std::fs::read_to_string("data/geometry.json")?;
        let mut corrector = Corrector::new(&geometry, Options::default())?;
        corrector.add(model)?;
        let mut layouts: BTreeSet<String> = BTreeSet::new();
        let mut sets = vec![];
        for f in files {
            if f.contains(".test.") {
                return Err("test sets are for the final evaluation only".into());
            }
            let mut items = vec![];
            for line in std::fs::read_to_string(f)?.lines() {
                let v: Value = serde_json::from_str(line)?;
                if v["lang"] != lang.as_str() {
                    continue;
                }
                let get = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
                let active = v["active"].as_str().map(str::to_owned);
                layouts.insert(get("layout"));
                layouts.extend(active.clone());
                items.push(Item {
                    layout: get("layout"),
                    active,
                    text: get("text"),
                    target: words(&get("target")),
                });
                if items.len() == limit {
                    break;
                }
            }
            let name = Path::new(f)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            sets.push(Set { name, items });
        }
        for id in layouts {
            let json = std::fs::read_to_string(format!("data/layouts/{id}.json"))
                .map_err(|e| format!("layout {id:?}: {e}"))?;
            corrector.add_layout(&json)?;
            corrector.engine(&lang, &id)?;
        }
        Ok(Bench {
            corrector,
            lang,
            sets,
            threads,
            alarm: 40.0,
        })
    }

    /// Scores every set; `show` prints that many mistakes of each.
    pub fn run(&self, options: &Options, show: usize) -> Vec<Score> {
        let corrector = self.corrector.with_options(options.clone());
        let all: Vec<(usize, &Item)> = self
            .sets
            .iter()
            .enumerate()
            .flat_map(|(s, x)| x.items.iter().map(move |i| (s, i)))
            .collect();
        let next = AtomicUsize::new(0);
        let total = Mutex::new((
            vec![Score::default(); self.sets.len()],
            vec![0; self.sets.len()],
        ));
        std::thread::scope(|scope| {
            for _ in 0..self.threads {
                scope.spawn(|| {
                    let mut mine = vec![Score::default(); self.sets.len()];
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(s, item)) = all.get(k) else { break };
                        let own = [(self.lang.clone(), item.layout.clone())];
                        let (on, others) = match &item.active {
                            Some(active) => (active, &own[..]),
                            None => (&item.layout, &[][..]),
                        };
                        let out = corrector.correct(&item.text, &self.lang, on, others);
                        let out = out.expect("the model and the layouts are loaded").text;
                        let before = distance(&words(&item.text), &item.target);
                        let after = distance(&words(&out), &item.target);
                        let m = &mut mine[s];
                        m.words += item.target.len();
                        m.before += before;
                        m.after += after;
                        m.right += usize::from(after == 0);
                        m.spoiled += usize::from(before == 0 && after > 0);
                        if show > 0 && after > 0 {
                            let mut t = total.lock().unwrap();
                            if t.1[s] < show {
                                t.1[s] += 1;
                                let set = &self.sets[s].name;
                                println!(
                                    "{set}\n  typed {}\n  fixed {out}\n  meant {}",
                                    item.text,
                                    item.target.join(" ")
                                );
                            }
                        }
                    }
                    let mut t = total.lock().unwrap();
                    for (a, b) in t.0.iter_mut().zip(mine) {
                        a.words += b.words;
                        a.before += b.before;
                        a.after += b.after;
                        a.spoiled += b.spoiled;
                        a.right += b.right;
                    }
                });
            }
        });
        total.into_inner().unwrap().0
    }

    pub fn print(&self, scores: &[Score]) {
        println!(
            "{:<28}{:>7}{:>8}{:>9}{:>9}{:>9}{:>9}",
            "set", "items", "words", "WER in", "WER out", "removed", "spoiled"
        );
        for (set, s) in self.sets.iter().zip(scores) {
            let pc = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
            println!(
                "{:<28}{:>7}{:>8}{:>8.2}%{:>8.2}%{:>8.1}%{:>9}",
                set.name,
                set.items.len(),
                s.words,
                pc(s.before, s.words),
                pc(s.after, s.words),
                if s.before > 0 {
                    100.0 - pc(s.after, s.before)
                } else {
                    0.0
                },
                s.spoiled
            );
        }
    }

    /// What tuning minimises: the share of errors left on sets with typos,
    /// and false alarms on clean ones.
    fn objective(&self, scores: &[Score]) -> f64 {
        let one = |s: &Score| {
            if s.before * 200 > s.words {
                s.after as f64 / s.before as f64
            } else {
                self.alarm * s.after.saturating_sub(s.before) as f64 / s.words.max(1) as f64
            }
        };
        scores.iter().map(one).sum::<f64>() / scores.len() as f64
    }

    /// Coordinate descent: each option in turn, up and down, keeping gains.
    pub fn tune(&self, start: Options, rounds: usize, only: &str, out: &Path) -> Res<Options> {
        let mut best: Value = serde_json::to_value(&start)?;
        let mut score = self.objective(&self.run(&start, 0));
        println!("start {score:.4}");
        let mut names: Vec<(String, f64)> = vec![];
        for k in [
            "lm_weight",
            "caution",
            "caution_known",
            "caution_name",
            "caution_coined",
            "lazy",
            "untrusted",
            "unknown",
            "compound",
            "possessive",
            "repeated",
            "mixed",
            "punctuation",
            "prior",
            "split",
        ] {
            names.push((format!("/{k}"), 1.3));
        }
        for k in [
            "near",
            "mirror",
            "sound",
            "any",
            "double",
            "cross_hand_swap",
            "level",
            "apostrophe",
            "habit_weight",
        ] {
            names.push((format!("/params/{k}"), 1.6));
        }
        for r in 0..start.params.regimes.len() {
            for k in [
                "prior", "sub", "ins", "del", "swap", "space", "sigma_x", "sigma_y", "habit",
            ] {
                names.push((
                    format!("/params/regimes/{r}/{k}"),
                    if k.starts_with('s') && k.contains('_') {
                        1.2
                    } else {
                        1.6
                    },
                ));
            }
        }
        names.retain(|(name, _)| only.is_empty() || only.split(',').any(|o| name.contains(o)));
        for round in 0..rounds {
            let before = score;
            for (name, step) in &names {
                let step = step.powf(0.6f64.powi(round as i32));
                for factor in [step, 1.0 / step] {
                    let mut moved = false;
                    loop {
                        let mut v = best.clone();
                        let Some(slot) = v.pointer_mut(name) else {
                            break;
                        };
                        let old = slot.as_f64().unwrap_or(0.0);
                        let new = if old == 0.0 {
                            0.1 * (factor - 1.0)
                        } else {
                            old * factor
                        };
                        *slot = json!(new);
                        let o: Options = serde_json::from_value(v.clone())?;
                        if o.params
                            .regimes
                            .iter()
                            .any(|r| r.sub + r.ins + r.del + r.swap > 0.9)
                        {
                            break;
                        }
                        let s = self.objective(&self.run(&o, 0));
                        if s >= score - 1e-5 {
                            break;
                        }
                        println!("{s:.4}  {name} {old:.4} -> {new:.4}");
                        (best, score, moved) = (v, s, true);
                        std::fs::write(out, serde_json::to_string_pretty(&best)?)?;
                    }
                    if moved {
                        break;
                    }
                }
            }
            println!("round {round}: {score:.4}");
            if before - score < 2e-4 {
                break;
            }
        }
        Ok(serde_json::from_value(best)?)
    }
}

/// `eval` and `tune`: `<model> <files...> [--limit N] [--threads N]
/// [--options file] [--show N] [--rounds N] [--out file] [--only names]
/// [--alarm weight]`
pub fn main(tune: bool, args: &[&str]) -> Res<()> {
    let mut files = vec![];
    let (mut limit, mut threads, mut show, mut rounds) = (usize::MAX, 4, 0, 3);
    let mut options = Options::default();
    let mut out = "build/options.json";
    let mut only = "";
    let mut alarm = 40.0;
    let mut it = args[1..].iter();
    while let Some(&a) = it.next() {
        let mut value = || it.next().copied().ok_or(format!("{a} needs a value"));
        match a {
            "--limit" => limit = value()?.parse()?,
            "--threads" => threads = value()?.parse()?,
            "--show" => show = value()?.parse()?,
            "--rounds" => rounds = value()?.parse()?,
            "--out" => out = value()?,
            "--only" => only = value()?,
            "--alarm" => alarm = value()?.parse()?,
            "--options" => options = serde_json::from_str(&std::fs::read_to_string(value()?)?)?,
            _ => files.push(a),
        }
    }
    let mut bench = Bench::load(Path::new(args[0]), &files, limit, threads)?;
    bench.alarm = alarm;
    if tune {
        options = bench.tune(options, rounds, only, Path::new(out))?;
    }
    let start = Instant::now();
    let scores = bench.run(&options, show);
    bench.print(&scores);
    let words: usize = scores.iter().map(|s| s.words).sum();
    let ms = start.elapsed().as_secs_f64() * 1e3 * threads as f64 / words.max(1) as f64;
    println!(
        "objective {:.4}, {ms:.2} ms per word and thread",
        bench.objective(&scores)
    );
    Ok(())
}
