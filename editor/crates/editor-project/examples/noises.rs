//! Holds what is said about noises (N1-N3) against a finished edit, in numbers only.
//!
//! `noises BEFORE.sesx AFTER.sesx LIBRARY_FOLDER [WHISPER_MODEL]`
//!
//! For each noise in the first session it prints whether the finished one still has it. One that is
//! gone together with what the others said at the time was cut for another reason and says nothing.

use editor_core::Taste;
use editor_project::{Episode, Input, Library, ShowStyle, TrackKind, episode, guess_kind, listen};
use std::collections::HashSet;
use std::error::Error;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Whether a session plays a moment of a recording.
fn plays(session: &Episode, file: &Path, moment: i64) -> bool {
    let same = |other: &PathBuf| other.file_name() == file.file_name();
    (session.reels.iter().flat_map(|r| r.heard())).any(|(clip, other)| {
        let from = clip.source_start;
        same(other) && (from..from + clip.at.len()).contains(&moment)
    })
}

/// What each track plays at a moment, by its number.
fn there(session: &Episode, at: i64) -> Vec<(usize, &Path, i64)> {
    let tracks = session.reels.iter().enumerate();
    tracks
        .filter(|(_, reel)| reel.kind == TrackKind::Speech)
        .flat_map(|(i, reel)| reel.heard().map(move |clip| (i, clip)))
        .filter(|(_, (clip, _))| (clip.at.start..clip.at.end).contains(&at))
        .map(|(i, (clip, file))| (i, file.as_path(), clip.source_start + at - clip.at.start))
        .collect()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [before, after, library, model @ ..] = &args[..] else {
        return Err("give two sessions, a folder for transcripts, and a Whisper model".into());
    };
    let open = |path: &PathBuf| episode(&Input::Session(path.clone()), guess_kind);
    let (before, after) = (open(before)?, open(after)?);
    let files = |e: &Episode| -> HashSet<_> {
        let all = e.reels.iter().flat_map(|r| &r.clips);
        all.filter_map(|(_, f)| f.file_name().map(OsStr::to_owned))
            .collect()
    };
    let shared = files(&before).intersection(&files(&after)).count();
    eprintln!("{shared} recordings are in both");

    let style = ShowStyle {
        ums: false,
        shorten_pauses: false,
        ..ShowStyle::default()
    };
    let library = Library::open(library)?;
    let audio = listen(
        before,
        &style,
        &library,
        model.first().map(PathBuf::as_path),
        |_| true,
    )?;
    let before = audio.episode();
    let taste = Taste::default();
    println!("what,track,start,score,seconds,loudness,sudden,apart,voiced,bright,silenced");
    let left_out = audio.left_out().iter().map(|p| (p, true));
    for (noise, left_out) in (audio.noises().iter().map(|p| (p, false))).chain(left_out) {
        let (Some(t), Some(who)) = (noise.traits, &noise.speaker) else {
            continue;
        };
        let track = before.reels.iter().position(|r| r.name == *who);
        let track = track.ok_or("a track is gone")?;
        let middle = noise.gap.start + noise.gap.len() / 2;
        let now = there(before, middle);
        let own = now.iter().find(|(i, ..)| *i == track);
        let kept = own.is_some_and(|(_, file, at)| plays(&after, file, *at));
        let mut others = now.iter().filter(|(i, ..)| *i != track).peekable();
        let what = if left_out {
            "left out"
        } else if kept {
            "kept"
        } else if others.peek().is_none() {
            "alone"
        } else if others.any(|(_, file, at)| plays(&after, file, *at)) {
            "gone"
        } else {
            "cut"
        };
        let seconds = |samples: i64| samples as f64 / f64::from(before.rate);
        println!(
            "{what},{track},{:.2},{:.3},{:.2},{:.1},{:.1},{:.2},{:.2},{:.0},{:.2}",
            seconds(noise.gap.start),
            taste.score(noise),
            t.seconds,
            t.loudness,
            t.sudden,
            t.apart,
            t.voiced,
            t.bright,
            seconds(noise.cut.removed()),
        );
    }
    Ok(())
}
