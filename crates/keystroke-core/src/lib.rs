//! Autocorrect that thinks in key presses instead of spellings.

pub mod channel;
pub mod compose;
pub mod corrector;
pub mod decode;
pub mod endings;
pub mod explain;
pub mod layout;
pub mod lm;
pub mod model;
pub mod text;
pub mod trie;

pub use channel::{Channel, Params, Regime};
pub use corrector::{Corrector, Outcome, Reading};
pub use decode::{Change, Context, Correction, Engine, Options, Suggestion};
pub use layout::{Error, Geometry, Layout, Result};
pub use model::Model;
