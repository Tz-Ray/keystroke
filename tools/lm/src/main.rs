//! kslm: the fast parts of the Keystroke language-model build.
//! `tools/build_lm.py` runs it; see that file for the order of the steps.

mod ads;
mod corpus;
mod kn;
mod tokenize;
mod typos;

use std::io::Read;
use std::path::Path;

fn threads() -> usize {
    std::env::var("KSLM_THREADS").ok().and_then(|s| s.parse().ok()).unwrap_or(3)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = |i: usize| Path::new(&a[i]);
    match a.get(1).map(String::as_str) {
        Some("test") => std::process::exit((tokenize::check_tests() > 0) as i32),
        Some("tokenize") => {
            // One document per line on stdin, one sentence per line on stdout.
            let rules = tokenize::Rules::new(&a[2]);
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).unwrap();
            let mut out = Vec::new();
            for line in s.lines() {
                tokenize::tokenize(line, &rules, &mut out);
            }
            for sent in out {
                println!("{}", sent.iter().map(|t| t.text()).collect::<Vec<_>>().join(" "));
            }
        }
        Some("bench") => {
            let rules = tokenize::Rules::new(&a[2]);
            let text = std::fs::read_to_string(&a[3]).unwrap();
            let docs: Vec<&str> = text.lines().collect();
            let t = std::time::Instant::now();
            let mut n = 0;
            for d in &docs {
                n += tokenize::normalise(d, &rules).len();
            }
            eprintln!("normalise {:?} {n}", t.elapsed());
            let t = std::time::Instant::now();
            let mut out = Vec::new();
            let mut toks = 0;
            for d in &docs {
                out.clear();
                tokenize::tokenize(d, &rules, &mut out);
                toks += out.iter().map(|s| s.len()).sum::<usize>();
            }
            eprintln!("tokenize {:?} {toks} tokens, {:.1} MB/s", t.elapsed(), text.len() as f64 / 1e6 / t.elapsed().as_secs_f64());
        }
        Some("words") => corpus::words(&a[2], &a[5..], p(3), a[4].parse().unwrap(), threads()),
        Some("encode") => corpus::encode(&a[2], &a[7..], p(3), p(4), a[5].parse::<f64>().unwrap() as u64, a[6].parse().unwrap(), threads()),
        Some("typos") => typos::typos(p(2), p(3), p(4), threads()),
        Some("idcount") => kn::idcount(p(2), a[3].parse().unwrap(), p(4)),
        Some("kn") => kn::build(p(2), p(3), p(4), p(5), p(6), a[7].parse::<f64>().unwrap() as usize, a[8].parse().unwrap(), threads(), a.get(9).map(String::as_str) == Some("adapt")),
        Some("check") => kn::check(p(2), p(3)),
        _ => {
            eprintln!(
                "usage: kslm test | tokenize LANG | words LANG OUT MIN RAW.. | encode LANG WORDS DIR TOKENS CASUAL RAW.. \
                 | typos LIST DIR OUT | idcount DIR N OUT | kn DIR WIDE VOCAB EVAL OUT.arpa.gz TARGET PARTS [adapt] | check ARPA EVAL"
            );
            std::process::exit(2);
        }
    }
}
