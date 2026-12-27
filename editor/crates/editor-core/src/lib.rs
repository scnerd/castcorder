//! Suggestions, decisions and ripple cuts, as pure code.
//!
//! Rule ids in comments and test names (D1, T2, ...) refer to `docs/spec.md`.

mod cut;
mod edges;
mod pause;
mod removal;
mod review;
mod style;
mod taste;
mod timeline;

pub use cut::{Cut, CutError, CutList, Longer, Span};
pub use edges::{EdgeStyle, Recording, soften};
pub use pause::{Pause, PauseCurve, propose_pause};
pub use removal::{Edit, Own, Removal, TrackCuts};
pub use review::{
    DOUBTFUL, Decision, Kind, Proposal, Review, ReviewError, Suggestion, SuggestionId, Traits,
};
pub use style::{JoinStyle, Surroundings, propose_cut};
pub use taste::{DOUBT, Heard, Taste, Trusted, trusted};
pub use timeline::{Clip, ClipKind, Edge, Fades, Piece, arrange};
