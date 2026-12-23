//! Runs the editor's core from a plan file, until there is an app.
//!
//! `editor-cli tracks PLAN.json FOLDER` cuts loose files and writes one edited track per input.
//!
//! `editor-cli session PLAN.json IN.sesx OUT.sesx` cuts a copy of an Audition session.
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

use editor_audio::{Placed, Source, Track, render};
use editor_core::{ClipKind, Cut, CutList};
use editor_sesx::{Session, write_beside};
use serde::Deserialize;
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
}

impl Plan {
    fn read(path: &Path) -> Result<Self, Box<dyn Error>> {
        Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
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
        ["session", plan, original, new] => {
            session(Path::new(plan), Path::new(original), Path::new(new))
        }
        _ => Err("usage: editor-cli tracks PLAN.json FOLDER\n       \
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
    let first = plan
        .tracks
        .iter()
        .flat_map(|t| &t.files)
        .next()
        .ok_or("the plan has no files")?;
    let rate = Source::open(&base.join(&first.path))?.format().rate;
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
