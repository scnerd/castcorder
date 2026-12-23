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
//! Listening takes a while, so if a track names a `words` file, the words are kept there and used
//! again next time. It holds `[{ "text": "Um,", "start": 61.4, "end": 61.7, "confidence": 0.9 }]`,
//! and one made some other way will do too. Whisper keeps ums because its `prompt` has some; give
//! your own next to `model` if it suits the show better.

use editor_audio::{Placed, Source, Track, render};
use editor_core::{ClipKind, Cut, CutList, JoinStyle, Span};
use editor_find::{Hearing, Levels, Reason, Speaker, Word, find_ums};
use editor_sesx::{Session, write_beside};
use editor_words::{Listener, PROMPT};
use serde::{Deserialize, Serialize};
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
    style: Option<JoinStyle>,
    #[serde(default)]
    hearing: Hearing,
    whisper: Option<PlanWhisper>,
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

    fn cuts(&self, rate: u32) -> Result<CutList, Box<dyn Error>> {
        Ok(CutList::new(self.cuts.iter().map(|cut| Cut {
            cut_out: samples(cut.cut_out, rate),
            cut_in: samples(cut.cut_in, rate),
            fade: samples(cut.fade, rate),
        }))?)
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

/// What `find` writes: the proposals, cleanest first, and why each other um is not one.
#[derive(Serialize)]
struct Report {
    proposed: Vec<Proposed>,
    dropped: Vec<Dropped>,
}

#[derive(Serialize)]
struct Dropped {
    speaker: String,
    start: f64,
    end: f64,
    reason: Reason,
}

#[derive(Serialize)]
struct Proposed {
    speaker: String,
    reason: String,
    cut_out: f64,
    cut_in: f64,
    fade: f64,
    confidence: f32,
    cleanliness: f32,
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

#[derive(Deserialize)]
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

/// Reads one speaker's files into a single run of loudness, quiet where there is no file.
fn listen(files: &[PlanFile], base: &Path, rate: u32) -> Result<Levels, Box<dyn Error>> {
    const BLOCK: i64 = 1 << 16;
    let mut files: Vec<&PlanFile> = files.iter().collect();
    files.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut levels = Levels::new(rate);
    let mut at = 0;
    let mut samples = Vec::new();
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
        for from in (0..source.frames()).step_by(BLOCK as usize) {
            source.read(
                Span::new(from, (from + BLOCK).min(source.frames())),
                &mut samples,
            )?;
            let channels = usize::from(format.channels);
            let mono: Vec<f64> = samples
                .chunks(channels)
                .map(|frame| frame.iter().sum::<f64>() / channels as f64)
                .collect();
            levels.push(&mono);
        }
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
    for track in plan.tracks {
        if matches!(track.kind, PlanKind::Music) {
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
    let found = find_ums(&speakers, &style, &plan.hearing, rate);
    let proposed = found
        .proposals
        .into_iter()
        .map(|p| Proposed {
            speaker: p.speaker,
            reason: p.reason,
            cut_out: seconds(p.cut.cut_out),
            cut_in: seconds(p.cut.cut_in),
            fade: seconds(p.cut.fade),
            confidence: p.confidence,
            cleanliness: p.cleanliness,
        })
        .collect();
    let dropped = found
        .dropped
        .into_iter()
        .map(|d| Dropped {
            speaker: d.speaker,
            start: seconds(d.at.start),
            end: seconds(d.at.end),
            reason: d.reason,
        })
        .collect();
    let written = Report { proposed, dropped };
    let mut file = std::fs::File::create_new(report)?;
    serde_json::to_writer_pretty(&mut file, &written)?;
    println!(
        "{} cuts proposed, {} ums left alone",
        written.proposed.len(),
        written.dropped.len()
    );
    Ok(())
}

fn session(plan: &Path, original: &Path, new: &Path) -> Result<(), Box<dyn Error>> {
    let plan = Plan::read(plan)?;
    if !plan.tracks.is_empty() {
        return Err("a session has its own tracks; leave `tracks` out of the plan".into());
    }
    let is_music = |track: &str| plan.music.iter().any(|m| m == track);
    let session = Session::parse(&std::fs::read_to_string(original)?, is_music)?;
    // A misspelt name would let the music be sliced.
    for name in &plan.music {
        if !session.tracks().iter().any(|t| t.name == *name) {
            return Err(format!("the session has no track called {name:?}").into());
        }
    }
    let cuts = plan.cuts(session.rate())?;
    let markers: Vec<(i64, &str)> = plan
        .markers
        .iter()
        .map(|m| (cuts.map(samples(m.at, session.rate())), m.name.as_str()))
        .collect();
    write_beside(original, new, &session.cut(&cuts, &markers)?)?;
    println!("{}", new.display());
    report(&cuts, session.rate());
    Ok(())
}

fn tracks(plan: &Path, folder: &Path) -> Result<(), Box<dyn Error>> {
    let base = plan.parent().unwrap_or(Path::new(""));
    let plan = Plan::read(plan)?;
    if !plan.music.is_empty() || !plan.markers.is_empty() {
        return Err("`music` and `markers` in a plan are for sessions only".into());
    }
    let rate = plan.rate(base)?;
    let cuts = plan.cuts(rate)?;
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
