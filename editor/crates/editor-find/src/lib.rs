//! Turns ums in a transcript into cuts worth proposing (F2).
//!
//! A transcript says roughly where an um is. Where it can be cut is decided by the sound: an um is
//! only proposed when it stands apart from the words around it, with room for a decent fade.

mod sound;
mod ums;

pub use sound::{Hearing, Levels};
pub use ums::{Dropped, Found, Reason, Speaker, Word, find_ums, is_um};
