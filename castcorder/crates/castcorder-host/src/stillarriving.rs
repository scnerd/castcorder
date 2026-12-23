//! A note in a take's `aligned` folder while somebody's recording of it is
//! still to come. That folder is what an editor opens, and with one person
//! fewer it looks complete: nothing else in it says otherwise. Written after
//! each alignment and removed once everybody is in.

use std::io;
use std::path::Path;

use castcorder_core::expected::Expected;
use castcorder_core::library::read_entries;
use castcorder_port_disk::FsStorage;
use tracing::warn;

/// The note's file name.
pub const NOTE: &str = "STILL ARRIVING.txt";

/// Whose recordings of the take in `dir` are still to come: offered and not
/// whole here (or not to be aligned yet), or never offered by a device that
/// recorded it. Those nobody waits for are left out. Sorted by name.
fn waiting_for(dir: &FsStorage) -> io::Result<Vec<String>> {
    let entries = read_entries(dir)?;
    let expected = Expected::read(dir)?;
    let mut names = castcorder_align::waiting_for(&entries);
    names.retain(|n| expected.waits_for(n));
    names.extend(expected.missing(&entries).into_iter().map(|m| m.name));
    names.sort();
    names.dedup();
    Ok(names)
}

fn text(take: u32, names: &[String], safety: bool) -> String {
    let list: String = names.iter().map(|n| format!("  {n}\n")).collect();
    let copies = if safety {
        format!(
            "\nUntil then, take{take:02}/{} holds the lower-quality copy the host kept of\neveryone during the call.\n",
            castcorder_core::safety::DIR
        )
    } else {
        String::new()
    };
    format!(
        "Take {take} is not complete. Still to arrive:\n\n{list}\n\
         These recordings are on each person's own device. Ask them to open\n\
         Castcorder, or the call link in the same browser they used for the call, and\n\
         to keep it open until it says everything is delivered.\n\n\
         Each one is lined up and added here by itself once it arrives. The files\n\
         already here keep their timing, so you can start editing with them. If more\n\
         of someone's recording arrives, a fuller file replaces theirs, in step with\n\
         the rest like the one before.\n\
         {copies}\n\
         Castcorder removes this note when the take is complete.\n"
    )
}

/// Write, update or remove the note of take `take` in `dir`, as its folder
/// says now. A take with nothing aligned has no folder to put it in.
pub fn update(take: u32, dir: &FsStorage) {
    if let Err(e) = try_update(take, dir) {
        warn!(take, dir = %dir.root().display(), error = %e, "note of recordings still to arrive not updated");
    }
}

fn try_update(take: u32, dir: &FsStorage) -> io::Result<()> {
    let aligned = dir.root().join(castcorder_align::ALIGNED_DIR);
    if !aligned.is_dir() {
        return Ok(());
    }
    let note = aligned.join(NOTE);
    let names = waiting_for(dir)?;
    if names.is_empty() {
        return match std::fs::remove_file(&note) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let safety = has_files(&dir.root().join(castcorder_core::safety::DIR));
    let text = text(take, &names, safety);
    if std::fs::read_to_string(&note).is_ok_and(|t| t == text) {
        return Ok(());
    }
    std::fs::write(&note, text)
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_names_who_is_missing_until_nobody_is_waited_for() {
        let root = std::env::temp_dir().join(format!("still-arriving-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = FsStorage::new(&root).expect("take folder");
        let mut who = Expected::default();
        who.recorded(&dir, "dev-greg", "Greg").expect("noted");
        let note = root.join(castcorder_align::ALIGNED_DIR).join(NOTE);

        update(1, &dir);
        assert!(!note.exists(), "nothing aligned, no folder made for it");

        std::fs::create_dir_all(note.parent().expect("parent")).expect("aligned");
        update(1, &dir);
        let said = std::fs::read_to_string(&note).expect("the note");
        assert!(said.contains("Take 1 is not complete"), "{said}");
        assert!(said.contains("\n  Greg\n"), "{said}");
        assert!(!said.contains("safety"), "no safety copies here: {said}");
        assert!(said.is_ascii());

        who.stop_waiting(&dir, "Greg").expect("stopped");
        update(1, &dir);
        assert!(!note.exists(), "nobody is waited for");
        let _ = std::fs::remove_dir_all(&root);
    }
}
