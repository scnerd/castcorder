use crate::{Helper, TrackKind};
use editor_core::{EdgeStyle, JoinStyle, PauseCurve, Taste};
use editor_find::{Hearing, Phrases};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a show sounds: which cuts are looked for, how they are joined, and what is handed over.
/// The defaults suit a natural conversation: generous fades, breaths kept, some pause left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowStyle {
    /// Look for ums.
    pub ums: bool,
    /// Propose to silence ums that are said while someone else talks (T7).
    pub talked_over: bool,
    /// Look for sounds that someone makes while they say nothing (N1).
    pub noises: bool,
    /// How cuts are joined.
    pub joins: JoinStyle,
    /// Look for long pauses.
    pub shorten_pauses: bool,
    /// How long they may last.
    pub pauses: PauseCurve,
    /// Look for chatter around the show, retakes and production talk.
    pub parts: bool,
    /// Let clips start earlier and end later in the cut copy.
    pub soften_edges: bool,
    /// By how much.
    pub edges: EdgeStyle,
    /// How sound is told from quiet.
    pub hearing: Hearing,
    /// What Whisper is prompted with, if not the usual ums.
    pub prompt: Option<String>,
    /// Mark every cut that is made.
    pub mark_cuts: bool,
    /// Mark ums that could not be proposed.
    pub mark_left: bool,
    /// Put markers on the clips, in copies of the recordings, rather than on the session.
    pub markers_in_files: bool,
}

impl Default for ShowStyle {
    fn default() -> Self {
        Self {
            ums: true,
            talked_over: true,
            noises: true,
            joins: JoinStyle {
                fade_share: 0.6,
                min_fade: 0.1,
                max_fade: 1.0,
                before_next: 0.1,
                pause: 0.8,
            },
            shorten_pauses: true,
            pauses: PauseCurve {
                leave: 1.5,
                share: 0.0,
                longest: 0.8,
            },
            parts: true,
            soften_edges: true,
            edges: EdgeStyle {
                extend: 0.5,
                fade: 0.25,
            },
            hearing: Hearing::default(),
            prompt: None,
            mark_cuts: true,
            mark_left: true,
            markers_in_files: true,
        }
    }
}

impl ShowStyle {
    /// Refuses numbers that make no sense, and says which.
    pub fn check(&self) -> crate::Result<()> {
        let (j, p, e) = (&self.joins, &self.pauses, &self.edges);
        let within = |name: &str, value: f64, least: f64, most: f64| {
            if (least..=most).contains(&value) {
                Ok(())
            } else {
                Err(format!("{name} must be between {least} and {most}"))
            }
        };
        within("Fade share", j.fade_share, 0.05, 1.0)?;
        within("Shortest fade", j.min_fade, 0.0, 5.0)?;
        within("Longest fade", j.max_fade, j.min_fade, 10.0)?;
        within("Quiet before the next word", j.before_next, 0.0, 5.0)?;
        within("Pause left where an um was", j.pause, 0.0, 10.0)?;
        within("Longest pause to leave alone", p.leave, 0.1, 60.0)?;
        within("Share kept of longer pauses", p.share, 0.0, 1.0)?;
        within("Longest shortened pause", p.longest, 0.1, 60.0)?;
        within("Clip extension", e.extend, 0.0, 10.0)?;
        within("Clip edge fade", e.fade, 0.0, 10.0)?;
        Ok(())
    }
}

/// A show and what is remembered about it from one episode to the next.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    /// Its name, which is how it is found.
    pub name: String,
    /// How it sounds.
    pub style: ShowStyle,
    /// How its episodes start and end.
    pub phrases: Phrases,
    /// What its episodes taught about the person's choices.
    pub taste: Taste,
    /// What each track is, by the track's name.
    pub tracks: BTreeMap<String, TrackKind>,
}

/// How the person likes the app to behave, whatever the show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Seconds played on either side of a cut.
    pub around: f64,
    /// `episode`, `sure` or `unsure`.
    pub order: String,
    /// Play what was recorded as well, not only the cut.
    pub play_before: bool,
    /// Play the cut again after a drag.
    pub play_after_drag: bool,
    /// What the tracks show: `wave`, `spectrum` or `both`.
    pub sound: String,
    /// Measure the gap out on the waveforms.
    pub tape: bool,
    /// The language model that may be asked about longer parts.
    pub helper: Helper,
    /// Show how all cuts score, and the lines to accept from.
    pub scores: bool,
    /// The share of wrong ones that a suggested line may let in.
    pub wrong: f64,
    /// Keep a cut copy of an Audition session up to date with every answer.
    pub follow: bool,
    /// `system`, `dark` or `light`.
    pub theme: String,
    /// The tips that were shown.
    pub tips: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            around: 1.5,
            order: "episode".into(),
            play_before: true,
            play_after_drag: true,
            sound: "both".into(),
            tape: true,
            helper: Helper::default(),
            scores: true,
            wrong: 0.05,
            follow: true,
            theme: "system".into(),
            tips: Vec::new(),
        }
    }
}
