use editor_core::{Cut, CutList, DOUBTFUL, Kind};
use editor_find::Reason;
use editor_sesx::Mark;
use serde::{Deserialize, Serialize};

fn name(kind: Kind, who: &str) -> String {
    let what = match kind {
        Kind::Um => "Um",
        Kind::Pause => "Pause",
        Kind::Noise => "Sound",
    };
    if who.is_empty() {
        what.into()
    } else {
        format!("{what} ({who})")
    }
}

/// What a cut's marker says (I4, Q3). The gaps are in seconds.
pub fn explain_cut(
    kind: Kind,
    who: &[&str],
    gap: (f64, f64),
    takes_sound: bool,
    confidence: f32,
) -> String {
    let check = if takes_sound {
        " (check: takes out a sound)"
    } else if kind == Kind::Um && confidence <= DOUBTFUL {
        " (check: may not be an um)"
    } else {
        ""
    };
    let name = name(kind, &who.join(", "));
    format!("{name} cut: gap {:.1} s to {:.1} s{check}", gap.0, gap.1)
}

/// What the marker of a stretch that was silenced on its own track says (T7).
pub fn explain_silence(kind: Kind, who: &[&str]) -> String {
    format!("{} silenced", name(kind, &who.join(", ")))
}

/// What the marker of an um or a pause that was left alone says.
pub fn explain_left(kind: Kind, who: Option<&str>, reason: Reason) -> String {
    let why = match reason {
        Reason::NotHeard => "no sound there",
        Reason::JoinedToWord => "runs into a word",
        Reason::LastSound => "nothing said after it",
        Reason::SomeoneElse => "someone else is talking",
        Reason::NoRoom => "no room for a fade",
        Reason::Breath => "a breath is in the way",
        Reason::Collides => "too close to another cut",
        Reason::Music => "music under it",
    };
    format!("{} left: {why}", name(kind, who.unwrap_or_default()))
}

/// Something found and not proposed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Left {
    /// What it is.
    pub kind: Kind,
    /// Who said it, if anyone did.
    pub speaker: Option<String>,
    /// Roughly where, in samples of the uncut recording.
    pub at: i64,
    /// Where it ends.
    pub end: i64,
    /// Why not.
    pub reason: Reason,
}

fn inside(cuts: &CutList, at: i64) -> bool {
    let mut cuts = cuts.as_slice().iter();
    cuts.any(|c| (c.cut_out..c.cut_in).contains(&at))
}

/// Where the marker of a cut that is made goes.
pub fn cut_mark(cut: Cut, cuts: &CutList, rate: u32, track: Option<String>, name: String) -> Mark {
    let half = cut.tail() + 1;
    let last = cut.cut_out - half;
    // The farther ahead, the more of the name is readable before the join.
    let ahead = |seconds: f64| last - (seconds * f64::from(rate)) as i64;
    Mark {
        // Audition writes the name to the right of the marker and draws the later clip on top, so
        // a marker before the join would have its name covered.
        at: cut.cut_in + half,
        or: [2.5, 0.5, 0.0]
            .map(ahead)
            .into_iter()
            .filter(|at| !inside(cuts, *at))
            .collect(),
        track,
        name,
    }
}

/// The marker of an um that was left alone, or `None` if there is nothing to put one on: no sound,
/// or a cut that took it out.
pub fn left_mark(left: &Left, cuts: &CutList) -> Option<Mark> {
    let there = left.kind == Kind::Um && left.reason != Reason::NotHeard;
    (there && !inside(cuts, left.at)).then(|| Mark {
        at: left.at,
        or: Vec::new(),
        track: left.speaker.clone(),
        name: explain_left(left.kind, left.speaker.as_deref(), left.reason),
    })
}
