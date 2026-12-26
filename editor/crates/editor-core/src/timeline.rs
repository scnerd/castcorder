use crate::removal::Step;
use crate::{Cut, CutList, Span, TrackCuts};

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
    /// The clip's own edge, with the fade it had, or what a cut close by leaves of that.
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
    /// The fade at each end, whichever kind of edge that is.
    pub fades: Fades,
}

/// Applies cuts to the clips of one track. The cuts of every track must come from the same
/// [`Edit`](crate::Edit), which is what keeps them lined up (T2). Pieces come back in clip order, then time order.
///
/// A cut may run into a fade that a clip already has (T8). Where that fade joins two clips, it gets
/// shorter, to be over before the cut's own fade begins or to begin once that is over. Any other
/// fade is shortened to fit, or becomes one with the cut's.
pub fn arrange(clips: &[Clip], cuts: &TrackCuts) -> Vec<Piece> {
    let fades: Vec<Crossfade> = cuts
        .steps
        .iter()
        .map(|step| Crossfade::fit(*step, clips))
        .collect();
    let mut pieces = Vec::new();
    for (index, clip) in clips.iter().enumerate() {
        match clip.kind {
            ClipKind::Music => pieces.push(whole(index, clip, &cuts.time)),
            ClipKind::Speech => slice(index, clips, &fades, &mut pieces),
        }
    }
    pieces
}

/// The part of a cut's fade in which this track has something on both sides.
///
/// A clip may end, or the next one start, partway through the fade. Fading over the whole length
/// would then stop one side short at full level, so the track gets a shorter fade instead.
#[derive(Clone, Copy)]
struct Crossfade {
    cut: Cut,
    /// How much earlier everything after it comes: nothing after a stretch that falls silent.
    removed: i64,
    /// Counted from the start of the cut's fade.
    from: i64,
    to: i64,
    /// Whether two clips really meet here, rather than one meeting silence.
    met: bool,
}

impl Crossfade {
    fn fit(step: Step, clips: &[Clip]) -> Self {
        let (cut, removed) = (step.cut, step.removed());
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
                    removed,
                    from,
                    to,
                    met: true,
                };
            }
        }
        Self {
            cut,
            removed,
            from: 0,
            to: cut.fade,
            met: false,
        }
    }

    /// Whether a clip that leaves goes on through the fade, so that this is where it ends.
    fn takes_out(&self, clip: &Clip) -> bool {
        let latest = self.cut.outgoing().start + self.to;
        clip.at.end > latest || (self.met && clip.at.end == latest)
    }

    /// Whether a clip that arrives was on before the fade, so that this is where it starts.
    fn brings_in(&self, clip: &Clip) -> bool {
        let earliest = self.cut.incoming().start + self.from;
        clip.at.start < earliest || (self.met && clip.at.start == earliest)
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
        fades: clip.fades,
    }
}

fn slice(index: usize, clips: &[Clip], fades: &[Crossfade], pieces: &mut Vec<Piece>) {
    let clip = &clips[index];
    let mut before: Option<Crossfade> = None;
    let mut removed = 0;
    for after in fades.iter().copied().map(Some).chain([None]) {
        // What is left between two cuts, with this track's share of their fades.
        let (mut start, mut start_edge) = (clip.at.start, Edge::Original);
        if let Some(fade) = before {
            let over = fade.cut.incoming().start + fade.to;
            if clip.at.start < over && takes_over(clips, clip, fade) {
                start = over;
            } else if fade.brings_in(clip) {
                start = fade.cut.incoming().start + fade.from;
                start_edge = Edge::Join {
                    fade: fade.to - fade.from + fade.cut.longer.into,
                };
            }
        }
        let (mut end, mut end_edge) = (clip.at.end, Edge::Original);
        if let Some(fade) = after {
            let begins = fade.cut.outgoing().start + fade.from;
            if clip.at.end > begins && gives_way(clips, clip, fade) {
                end = begins;
            } else if fade.takes_out(clip) {
                end = fade.cut.outgoing().start + fade.to;
                end_edge = Edge::Join {
                    fade: fade.to - fade.from + fade.cut.longer.out,
                };
            }
        }
        let plays = before.is_none_or(|f| clip.at.end > f.cut.incoming().end)
            && after.is_none_or(|f| clip.at.start <= f.cut.outgoing().start);
        if plays && start < end {
            let met = |fade: Option<Crossfade>| fade.is_some_and(|f| f.met);
            pieces.push(Piece {
                clip: index,
                at: Span::new(start - removed, end - removed),
                source_start: clip.source_start + (start - clip.at.start),
                start: start_edge,
                end: end_edge,
                fades: fit_fades(
                    clip,
                    Span::new(start, end),
                    (
                        start_edge,
                        met(before),
                        before.map_or(0, |f| f.cut.longer.into),
                    ),
                    (end_edge, met(after), after.map_or(0, |f| f.cut.longer.out)),
                ),
            });
        }
        if let Some(fade) = after {
            removed += fade.removed;
        }
        before = after;
    }
}

/// Whether a clip is still fading into the next one as that one fades out for a cut.
fn gives_way(clips: &[Clip], clip: &Clip, fade: Crossfade) -> bool {
    let next = |c: &&Clip| c.kind == ClipKind::Speech && follows(c, clip);
    (clips.iter().filter(next)).any(|c| leaves(c, fade.cut) && fade.takes_out(c))
}

/// Whether a clip follows one that fades in after a cut, and then still fades into it.
fn takes_over(clips: &[Clip], clip: &Clip, fade: Crossfade) -> bool {
    let last = |c: &&Clip| c.kind == ClipKind::Speech && follows(clip, c);
    (clips.iter().filter(last)).any(|c| arrives(c, fade.cut) && fade.brings_in(c))
}

/// Whether a clip crossfades with an earlier one: both have a fade where they overlap.
fn follows(clip: &Clip, earlier: &Clip) -> bool {
    earlier.at.start < clip.at.start
        && earlier.at.end < clip.at.end
        && earlier.at.overlaps(clip.at)
        && earlier.fades.fade_out > 0
        && clip.fades.fade_in > 0
}

/// The fades of what is left of a clip: `at` is in the uncut recording, and with each edge comes
/// whether two clips meet in its cut, and how much of the fade is outside of that.
fn fit_fades(clip: &Clip, at: Span, start: (Edge, bool, i64), end: (Edge, bool, i64)) -> Fades {
    let own_in = (clip.at.start + clip.fades.fade_in - at.start).max(0);
    let own_out = (at.end - (clip.at.end - clip.fades.fade_out)).max(0);
    // The two sides of a join fade together. One that meets silence can take longer.
    let fade = |(edge, met, longer): (Edge, bool, i64), own: i64| match edge {
        Edge::Original => (0, own),
        Edge::Join { fade } if met => (fade - longer, fade),
        Edge::Join { fade } => (fade - longer, fade.max(own)),
    };
    let (least_in, mut fade_in) = fade(start, own_in);
    let (least_out, mut fade_out) = fade(end, own_out);
    if (at, start.0, end.0) != (clip.at, Edge::Original, Edge::Original) {
        let over = |a: i64, b: i64| (a + b - at.len()).max(0);
        fade_in -= over(fade_in, fade_out).min(fade_in - least_in);
        fade_out -= over(fade_in, fade_out).min(fade_out - least_out);
    }
    Fades { fade_in, fade_out }
}
