use crate::{Cut, Span};
use serde::{Deserialize, Serialize};

/// How a show likes its cuts joined (J1). All lengths are in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinStyle {
    /// Fade length as a share of the shorter quiet side of an um, or of what is left of a pause. A
    /// tight um may take a larger share, to reach `min_fade`.
    pub fade_share: f64,
    /// Shorter than this is not worth proposing (J3).
    pub min_fade: f64,
    /// Never longer than this.
    pub max_fade: f64,
    /// Quiet between the end of the fade and the next word.
    pub before_next: f64,
    /// Total pause between the words on either side of an um, once cut.
    pub pause: f64,
}

/// What surrounds an um on its speaker's track, in samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surroundings {
    /// Where the last kept word ends.
    pub previous_word_end: i64,
    /// The um itself.
    pub um: Span,
    /// Where the next kept word starts.
    pub next_word_start: i64,
    /// Audible breaths. A fade may not cross one (J2).
    pub breaths: Vec<Span>,
}

/// Places a cut around an um the way `style` asks, or returns `None` if no acceptable fade fits.
///
/// For each fade length, longest first, it looks for the place nearest the style's preferred one
/// that touches neither the um nor a breath. It gives up as much as half the fade if that gets the
/// pause down to about what the style asks for, as when a breath would otherwise stay in, and
/// beyond that only what it must.
pub fn propose_cut(around: &Surroundings, style: &JoinStyle, rate: u32) -> Option<Cut> {
    let samples = |seconds: f64| (seconds * f64::from(rate)).round() as i64;
    let step = i64::from(rate / 200).max(1);
    let before = Span::new(around.previous_word_end, around.um.start);
    let after = Span::new(around.um.end, around.next_word_start);
    let room = before.len().min(after.len());
    let shortest = samples(style.min_fade).max(1);
    let longest = ((room as f64 * style.fade_share) as i64)
        .max(shortest)
        .min(samples(style.max_fade));

    let whole = around.next_word_start - around.previous_word_end;
    let near_enough = samples(style.pause * 1.25);
    let mut generous = None;
    let mut fade = longest;
    while fade >= shortest {
        let incoming = place(
            after,
            fade,
            after.end - samples(style.before_next) - fade,
            step,
            &around.breaths,
        );
        if let Some(incoming) = incoming {
            // A join sits where both fades overlap, so the pause left is the quiet before the
            // outgoing fade, the fade itself, and the quiet after the incoming one.
            let quiet_after = after.end - incoming.end;
            let preferred = before.start + samples(style.pause) - quiet_after - fade;
            if let Some(outgoing) = place(before, fade, preferred, step, &around.breaths) {
                let cut = Cut {
                    cut_out: outgoing.start + fade / 2,
                    cut_in: incoming.start + fade / 2,
                    fade,
                    longer: crate::Longer::default(),
                };
                let first = *generous.get_or_insert(cut);
                if fade * 2 < longest {
                    return Some(first);
                }
                if whole - cut.removed() <= near_enough {
                    return Some(cut);
                }
            }
        }
        fade -= step;
    }
    generous
}

/// The stretch of `fade` samples inside `room`, clear of breaths, that starts nearest `preferred`.
fn place(room: Span, fade: i64, preferred: i64, step: i64, breaths: &[Span]) -> Option<Span> {
    let last = room.end - fade;
    if last < room.start {
        return None;
    }
    let preferred = preferred.clamp(room.start, last);
    let reach = (last - room.start) / step + 1;
    (0..=reach)
        .flat_map(|n| [preferred - n * step, preferred + n * step])
        .filter(|start| (room.start..=last).contains(start))
        .map(|start| Span::new(start, start + fade))
        .find(|fade| !breaths.iter().any(|b| b.overlaps(*fade)))
}
