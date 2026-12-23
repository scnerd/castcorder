//! Runs the editor's core from a plan file, until there is an app.
//!
//! `editor-cli tracks PLAN.json FOLDER` cuts loose files and writes one edited track per input.
//!
//! `editor-cli session PLAN.json IN.sesx OUT.sesx` cuts a copy of an Audition session.
//!
//! `editor-cli find PLAN.json FOUND.json` proposes a cut for every um that can come out cleanly.
//!
//! A plan gives times in seconds of the uncut recording, and paths relative to itself:
//!
//! ```json
//! {
//!   "tracks": [
//!     { "name": "Ann", "files": [{ "path": "ann.flac" }] },
//!     { "name": "Music", "kind": "music", "files": [{ "path": "intro.wav", "at": 2.5 }] }
//!   ],
//!   "cuts": [{ "cut_out": 61.2, "cut_in": 62.05, "fade": 0.35 }]
//! }
//! ```
//!
//! For a session, leave out `tracks`. Name the tracks that must not be sliced in `music`, and add
//! `markers` if you like:
//!
//! ```json
//! {
//!   "music": ["Theme"],
//!   "cuts": [{ "cut_out": 61.2, "cut_in": 62.05, "fade": 0.35 }],
//!   "markers": [{ "at": 61.2, "name": "Join 1" }]
//! }
//! ```
//!
//! With `"edges": { "extend": 0.5, "fade": 0.25 }`, every clip in the session also starts and ends
//! about that much further out, with the outermost part faded in silence. `"found": "found.json"`
//! makes every cut that `find` proposed. Each gets a marker that says what it did, and each um
//! left alone gets one that says why, unless `"mark_cuts"` or `"mark_left"` is `false`. With
//! `"markers_in_files": true` they go on the clips and not on the session, so that they follow
//! later edits: the new session then plays copies of the recordings, made beside it.
//!
//! To find ums, say how the show likes its joins and which Whisper model to listen with, a file
//! from whisper.cpp under its own name:
//!
//! ```json
//! {
//!   "tracks": [{ "name": "Ann", "files": [{ "path": "ann.flac" }], "words": "ann.json" }],
//!   "whisper": { "model": "ggml-large-v3-turbo.bin" },
//!   "style": { "fade_share": 0.6, "min_fade": 0.15, "max_fade": 1.0, "before_next": 0.1, "pause": 0.8 }
//! }
//! ```
//!
//! Add `"pauses": { "leave": 1.2, "share": 0.2, "longest": 1.5 }` to shorten long pauses too: ones
//! up to `leave` are left alone, `share` of any time past that is kept, and none stays longer than
//! `longest`. Give any music tracks as well, because a pause with music under it is left alone.
//!
//! Listening takes a while, so if a track names a `words` file, the words are kept there and used
//! again next time. It holds `[{ "text": "Um,", "start": 61.4, "end": 61.7, "confidence": 0.9 }]`,
//! and one made some other way will do too. Whisper keeps ums because its `prompt` has some; give
//! your own next to `model` if it suits the show better.

use editor_audio::{Placed, Source, Track, copy_with_markers, render};
use editor_core::{
    ClipKind, Cut, CutList, EdgeStyle, JoinStyle, Kind, PauseCurve, Recording, Span,
};
use editor_find::{DOUBTFUL, Hearing, Levels, Reason, Room, Speaker, Word};
use editor_sesx::{Mark, Session, mark_file, write_beside};
use editor_words::{Listener, PROMPT};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(default)]
    tracks: Vec<PlanTrack>,
    #[serde(default)]
    music: Vec<String>,
    #[serde(default)]
    cuts: Vec<PlanCut>,
    #[serde(default)]
    markers: Vec<PlanMarker>,
    /// What `find` wrote. Every cut in it is made.
    found: Option<PathBuf>,
    #[serde(default = "yes")]
    mark_cuts: bool,
    #[serde(default = "yes")]
    mark_left: bool,
    #[serde(default)]
    markers_in_files: bool,
    edges: Option<EdgeStyle>,
    style: Option<JoinStyle>,
    pauses: Option<PauseCurve>,
    #[serde(default)]
    hearing: Hearing,
    whisper: Option<PlanWhisper>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanWhisper {
    model: PathBuf,
    prompt: Option<String>,
}

impl Plan {
    fn read(path: &Path) -> Result<Self, Box<dyn Error>> {
        Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }

    /// The sample rate of the first file. The rest are held to it as they are read.
    fn rate(&self, base: &Path) -> Result<u32, Box<dyn Error>> {
        let mut files = self.tracks.iter().flat_map(|t| &t.files);
        let first = files.next().ok_or("the plan has no files")?;
        Ok(Source::open(&base.join(&first.path))?.format().rate)
    }

    fn cuts(&self, found: &Report, rate: u32) -> Result<CutList, Box<dyn Error>> {
        let cuts = self
            .cuts
            .iter()
            .chain(found.proposed.iter().map(|p| &p.cut));
        Ok(CutList::new(cuts.map(|cut| Cut {
            cut_out: samples(cut.cut_out, rate),
            cut_in: samples(cut.cut_in, rate),
            fade: samples(cut.fade, rate),
        }))?)
    }

    fn found(&self, base: &Path) -> Result<Report, Box<dyn Error>> {
        Ok(match &self.found {
            Some(path) => serde_json::from_str(&std::fs::read_to_string(base.join(path))?)?,
            None => Report::default(),
        })
    }

    /// The plan's own markers, then the ones that say what `find` did, by the time and the track
    /// they are about.
    fn marks(&self, found: &Report, cuts: &CutList, rate: u32) -> Vec<Mark> {
        let inside = |at: i64| {
            let mut cuts = cuts.as_slice().iter();
            cuts.any(|c| (c.cut_out..c.cut_in).contains(&at))
        };
        let own = self.markers.iter().map(|m| Mark {
            at: samples(m.at, rate),
            or: None,
            track: None,
            name: m.name.clone(),
        });
        let made = found.proposed.iter().filter(|_| self.mark_cuts);
        let made = made.map(|p| {
            let half = samples(p.cut.fade, rate) / 2 + 1;
            let last = samples(p.cut.cut_out, rate) - half;
            let earlier = last - i64::from(rate) / 2;
            Mark {
                // Audition writes the name to the right of the marker and draws the later clip on
                // top, so a marker before the join would have its name covered.
                at: samples(p.cut.cut_in, rate) + half,
                or: Some(if inside(earlier) { last } else { earlier }),
                track: p.speaker.clone(),
                name: p.explain(),
            }
        });
        let left = found.dropped.iter().filter(|d| {
            self.mark_left && d.kind == Kind::Um && !matches!(d.reason, Reason::NotHeard)
        });
        let left = left.map(|d| Mark {
            at: samples(d.start, rate),
            or: None,
            track: d.speaker.clone(),
            name: d.explain(),
        });
        // Inside a cut there is nothing to put a marker on.
        let left = left.filter(|mark| !inside(mark.at));
        own.chain(made).chain(left).collect()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanMarker {
    at: f64,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanTrack {
    name: String,
    #[serde(default)]
    kind: PlanKind,
    files: Vec<PlanFile>,
    words: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
struct PlanWord {
    text: String,
    start: f64,
    end: f64,
    confidence: f32,
}

/// What `find` writes: the proposals, cleanest first, and why each other um or pause is not one.
#[derive(Default, Deserialize, Serialize)]
struct Report {
    proposed: Vec<Proposed>,
    dropped: Vec<Dropped>,
}

#[derive(Deserialize, Serialize)]
struct Dropped {
    kind: Kind,
    speaker: Option<String>,
    start: f64,
    end: f64,
    reason: Reason,
}

impl Dropped {
    fn explain(&self) -> String {
        let why = match self.reason {
            Reason::NotHeard => "no sound there",
            Reason::JoinedToWord => "runs into a word",
            Reason::LastSound => "nothing said after it",
            Reason::SomeoneElse => "someone else is talking",
            Reason::NoRoom => "no room for a fade",
            Reason::Breath => "a breath is in the way",
            Reason::Collides => "too close to another cut",
            Reason::Music => "music under it",
        };
        format!("{} left: {why}", name(self.kind, self.speaker.as_deref()))
    }
}

#[derive(Deserialize, Serialize)]
struct Proposed {
    kind: Kind,
    speaker: Option<String>,
    /// Others whose ums it takes out as well.
    #[serde(default)]
    also: Vec<String>,
    #[serde(flatten)]
    cut: PlanCut,
    /// From what is said before to what is said after, as recorded and with this one cut made.
    gap_before: f64,
    gap_after: f64,
    confidence: f32,
    #[serde(default)]
    takes_sound: bool,
    cleanliness: f32,
}

impl Proposed {
    fn explain(&self) -> String {
        let who: Vec<&str> = (self.speaker.iter().chain(&self.also))
            .map(String::as_str)
            .collect();
        let who = who.join(", ");
        let check = if self.takes_sound {
            " (check: takes out a sound)"
        } else if self.kind == Kind::Um && self.confidence <= DOUBTFUL {
            " (check: may not be an um)"
        } else {
            ""
        };
        format!(
            "{} cut: gap {:.1} s to {:.1} s{check}",
            name(self.kind, (!who.is_empty()).then_some(&who)),
            self.gap_before,
            self.gap_after
        )
    }
}

fn name(kind: Kind, speaker: Option<&str>) -> String {
    let what = match kind {
        Kind::Um => "Um",
        Kind::Pause => "Pause",
    };
    speaker.map_or(what.into(), |who| format!("{what} ({who})"))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum PlanKind {
    #[default]
    Speech,
    Music,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    path: PathBuf,
    #[serde(default)]
    at: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PlanCut {
    cut_out: f64,
    cut_in: f64,
    fade: f64,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["tracks", plan, folder] => tracks(Path::new(plan), Path::new(folder)),
        ["find", plan, found] => find(Path::new(plan), Path::new(found)),
        ["session", plan, original, new] => {
            session(Path::new(plan), Path::new(original), Path::new(new))
        }
        _ => Err("usage: editor-cli tracks PLAN.json FOLDER\n       \
                  editor-cli find PLAN.json FOUND.json\n       \
                  editor-cli session PLAN.json IN.sesx OUT.sesx"
            .into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// How much of a file is read at a time.
const BLOCK: i64 = 1 << 16;

fn samples(seconds: f64, rate: u32) -> i64 {
    (seconds * f64::from(rate)).round() as i64
}

fn report(cuts: &CutList, rate: u32) {
    println!(
        "{} cuts, {:.1} seconds removed",
        cuts.as_slice().len(),
        cuts.removed() as f64 / f64::from(rate)
    );
}

/// What the ends of clips need to know of an audio file.
fn recording(path: &Path, hearing: &Hearing) -> Result<Recording, Box<dyn Error>> {
    let mut source = Source::open(path)?;
    let mut levels = Levels::new(source.format().rate);
    hear(&mut source, &mut levels)?;
    Ok(Recording {
        length: source.frames(),
        sounds: levels.sounds(hearing),
    })
}

/// Reads a whole file's loudness.
fn hear(source: &mut Source, levels: &mut Levels) -> Result<(), Box<dyn Error>> {
    let channels = usize::from(source.format().channels);
    let mut samples = Vec::new();
    for from in (0..source.frames()).step_by(BLOCK as usize) {
        source.read(
            Span::new(from, (from + BLOCK).min(source.frames())),
            &mut samples,
        )?;
        let mono: Vec<f64> = samples
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f64>() / channels as f64)
            .collect();
        levels.push(&mono);
    }
    Ok(())
}

/// Reads one speaker's files into a single run of loudness, quiet where there is no file.
fn listen(files: &[PlanFile], base: &Path, rate: u32) -> Result<Levels, Box<dyn Error>> {
    let mut files: Vec<&PlanFile> = files.iter().collect();
    files.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut levels = Levels::new(rate);
    let mut at = 0;
    for file in files {
        let mut source = Source::open(&base.join(&file.path))?;
        let format = source.format();
        if format.rate != rate {
            return Err("every file must have the same sample rate".into());
        }
        let start = crate::samples(file.at, rate);
        if start < at {
            return Err("two files of one track overlap".into());
        }
        while at < start {
            let quiet = BLOCK.min(start - at);
            levels.push(&vec![0.0; quiet as usize]);
            at += quiet;
        }
        hear(&mut source, &mut levels)?;
        at += source.frames();
    }
    Ok(levels)
}

/// Writes down the words of tracks, loading the model only once it is needed.
struct Scribe<'a> {
    base: &'a Path,
    whisper: Option<PlanWhisper>,
    listener: Option<Listener>,
}

impl Scribe<'_> {
    fn words(&mut self, track: &PlanTrack) -> Result<Vec<PlanWord>, Box<dyn Error>> {
        let kept = track.words.as_ref().map(|path| self.base.join(path));
        if let Some(path) = kept.as_ref().filter(|path| path.exists()) {
            return Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?);
        }
        let Some(whisper) = &self.whisper else {
            return Err(format!(
                "track {:?} has no words yet, and the plan has no `whisper` to listen with",
                track.name
            )
            .into());
        };
        // Better to find out now than after listening for minutes.
        if let Some(folder) = kept.as_ref().and_then(|path| path.parent())
            && !folder.as_os_str().is_empty()
            && !folder.is_dir()
        {
            return Err(format!("there is no folder {}", folder.display()).into());
        }
        let listener = match &mut self.listener {
            Some(listener) => listener,
            none => none.insert(Listener::load(&self.base.join(&whisper.model))?),
        };
        let prompt = whisper.prompt.as_deref().unwrap_or(PROMPT);
        let mut words = Vec::new();
        for file in &track.files {
            let mut source = Source::open(&self.base.join(&file.path))?;
            let rate = f64::from(source.format().rate);
            let heard = listener.words(&mut source, prompt, |done| {
                eprint!("\rlistening to {}: {:.0}%", track.name, done * 100.0);
            })?;
            eprintln!();
            words.extend(heard.into_iter().map(|word| PlanWord {
                start: file.at + word.at.start as f64 / rate,
                end: file.at + word.at.end as f64 / rate,
                text: word.text,
                confidence: word.confidence,
            }));
        }
        words.sort_by(|a, b| a.start.total_cmp(&b.start));
        if let Some(path) = kept {
            let file = std::fs::File::create_new(path)?;
            serde_json::to_writer_pretty(file, &words)?;
        }
        Ok(words)
    }
}

fn find(plan: &Path, report: &Path) -> Result<(), Box<dyn Error>> {
    if report.exists() {
        return Err(format!("{} already exists", report.display()).into());
    }
    let base = plan.parent().unwrap_or(Path::new(""));
    let plan = Plan::read(plan)?;
    let style = plan
        .style
        .ok_or("the plan does not say what `style` to use")?;
    let rate = plan.rate(base)?;
    let mut scribe = Scribe {
        base,
        whisper: plan.whisper,
        listener: None,
    };
    let mut speakers = Vec::new();
    let mut music = Vec::new();
    for track in plan.tracks {
        if matches!(track.kind, PlanKind::Music) {
            for file in &track.files {
                let start = samples(file.at, rate);
                let source = Source::open(&base.join(&file.path))?;
                if source.format().rate != rate {
                    return Err("every file must have the same sample rate".into());
                }
                music.push(Span::new(start, start + source.frames()));
            }
            continue;
        }
        let words = scribe.words(&track)?;
        speakers.push(Speaker {
            levels: listen(&track.files, base, rate)?,
            name: track.name,
            words: words
                .into_iter()
                .map(|word| Word {
                    text: word.text,
                    at: Span::new(samples(word.start, rate), samples(word.end, rate)),
                    confidence: word.confidence,
                })
                .collect(),
        });
    }
    let seconds = |samples: i64| samples as f64 / f64::from(rate);
    let room = Room::listen(speakers, &plan.hearing, rate);
    let found = match &plan.pauses {
        Some(curve) => room.everything(&music, curve, &style),
        None => room.ums(&style),
    };
    let proposed = found
        .proposals
        .into_iter()
        .map(|p| Proposed {
            kind: p.kind,
            speaker: p.speaker,
            also: p.also,
            cut: PlanCut {
                cut_out: seconds(p.cut.cut_out),
                cut_in: seconds(p.cut.cut_in),
                fade: seconds(p.cut.fade),
            },
            gap_before: seconds(p.gap.len()),
            gap_after: seconds(p.gap.len() - p.cut.removed()),
            confidence: p.confidence,
            takes_sound: p.takes_sound,
            cleanliness: p.cleanliness,
        })
        .collect();
    let dropped = found
        .dropped
        .into_iter()
        .map(|d| Dropped {
            kind: d.kind,
            speaker: d.speaker,
            start: seconds(d.at.start),
            end: seconds(d.at.end),
            reason: d.reason,
        })
        .collect();
    let written = Report { proposed, dropped };
    let mut file = std::fs::File::create_new(report)?;
    serde_json::to_writer_pretty(&mut file, &written)?;
    for (kind, what) in [(Kind::Um, "ums"), (Kind::Pause, "long pauses")] {
        println!(
            "{what}: {} to cut, {} left alone",
            written.proposed.iter().filter(|p| p.kind == kind).count(),
            written.dropped.iter().filter(|d| d.kind == kind).count()
        );
    }
    Ok(())
}

fn session(plan: &Path, original: &Path, new: &Path) -> Result<(), Box<dyn Error>> {
    let base = plan.parent().unwrap_or(Path::new(""));
    let plan = Plan::read(plan)?;
    if !plan.tracks.is_empty() {
        return Err("a session has its own tracks; leave `tracks` out of the plan".into());
    }
    let is_music = |track: &str| plan.music.iter().any(|m| m == track);
    let mut session = Session::parse(&std::fs::read_to_string(original)?, is_music)?;
    // A misspelt name would let the music be sliced.
    for name in &plan.music {
        if !session.tracks().iter().any(|t| t.name == *name) {
            return Err(format!("the session has no track called {name:?}").into());
        }
    }
    let found = plan.found(base)?;
    let cuts = plan.cuts(&found, session.rate())?;
    if let Some(edges) = &plan.edges {
        let speech = session.tracks().iter().filter(|t| !is_music(&t.name));
        let mut recordings = HashMap::new();
        for clip in speech.flat_map(|t| &t.clips) {
            if !recordings.contains_key(&clip.file) {
                let recording = recording(Path::new(&clip.file), &plan.hearing)
                    .map_err(|error| format!("{}: {error}", clip.file))?;
                recordings.insert(clip.file.clone(), recording);
            }
        }
        session.soften(edges, &cuts, &recordings);
    }
    let mut marks = plan.marks(&found, &cuts, session.rate());
    if plan.markers_in_files {
        let placed = session.place(marks);
        marks = placed.elsewhere;
        session.play_copies(copies(&placed.in_files, new)?);
    }
    let markers: Vec<(i64, &str)> = marks
        .iter()
        .map(|mark| (cuts.map(mark.at), mark.name.as_str()))
        .collect();
    write_beside(original, new, &session.cut(&cuts, &markers)?)?;
    println!("{}", new.display());
    report(&cuts, session.rate());
    Ok(())
}

/// Copies each recording to lie beside the new session, with its markers where Audition keeps them:
/// for a FLAC, in an `.xmp` file beside it. The recordings themselves are only read (I5).
fn copies(
    files: &BTreeMap<String, Vec<(i64, String)>>,
    session: &Path,
) -> Result<HashMap<String, PathBuf>, Box<dyn Error>> {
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
        let from = PathBuf::from(file);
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
    let mut copies = HashMap::new();
    for (file, from, to, markers) in planned {
        let markers: Vec<(i64, &str)> = markers.iter().map(|(at, n)| (*at, n.as_str())).collect();
        if to
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("flac"))
        {
            let beside = from.with_extension("xmp");
            let known = beside.exists().then(|| std::fs::read_to_string(&beside));
            let known = known.transpose()?;
            let rate = Source::open(&from)?.format().rate;
            let xmp = mark_file(known.as_deref(), rate, &markers)?;
            std::fs::copy(&from, &to)?;
            std::fs::write(to.with_extension("xmp"), xmp)?;
        } else {
            copy_with_markers(&from, &to, &markers)?;
        }
        copies.insert(file.clone(), to);
    }
    Ok(copies)
}

fn tracks(plan: &Path, folder: &Path) -> Result<(), Box<dyn Error>> {
    let base = plan.parent().unwrap_or(Path::new(""));
    let plan = Plan::read(plan)?;
    if !plan.music.is_empty() || !plan.markers.is_empty() || plan.edges.is_some() {
        return Err("`music`, `markers` and `edges` in a plan are for sessions only".into());
    }
    let rate = plan.rate(base)?;
    let cuts = plan.cuts(&plan.found(base)?, rate)?;
    let tracks: Vec<Track> = plan
        .tracks
        .into_iter()
        .map(|track| Track {
            name: track.name,
            kind: match track.kind {
                PlanKind::Speech => ClipKind::Speech,
                PlanKind::Music => ClipKind::Music,
            },
            files: track
                .files
                .into_iter()
                .map(|file| Placed {
                    path: base.join(file.path),
                    at: samples(file.at, rate),
                })
                .collect(),
        })
        .collect();
    std::fs::create_dir_all(folder)?;
    for path in render(&tracks, &cuts, folder)? {
        println!("{}", path.display());
    }
    report(&cuts, rate);
    Ok(())
}
