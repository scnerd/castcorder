//! A cut copy of a session that follows every answer (I6), so that it is always there to be opened.

use crate::handoff::{self, is_flac};
use crate::{Input, Project, ProjectError, Result, TrackKind};
use editor_core::Recording;
use editor_sesx::{beside, mark_file};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// A cut copy that is kept up to date, and what is known of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    /// The session.
    pub path: PathBuf,
    /// Copies of recordings for markers to go beside, by the name the session has for each.
    recordings: BTreeMap<String, PathBuf>,
    /// What each file held when it was last written, so that a change by anyone else is noticed.
    written: BTreeMap<PathBuf, u64>,
}

impl Copy {
    /// Whether someone else has changed or moved what was written. A copy that was saved in
    /// Audition is the person's own, and is never written to again.
    pub fn is_taken(&self) -> bool {
        self.written
            .iter()
            .any(|(path, was)| std::fs::read(path).map_or(true, |now| mark(&now) != *was))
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

/// Stands for what a file holds (FNV-1a). It only has to notice a change, not to withstand anyone.
fn mark(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Where the copy of a recording goes for a session's cut copy.
fn copy_of(recording: &Path, copy: &Path) -> PathBuf {
    let stem = |path: &Path| {
        let stem = path.file_stem().unwrap_or_default();
        stem.to_string_lossy().into_owned()
    };
    copy.with_file_name(format!("{} - {}.flac", stem(recording), stem(copy)))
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
    let cuts = project.cuts()?;
    let marks = handoff::marks(project, &cuts)?;
    let (mut session, found) = handoff::opened(project, original)?;
    if project.style.soften_edges {
        handoff::soften(project, &mut session, &cuts, &found, recording)?;
    }
    let flac = |file: &str| found.get(file).is_some_and(|path| is_flac(path));
    let mut placed = if project.style.markers_in_files {
        session.place(marks, flac)
    } else {
        session.place(marks, |_| false)
    };

    let copy = match copy {
        Some(copy) => copy,
        None => {
            let speech = |name: &str| project.kind(name) != TrackKind::Music;
            let clips = (session.tracks().iter())
                .filter(|t| speech(&t.name))
                .flat_map(|t| &t.clips);
            let files: Vec<&PathBuf> = clips.filter_map(|c| found.get(&c.file)).collect();
            // Nothing that is there may be in the way, now or once another file needs a copy.
            let free = |path: &PathBuf| {
                let copies = files.iter().map(|file| copy_of(file, path));
                !path.exists()
                    && copies
                        .into_iter()
                        .all(|c| !c.exists() && !c.with_extension("xmp").exists())
            };
            let path = handoff::names(project)
                .find(free)
                .expect("there is always another number");
            beside(original, &path)?;
            copy.insert(Copy {
                path,
                recordings: BTreeMap::new(),
                written: BTreeMap::new(),
            })
        }
    };
    // One that has a copy keeps it, also once its last marker is gone.
    for file in copy.recordings.keys() {
        placed.in_files.entry(file.clone()).or_default();
    }
    for (file, markers) in &placed.in_files {
        let from = found.get(file).ok_or("a clip has no file")?;
        let to = match copy.recordings.get(file) {
            Some(to) => to.clone(),
            None => copy_of(from, &copy.path),
        };
        if copy.recordings.values().any(|other| *other == to) && !copy.recordings.contains_key(file)
        {
            return Err(format!("two recordings would both be copied to {}", to.display()).into());
        }
        if !to.exists() {
            let about = || ProjectError::about(to.display());
            let folder = to.parent().unwrap_or(Path::new(""));
            let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(about())?;
            let mut source =
                std::fs::File::open(from).map_err(ProjectError::about(from.display()))?;
            std::io::copy(&mut source, temp.as_file_mut()).map_err(about())?;
            temp.persist_noclobber(&to).map_err(|e| about()(e.error))?;
        }
        copy.recordings.insert(file.clone(), to.clone());
        // The markers that the recording has already stay.
        let rate = editor_audio::probe(from)?.0.rate;
        let known = from.with_extension("xmp");
        let known = known.exists().then(|| std::fs::read_to_string(&known));
        let markers: Vec<(i64, &str)> = markers.iter().map(|(at, n)| (*at, n.as_str())).collect();
        let xmp = mark_file(known.transpose()?.as_deref(), rate, &markers)?;
        copy.write(&to.with_extension("xmp"), &xmp)?;
    }
    session.play_copies(copy.recordings.clone().into_iter().collect());
    let markers: Vec<(i64, &str)> = (placed.elsewhere.iter())
        .map(|mark| (cuts.map(mark.at), mark.name.as_str()))
        .collect();
    let text = session.cut(&cuts, &markers)?;
    let path = copy.path.clone();
    copy.write(&path, &text)?;
    Ok(left)
}
