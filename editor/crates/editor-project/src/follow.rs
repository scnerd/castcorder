//! A cut copy of a session that follows every answer (I6), so that it is always there to be opened.

use crate::handoff::{self, is_flac};
use crate::{Input, Project, ProjectError, Result};
use editor_core::Recording;
use editor_sesx::{beside, mark_file};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A cut copy that is kept up to date, and what is known of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    /// The session.
    pub path: PathBuf,
    /// Copies of recordings for markers to go beside, by the name the session has for each.
    recordings: BTreeMap<String, PathBuf>,
    /// What each file held when it was last written, so that a change by anyone else is noticed.
    written: BTreeMap<PathBuf, u64>,
    /// The last time that all of it was brought up to date.
    #[serde(default)]
    pub saved: Option<Saved>,
}

/// What a cut copy held when it was last brought up to date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    /// When that was, in seconds since 1970.
    pub at: u64,
    /// How many cuts it has.
    pub cuts: usize,
    /// How many markers it has.
    pub markers: usize,
    /// Stands for the project as it was.
    project: u64,
}

impl Copy {
    /// Whether someone else has changed or moved what was written. A copy that was saved in
    /// Audition is the person's own, and is never written to again.
    pub fn is_taken(&self) -> bool {
        self.written
            .iter()
            .any(|(path, was)| std::fs::read(path).map_or(true, |now| mark(&now) != *was))
    }

    /// Whether the session itself was ever written: something may have gone wrong until now.
    pub fn is_written(&self) -> bool {
        self.written.contains_key(&self.path)
    }

    /// Whether it has everything that is in the project now.
    pub fn is_current(&self, project: &Project) -> Result<bool> {
        let now = stamp(project)?;
        Ok(self.saved.as_ref().is_some_and(|s| s.project == now))
    }

    /// Writes one of its files, unless it holds this already.
    fn write(&mut self, path: &Path, text: &str) -> Result<()> {
        let about = || ProjectError::about(path.display());
        let new = mark(text.as_bytes());
        let was = self.written.get(path);
        if was == Some(&new) {
            return Ok(());
        }
        // A crash leaves the old one or the new one, never half of it.
        let folder = path.parent().unwrap_or(Path::new(""));
        let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(about())?;
        temp.write_all(text.as_bytes()).map_err(about())?;
        if was.is_some() {
            temp.persist(path).map_err(|e| about()(e.error))?;
        } else {
            temp.persist_noclobber(path).map_err(|e| about()(e.error))?;
        }
        self.written.insert(path.to_owned(), new);
        Ok(())
    }
}

fn stamp(project: &Project) -> Result<u64> {
    let text = serde_json::to_string(project)?;
    Ok(mark(text.as_bytes()))
}

/// Stands for what a file holds (FNV-1a). It only has to notice a change, not to withstand anyone.
fn mark(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Brings the cut copy up to date with the project, making it if there is none yet. Loose files
/// have none: their edit is whole tracks of audio, which are written when asked for.
///
/// Markers go on the clips of FLACs, in files beside copies of the recordings that are made once.
/// Those on other clips go on the session. `recording` says how a file sounds near its clips' ends.
///
/// If the person has changed the last copy, it stays as it is, another one is made, and the path
/// of the one that was left is returned. Whatever goes wrong, `copy` knows all that was written.
pub fn follow(
    project: &Project,
    copy: &mut Option<Copy>,
    recording: impl FnMut(&Path) -> Result<Recording>,
) -> Result<Option<PathBuf>> {
    let Input::Session(original) = &project.input else {
        return Ok(None);
    };
    let left = copy.take_if(|c| c.is_taken()).map(|c| c.path);
    let edit = project.edit()?;
    let marks = handoff::marks(project, &edit)?;
    let count = marks.len();
    let (mut session, found) = handoff::opened(project, original)?;
    if project.style.soften_edges {
        handoff::soften(project, &mut session, &edit, &found, recording)?;
    }
    let flac = |file: &str| found.get(file).is_some_and(|path| is_flac(path));
    let mut placed = if project.style.markers_in_files {
        session.place(marks, flac)
    } else {
        session.place(marks, |_| false)
    };

    let mut now = match copy {
        Some(copy) => copy.clone(),
        None => {
            let path = handoff::suggested(project);
            beside(original, &path)?;
            Copy {
                path,
                recordings: BTreeMap::new(),
                written: BTreeMap::new(),
                saved: None,
            }
        }
    };
    // One that has a copy keeps it, also once its last marker is gone.
    for file in now.recordings.keys() {
        placed.in_files.entry(file.clone()).or_default();
    }
    let mut recordings = BTreeMap::new();
    let mut files = Vec::new();
    for (file, markers) in &placed.in_files {
        let from = found.get(file).ok_or("a clip has no file")?;
        let to = match now.recordings.get(file) {
            Some(to) => to.clone(),
            None => handoff::copy_of(from, &now.path),
        };
        if recordings.values().any(|other| *other == to) {
            return Err(format!("two recordings would both be copied to {}", to.display()).into());
        }
        // The markers that the recording has already stay.
        let rate = editor_audio::probe(from)?.0.rate;
        let known = from.with_extension("xmp");
        let known = known.exists().then(|| std::fs::read_to_string(&known));
        let markers: Vec<(i64, &str)> = markers.iter().map(|(at, n)| (*at, n.as_str())).collect();
        let xmp = mark_file(known.transpose()?.as_deref(), rate, &markers)?;
        files.push((from, to.clone(), xmp));
        recordings.insert(file.clone(), to);
    }
    now.recordings.clone_from(&recordings);
    session.play_copies(recordings.into_iter().collect());
    let markers: Vec<(i64, &str)> = (placed.elsewhere.iter())
        .map(|mark| (edit.time().map(mark.at), mark.name.as_str()))
        .collect();
    let text = session.cut(&edit, &markers)?;

    // Nothing is written before all of it is known to work out.
    let copy = copy.insert(now);
    for (from, to, xmp) in files {
        if !to.exists() {
            let about = || ProjectError::about(to.display());
            let folder = to.parent().unwrap_or(Path::new(""));
            let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(about())?;
            let mut source =
                std::fs::File::open(from).map_err(ProjectError::about(from.display()))?;
            std::io::copy(&mut source, temp.as_file_mut()).map_err(about())?;
            temp.persist_noclobber(&to).map_err(|e| about()(e.error))?;
        }
        copy.write(&to.with_extension("xmp"), &xmp)?;
    }
    let path = copy.path.clone();
    copy.write(&path, &text)?;
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    copy.saved = Some(Saved {
        at: since.map_or(0, |since| since.as_secs()),
        cuts: edit.len(),
        markers: count,
        project: stamp(project)?,
    });
    Ok(left)
}
