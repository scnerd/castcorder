//! One episode from opening it to handing over the edit, and what is remembered in between.
//!
//! Everything here can block for as long as reading an hour of audio takes, so an app calls it
//! from a thread of its own. Nothing here writes beside the recordings except a [`handoff`].

mod episode;
mod explain;
mod follow;
mod habits;
pub mod handoff;
mod hearing;
mod helper;
mod library;
mod parts;
mod progress;
mod project;
mod show;
mod spectrum;

pub use episode::{Episode, Input, LooseFile, Reel, TrackKind, episode, guess_kind, sources};
pub use explain::{Left, cut_mark, explain_cut, explain_left, explain_silence, left_mark};
pub use follow::{Copy, follow};
pub use habits::{Habit, Setting};
pub use hearing::{Audio, listen};
pub use helper::{Helper, Transcript};
pub use library::{Library, Recent};
pub use parts::{Choice, Part};
pub use progress::{Progress, Step};
pub use project::{Answer, Flag, Project, ProjectTrack};
pub use show::{Preferences, Show, ShowStyle};

pub use editor_find::{FoundPart, PartKind, Phrases};
use thiserror::Error;

/// Why something could not be done, in words for the person.
#[derive(Debug, Error)]
#[error("{0}")]
pub struct ProjectError(pub String);

impl ProjectError {
    /// Anything that explains itself, with what it is about in front.
    pub(crate) fn about(what: impl std::fmt::Display) -> impl Fn(std::io::Error) -> Self {
        move |error| Self(format!("{what}: {error}"))
    }
}

macro_rules! explained {
    ($($error:ty),*) => {$(
        impl From<$error> for ProjectError {
            fn from(error: $error) -> Self {
                Self(error.to_string())
            }
        }
    )*};
}
explained!(
    std::io::Error,
    serde_json::Error,
    editor_audio::AudioError,
    editor_core::CutError,
    editor_core::ReviewError,
    editor_sesx::SesxError,
    editor_words::WordsError,
    &str,
    String
);

/// The result of nearly everything here.
pub type Result<T> = std::result::Result<T, ProjectError>;

/// Seconds as samples.
pub fn samples(seconds: f64, rate: u32) -> i64 {
    (seconds * f64::from(rate)).round() as i64
}
