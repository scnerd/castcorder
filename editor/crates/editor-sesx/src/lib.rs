//! An Audition session in, a cut copy out (I1).
//!
//! The session is edited as text: only the attributes that have to change are replaced, so
//! everything the cuts do not touch stays byte for byte as Audition wrote it. Anything whose
//! meaning is not known for sure is refused rather than guessed at.
//!
//! How the format works is written down in `docs/sesx.md`.

mod cut;
mod markers;
mod splice;

pub use markers::mark_file;

use editor_core::{Clip, ClipKind, EdgeStyle, Edit, Fades, Recording, Span, soften};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Why a session could not be read or cut.
#[allow(missing_docs)]
#[derive(Debug, Error)]
pub enum SesxError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not a readable Audition session: {0}")]
    Xml(#[from] roxmltree::Error),
    #[error("the session has no usable {what}")]
    Missing { what: String },
    #[error("track {track:?} has {what}, which cannot be cut safely yet")]
    Unsupported { track: String, what: &'static str },
    #[error("the session has markers written in a way that is not understood yet")]
    Markers,
    #[error("the cut copy must go in the same folder as the session, so it finds the same audio")]
    OtherFolder,
}

/// A clip as the session describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionClip {
    /// Unique within its track only.
    pub id: i64,
    /// The clip's audio file, as the session's absolute path.
    pub file: String,
    /// Whether it or its track is muted.
    pub muted: bool,
    /// Where it is and which part of the file it plays.
    pub clip: Clip,
}

/// An audio track. Buses and the master hold no clips and are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTrack {
    /// Unique within the session.
    pub id: i64,
    /// As shown in Audition.
    pub name: String,
    /// In time order.
    pub clips: Vec<SessionClip>,
}

/// Something to say about a moment of the recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// When, in the uncut recording. It should be a moment that is kept.
    pub at: i64,
    /// Other moments that will do, the best first, if that track plays nothing at `at`.
    pub or: Vec<i64>,
    /// Whose track it is about, by the track's name.
    pub track: Option<String>,
    /// What to say.
    pub name: String,
}

/// Where marks go so that they follow their clip (I5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placement {
    /// For each audio file, by [`SessionClip::file`]: samples from its start, and what to say.
    pub in_files: BTreeMap<String, Vec<(i64, String)>>,
    /// Marks for moments when no speech clip plays. These have to stay on the session.
    pub elsewhere: Vec<Mark>,
}

/// An Audition session. Holding one never locks or changes the file it came from.
#[derive(Debug, Clone)]
pub struct Session {
    text: String,
    rate: u32,
    tracks: Vec<SessionTrack>,
    copies: HashMap<String, PathBuf>,
}

impl Session {
    /// Reads a session from its text.
    ///
    /// `is_music` says, by name, which tracks move without being sliced (T3).
    pub fn parse(text: &str, is_music: impl Fn(&str) -> bool) -> Result<Self, SesxError> {
        let doc = document(text)?;
        let session = child(doc.root_element(), "session")?;
        let rate = u32::try_from(number(session, "sampleRate")?).unwrap_or(0);
        if rate == 0 {
            return Err(missing("sample rate"));
        }
        let mut files = HashMap::new();
        for file in named(doc.root_element(), "file") {
            files.insert(number(file, "id")?, file);
        }
        let mut tracks = Vec::new();
        for track in named(session, "audioTrack") {
            let name = named(track, "name")
                .next()
                .and_then(|n| n.text())
                .unwrap_or_default()
                .to_owned();
            let kind = if is_music(&name) {
                ClipKind::Music
            } else {
                ClipKind::Speech
            };
            let refuse = |what| SesxError::Unsupported {
                track: name.clone(),
                what,
            };
            let mut clips = Vec::new();
            for clip in named(track, "audioClip") {
                let file = files
                    .get(&number(clip, "fileID")?)
                    .ok_or_else(|| missing("audio file for a clip"))?;
                if let Some(found) = file_rate(*file)
                    && found != rate
                {
                    return Err(refuse("audio at another sample rate"));
                }
                clips.push(read_clip(clip, *file, kind, &refuse)?);
            }
            if named(track, "trackAudioParameters").any(is_muted) {
                clips.iter_mut().for_each(|c| c.muted = true);
            }
            clips.sort_by_key(|c| c.clip.at.start);
            tracks.push(SessionTrack {
                id: number(track, "id")?,
                name,
                clips,
            });
        }
        Ok(Self {
            text: text.to_owned(),
            rate,
            tracks,
            copies: HashMap::new(),
        })
    }

    /// Samples a second. Every position is in these.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The audio tracks, in the session's order.
    pub fn tracks(&self) -> &[SessionTrack] {
        &self.tracks
    }

    /// Lets every speech clip start a little earlier and end a little later, faded (J4). Takes the
    /// cuts that are about to be made, so that nothing they remove comes back.
    ///
    /// `recordings` has every audio file that speech clips play, by [`SessionClip::file`]. A track
    /// with a file that is not in it is left alone.
    pub fn soften(
        &mut self,
        style: &EdgeStyle,
        edit: &Edit,
        recordings: &HashMap<String, Recording>,
    ) {
        for track in &mut self.tracks {
            let known = track.clips.iter().map(|c| recordings.get(&c.file));
            let Some(known) = known.collect::<Option<Vec<&Recording>>>() else {
                continue;
            };
            let clips: Vec<Clip> = track.clips.iter().map(|c| c.clip).collect();
            let softened = soften(&clips, &known, &edit.on(&track.name), style, self.rate);
            for (clip, soft) in track.clips.iter_mut().zip(softened) {
                clip.clip = soft;
            }
        }
    }

    /// Finds the clip each mark belongs on: one of its own track if that plays then, or else any
    /// speech clip that does. One on a file that `takes` refuses is left for the session itself.
    pub fn place(&self, marks: Vec<Mark>, takes: impl Fn(&str) -> bool) -> Placement {
        let mut placed = Placement::default();
        for mark in marks {
            let playing = |track: &SessionTrack, at: i64| {
                let clips = track.clips.iter();
                let mut speech = clips.filter(|c| c.clip.kind == ClipKind::Speech);
                speech
                    .find(|c| (c.clip.at.start..c.clip.at.end).contains(&at))
                    .map(|c| (c.clone(), at))
            };
            let own = |t: &&SessionTrack| Some(&t.name) == mark.track.as_ref();
            let times = || std::iter::once(mark.at).chain(mark.or.iter().copied());
            let on = (self.tracks.iter().filter(own))
                .chain(&self.tracks)
                .find_map(|t| times().find_map(|at| playing(t, at)));
            match on {
                Some((on, at)) if takes(&on.file) => {
                    let at = on.clip.source_start + at - on.clip.at.start;
                    placed
                        .in_files
                        .entry(on.file)
                        .or_default()
                        .push((at, mark.name));
                }
                _ => placed.elsewhere.push(mark),
            }
        }
        placed
    }

    /// Has clips play copies instead, from [`SessionClip::file`] to the copy's full path. A copy
    /// must hold the same samples and lie in the folder the session is written to.
    pub fn play_copies(&mut self, copies: HashMap<String, PathBuf>) {
        self.copies = copies;
    }

    /// The session's text with the cuts made and the markers added.
    ///
    /// `markers` are in the edited episode's time, as [`editor_core::Review::markers`] gives them.
    pub fn cut(&self, edit: &Edit, markers: &[(i64, &str)]) -> Result<String, SesxError> {
        let doc = document(&self.text)?;
        let mut edits = splice::Edits::default();
        cut::cut(&doc, &self.tracks, edit, &mut edits)?;
        for file in named(doc.root_element(), "file") {
            let copy = file
                .attribute("absolutePath")
                .and_then(|f| self.copies.get(f));
            if let Some(copy) = copy {
                let name = copy.file_name().unwrap_or_default();
                edits.set(file, "absolutePath", escape(&copy.to_string_lossy()))?;
                edits.set(file, "relativePath", escape(&name.to_string_lossy()))?;
            }
        }
        markers::rewrite(&doc, self.rate, edit.time(), markers, &mut edits)?;
        Ok(edits.apply(&self.text))
    }
}

/// Writes text from [`Session::cut`] as a new session beside the original. Never overwrites (I3).
pub fn write_beside(original: &Path, new: &Path, text: &str) -> Result<(), SesxError> {
    beside(original, new)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(new)?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

/// Whether a new session may go there: only in the folder of the original, so that it finds the
/// same audio.
pub fn beside(original: &Path, new: &Path) -> Result<(), SesxError> {
    let folder = |path: &Path| {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        parent.unwrap_or(Path::new(".")).canonicalize()
    };
    if folder(original)? != folder(new)? {
        return Err(SesxError::OtherFolder);
    }
    Ok(())
}

fn read_clip(
    clip: Node,
    file: Node,
    kind: ClipKind,
    refuse: &impl Fn(&'static str) -> SesxError,
) -> Result<SessionClip, SesxError> {
    let at = Span::new(number(clip, "startPoint")?, number(clip, "endPoint")?);
    let source = Span::new(
        number(clip, "sourceInPoint")?,
        number(clip, "sourceOutPoint")?,
    );
    if clip.attribute("looped") == Some("true") {
        return Err(refuse("a looped clip"));
    }
    // Audition's own rounding leaves some clips a single sample off.
    if (at.len() - source.len()).abs() > 1 {
        return Err(refuse("a stretched clip"));
    }
    if clip.attribute("lockedInTime") == Some("true") {
        return Err(refuse("a clip locked in time"));
    }
    Ok(SessionClip {
        id: number(clip, "id")?,
        muted: is_muted(clip),
        file: file
            .attribute("absolutePath")
            .unwrap_or_default()
            .to_owned(),
        clip: Clip {
            at,
            source_start: source.start,
            kind,
            fades: Fades {
                fade_in: fade_length(clip, "fadeIn", at.len())?,
                fade_out: fade_length(clip, "fadeOut", at.len())?,
            },
        },
    })
}

/// Whether the mute button of a track or a clip is on.
fn is_muted(node: Node) -> bool {
    (node.children())
        .filter(|n| n.attribute("componentID") == Some("Audition.Mute"))
        .flat_map(|mute| mute.children())
        .filter(|n| n.attribute("name") == Some("mute"))
        .any(|n| n.attribute("parameterValue").is_some_and(|v| v != "0"))
}

/// Fade points count from the clip's start. Audition sometimes leaves stale ones behind that lie
/// past the clip's end, where nobody can hear them, so only the part inside the clip counts.
fn fade_length(clip: Node, which: &'static str, clip_length: i64) -> Result<i64, SesxError> {
    let fade = child(clip, which)?;
    let end = number(fade, "endPoint")?.min(clip_length);
    Ok((end - number(fade, "startPoint")?).max(0))
}

fn file_rate(file: Node) -> Option<u32> {
    let settings = file.attribute("importerPrivateSettings")?;
    let setting = settings.split(';').find(|s| s.starts_with("SampleRate:"))?;
    setting.rsplit(':').next()?.parse().ok()
}

fn document(text: &str) -> Result<Document<'_>, SesxError> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    Ok(Document::parse_with_options(text, options)?)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn missing(what: impl Into<String>) -> SesxError {
    SesxError::Missing { what: what.into() }
}

fn named<'a, 'i>(
    node: Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> + use<'a, 'i> {
    node.descendants()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Result<Node<'a, 'i>, SesxError> {
    node.children()
        .find(|n| n.tag_name().name() == name)
        .ok_or_else(|| missing(name))
}

fn number(node: Node, name: &str) -> Result<i64, SesxError> {
    node.attribute(name)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| missing(format!("{name} on <{}>", node.tag_name().name())))
}
