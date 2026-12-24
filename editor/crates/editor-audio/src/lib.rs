//! Loose audio files in, edited tracks out (I2).

mod marked;
mod render;
mod source;

pub use marked::copy_with_markers;
pub use render::{Placed, Track, render};
pub use source::{Format, Source, probe};

use editor_core::{CutError, TimelineError};
use std::path::PathBuf;
use thiserror::Error;

/// Why audio could not be read or written. The messages say what each one means.
#[allow(missing_docs)]
#[derive(Debug, Error)]
pub enum AudioError {
    #[error("{path}: {source}")]
    Wav { path: PathBuf, source: hound::Error },
    #[error("{path}: {source}")]
    Flac {
        path: PathBuf,
        source: claxon::Error,
    },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: only .wav and .flac files can be read")]
    UnknownKind { path: PathBuf },
    #[error("{path} is {found} Hz but the episode is {expected} Hz")]
    Rate {
        path: PathBuf,
        found: u32,
        expected: u32,
    },
    #[error("track {track:?} mixes files with different channel counts")]
    Channels { track: String },
    #[error("two tracks would both be written to {path}")]
    SameName { path: PathBuf },
    #[error("{path} already exists, and handoffs never overwrite")]
    Exists { path: PathBuf },
    #[error("track {track:?} is too long for a WAV file")]
    TooLong { track: String },
    #[error("there are no tracks to write")]
    Nothing,
    #[error("a clip asks for more audio than its file holds: {path}")]
    PastEnd { path: PathBuf },
    #[error(transparent)]
    Cut(#[from] CutError),
    #[error(transparent)]
    Timeline(#[from] TimelineError),
}
