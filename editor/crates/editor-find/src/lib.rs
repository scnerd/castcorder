//! Turns ums in a transcript (F2) and pauses that last too long (Q1) into cuts worth proposing.
//!
//! A transcript says roughly where an um is. Where it can be cut is decided by the sound: an um is
//! only proposed when it stands apart from the words around it, with room for a decent fade.

mod heard;
mod noises;
mod parts;
mod pauses;
mod room;
mod sound;
mod ums;

pub use noises::{Noise, Sound};
pub use parts::{FoundPart, PartKind, Phrases, find_parts, phrases};
pub use room::Room;
pub use sound::{Hearing, Levels};
pub use ums::{Dropped, Found, Reason, Speaker, Word, is_um};
