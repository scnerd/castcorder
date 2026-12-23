//! A note at the top of a call's folder saying which of its files to edit
//! (walkthrough, 2026-12-23). A take's folder holds every track three times
//! (as recorded, as FLAC, and lined up), and nothing in it said that the
//! lined-up ones are the ones to drop into an editor.

use std::io;
use std::path::Path;

use tracing::warn;

/// The note's file name.
pub const NOTE: &str = "WHICH FILES TO EDIT.txt";

fn text() -> String {
    format!(
        "To edit a take, open its \"{aligned}\" folder:\n\n\
         \x20 take01/{aligned}/    one file per microphone, lined up with each other\n\n\
         Every file in it starts at the same moment and has the same length. Put them\n\
         on separate tracks in your editor, all at 0:00, and they stay in step.\n\n\
         Also in there:\n\
         \x20 takeNN_markers.txt   labels for Audacity (File, Import, Labels)\n\
         \x20 takeNN_markers.csv   markers for Adobe Audition\n\
         Both hold the marks dropped during the take, and any gaps in a recording.\n\n\
         The rest of a take's folder:\n\
         \x20 takeNN_NAME_mic...   each recording exactly as that computer made it. Every\n\
         \x20                      computer's clock runs a little differently, so these\n\
         \x20                      drift apart over a long take. Keep them as originals.\n\
         \x20 {safety}/              a lower-quality copy of what was heard in the call, in\n\
         \x20                      case a recording never arrives\n\
         \x20 video files          not lined up; their sound helps you place them\n",
        aligned = castcorder_align::ALIGNED_DIR,
        safety = castcorder_core::safety::DIR,
    )
}

/// Put the note in the call folder of the take in `take_dir`, once it has
/// lined-up tracks to point to.
pub fn update(take_dir: &Path) {
    if let Err(e) = try_update(take_dir) {
        warn!(dir = %take_dir.display(), error = %e, "note of which files to edit not written");
    }
}

fn try_update(take_dir: &Path) -> io::Result<()> {
    let Some(call) = take_dir.parent() else {
        return Ok(());
    };
    if !take_dir.join(castcorder_align::ALIGNED_DIR).is_dir() {
        return Ok(());
    }
    let (note, text) = (call.join(NOTE), text());
    if std::fs::read_to_string(&note).is_ok_and(|t| t == text) {
        return Ok(());
    }
    std::fs::write(&note, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_with_lined_up_tracks_says_which_files_to_edit() {
        let call = std::env::temp_dir().join(format!("which-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&call);
        let take = call.join("take01");
        std::fs::create_dir_all(&take).expect("take folder");
        update(&take);
        assert!(!call.join(NOTE).exists(), "nothing to point to yet");
        std::fs::create_dir_all(take.join(castcorder_align::ALIGNED_DIR)).expect("aligned");
        update(&take);
        let said = std::fs::read_to_string(call.join(NOTE)).expect("the note");
        assert!(said.contains("take01/aligned/"), "{said}");
        assert!(said.is_ascii());
        let _ = std::fs::remove_dir_all(&call);
    }
}
