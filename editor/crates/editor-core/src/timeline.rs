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

/// Applies cuts to clips. Every clip on every track must go through the same [`CutList`], which is
/// what keeps tracks lined up (T2). Pieces come back in clip order, then time order.
pub fn arrange(clips: &[Clip], cuts: &CutList) -> Result<Vec<Piece>, TimelineError> {
    let mut pieces = Vec::new();
    for (index, clip) in clips.iter().enumerate() {
        match clip.kind {
            ClipKind::Music => pieces.push(whole(index, clip, cuts)),
            ClipKind::Speech => slice(index, clip, cuts, &mut pieces)?,
        }
    }
    Ok(pieces)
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
    cuts: &CutList,
    pieces: &mut Vec<Piece>,
) -> Result<(), TimelineError> {
    let mut before: Option<Cut> = None;
    let mut removed = 0;
    let ends = cuts.as_slice().iter().copied().map(Some).chain([None]);
    for after in ends {
        // The stretch between two cuts, widened to include its share of both fades.
        let keep_start = before.map_or(i64::MIN, |c| c.incoming().start);
        let keep_end = after.map_or(i64::MAX, |c| c.outgoing().end);
        let start = keep_start.max(clip.at.start);
        let end = keep_end.min(clip.at.end);
        if start < end {
            let start_edge = match before {
                Some(cut) if start > clip.at.start => Edge::Join {
                    fade: cut.fade.min(end - start),
                },
                _ => Edge::Original,
            };
            let end_edge = match after {
                Some(cut) if end < clip.at.end => Edge::Join {
                    fade: cut.fade.min(end - start),
                },
                _ => Edge::Original,
            };
            for (edge, cut) in [(start_edge, before), (end_edge, after)] {
                if let (Edge::Join { .. }, Some(cut)) = (edge, cut)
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
        if let Some(cut) = after {
            removed += cut.removed();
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
