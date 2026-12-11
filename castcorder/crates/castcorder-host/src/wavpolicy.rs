//! Whether a track's WAV is kept once its FLAC copy verifies (cast-yztg).
//!
//! FLAC saves disk; the WAV is the original. The host's default is a setting
//! of this install (Settings, `storage.json` in the recordings folder, so it
//! moves with it), falling back to `--keep-wav` (on unless told otherwise).
//! Each room may override it (`room.json`, the home's room settings). It is
//! host-side storage only: what guests record and send never changes.
//!
//! A WAV goes only after its FLAC was read back from disk and matched sample
//! for sample, and only once its manifest item is verified (a guest's) or
//! recorded (the host's own): see [`crate::local::apply_wav_policy`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::{info, warn};

/// The file in the recordings folder that holds the host's default.
pub const FILE: &str = "storage.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    keep_wav: bool,
}

/// The host's default WAV policy, shared by the call thread and the home's
/// Settings.
#[derive(Clone, Debug)]
pub struct KeepWav {
    on: Arc<AtomicBool>,
    /// Where it is saved (`None`: not saved, a test's fixed value).
    file: Option<PathBuf>,
}

impl KeepWav {
    /// The default saved in `library`, else `fallback` (`--keep-wav`).
    pub fn load(library: &Path, fallback: bool) -> Self {
        let file = library.join(FILE);
        let on = match std::fs::read_to_string(&file) {
            Ok(text) => match serde_json::from_str::<Stored>(&text) {
                Ok(s) => s.keep_wav,
                Err(e) => {
                    warn!(file = %file.display(), error = %e, "storage settings unreadable; using --keep-wav");
                    fallback
                }
            },
            Err(_) => fallback,
        };
        Self {
            on: Arc::new(AtomicBool::new(on)),
            file: Some(file),
        }
    }

    /// A default that is never saved.
    #[cfg(test)]
    pub fn fixed(keep: bool) -> Self {
        Self {
            on: Arc::new(AtomicBool::new(keep)),
            file: None,
        }
    }

    /// Whether WAVs are kept where a room does not say.
    pub fn get(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// Change the default and save it.
    pub fn set(&self, keep: bool) -> io::Result<()> {
        if let Some(f) = &self.file {
            let text =
                serde_json::to_string(&Stored { keep_wav: keep }).map_err(io::Error::other)?;
            let tmp = f.with_extension("json.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, f)?;
        }
        self.on.store(keep, Ordering::Relaxed);
        info!(keep_wav = keep, "default WAV policy set");
        Ok(())
    }

    /// The policy for a room that says `room` (`None`: follow the default).
    pub fn for_room(&self, room: Option<bool>) -> bool {
        room.unwrap_or_else(|| self.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_saved_with_the_library_and_rooms_override_it() {
        let dir = std::env::temp_dir().join(format!("cc-keepwav-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Nothing saved: --keep-wav decides.
        assert!(KeepWav::load(&dir, true).get());
        assert!(!KeepWav::load(&dir, false).get());
        let k = KeepWav::load(&dir, true);
        k.set(false).unwrap();
        assert!(!k.get());
        // Saved: it wins over the flag at the next start.
        assert!(!KeepWav::load(&dir, true).get());
        assert!(!k.for_room(None) && k.for_room(Some(true)));
        k.set(true).unwrap();
        assert!(!k.for_room(Some(false)) && k.for_room(None));
        // An unreadable file falls back to the flag.
        std::fs::write(dir.join(FILE), "not json").unwrap();
        assert!(!KeepWav::load(&dir, false).get());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
