//! Runs the editor's core from a plan file, until there is an app.
//!
//! `editor-cli tracks PLAN.json FOLDER` cuts loose files and writes one edited track per input.
//!
//! A plan gives times in seconds, and paths relative to itself:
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

use editor_audio::{Placed, Source, Track, render};
use editor_core::{ClipKind, Cut, CutList};
use serde::Deserialize;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    tracks: Vec<PlanTrack>,
    #[serde(default)]
    cuts: Vec<PlanCut>,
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
        _ => Err("usage: editor-cli tracks PLAN.json FOLDER".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn tracks(plan: &Path, folder: &Path) -> Result<(), Box<dyn Error>> {
    let base = plan.parent().unwrap_or(Path::new(""));
    let plan: Plan = serde_json::from_str(&std::fs::read_to_string(plan)?)?;
    let first = plan
        .tracks
        .iter()
        .flat_map(|t| &t.files)
        .next()
        .ok_or("the plan has no files")?;
    let rate = f64::from(Source::open(&base.join(&first.path))?.format().rate);
    let samples = |seconds: f64| (seconds * rate).round() as i64;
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
                    at: samples(file.at),
                })
                .collect(),
        })
        .collect();
    let cuts = CutList::new(plan.cuts.iter().map(|cut| Cut {
        cut_out: samples(cut.cut_out),
        cut_in: samples(cut.cut_in),
        fade: samples(cut.fade),
    }))?;
    std::fs::create_dir_all(folder)?;
    for path in render(&tracks, &cuts, folder)? {
        println!("{}", path.display());
    }
    println!(
        "{} cuts, {:.1} seconds removed",
        cuts.as_slice().len(),
        cuts.removed() as f64 / rate
    );
    Ok(())
}
