use crate::splice::Edits;
use crate::{SessionTrack, SesxError, child, named, number};
use editor_core::{Clip, ClipKind, Edge, Edit, Fades, Piece, TrackCuts, arrange};
use roxmltree::{Document, Node};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

/// The shapes Audition itself most often gives the two sides of a crossfade.
const FADE_OUT_SHAPE: i64 = 19;
const FADE_IN_SHAPE: i64 = 18;

/// Audition's "no crossfade on this side".
const NO_LINK: i64 = -1;

/// What a clip becomes: its pieces, and the id each one gets.
type Placed = Vec<(i64, Piece)>;

pub(crate) fn cut(
    doc: &Document,
    tracks: &[SessionTrack],
    edit: &Edit,
    edits: &mut Edits,
) -> Result<(), SesxError> {
    let session = child(doc.root_element(), "session")?;
    if edit.is_empty() && !softened(session, tracks)? {
        return Ok(());
    }
    refuse_track_automation(session)?;

    let mut placed: HashMap<(i64, i64), Placed> = HashMap::new();
    for (node, track) in named(session, "audioTrack").zip(tracks) {
        cut_track(doc, node, track, &edit.on(&track.name), edits, &mut placed)?;
    }
    for item in named(session, "clipGroups").flat_map(|g| named(g, "item")) {
        let key = (number(item, "trackID")?, number(item, "clipID")?);
        if let Some(pieces) = placed.get(&key) {
            // A new piece that is not added to the group would be left behind by it.
            copies(doc, item, pieces.len(), edits, |i, copy| {
                copy.set(item, "clipID", pieces[i].0)
            })?;
        }
    }
    let cuts = edit.time();
    let duration = number(session, "duration")? - cuts.removed();
    // Softening can move the last edge out past the end.
    let ends = tracks.iter().flat_map(|t| &t.clips);
    let ends = ends.filter(|c| c.clip.kind == ClipKind::Speech);
    let last = ends.map(|c| cuts.map(c.clip.at.end)).max().unwrap_or(0);
    edits.set(session, "duration", duration.max(last))
}

/// Whether any clip is no longer where the session has it.
fn softened(session: Node, tracks: &[SessionTrack]) -> Result<bool, SesxError> {
    for (node, track) in named(session, "audioTrack").zip(tracks) {
        for clip in named(node, "audioClip") {
            let id = number(clip, "id")?;
            if let Some(known) = track.clips.iter().find(|c| c.id == id)
                && moved(clip, &known.clip)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn moved(node: Node, clip: &Clip) -> Result<bool, SesxError> {
    let was = (number(node, "startPoint")?, number(node, "endPoint")?);
    Ok(was != (clip.at.start, clip.at.end))
}

/// Clip automation counts from the start of the clip's file, so it moves with the clip. How
/// automation on a track counts time is not known.
fn refuse_track_automation(session: Node) -> Result<(), SesxError> {
    for kind in ["audioTrack", "busTrack", "masterTrack"] {
        for track in named(session, kind) {
            let on_track = named(track, "parameterKeyframe")
                .any(|k| !k.ancestors().any(|a| a.tag_name().name() == "audioClip"));
            if on_track {
                let name = named(track, "name").next().and_then(|n| n.text());
                return Err(SesxError::Unsupported {
                    track: name.unwrap_or(kind).to_owned(),
                    what: "automation on the track itself",
                });
            }
        }
    }
    Ok(())
}

fn cut_track(
    doc: &Document,
    node: Node,
    track: &SessionTrack,
    cuts: &TrackCuts,
    edits: &mut Edits,
    placed: &mut HashMap<(i64, i64), Placed>,
) -> Result<(), SesxError> {
    let clips: Vec<_> = track.clips.iter().map(|c| c.clip).collect();
    let pieces = arrange(&clips, cuts);

    // The first piece keeps the clip's id, so whatever points at the clip still finds it.
    let mut next_id = track.clips.iter().map(|c| c.id).max().unwrap_or(0) + 1;
    let mut by_clip: HashMap<i64, Placed> = track.clips.iter().map(|c| (c.id, vec![])).collect();
    for piece in &pieces {
        let id = track.clips[piece.clip].id;
        let own = by_clip.entry(id).or_default();
        let piece_id = if own.is_empty() {
            id
        } else {
            next_id += 1;
            next_id - 1
        };
        own.push((piece_id, *piece));
    }
    let all: Placed = track
        .clips
        .iter()
        .flat_map(|c| by_clip[&c.id].iter().copied())
        .collect();

    let nodes: Vec<Node> = named(node, "audioClip").collect();
    let layers = layers(&nodes, &by_clip, &all)?;
    for clip in &nodes {
        let id = number(*clip, "id")?;
        let own = &by_clip[&id];
        let known = track.clips.iter().find(|c| c.id == id);
        let moved = known.map_or(Ok(false), |c| moved(*clip, &c.clip))?;
        copies(doc, *clip, own.len(), edits, |i, copy| {
            let (id, piece) = own[i];
            let length = piece.at.len();
            copy.set(*clip, "id", id)?;
            copy.set(*clip, "startPoint", piece.at.start)?;
            copy.set(*clip, "endPoint", piece.at.end)?;
            let whole = &clips[piece.clip];
            if moved || length != whole.at.len() {
                copy.set(*clip, "sourceInPoint", piece.source_start)?;
                copy.set(*clip, "sourceOutPoint", piece.source_start + length)?;
            }
            if let Some(layers) = &layers {
                copy.set(*clip, "zOrder", layers[&id])?;
            }

            let head = number(*clip, "crossFadeHeadClipID")?;
            let tail = number(*clip, "crossFadeTailClipID")?;
            let head = match piece.start {
                Edge::Join { .. } => partner(&all, |(_, other)| meets(other, &piece)),
                Edge::Original => by_clip
                    .get(&head)
                    .and_then(|p| {
                        p.iter()
                            .find(|(_, other)| still_meets(&clips, other, &piece))
                    })
                    .map(|(id, _)| *id),
            };
            let tail = match piece.end {
                Edge::Join { .. } => partner(&all, |(_, other)| meets(&piece, other)),
                Edge::Original => by_clip
                    .get(&tail)
                    .and_then(|p| {
                        p.iter()
                            .find(|(_, other)| still_meets(&clips, &piece, other))
                    })
                    .map(|(id, _)| *id),
            };
            copy.set(*clip, "crossFadeHeadClipID", head.unwrap_or(NO_LINK))?;
            copy.set(*clip, "crossFadeTailClipID", tail.unwrap_or(NO_LINK))?;

            let Fades {
                fade_in: head,
                fade_out: tail,
            } = piece.fades;
            if let Edge::Join { .. } = piece.start {
                set_fade(copy, child(*clip, "fadeIn")?, 0, head, FADE_IN_SHAPE)?;
            } else if moved || head != whole.fades.fade_in {
                // Longer or shorter than it was, in the shape it had.
                let fade_in = child(*clip, "fadeIn")?;
                copy.set(fade_in, "startPoint", 0)?;
                copy.set(fade_in, "endPoint", head)?;
            }
            let fade_out = child(*clip, "fadeOut")?;
            if let Edge::Join { .. } = piece.end {
                set_fade(copy, fade_out, length - tail, length, FADE_OUT_SHAPE)?;
            } else if moved || (length, tail) != (whole.at.len(), whole.fades.fade_out) {
                // Still the clip's own fade, but measured from this piece's start.
                copy.set(fade_out, "startPoint", length - tail)?;
                copy.set(fade_out, "endPoint", length)?;
            }
            Ok(())
        })?;
    }
    for (id, pieces) in by_clip {
        placed.insert((track.id, id), pieces);
    }
    Ok(())
}

fn set_fade(
    edits: &mut Edits,
    fade: Node,
    start: i64,
    end: i64,
    shape: i64,
) -> Result<(), SesxError> {
    edits.set(fade, "startPoint", start)?;
    edits.set(fade, "endPoint", end)?;
    edits.set(fade, "shape", shape)?;
    edits.set(fade, "type", "log")
}

/// Whether two pieces are the two sides of the same join.
fn meets(before: &Piece, after: &Piece) -> bool {
    match (before.end, after.start) {
        (Edge::Join { fade: out }, Edge::Join { fade: into }) => {
            // They cross over for as long as the shorter fade (T9). A cut with no fade is a hard join,
            // which Audition does not link.
            let shared = out.min(into);
            shared > 0 && before.at.end - shared == after.at.start
        }
        _ => false,
    }
}

/// Whether two pieces that faded into each other still do so in these pieces of them. Music that
/// moves may come to cover more of the music before it than the two fade over.
fn still_meets(clips: &[Clip], before: &Piece, after: &Piece) -> bool {
    let was = clips[before.clip].at.end - clips[after.clip].at.start;
    let overlap = before.at.end - after.at.start;
    (before.end, after.start) == (Edge::Original, Edge::Original)
        && (was.min(1)..=was.max(0)).contains(&overlap)
        && before.at.start < after.at.start
}

fn partner(all: &Placed, is_it: impl Fn(&(i64, Piece)) -> bool) -> Option<i64> {
    all.iter().find(|p| is_it(p)).map(|(id, _)| *id)
}

/// New `zOrder` values for a track where a clip was split, keeping the order clips had: in
/// Audition, the later side of a crossfade always sits above the earlier one.
fn layers(
    nodes: &[Node],
    by_clip: &HashMap<i64, Placed>,
    all: &Placed,
) -> Result<Option<HashMap<i64, usize>>, SesxError> {
    if by_clip.values().all(|pieces| pieces.len() <= 1) {
        return Ok(None);
    }
    let mut order = Vec::new();
    for node in nodes {
        let layer = number(*node, "zOrder")?;
        for (id, piece) in &by_clip[&number(*node, "id")?] {
            order.push((layer, piece.at.start, *id));
        }
    }
    order.sort_unstable();
    let mut order: Vec<i64> = order.into_iter().map(|(_, _, id)| id).collect();
    // Where a cut goes through a crossfade, a later piece of the lower clip follows one of the
    // upper clip.
    let mut in_time = all.clone();
    in_time.sort_by_key(|(_, piece)| piece.at.start);
    for (id, piece) in &in_time {
        let place = |id: i64| order.iter().position(|other| *other == id);
        if let Some(next) = partner(all, |(_, other)| meets(piece, other))
            && let (Some(below), Some(above)) = (place(*id), place(next))
            && above < below
        {
            order[above..=below].rotate_left(1);
        }
    }
    Ok(Some(
        order
            .into_iter()
            .enumerate()
            .map(|(layer, id)| (id, layer))
            .collect(),
    ))
}

/// Replaces an element with `count` edited copies of itself, each on a line of its own.
fn copies(
    doc: &Document,
    node: Node,
    count: usize,
    edits: &mut Edits,
    mut edit: impl FnMut(usize, &mut Edits) -> Result<(), SesxError>,
) -> Result<(), SesxError> {
    let text = doc.input_text();
    let line_start = text[..node.range().start].rfind('\n').map_or(0, |i| i + 1);
    let indent = &text[line_start..node.range().start];
    let mut out = String::new();
    for i in 0..count {
        let mut copy = Edits::default();
        edit(i, &mut copy)?;
        if i > 0 {
            out.push('\n');
            out.push_str(indent);
        }
        let copy = copy.apply_within(text, node.range());
        out.push_str(&if i == 0 {
            copy
        } else {
            fresh_ids(node, copy, i)
        });
    }
    edits.replace(node.range(), out);
    Ok(())
}

/// Gives a copied clip component ids of its own. Audition never repeats one in a session.
///
/// Every mention inside the clip changes along with it: ducking settings name an effect by its id.
/// The new id is derived from the old one, so the same cut always gives the same file.
fn fresh_ids(node: Node, mut copy: String, piece: usize) -> String {
    let ids: BTreeSet<&str> = node
        .descendants()
        .filter_map(|n| n.attribute("componentGuid"))
        .collect();
    for old in ids {
        let new = Uuid::new_v5(&Uuid::NAMESPACE_OID, format!("{old}/{piece}").as_bytes());
        copy = copy.replace(old, &new.to_string());
    }
    copy
}
