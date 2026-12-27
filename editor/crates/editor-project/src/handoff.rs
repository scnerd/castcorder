//! Writing the edit out for an audio editor, always as new files (I3).

use crate::progress::{Together, Tracker};
use crate::{
    Audio, Choice, Input, Part, PartKind, Progress, Project, ProjectError, Result, Step, TrackKind,
    cut_mark, episode, explain_cut, explain_silence, left_mark,
};
use editor_audio::{Placed, Source, Track, copy_with_markers, render};
use editor_core::{ClipKind, CutList, Decision, Edit, Recording, Span, Suggestion};
use editor_sesx::{Mark, Session, beside, mark_file, write_beside};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};

/// What was written.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Handoff {
    /// The new session, or the folder of edited tracks.
    pub path: PathBuf,
    /// How many cuts were made.
    pub cuts: usize,
    /// How much shorter the episode is, in seconds.
    pub shorter: f64,
    /// How many markers it has.
    pub markers: usize,
    /// The folder with the outtakes, if there are any.
    pub outtakes: Option<PathBuf>,
}

/// Where a handoff would go if the person does not say: a new session beside the old one, or a
/// new folder beside the first file. Never something that is already there, in whole or in part.
pub fn suggested(project: &Project) -> PathBuf {
    let there: Vec<String> = (names(project).next())
        .and_then(|first| std::fs::read_dir(first.parent()?).ok())
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(file_stem(&entry.ok()?.path()).to_lowercase()))
        .collect();
    // Copies of recordings lie beside a session, and may be all that is left of an earlier one.
    let free = |path: &PathBuf| {
        let stem = file_stem(path).to_lowercase();
        let copy = format!(" - {stem}");
        !path.exists() && !there.iter().any(|s| *s == stem || s.ends_with(&copy))
    };
    names(project)
        .find(free)
        .expect("there is always another number")
}

/// Where the copy of a recording goes that a session's cut copy plays.
pub(crate) fn copy_of(recording: &Path, session: &Path) -> PathBuf {
    let kind = recording.extension().unwrap_or_default().to_string_lossy();
    let name = format!("{} - {}.{kind}", file_stem(recording), file_stem(session));
    session.with_file_name(name)
}

/// Every name a handoff would be given, the first choice first.
fn names(project: &Project) -> impl Iterator<Item = PathBuf> {
    let (beside, end) = match &project.input {
        Input::Session(path) => (path.clone(), ".sesx"),
        Input::Files(files) => {
            let first = files.first().map(|f| f.path.clone()).unwrap_or_default();
            (first.with_file_name(&project.name), "")
        }
    };
    let name = if end.is_empty() {
        project.name.clone()
    } else {
        file_stem(&beside)
    };
    (1..).map(move |n: usize| {
        beside.with_file_name(match n {
            1 => format!("{name} - tightened{end}"),
            n => format!("{name} - tightened {n}{end}"),
        })
    })
}

/// The markers for everything decided, as moments of the uncut recording.
pub fn marks(project: &Project, edit: &Edit) -> Result<Vec<Mark>> {
    let cuts = edit.time();
    let review = project.review()?;
    let rate = project.rate;
    let seconds = |samples: i64| samples as f64 / f64::from(rate);
    let mut marks = Vec::new();
    for part in project.parts() {
        let own = part.marker.as_ref().filter(|text| !text.is_empty());
        let named = |what: String| match own {
            Some(own) => format!("{own} - {what}"),
            None => what,
        };
        if part.choice.is_out() {
            if project.style.mark_cuts || part.marker.is_some() {
                let name = named(explain_part(part, rate));
                marks.push(cut_mark(part.cut, cuts, rate, None, name));
            }
        } else if part.marker.is_some() {
            marks.push(Mark {
                at: cuts_free(part.said.start, cuts),
                or: Vec::new(),
                track: None,
                name: named(format!(
                    "{}, {}",
                    part.title(),
                    minutes(part.said.len(), rate)
                )),
            });
        }
    }
    let auto = project.auto();
    for suggestion in review.suggestions().iter().filter(|s| !project.is_moot(s)) {
        let unheard = auto.contains(&suggestion.id());
        let made = unheard || suggestion.decision() == Decision::Accepted;
        let own = suggestion.marker().filter(|text| !text.is_empty());
        if !(made && project.style.mark_cuts || suggestion.marker().is_some()) {
            continue;
        }
        let track = suggestion.proposal().speaker.clone();
        let (before, after) = review.gap(suggestion.id(), &auto)?;
        let mut what = explain(suggestion, (seconds(before), seconds(after)));
        if unheard {
            what += " (accepted automatically)";
        }
        if made {
            let name = own.map_or(what.clone(), |own| format!("{own} - {what}"));
            // Where it falls on the track that the marker goes on.
            let there = track.as_ref().and_then(|t| suggestion.removal().on(t));
            let cut = there.unwrap_or(suggestion.cut());
            marks.push(cut_mark(cut, cuts, rate, track, name));
        } else {
            let not = match suggestion.decision() {
                Decision::Rejected => "Cut rejected",
                _ => "Cut not decided",
            };
            marks.push(Mark {
                at: cuts_free(suggestion.cut().cut_out, cuts),
                or: Vec::new(),
                track,
                name: own.map_or(not.into(), |own| format!("{own} - {not}")),
            });
        }
    }
    for (at, flag) in &project.notes {
        marks.push(Mark {
            at: cuts_free(*at, cuts),
            or: Vec::new(),
            track: flag.on.clone(),
            name: if flag.text.is_empty() {
                "Marker"
            } else {
                &flag.text
            }
            .into(),
        });
    }
    if project.style.mark_left {
        marks.extend(project.left.iter().filter_map(|left| left_mark(left, cuts)));
    }
    Ok(marks)
}

/// A moment that is kept: itself, or the end of the cut that takes it out.
fn cuts_free(at: i64, cuts: &CutList) -> i64 {
    let cut = (cuts.as_slice().iter()).find(|c| (c.cut_out..c.cut_in).contains(&at));
    cut.map_or(at, |c| c.reach().end)
}

/// What a suggestion's marker says if it is cut.
pub fn explain(suggestion: &Suggestion, gap: (f64, f64)) -> String {
    let proposal = suggestion.proposal();
    let who: Vec<&str> = proposal.speakers().map(String::as_str).collect();
    if suggestion.is_quiet() {
        return explain_silence(proposal.kind, &who);
    }
    explain_cut(
        proposal.kind,
        &who,
        gap,
        proposal.takes_sound,
        proposal.confidence,
    )
}

/// Writes the accepted cuts out. `to` is the new session, or for loose files the new folder.
/// A session's name gets its `.sesx` if that was left out, or Audition would not list it.
/// `tell` hears how far it is.
pub fn hand_over(
    project: &Project,
    audio: &mut Audio,
    to: &Path,
    mut tell: impl FnMut(&Progress),
) -> Result<Handoff> {
    let mut to = to.to_owned();
    if let Input::Session(original) = &project.input {
        if !(to.extension()).is_some_and(|e| e.eq_ignore_ascii_case("sesx")) {
            to.as_mut_os_string().push(".sesx");
        }
        // Before anything is copied there.
        beside(original, &to)?;
    }
    let to = to.as_path();
    let edit = project.edit()?;
    let outtakes = outtakes(project, to)?;
    let marks = marks(project, &edit)?;
    let count = marks.len();
    let mut tell = |now: &Progress| {
        tell(now);
        true
    };
    let mut tracker = Tracker::new(&plan(project, audio), &mut tell);
    match &project.input {
        Input::Session(original) => {
            session(project, audio, original, to, &edit, marks, &mut tracker)?;
        }
        Input::Files(_) => files(project, to, &edit, &marks, &mut tracker)?,
    }
    if let Some(folder) = &outtakes {
        write_outtakes(project, audio, folder, &mut tracker)?;
    }
    Ok(Handoff {
        path: to.into(),
        outtakes,
        cuts: edit.len(),
        shorter: edit.time().removed() as f64 / f64::from(project.rate),
        markers: count,
    })
}

/// What there is to write, and about how long it takes, in samples to read or write.
fn plan(project: &Project, audio: &Audio) -> Vec<(Step, f64)> {
    let style = &project.style;
    let saved = project.gone().filter(|p| p.choice == Choice::Outtake);
    let saved: i64 = saved.map(|p| p.cut.removed()).sum();
    let tracks = (project.tracks.iter()).filter(|t| t.kind != TrackKind::Music);
    let outtakes = (Step::Outtakes, saved as f64 * tracks.count() as f64);
    if let Input::Files(_) = project.input {
        let all = audio.episode().length() as f64 * project.tracks.len() as f64;
        return vec![(Step::Render, all), outtakes];
    }
    let to_read: i64 = (audio.files())
        .filter(|(file, _)| style.soften_edges && !audio.is_measured(file))
        .map(|(_, frames)| frames)
        .sum();
    // A FLAC is copied as it is, and a WAV sample by sample.
    let to_copy = (audio.files())
        .filter(|_| style.markers_in_files)
        .map(|(file, frames)| frames as f64 * if is_flac(file) { 0.2 } else { 1.0 })
        .sum();
    vec![
        (Step::Edges, to_read as f64),
        (Step::Copy, to_copy),
        outtakes,
    ]
}

/// What a part's marker says where it was taken out.
fn explain_part(part: &Part, rate: u32) -> String {
    let what = match part.kind {
        PartKind::Before => "chatter before the show",
        PartKind::After => "chatter after the show",
        PartKind::Retake => "an earlier take",
        PartKind::Talk => "production talk",
        PartKind::Outtake => "an outtake",
        PartKind::Picked => "words by hand",
    };
    format!("Cut {what}, {}", minutes(part.cut.removed(), rate))
}

fn minutes(samples: i64, rate: u32) -> String {
    let seconds = samples / i64::from(rate);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Where the outtakes go, if there are any: a folder in the one with the edited tracks, or beside
/// the new session.
fn outtakes(project: &Project, to: &Path) -> Result<Option<PathBuf>> {
    if !project.gone().any(|p| p.choice == Choice::Outtake) {
        return Ok(None);
    }
    let folder = match &project.input {
        Input::Files(_) => to.join("Outtakes"),
        Input::Session(_) => {
            let name = to.file_stem().unwrap_or_default().to_string_lossy();
            to.with_file_name(format!("{name} - outtakes"))
        }
    };
    if folder.exists() {
        return Err(format!("{} already exists", folder.display()).into());
    }
    Ok(Some(folder))
}

fn write_outtakes(
    project: &Project,
    audio: &mut Audio,
    folder: &Path,
    tracker: &mut Tracker,
) -> Result<()> {
    let parts: Vec<&Part> = (project.gone())
        .filter(|p| p.choice == Choice::Outtake)
        .collect();
    let stretches: Vec<Span> = (parts.iter())
        .map(|p| Span::new(p.cut.cut_out, p.cut.cut_in))
        .collect();
    audio.write_stretches(&stretches, folder, |track, done| {
        tracker.tell(Step::Outtakes, track, done);
    })?;
    let mut labels = String::new();
    let mut at = 0;
    let seconds = |samples: i64| samples as f64 / f64::from(project.rate);
    for (part, stretch) in parts.iter().zip(&stretches) {
        let was = stretch.start / i64::from(project.rate);
        let (from, to) = (seconds(at), seconds(at + stretch.len()));
        let title = part.title();
        writeln!(
            labels,
            "{from:.6}\t{to:.6}\t{title}, from {}:{:02}",
            was / 60,
            was % 60
        )
        .expect("a string takes any text");
        at += stretch.len() + i64::from(project.rate);
    }
    let path = folder.join("Markers (Audacity labels).txt");
    std::fs::write(&path, labels).map_err(ProjectError::about(path.display()))?;
    Ok(())
}

/// The outtakes by themselves, in a new folder beside a session's cut copy.
pub fn write_outtakes_of(
    project: &Project,
    audio: &mut Audio,
    copy: &Path,
    mut tell: impl FnMut(&Progress),
) -> Result<PathBuf> {
    let stem = file_stem(copy);
    let folder = (1..)
        .map(|n| match n {
            1 => copy.with_file_name(format!("{stem} - outtakes")),
            n => copy.with_file_name(format!("{stem} - outtakes {n}")),
        })
        .find(|p| !p.exists())
        .expect("there is always another number");
    let steps = plan(project, audio).into_iter();
    let steps: Vec<_> = steps.filter(|(step, _)| *step == Step::Outtakes).collect();
    let mut tell = |now: &Progress| {
        tell(now);
        true
    };
    let mut tracker = Tracker::new(&steps, &mut tell);
    write_outtakes(project, audio, &folder, &mut tracker)?;
    Ok(folder)
}

/// Where each file that a session names is, by that name.
type FoundFiles = HashMap<String, PathBuf>;

/// The session as it is now, and where the files it names were found.
pub(crate) fn opened(project: &Project, original: &Path) -> Result<(Session, FoundFiles)> {
    let text =
        std::fs::read_to_string(original).map_err(ProjectError::about(original.display()))?;
    let session = Session::parse(&text, |n| project.kind(n) == TrackKind::Music)?;
    let mut found = HashMap::new();
    let opened = episode(&project.input, |name| project.kind(name))?;
    let all = session.tracks().iter().filter(|t| !t.clips.is_empty());
    for (track, reel) in all.zip(&opened.reels) {
        for (clip, (_, path)) in track.clips.iter().zip(&reel.clips) {
            found.insert(clip.file.clone(), path.clone());
        }
    }
    Ok((session, found))
}

/// Has the clips that stay start earlier and end later, as the show likes (J4).
pub(crate) fn soften(
    project: &Project,
    session: &mut Session,
    edit: &Edit,
    found: &FoundFiles,
    mut recording: impl FnMut(&Path) -> Result<Recording>,
) -> Result<()> {
    let sliced = (session.tracks().iter()).filter(|t| project.kind(&t.name) != TrackKind::Music);
    let names: BTreeSet<&String> = sliced.flat_map(|t| &t.clips).map(|c| &c.file).collect();
    let mut recordings: HashMap<String, Recording> = HashMap::new();
    for name in names {
        let path = found.get(name).ok_or("a clip has no file")?;
        recordings.insert(name.clone(), recording(path)?);
    }
    session.soften(&project.style.edges, edit, &recordings);
    Ok(())
}

fn session(
    project: &Project,
    audio: &mut Audio,
    original: &Path,
    to: &Path,
    edit: &Edit,
    mut marks: Vec<Mark>,
    tracker: &mut Tracker,
) -> Result<()> {
    let (mut session, found) = opened(project, original)?;
    if project.style.soften_edges {
        let new = (audio.files())
            .filter(|(file, _)| !audio.is_measured(file))
            .map(|(file, frames)| (file.to_owned(), frames as f64));
        let mut reading = Together::new(new.collect::<Vec<_>>());
        soften(project, &mut session, edit, &found, |path| {
            audio.recording(path, &project.style.hearing, |done| {
                tracker.tell(
                    Step::Edges,
                    &file_name(path),
                    reading.at(&path.to_owned(), done),
                );
            })
        })?;
    }
    let mut in_files = BTreeMap::new();
    if project.style.markers_in_files {
        let placed = session.place(marks, |_| true);
        (marks, in_files) = (placed.elsewhere, placed.in_files);
        let copies = (in_files.keys()).map(|file| (file.clone(), copy_of(&found[file], to)));
        session.play_copies(copies.collect());
    }
    let markers: Vec<(i64, &str)> = (marks.iter())
        .map(|mark| (edit.time().map(mark.at), mark.name.as_str()))
        .collect();
    // Nothing is written before all of it is known to work out.
    let text = session.cut(edit, &markers)?;
    copies(
        &in_files,
        |f| found[f].clone(),
        to,
        |file, done| {
            tracker.tell(Step::Copy, file, done);
        },
    )?;
    write_beside(original, to, &text)?;
    Ok(())
}

/// Copies each recording to lie beside the new session, with its markers where Audition keeps them:
/// for a FLAC, in an `.xmp` file beside it. The recordings themselves are only read (I5).
///
/// `files` has the markers by the name the session gives each file, and `find` says where that is.
/// `progress` is told the file at hand and how much of all of them is copied, 0 to 1.
pub fn copies(
    files: &BTreeMap<String, Vec<(i64, String)>>,
    find: impl Fn(&str) -> PathBuf,
    session: &Path,
    mut progress: impl FnMut(&str, f32),
) -> Result<HashMap<String, PathBuf>> {
    let folder = std::path::absolute(session)?;
    let folder = folder.parent().ok_or("the new session has no folder")?;
    let stem = |path: &Path| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    // Everything is checked before anything is written.
    let mut planned = Vec::new();
    let mut taken = HashSet::new();
    for (file, markers) in files {
        let from = find(file);
        let kind = from
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let name = format!("{} - {}.{kind}", stem(&from), stem(session));
        let to = folder.join(&name);
        if !taken.insert(name.to_lowercase()) {
            return Err(format!("two recordings would both be copied to {name}").into());
        }
        for path in [session.to_owned(), to.clone(), to.with_extension("xmp")] {
            if path.exists() {
                return Err(format!("{} already exists", path.display()).into());
            }
        }
        planned.push((file, from, to, markers));
    }
    let sizes = (planned.iter())
        .map(|(_, from, ..)| Ok((from.clone(), std::fs::metadata(from)?.len() as f64)))
        .collect::<Result<Vec<_>>>()?;
    let mut copying = Together::new(sizes);
    let mut copies = HashMap::new();
    for (file, from, to, markers) in planned {
        let mut progress = |done| progress(&file_name(&from), copying.at(&from, done));
        let markers: Vec<(i64, &str)> = markers.iter().map(|(at, n)| (*at, n.as_str())).collect();
        if is_flac(&to) {
            let beside = from.with_extension("xmp");
            let known = beside.exists().then(|| std::fs::read_to_string(&beside));
            let known = known.transpose()?;
            let rate = editor_audio::probe(&from)?.0.rate;
            let xmp = mark_file(known.as_deref(), rate, &markers)?;
            copy(&from, &to, &mut progress)?;
            std::fs::write(to.with_extension("xmp"), xmp)?;
        } else {
            copy_with_markers(&from, &to, &markers, &mut progress)?;
        }
        copies.insert(file.clone(), to);
    }
    Ok(copies)
}

pub(crate) fn is_flac(path: &Path) -> bool {
    (path.extension()).is_some_and(|e| e.eq_ignore_ascii_case("flac"))
}

fn file_stem(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Copies a file as it is to a new one.
fn copy(from: &Path, to: &Path, mut progress: impl FnMut(f32)) -> std::io::Result<()> {
    let mut source = File::open(from)?;
    let all = source.metadata()?.len();
    let mut new = File::create_new(to)?;
    let mut block = vec![0; 1 << 20];
    let mut copied = 0;
    loop {
        let count = source.read(&mut block)?;
        if count == 0 {
            return Ok(());
        }
        new.write_all(&block[..count])?;
        copied += count as u64;
        progress(copied as f32 / all as f32);
    }
}

fn files(
    project: &Project,
    to: &Path,
    edit: &Edit,
    marks: &[Mark],
    tracker: &mut Tracker,
) -> Result<()> {
    if to.exists() {
        return Err(format!("{} already exists", to.display()).into());
    }
    let opened = episode(&project.input, |name| project.kind(name))?;
    let tracks: Vec<Track> = (opened.reels.iter())
        .map(|reel| Track {
            name: reel.name.clone(),
            kind: match reel.kind {
                TrackKind::Music => ClipKind::Music,
                TrackKind::Speech | TrackKind::Other => ClipKind::Speech,
            },
            files: (reel.clips.iter())
                .map(|(clip, path)| Placed {
                    path: path.clone(),
                    at: clip.at.start,
                })
                .collect(),
        })
        .collect();
    std::fs::create_dir_all(to).map_err(ProjectError::about(to.display()))?;
    render(&tracks, edit, to, |track, done| {
        tracker.tell(Step::Render, track, done);
    })?;
    if !marks.is_empty() {
        // Audacity reads this as a label track, and it is plain enough to read by eye.
        let mut marks: Vec<(i64, &str)> = (marks.iter())
            .map(|m| (edit.time().map(m.at), m.name.as_str()))
            .collect();
        marks.sort();
        let mut labels = String::new();
        for (at, name) in marks {
            let at = at as f64 / f64::from(project.rate);
            let name = name.replace(['\t', '\n', '\r'], " ");
            writeln!(labels, "{at:.6}\t{at:.6}\t{name}").expect("a string takes any text");
        }
        let path = to.join("Markers (Audacity labels).txt");
        std::fs::write(&path, labels).map_err(ProjectError::about(path.display()))?;
    }
    Ok(())
}

/// Reads how a file sounds for [`Session::soften`], where nothing is open yet.
pub fn recording(path: &Path, hearing: &editor_find::Hearing) -> Result<Recording> {
    crate::hearing::recording(&mut Source::open(path)?, hearing, |_| ())
}
