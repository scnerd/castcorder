//! What the app does besides its window, which is in `main.rs` behind the `desktop` feature.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// The model the installers ship. It has to keep this name, by which whisper.cpp knows it.
pub const MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";

/// The first of `folders` that has the model, in its own `models` folder.
pub fn model(folders: &[PathBuf]) -> Option<PathBuf> {
    (folders.iter())
        .map(|folder| folder.join("models").join(MODEL))
        .find(|path| path.is_file())
}

/// A file dialog the page asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// One Audition session to open.
    Session,
    /// Any number of recordings to open.
    Recordings,
    /// Where to write a session, starting from a suggestion.
    SaveSession(PathBuf),
    /// Where to write a folder, starting from a suggestion.
    SaveFolder(PathBuf),
}

impl Pick {
    /// Reads what the page sent: `{"what": ..., "path": ...}`.
    pub fn read(input: &Value) -> Option<Self> {
        let path = || PathBuf::from(input["path"].as_str().unwrap_or_default());
        Some(match input["what"].as_str()? {
            "session" => Self::Session,
            "recordings" => Self::Recordings,
            "save_session" => Self::SaveSession(path()),
            "save_folder" => Self::SaveFolder(path()),
            _ => return None,
        })
    }
}

/// The nearest folder of `path` that is there, for a dialog to start in.
pub fn start_in(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|folder| folder.is_dir())
}
