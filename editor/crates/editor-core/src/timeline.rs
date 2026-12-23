use crate::{Cut, CutList, Span};
use thiserror::Error;

/// Whether cuts may slice a clip (T3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKind {
    /// Sliced by every cut.
    Speech,
    /// Moves, but stays whole.
    Music,
}

/// A stretch of a source file placed on the timeline, with any fades it already has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clip {
    /// Where it sits in the recording.
    pub at: Span,
    /// The sample of the source file it starts from.
    pub source_start: i64,
    /// Whether cuts may slice it.
    pub kind: ClipKind,
    /// Fades it already has.
    pub fades: Fades,
}

/// Fade lengths at a clip's two ends. Zero is a plain edge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fades {
    /// At its start.
    pub fade_in: i64,
    /// At its end.
    pub fade_out: i64,
}

/// Why a piece starts or ends where it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// The clip's own edge. Keep whatever fade it has.
    Original,
    /// A new edge made by a cut, with a crossfade of this many samples.
    Join {
        /// Crossfade length.
        fade: i64,
    },
}

/// What is left of a clip: `at` is in the edited episode, `source_start` in the source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// Index of the clip it came from.
    pub clip: usize,
    /// Where it lands in the edited episode.
    pub at: Span,
    /// The sample of the source file it starts from.
    pub source_start: i64,
    /// What its start is.
    pub start: Edge,
    /// What its end is.
    pub end: Edge,
}

/// Why cuts cannot be applied to these clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TimelineError {
    /// A fade cannot be split in two.
    #[error("the cut at sample {cut_out} runs into a fade that clip {clip} already has")]
    InsideFade {
        /// Index of the clip.
        clip: usize,
        /// Which cut.
        cut_out: i64,
    },
}

/// Applies cuts to the clips of one track. Every track must go through the same [`CutList`], which
/// is what keeps them lined up (T2). Pieces come back in clip order, then time order.
pub fn arrange(clips: &[Clip], cuts: &CutList) -> Result<Vec<Piece>, TimelineError> {
    let fades: Vec<Crossfade> = cuts
        .as_slice()
        .iter()
        .map(|cut| Crossfade::fit(*cut, clips))
        .collect();
    let mut pieces = Vec::new();
    for (index, clip) in clips.iter().enumerate() {
        match clip.kind {
            ClipKind::Music => pieces.push(whole(index, clip, cuts)),
            ClipKind::Speech => slice(index, clip, &fades, &mut pieces)?,
        }
    }
    Ok(pieces)
}

/// The part of a cut's fade in which this track has something on both sides.
///
/// A clip may end, or the next one start, partway through the fade. Fading over the whole length
/// would then stop one side short at full level, so the track gets a shorter fade instead.
#[derive(Clone, Copy)]
struct Crossfade {
    cut: Cut,
    /// Counted from the start of the cut's fade.
    from: i64,
    to: i64,
    /// Whether two clips really meet here, rather than one meeting silence.
    met: bool,
}

impl Crossfade {
    fn fit(cut: Cut, clips: &[Clip]) -> Self {
        let speech = || clips.iter().filter(|c| c.kind == ClipKind::Speech);
        let leaving = speech()
            .filter(|c| leaves(c, cut))
            .map(|c| c.at.end - cut.outgoing().start)
            .max();
        let arriving = speech()
            .filter(|c| arrives(c, cut))
            .map(|c| c.at.start - cut.incoming().start)
            .min();
        if let (Some(leaving), Some(arriving)) = (leaving, arriving) {
            let (from, to) = (arriving.max(0), leaving.min(cut.fade));
            if from < to {
                return Self {
                    cut,
                    from,
                    to,
                    met: true,
                };
            }
        }
        Self {
            cut,
            from: 0,
            to: cut.fade,
            met: false,
        }
    }
}

/// Whether a clip is playing as the cut's fade begins. One that only starts during the fade would
/// be a sliver on its way out, and is left out.
fn leaves(clip: &Clip, cut: Cut) -> bool {
    let start = cut.outgoing().start;
    clip.at.start <= start && clip.at.end > start
}

/// Whether a clip is still playing once the cut's fade is over.
fn arrives(clip: &Clip, cut: Cut) -> bool {
    let end = cut.incoming().end;
    clip.at.end > end && clip.at.start < end
}

fn whole(index: usize, clip: &Clip, cuts: &CutList) -> Piece {
    let start = cuts.map(clip.at.start);
    Piece {
        clip: index,
        at: Span::new(start, start + clip.at.len()),
        source_start: clip.source_start,
        start: Edge::Original,
        end: Edge::Original,
    }
}

fn slice(
    index: usize,
    clip: &Clip,
    fades: &[Crossfade],
    pieces: &mut Vec<Piece>,
) -> Result<(), TimelineError> {
    let mut before: Option<Crossfade> = None;
    let mut removed = 0;
    for after in fades.iter().copied().map(Some).chain([None]) {
        // What is left between two cuts, with this track's share of their fades.
        let (mut start, mut start_edge) = (clip.at.start, Edge::Original);
        if let Some(fade) = before {
            let earliest = fade.cut.incoming().start + fade.from;
            if clip.at.start < earliest || (fade.met && clip.at.start == earliest) {
                start = earliest;
                start_edge = Edge::Join {
                    fade: fade.to - fade.from,
                };
            }
        }
        let (mut end, mut end_edge) = (clip.at.end, Edge::Original);
        if let Some(fade) = after {
            let latest = fade.cut.outgoing().start + fade.to;
            if clip.at.end > latest || (fade.met && clip.at.end == latest) {
                end = latest;
                end_edge = Edge::Join {
                    fade: fade.to - fade.from,
                };
            }
        }
        let plays = before.is_none_or(|f| clip.at.end > f.cut.incoming().end)
            && after.is_none_or(|f| clip.at.start <= f.cut.outgoing().start);
        if plays && start < end {
            for (edge, fade) in [(start_edge, before), (end_edge, after)] {
                if let (Edge::Join { .. }, Some(Crossfade { cut, .. })) = (edge, fade)
                    && hits_own_fade(clip, cut)
                {
                    return Err(TimelineError::InsideFade {
                        clip: index,
                        cut_out: cut.cut_out,
                    });
                }
            }
            pieces.push(Piece {
                clip: index,
                at: Span::new(start - removed, end - removed),
                source_start: clip.source_start + (start - clip.at.start),
                start: start_edge,
                end: end_edge,
            });
        }
        if let Some(fade) = after {
            removed += fade.cut.removed();
        }
        before = after;
    }
    Ok(())
}

/// A clip's own fade would have to be split in two to survive a cut through it.
fn hits_own_fade(clip: &Clip, cut: Cut) -> bool {
    let fade_in = Span::new(clip.at.start, clip.at.start + clip.fades.fade_in);
    let fade_out = Span::new(clip.at.end - clip.fades.fade_out, clip.at.end);
    [fade_in, fade_out]
        .into_iter()
        .any(|f| !f.is_empty() && f.overlaps(cut.reach()))
}
