use crate::{Cut, JoinStyle, Span};
use serde::{Deserialize, Serialize};

/// How long a show lets a pause last (Q1), much as a compressor treats loudness. In seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PauseCurve {
    /// Pauses up to this long are left alone.
    pub leave: f64,
    /// How much of the time past `leave` is kept: 0 for none, 1 for all of it.
    pub share: f64,
    /// No shortened pause stays longer than this. It may be less than `leave`.
    pub longest: f64,
}

impl PauseCurve {
    /// How long a pause of `length` seconds should last.
    pub fn target(&self, length: f64) -> f64 {
        if length <= self.leave {
            length
        } else {
            (self.leave + (length - self.leave) * self.share)
                .min(self.longest)
                .min(length)
        }
    }
}

/// A stretch where nobody says anything, and the sounds in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pause {
    /// From the end of the last word to the start of the next, whoever says them.
    pub at: Span,
    /// Sounds that go or stay whole, such as breaths (J2).
    pub breaths: Vec<Span>,
    /// Sounds this cut may not take out, such as an um that is decided on by itself.
    pub kept: Vec<Span>,
    /// A sound this cut has to take out, such as the um it is for.
    pub gone: Option<Span>,
    /// How much of the pause other cuts already take out. Their reach belongs in `kept`.
    pub removed: i64,
}

/// Shortens a pause with a single cut, or returns `None` if the curve leaves it alone or no cut
/// makes a difference worth a join: half a second, or half of what the curve asks for.
///
/// It never goes past what the curve asks for. Of the cuts that come equally close, the longest
/// fade wins, then the one that takes out the fewest breaths.
pub fn propose_pause(
    pause: &Pause,
    curve: &PauseCurve,
    style: &JoinStyle,
    rate: u32,
) -> Option<Cut> {
    let samples = |seconds: f64| (seconds * f64::from(rate)).round() as i64;
    let left = pause.at.len() - pause.removed;
    let target = curve.target(left as f64 / f64::from(rate));
    let wanted = left - samples(target);
    if wanted <= 0 {
        return None;
    }
    let shortest = samples(style.min_fade).max(1);
    let longest = samples((target * style.fade_share).min(style.max_fade)).max(shortest);
    let sounds: Vec<Span> = (pause.breaths.iter().chain(&pause.kept))
        .chain(&pause.gone)
        .copied()
        .collect();
    let quiet = pause.at.without(&sounds);
    let latest_end = pause.at.end - samples(style.before_next);

    let mut best: Option<((i64, i64, usize), Cut)> = None;
    for fade in (shortest..=longest).step_by((rate / 200).max(1) as usize) {
        for (i, out) in quiet.iter().enumerate() {
            for into in &quiet[i..] {
                let between = Span::new(out.end, into.start);
                if out.len() < fade
                    || into.len() < fade
                    || pause.kept.iter().any(|k| k.overlaps(between))
                    || pause
                        .gone
                        .is_some_and(|g| g.start < out.end || g.end > into.start)
                {
                    continue;
                }
                let least = into.start - (out.end - fade);
                let most = into.end - fade - out.start;
                let removed = wanted.min(most);
                if removed < least.max(1) {
                    continue;
                }
                // Where the incoming fade may start, and the outgoing one still fit.
                let first = into.start.max(out.start + removed);
                let last = (into.end - fade).min(out.end - fade + removed);
                let start = (latest_end - fade).clamp(first, last);
                let taken = pause.breaths.iter().filter(|b| b.overlaps(between));
                let rank = (wanted - removed, -fade, taken.count());
                if best.is_none_or(|(least, _)| rank < least) {
                    let cut_in = start + fade / 2;
                    let cut = Cut {
                        cut_out: cut_in - removed,
                        cut_in,
                        fade,
                        longer: crate::Longer::default(),
                    };
                    best = Some((rank, cut));
                }
            }
        }
    }
    best.map(|(_, cut)| cut)
        .filter(|cut| cut.removed() * 2 >= wanted || cut.removed() >= samples(0.5))
}
