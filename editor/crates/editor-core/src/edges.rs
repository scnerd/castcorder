use crate::{Clip, ClipKind, CutList, Span};
use serde::{Deserialize, Serialize};

/// How a show likes the ends of clips that meet silence (J4). In seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeStyle {
    /// How much more of the recording to let in at each end.
    pub extend: f64,
    /// How much of that is faded, at the outside.
    pub fade: f64,
}

/// Lets each speech clip of one track start a little earlier and end a little later, faded, so
/// that no edge is abrupt (J4). What a clip already played stays at the level it had.
///
/// An end gets less, or nothing, where the recording runs out, where another clip is near (the
/// two share the room between them), and where a cut is near, because what was cut must not come
/// back. `lengths` has the length of each clip's source file.
pub fn soften(
    clips: &[Clip],
    lengths: &[i64],
    cuts: &CutList,
    style: &EdgeStyle,
    rate: u32,
) -> Vec<Clip> {
    let samples = |seconds: f64| ((seconds * f64::from(rate)).round() as i64).max(0);
    let (extend, fade) = (samples(style.extend), samples(style.fade));
    let reaches: Vec<Span> = cuts.as_slice().iter().map(|cut| cut.reach()).collect();
    let soft = |(index, (clip, length)): (usize, (&Clip, &i64))| {
        let mut soft = *clip;
        if clip.kind == ClipKind::Music {
            return soft;
        }
        let others = || {
            let others = clips.iter().enumerate();
            others.filter(move |(i, _)| *i != index).map(|(_, c)| c.at)
        };
        let Span { start, end } = clip.at;
        let source_end = clip.source_start + clip.at.len();

        let to_clip = others()
            .filter(|o| o.start < start)
            .map(|o| (start - o.end) / 2);
        let to_cut = reaches
            .iter()
            .filter(|r| r.start < start)
            .map(|r| start - r.end);
        let room = to_clip.chain(to_cut).min().unwrap_or(extend);
        let head = room.min(extend).min(start).min(clip.source_start).max(0);

        let to_clip = others()
            .filter(|o| o.end > end)
            .map(|o| (o.start - end) / 2);
        let to_cut = reaches
            .iter()
            .filter(|r| r.end > end)
            .map(|r| r.start - end);
        let room = to_clip.chain(to_cut).min().unwrap_or(extend);
        let tail = room.min(extend).min(length - source_end).max(0);

        soft.at = Span::new(start - head, end + tail);
        soft.source_start -= head;
        soft.fades.fade_in += fade.min(head);
        soft.fades.fade_out += fade.min(tail);
        soft
    };
    clips.iter().zip(lengths).enumerate().map(soft).collect()
}
