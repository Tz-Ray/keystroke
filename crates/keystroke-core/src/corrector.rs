//! The front door: several languages and layouts, and text typed with the
//! hands or the layout in the wrong place.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::decode::{Change, Context, Correction, Engine, Options, Suggestion};
use crate::layout::{err, is_mark, Geometry, Hand, Layout, Result, Stroke};
use crate::model::Model;
use crate::text::{Kind, Rules};

/// Costs of the rarer explanations, in nats.
const SHIFTED_HANDS: f32 = 9.0;
const WRONG_LAYOUT: f32 = 7.0;
/// They are only tried when this much of the text makes no sense as it stands.
const UNREADABLE: f32 = 0.3;
/// The same for a layout that the typist is known to use as well.
const MISFIT: f32 = 0.05;

/// How the text had to be read to make sense of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reading {
    /// As it stands.
    Direct,
    /// One or both hands rested `columns` keys to the right (or left, if
    /// negative) of where they belong.
    ShiftedHands { hand: &'static str, columns: i8 },
    /// Another layout was switched on.
    WrongLayout { active: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub text: String,
    pub changes: Vec<Change>,
    pub lang: String,
    pub layout: String,
    pub typing: String,
    pub reading: Reading,
    pub cost: f32,
    pub literal_cost: f32,
}

type Engines = FxHashMap<(String, String), Arc<Engine>>;

pub struct Corrector {
    pub(crate) geometry: Geometry,
    options: Options,
    pub(crate) layouts: FxHashMap<String, Layout>,
    models: Vec<Arc<Model>>,
    engines: Mutex<Engines>,
}

impl Corrector {
    pub fn new(geometry_json: &str, options: Options) -> Result<Self> {
        if options.params.regimes.is_empty() {
            return err("options: at least one way of typing (regime) is needed");
        }
        Ok(Corrector {
            geometry: Geometry::from_json(geometry_json)?,
            options,
            layouts: FxHashMap::default(),
            models: vec![],
            engines: Mutex::default(),
        })
    }

    fn engines(&self) -> MutexGuard<'_, Engines> {
        self.engines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The same corrector with other options. Models are shared, not copied.
    pub fn with_options(&self, options: Options) -> Self {
        let again = |e: &Arc<Engine>| Arc::new(e.with_options(&self.geometry, options.clone()));
        let engines = self
            .engines()
            .iter()
            .map(|(k, e)| (k.clone(), again(e)))
            .collect();
        Corrector {
            geometry: self.geometry.clone(),
            layouts: self.layouts.clone(),
            models: self.models.clone(),
            engines: Mutex::new(engines),
            options,
        }
    }

    pub fn add_layout(&mut self, json: &str) -> Result<String> {
        let layout = Layout::from_json(json, &self.geometry)?;
        let id = layout.id.clone();
        self.engines().retain(|k, _| k.1 != id);
        self.layouts.insert(id.clone(), layout);
        Ok(id)
    }

    pub fn add_model(&mut self, bytes: &[u8]) -> Result<String> {
        self.add(Model::from_bytes(bytes)?)
    }

    pub fn add(&mut self, model: Model) -> Result<String> {
        let lang = model.lang.clone();
        self.engines().retain(|k, _| k.0 != lang);
        self.models.retain(|m| m.lang != lang);
        self.models.push(Arc::new(model));
        Ok(lang)
    }

    /// Makes words known that the typist uses: names, jargon, slang.
    pub fn add_words<S: AsRef<str>>(&mut self, lang: &str, words: &[S]) -> Result<()> {
        let Some(model) = self.models.iter_mut().find(|m| m.lang == lang) else {
            return err(format!("no model loaded for language {lang:?}"));
        };
        let rules = Rules::new(lang);
        let mut new = vec![];
        for word in words {
            let word = word.as_ref().trim();
            match &rules.chunks(word)[..] {
                [c] if c.kind == Kind::Word
                    && c.tokens.len() == 1
                    && c.end - c.start == word.len() =>
                {
                    new.push((c.tokens[0].clone(), word));
                }
                _ => return err(format!("{word:?} is not a single word")),
            }
        }
        self.engines
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|k, _| k.0 != lang);
        let model = Arc::make_mut(model);
        for (word, written) in new {
            model.learn(&word, written);
        }
        Ok(())
    }

    pub fn languages(&self) -> Vec<&str> {
        self.models.iter().map(|m| m.lang.as_str()).collect()
    }

    pub fn layouts(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self.layouts.keys().map(String::as_str).collect();
        out.sort_unstable();
        out
    }

    pub fn model(&self, lang: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.lang == lang).map(|m| &**m)
    }

    /// The engine for a language on a layout, built on first use.
    pub fn engine(&self, lang: &str, layout: &str) -> Result<Arc<Engine>> {
        let key = (lang.to_owned(), layout.to_owned());
        if let Some(e) = self.engines().get(&key) {
            return Ok(e.clone());
        }
        let Some(model) = self.models.iter().find(|m| m.lang == lang) else {
            return err(format!("no model loaded for language {lang:?}"));
        };
        let Some(l) = self.layouts.get(layout) else {
            return err(format!("no layout {layout:?} loaded"));
        };
        let e = Engine::new(
            model.clone(),
            &self.geometry,
            l.clone(),
            self.options.clone(),
        );
        let e = Arc::new(e);
        self.engines().insert(key, e.clone());
        Ok(e)
    }

    pub fn suggest(
        &self,
        word: &str,
        lang: &str,
        layout: &str,
        context: &Context,
        count: usize,
    ) -> Result<Vec<Suggestion>> {
        Ok(self.engine(lang, layout)?.suggest(word, context, count))
    }

    /// Corrects text typed in `lang` on `layout`. `others` are (language,
    /// layout) pairs the typist also uses: the text may be in one of those
    /// languages, or have been typed with the wrong one of the layouts on.
    pub fn correct(
        &self,
        text: &str,
        lang: &str,
        layout: &str,
        others: &[(String, String)],
    ) -> Result<Outcome> {
        let engine = self.engine(lang, layout)?;
        let outcome = |c: Correction, reading, lang: &str, layout: &str| Outcome {
            text: c.text,
            changes: c.changes,
            lang: lang.into(),
            layout: layout.into(),
            typing: c.typing,
            reading,
            cost: c.cost,
            literal_cost: c.literal_cost,
        };
        let direct = engine.correct(text);
        let literal_cost = direct.literal_cost;
        let mut best = outcome(direct, Reading::Direct, lang, layout);
        // Nothing much to explain: skip the exotic readings.
        if best.changes.is_empty() && engine.unknown_words(text) == 0 && others.is_empty() {
            return Ok(best);
        }
        let share = engine.unknown_share(text);
        let unreadable = share >= UNREADABLE;
        let nonsense = engine.nonsense_share(text);
        let mut consider = |c: Correction, extra: f32, reading, lang: &str, layout: &str| {
            if c.cost + extra < best.cost {
                let to = c.text.clone();
                let cost = c.cost + extra;
                let as_typed = reading == Reading::Direct;
                best = outcome(c, reading, lang, layout);
                best.cost = cost;
                best.literal_cost = literal_cost;
                if as_typed {
                    return; // its changes are changes of the typed text
                }
                best.changes = if to == text {
                    vec![]
                } else {
                    vec![Change {
                        start: 0,
                        end: text.len(),
                        from: text.into(),
                        to,
                    }]
                };
            }
        };
        if unreadable {
            for (hand, name) in [
                (Hand::Both, "both"),
                (Hand::Left, "left"),
                (Hand::Right, "right"),
            ] {
                for columns in [1i8, -1] {
                    let Some(t) = self.unshift(text, &engine.layout, hand, columns) else {
                        continue;
                    };
                    // A full search is slow on nonsense, so look first.
                    if engine.nonsense_share(&t) >= nonsense {
                        continue;
                    }
                    let reading = Reading::ShiftedHands {
                        hand: name,
                        columns,
                    };
                    consider(engine.correct(&t), SHIFTED_HANDS, reading, lang, layout);
                }
            }
        }
        let own = (lang.to_owned(), layout.to_owned());
        let mut ways: Vec<&(String, String)> = vec![&own];
        for way in others {
            if !self.layouts.contains_key(&way.1) {
                return err(format!("no layout {:?} loaded", way.1));
            }
            if !ways.contains(&way) {
                ways.push(way);
            }
        }
        // The text may simply be in another of the languages. How little sense
        // it makes in the best of them:
        let (mut share, mut nonsense) = if engine.can_type(text) {
            (share, nonsense)
        } else {
            (1.0, 1.0)
        };
        for (other_lang, other_layout) in &ways[1..] {
            let other = self.engine(other_lang, other_layout)?;
            if other.can_type(text) {
                let strange = other.unknown_share(text);
                if strange > share {
                    continue; // it makes more sense as it is
                }
                share = strange;
                nonsense = nonsense.min(other.nonsense_share(text));
                let direct = other.correct(text);
                consider(direct, 1.0, Reading::Direct, other_lang, other_layout);
            }
        }
        // Or meant for one layout and typed with another switched on.
        if share >= MISFIT {
            let mut switched_on: Vec<&str> = vec![];
            for (_, active) in &ways {
                if switched_on.contains(&active.as_str()) {
                    continue;
                }
                switched_on.push(active);
                for (meant_lang, meant) in &ways {
                    if meant == active {
                        continue;
                    }
                    let Some(t) = reread(text, &self.layouts[active], &self.layouts[meant]) else {
                        continue;
                    };
                    let engine = self.engine(meant_lang, meant)?;
                    if engine.nonsense_share(&t) >= nonsense {
                        continue;
                    }
                    let reading = Reading::WrongLayout {
                        active: active.clone(),
                    };
                    let c = engine.correct(&t);
                    consider(c, WRONG_LAYOUT, reading, meant_lang, meant);
                }
            }
        }
        if best.reading == Reading::Direct && best.text == text {
            best.changes.clear();
        }
        Ok(best)
    }

    /// What the text would have been with the hand in its place.
    pub(crate) fn unshift(
        &self,
        text: &str,
        layout: &Layout,
        hand: Hand,
        columns: i8,
    ) -> Option<String> {
        let g = &self.geometry;
        map_strokes(text, layout, layout, |s| {
            let k = (s & 0x3F) as usize;
            if k >= g.len() || Some(k as u8) == g.space {
                return Some(s);
            }
            let to = g.nearest(g.x[k] - columns as f32, g.y[k], 0.4)?;
            // The hand that made the press is the one that owns the key it meant.
            if hand != Hand::Both && g.hand[to as usize] != hand {
                return Some(s);
            }
            Some(to | (s & 0xC0))
        })
    }
}

/// The same presses with another layout switched on.
pub fn reread(text: &str, from: &Layout, to: &Layout) -> Option<String> {
    map_strokes(text, from, to, Some)
}

/// A link or an e-mail address, which no layout mix-up looks like.
fn is_address(piece: &str) -> bool {
    let mail = |(name, host): (&str, &str)| {
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+');
        !name.is_empty() && name.chars().all(plain) && host.trim_end_matches('.').contains('.')
    };
    piece.contains("://") || piece.starts_with("www.") || piece.split_once('@').is_some_and(mail)
}

fn map_strokes(
    text: &str,
    from: &Layout,
    to: &Layout,
    f: impl Fn(Stroke) -> Option<Stroke>,
) -> Option<String> {
    let mut out = String::with_capacity(text.len() * 2);
    let mut run: Vec<Stroke> = vec![];
    let mut start = None;
    let mut ok = true;
    let flush = |out: &mut String, run: &mut Vec<Stroke>, piece: &str| {
        run.clear();
        if is_address(piece) {
            out.push_str(piece); // pasted, or typed with care
            return true;
        }
        for s in from.strokes(piece) {
            match f(s) {
                Some(s) if to.char_of(s).is_some() => run.push(s),
                _ => return false,
            }
        }
        out.push_str(&to.render(run));
        true
    };
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                ok &= flush(&mut out, &mut run, &text[s..i]);
            }
            out.push(c);
        } else if start.is_none() && !is_mark(c) {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        ok &= flush(&mut out, &mut run, &text[s..]);
    }
    ok.then_some(out)
}
