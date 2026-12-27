use crate::{ProjectError, Result, samples};
use editor_audio::probe;
use editor_core::{Clip, ClipKind, Fades, Span};
use editor_sesx::Session;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What was opened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    /// An Audition session.
    Session(PathBuf),
    /// Loose recordings, each a track of its own.
    Files(Vec<LooseFile>),
}

/// One loose recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LooseFile {
    /// The recording.
    pub path: PathBuf,
    /// When it starts, in seconds.
    #[serde(default)]
    pub at: f64,
}

/// What a track holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    /// Someone talking. Listened to, and cut.
    #[default]
    Speech,
    /// Moves with the episode and is never sliced (T3).
    Music,
    /// Cut with the speech, but not listened to.
    Other,
}

/// A track with everything on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reel {
    /// As the session or the file has it.
    pub name: String,
    /// What it holds.
    pub kind: TrackKind,
    /// Each clip and the file it plays, in time order.
    pub clips: Vec<(Clip, PathBuf)>,
    /// Which of them are not heard, by where they are in the list.
    pub muted: BTreeSet<usize>,
}

impl Reel {
    /// The clips that are heard.
    pub fn heard(&self) -> impl Iterator<Item = &(Clip, PathBuf)> {
        let all = self.clips.iter().enumerate();
        all.filter(|(i, _)| !self.muted.contains(i)).map(|(_, c)| c)
    }

    /// The same with what was taken out between clips of one recording put back, or nothing if
    /// there is none of that (N6).
    pub(crate) fn filled(&self) -> Option<Self> {
        let mut clips: Vec<(Clip, PathBuf)> = Vec::new();
        let mut put_back = false;
        for (clip, file) in self.heard() {
            let shift = |c: &Clip| c.at.start - c.source_start;
            match clips.last_mut() {
                Some((last, same))
                    if same == file
                        && shift(last) == shift(clip)
                        && last.at.end <= clip.at.start =>
                {
                    put_back |= last.at.end < clip.at.start;
                    last.at.end = clip.at.end;
                    last.fades.fade_out = clip.fades.fade_out;
                }
                _ => clips.push((*clip, file.clone())),
            }
        }
        put_back.then(|| Self {
            clips,
            muted: BTreeSet::new(),
            ..self.clone()
        })
    }

    /// What it plays around a stretch without falling silent.
    pub fn plays_around(&self, at: Span) -> Span {
        let gaps = self.gaps(i64::MAX);
        let start = gaps.iter().map(|g| g.end).filter(|end| *end <= at.end);
        let start = start.max().unwrap_or(0);
        let end = gaps.iter().map(|g| g.start).find(|gap| *gap > start);
        Span::new(start, end.unwrap_or(i64::MAX))
    }

    /// Where nothing is heard, up to `end` (V3).
    pub fn gaps(&self, end: i64) -> Vec<Span> {
        let mut heard: Vec<Span> = self.heard().map(|(clip, _)| clip.at).collect();
        heard.sort_by_key(|at| at.start);
        heard.push(Span::new(end, end));
        let mut gaps = Vec::new();
        let mut from = 0;
        for at in heard {
            if at.start > from {
                gaps.push(Span::new(from, at.start));
            }
            from = from.max(at.end);
        }
        gaps
    }
}

/// Everything that was opened, on one timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    /// Samples a second, on every track.
    pub rate: u32,
    /// The tracks that have anything on them.
    pub reels: Vec<Reel>,
}

impl Episode {
    /// Where the last clip ends.
    pub fn length(&self) -> i64 {
        let clips = self.reels.iter().flat_map(|r| &r.clips);
        clips.map(|(clip, _)| clip.at.end).max().unwrap_or(0)
    }

    /// Where there is music. Pauses under it are left alone (Q1).
    pub fn music(&self) -> Vec<Span> {
        let music = self.reels.iter().filter(|r| r.kind == TrackKind::Music);
        music.flat_map(|r| r.heard().map(|c| c.0.at)).collect()
    }
}

/// What a track most likely holds, going by its name.
pub fn guess_kind(name: &str) -> TrackKind {
    let name = name.to_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let is = |known: &[&str]| words.iter().any(|w| known.contains(w));
    if is(&["music", "theme", "intro", "outro", "song", "bed", "sting"]) {
        TrackKind::Music
    } else if is(&["sfx", "fx", "effects", "soundboard"]) {
        TrackKind::Other
    } else {
        TrackKind::Speech
    }
}

/// Reads what is on each track. `kind` says what a track holds, by its name.
pub fn episode(input: &Input, kind: impl Fn(&str) -> TrackKind) -> Result<Episode> {
    let as_clip = |kind| match kind {
        TrackKind::Music => ClipKind::Music,
        TrackKind::Speech | TrackKind::Other => ClipKind::Speech,
    };
    match input {
        Input::Session(path) => {
            let text =
                std::fs::read_to_string(path).map_err(ProjectError::about(path.display()))?;
            let session = Session::parse(&text, |name| kind(name) == TrackKind::Music)?;
            let used = session.tracks().iter().filter(|t| !t.clips.is_empty());
            let reels = used.map(|track| Reel {
                name: track.name.clone(),
                kind: kind(&track.name),
                clips: (track.clips.iter())
                    .map(|c| (c.clip, found_from(path, &c.file)))
                    .collect(),
                muted: (track.clips.iter().enumerate())
                    .filter(|(_, c)| c.muted)
                    .map(|(i, _)| i)
                    .collect(),
            });
            Ok(Episode {
                rate: session.rate(),
                reels: reels.collect(),
            })
        }
        Input::Files(files) => {
            let mut rate = None;
            let mut reels: Vec<Reel> = Vec::new();
            for file in files {
                let (format, frames) = probe(&file.path)?;
                let own = format.rate;
                let expected = *rate.get_or_insert(own);
                if own != expected {
                    return Err(format!(
                        "{} is {own} Hz, but the first file is {expected} Hz. Every file must have \
                         the same sample rate.",
                        file.path.display()
                    )
                    .into());
                }
                let name = name_of(&file.path);
                if reels.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
                    return Err(format!("two of the files are called {name:?}").into());
                }
                let start = samples(file.at, own);
                let kind = kind(&name);
                let clip = Clip {
                    at: Span::new(start, start + frames),
                    source_start: 0,
                    kind: as_clip(kind),
                    fades: Fades::default(),
                };
                reels.push(Reel {
                    name,
                    kind,
                    clips: vec![(clip, file.path.clone())],
                    muted: BTreeSet::new(),
                });
            }
            Ok(Episode {
                rate: rate.ok_or("no files were chosen")?,
                reels,
            })
        }
    }
}

/// A file as a session names it. A session that was moved with its audio still finds it: if the
/// full path is gone, the file of the same name nearest the session is used.
fn found_from(session: &Path, file: &str) -> PathBuf {
    let full = PathBuf::from(file);
    if full.exists() {
        return full;
    }
    // The session may come from another system, so either slash may part the names.
    let parts: Vec<&str> = file.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let folder = session.parent().unwrap_or(Path::new(""));
    let beside = (0..parts.len())
        .map(|skip| folder.join(parts[skip..].iter().collect::<PathBuf>()))
        .find(|path| path.is_file());
    beside.unwrap_or(full)
}

fn name_of(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Every file that tracks of some kind play.
pub fn sources(episode: &Episode, of: impl Fn(TrackKind) -> bool) -> Vec<PathBuf> {
    let reels = episode.reels.iter().filter(|r| of(r.kind));
    let files: BTreeSet<&PathBuf> = reels.flat_map(|r| r.heard().map(|c| &c.1)).collect();
    files.into_iter().cloned().collect()
}
