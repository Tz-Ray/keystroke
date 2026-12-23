//! The engine as a Python extension module. The friendly side of it is in
//! `python/keystroke`.

use std::collections::BTreeMap;

use keystroke_core::explain::by_word;
use keystroke_core::text::{Rules, NUMBER, UNKNOWN};
use keystroke_core::{Change, Context, Corrector, Model, Options, Outcome, Reading};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

mod data {
    include!(concat!(env!("OUT_DIR"), "/data.rs"));
}

fn bad(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

/// `(start, end, from, to)`, counted in characters as Python does.
type PyChange = (usize, usize, String, String);
/// `(kind, hand, columns, active layout)`
type PyReading = (&'static str, Option<&'static str>, i8, Option<String>);
type PyOutcome = (
    String,
    Vec<PyChange>,
    String,
    String,
    String,
    PyReading,
    f32,
    f32,
);

fn count_chars(text: &str, changes: Vec<Change>) -> Vec<PyChange> {
    let (mut byte, mut chars) = (0, 0);
    let mut at = |to: usize| {
        chars += text[byte..to].chars().count();
        byte = to;
        chars
    };
    changes
        .into_iter()
        .map(|c| (at(c.start), at(c.end), c.from, c.to))
        .collect()
}

fn for_python(text: &str, o: Outcome) -> PyOutcome {
    let changes = match o.reading {
        Reading::Direct => o.changes,
        // These readings change the line as a whole.
        _ => o.changes.iter().flat_map(by_word).collect(),
    };
    let reading = match o.reading {
        Reading::Direct => ("direct", None, 0, None),
        Reading::ShiftedHands { hand, columns } => ("shifted_hands", Some(hand), columns, None),
        Reading::WrongLayout { active } => ("wrong_layout", None, 0, Some(active)),
    };
    (
        o.text,
        count_chars(text, changes),
        o.lang,
        o.layout,
        o.typing,
        reading,
        o.cost,
        o.literal_cost,
    )
}

#[pyclass(module = "keystroke._core", frozen)]
struct Engine {
    corrector: Corrector,
    lang: String,
    layout: String,
    also: Vec<(String, String)>,
}

#[pymethods]
impl Engine {
    /// `options` is JSON, `models` the contents of model files, `words` what the
    /// typist's own language lacks.
    #[new]
    fn new(
        py: Python<'_>,
        lang: String,
        layout: String,
        also: Vec<(String, String)>,
        models: Vec<Vec<u8>>,
        options: &str,
        words: Vec<String>,
    ) -> PyResult<Self> {
        let options: Options = serde_json::from_str(options).map_err(bad)?;
        py.detach(|| {
            let mut corrector = Corrector::new(data::GEOMETRY, options).map_err(bad)?;
            for (id, json) in data::LAYOUTS {
                if *id == layout || also.iter().any(|a| a.1 == *id) {
                    corrector.add_layout(json).map_err(bad)?;
                }
            }
            for m in &models {
                corrector.add_model(m).map_err(bad)?;
            }
            if !words.is_empty() {
                corrector.add_words(&lang, &words).map_err(bad)?;
            }
            // Build everything now, so that the first correction is not slow.
            corrector.engine(&lang, &layout).map_err(bad)?;
            for (lang, layout) in &also {
                corrector.engine(lang, layout).map_err(bad)?;
            }
            Ok(Engine {
                corrector,
                lang,
                layout,
                also,
            })
        })
    }

    fn correct(&self, py: Python<'_>, text: &str) -> PyResult<PyOutcome> {
        py.detach(|| self.one(text))
    }

    /// Corrects many texts on `threads` threads (0: one per processor).
    fn correct_many(
        &self,
        py: Python<'_>,
        texts: Vec<String>,
        threads: usize,
    ) -> PyResult<Vec<PyOutcome>> {
        py.detach(|| {
            let threads = match threads {
                0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
                n => n,
            }
            .min(texts.len());
            if threads < 2 {
                return texts.iter().map(|t| self.one(t)).collect();
            }
            let next = std::sync::atomic::AtomicUsize::new(0);
            let work = || {
                let mut done = vec![];
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    match texts.get(i) {
                        Some(t) => done.push((i, self.one(t))),
                        None => return done,
                    }
                }
            };
            let mut all: Vec<(usize, PyResult<PyOutcome>)> = std::thread::scope(|s| {
                let running: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
                running
                    .into_iter()
                    .flat_map(|t| t.join().expect("a correcting thread panicked"))
                    .collect()
            });
            all.sort_unstable_by_key(|r| r.0);
            all.into_iter().map(|r| r.1).collect()
        })
    }

    fn suggest(
        &self,
        py: Python<'_>,
        word: &str,
        left: &str,
        right: &str,
        count: usize,
        typing: Option<&str>,
    ) -> PyResult<Vec<(String, f32)>> {
        py.detach(|| {
            let context = Context {
                left,
                right,
                typing,
            };
            let found = self
                .corrector
                .suggest(word, &self.lang, &self.layout, &context, count)
                .map_err(bad)?;
            Ok(found.into_iter().map(|s| (s.text, s.probability)).collect())
        })
    }
}

impl Engine {
    fn one(&self, text: &str) -> PyResult<PyOutcome> {
        let o = self
            .corrector
            .correct(text, &self.lang, &self.layout, &self.also)
            .map_err(bad)?;
        Ok(for_python(text, o))
    }
}

/// A model file made from word counts. Words may be written with their usual
/// capitals: `London` is then restored as such.
#[pyfunction]
fn model_from_counts<'py>(
    py: Python<'py>,
    lang: &str,
    counts: Vec<(String, f64)>,
) -> PyResult<Bound<'py, PyBytes>> {
    let rules = Rules::new(lang);
    let mut words: BTreeMap<String, (f64, f64, Option<String>)> = BTreeMap::new();
    for (word, count) in counts {
        if !(count.is_finite() && count > 0.0) {
            return Err(bad(format!(
                "the count of {word:?} must be positive, not {count}"
            )));
        }
        let tokens = rules.whole(&word).tokens;
        let whole = tokens.len() == 1;
        for t in tokens {
            if t == NUMBER || t == UNKNOWN {
                return Err(bad(format!("{word:?} is not a word")));
            }
            let e = words.entry(t).or_default();
            e.0 += count;
            // The commonest way of writing it wins.
            if whole && count > e.1 {
                e.1 = count;
                e.2 = Some(word.clone());
            }
        }
    }
    if words.is_empty() {
        return Err(bad("at least one word is needed"));
    }
    let mut sorted: Vec<_> = words.iter().collect();
    sorted.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    let list: Vec<(&str, f32)> = sorted
        .iter()
        .map(|(w, c)| (w.as_str(), c.0 as f32))
        .collect();
    let mut model = Model::from_counts(lang, &list);
    for (word, (_, _, surface)) in &words {
        if let (Some(id), Some(s)) = (model.id(word), surface) {
            if s != word && rules.normal(s) == *word {
                model.surface.insert(id, s.clone());
            }
        }
    }
    Ok(PyBytes::new(py, &model.to_bytes()))
}

/// What a model file says about its sources.
#[pyfunction]
fn model_notice(data: &[u8]) -> PyResult<String> {
    Model::notice_of(data).map_err(bad)
}

/// The engine's options and their defaults, as JSON.
#[pyfunction]
fn default_options() -> PyResult<String> {
    serde_json::to_string(&Options::default()).map_err(bad)
}

/// `data/layouts/index.json`
#[pyfunction]
fn layout_index() -> &'static str {
    data::INDEX
}

/// The layouts as `(id, JSON)`.
#[pyfunction]
fn layout_files() -> Vec<(&'static str, &'static str)> {
    data::LAYOUTS.to_vec()
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_class::<Engine>()?;
    m.add_function(wrap_pyfunction!(model_from_counts, m)?)?;
    m.add_function(wrap_pyfunction!(model_notice, m)?)?;
    m.add_function(wrap_pyfunction!(default_options, m)?)?;
    m.add_function(wrap_pyfunction!(layout_index, m)?)?;
    m.add_function(wrap_pyfunction!(layout_files, m)?)?;
    Ok(())
}
