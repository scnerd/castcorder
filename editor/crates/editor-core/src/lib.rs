//! Suggestions, decisions and ripple cuts, as pure code.
//!
//! Rule ids in comments and test names (D1, T2, ...) refer to `docs/spec.md`.

mod cut;
mod review;
mod style;
mod timeline;

pub use cut::{Cut, CutError, CutList, Span};
pub use review::{Decision, Proposal, Review, ReviewError, Suggestion, SuggestionId};
pub use style::{JoinStyle, Surroundings, propose_cut};
pub use timeline::{Clip, ClipKind, Edge, Fades, Piece, TimelineError, arrange};
