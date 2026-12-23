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

/// What is known of the file a clip plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    /// Its length.
    pub length: i64,
    /// Everything in it louder than the background, in time order: speech, breaths and bumps.
    pub sounds: Vec<Span>,
}

/// Lets each speech clip of one track start a little earlier and end a little later, faded, so
/// that no edge is abrupt (J4). What a clip already played stays at the level it had.
///
/// An end gets less, or nothing, where the recording runs out, where another clip is near (the
/// two share the room between them), and where a cut is near, because what was cut must not come
/// back. It also moves, by no more than `extend` either way, so that the fade falls in silence and
/// not in a breath or a bump. `recordings` has the recording of each clip.
pub fn soften(
    clips: &[Clip],
    recordings: &[&Recording],
    cuts: &CutList,
    style: &EdgeStyle,
    rate: u32,
) -> Vec<Clip> {
    let samples = |seconds: f64| ((seconds * f64::from(rate)).round() as i64).max(0);
    let (extend, fade) = (samples(style.extend), samples(style.fade));
    let reaches: Vec<Span> = cuts.as_slice().iter().map(|cut| cut.reach()).collect();
    let soft = |(index, (clip, recording)): (usize, (&Clip, &&Recording))| {
        let mut soft = *clip;
        if clip.kind == ClipKind::Music {
            return soft;
        }
        let others = || {
            let others = clips.iter().enumerate();
            others.filter(move |(i, _)| *i != index).map(|(_, c)| c.at)
        };
        let Span { start, end } = clip.at;
        let source = Span::new(clip.source_start, clip.source_start + clip.at.len());

        let to_clip = others()
            .filter(|o| o.start < start)
            .map(|o| (start - o.end) / 2);
        let to_cut = reaches
            .iter()
            .filter(|r| r.start < start)
            .map(|r| start - r.end);
        let room = to_clip.chain(to_cut).min().unwrap_or(i64::MAX);
        let room = room.min(start).min(source.start).max(0);
        let before = |s: &Span| Span::new(source.start - s.end, source.start - s.start);
        let sounds: Vec<Span> = recording.sounds.iter().map(before).collect();
        let (head, fade_in) = reach(&sounds, room, extend, fade);

        let to_clip = others()
            .filter(|o| o.end > end)
            .map(|o| (o.start - end) / 2);
        let to_cut = reaches
            .iter()
            .filter(|r| r.end > end)
            .map(|r| r.start - end);
        let room = to_clip.chain(to_cut).min().unwrap_or(i64::MAX);
        let room = room.min(recording.length - source.end).max(0);
        let after = |s: &Span| Span::new(s.start - source.end, s.end - source.end);
        let sounds: Vec<Span> = recording.sounds.iter().map(after).collect();
        let (tail, fade_out) = reach(&sounds, room, extend, fade);

        soft.at = Span::new(start - head, end + tail);
        soft.source_start -= head;
        soft.fades.fade_in += fade_in;
        soft.fades.fade_out += fade_out;
        soft
    };
    clips.iter().zip(recordings).enumerate().map(soft).collect()
}

/// How far out to move an edge, counting outwards from it, and how much of that to fade: as near to
/// `extend` as the fade can lie in silence. Where no silence within twice `extend` is long enough,
/// the longest one gets a shorter fade. If that would be less than a quarter of `fade`, the edge
/// moves by `extend` as if there were no sounds.
fn reach(sounds: &[Span], room: i64, extend: i64, fade: i64) -> (i64, i64) {
    let furthest = Span::new(0, room.min(extend * 2));
    let nearest = |silence: &Span| {
        let fade = fade.min(silence.len());
        (extend.clamp(silence.start + fade, silence.end), fade)
    };
    let plain = extend.min(room);
    let silences = furthest.without(sounds);
    let best =
        (silences.iter().map(nearest)).min_by_key(|(out, fade)| (-fade, (out - extend).abs()));
    best.filter(|(_, faded)| faded * 4 >= fade.min(plain))
        .unwrap_or((plain, fade.min(plain)))
}
