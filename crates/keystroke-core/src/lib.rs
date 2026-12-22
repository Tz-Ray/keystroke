//! Autocorrect that thinks in key presses instead of spellings.

pub mod channel;
pub mod compose;
pub mod decode;
pub mod layout;
pub mod lm;
pub mod model;
pub mod text;
pub mod trie;

pub use channel::{Channel, Params, Regime};
pub use decode::{Change, Correction, Engine, Options, Suggestion};
pub use layout::{Error, Geometry, Layout, Result};
pub use model::Model;
