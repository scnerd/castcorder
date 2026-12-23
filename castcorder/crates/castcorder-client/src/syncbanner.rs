//! The call view's banner while recordings are not yet with the host
//! (David, 2026-12-16): in the main call view, not in a side panel, so
//! nobody closes the app thinking their files are safe. Pure, so native
//! tests cover it.
//!
//! Everyone sees their own files ([`mine`], from this device's outbox). A
//! producer also sees everyone else's, as the host reports them
//! ([`others`]).

use std::collections::BTreeSet;

use castcorder_protocol::{TrackState, TracksState};

use crate::delivery::{Delivery, take_of};
use crate::takes::{Saved, state_of};

/// This device's files not yet with the host: how many, and how far the
/// ones on their way have got together (0 to 99), or none when nothing is
/// owed. Tracks still recording are not owed yet, nor is any other track of
/// the take recording now (`take`): changing the microphone mid-take
/// finishes a track, and that is nothing to act on until the take stops.
pub fn mine(rows: &[(String, Delivery)], take: Option<u32>) -> Option<(usize, u8)> {
    let mut n = 0usize;
    let mut sum = 0u32;
    for (name, d) in rows {
        if take.is_some() && take_of(name) == take {
            continue;
        }
        match d {
            Delivery::Waiting => n += 1,
            Delivery::Uploading(p) => {
                n += 1;
                sum += u32::from(*p);
            }
            Delivery::Recording | Delivery::Delivered => {}
        }
    }
    (n > 0).then(|| (n, ((sum / n as u32) as u8).min(99)))
}

/// The banner's line for [`mine`].
pub fn mine_text(n: usize, percent: u8) -> String {
    let files = if n == 1 {
        "1 of your recordings is".to_string()
    } else {
        format!("{n} of your recordings are")
    };
    let how = if percent > 0 {
        format!(" ({percent}% sent)")
    } else {
        String::new()
    };
    format!(
        "{files} not with the host yet{how}. Keep Castcorder open until every one says delivered."
    )
}

/// One other person whose files the host still waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owed {
    /// Their display name.
    pub name: String,
    /// How many of their recordings are not on the host yet: a track's
    /// 24-bit copy and its original are one.
    pub recordings: usize,
    /// Where those files stand together.
    pub state: Saved,
}

/// A track's file name without its format.
fn stem(file: &str) -> &str {
    [".wav", ".lossy.flac", ".flac"]
        .iter()
        .find_map(|x| file.strip_suffix(x))
        .unwrap_or(file)
}

/// Everyone but `me` whose finished files the host does not hold yet,
/// across every take of the call, in the host's order. Tracks still
/// recording are left out, with every track of the take recording now
/// (`take`): they are not owed until the take stops.
pub fn others(state: &TracksState, me: &str, take: Option<u32>) -> Vec<Owed> {
    let mut names: Vec<&str> = Vec::new();
    // Each one's recordings (take and file stem) and the states of their files.
    type Files<'a> = (BTreeSet<(u32, &'a str)>, Vec<&'a TrackState>);
    let mut by: Vec<Files> = Vec::new();
    for t in state.takes.iter().filter(|t| Some(t.take.0) != take) {
        for tr in &t.tracks {
            let owed = matches!(
                tr.state,
                TrackState::Pending
                    | TrackState::Receiving { .. }
                    | TrackState::Offline
                    | TrackState::NoRoom
            );
            // Nor an original whose copy is here: the take can be edited.
            if !owed || tr.participant == me || crate::takes::copy_is_here(t, tr) {
                continue;
            }
            match names.iter().position(|n| *n == tr.participant) {
                Some(i) => {
                    by[i].0.insert((t.take.0, stem(&tr.file)));
                    by[i].1.push(&tr.state);
                }
                None => {
                    names.push(&tr.participant);
                    by.push((
                        BTreeSet::from([(t.take.0, stem(&tr.file))]),
                        vec![&tr.state],
                    ));
                }
            }
        }
    }
    names
        .into_iter()
        .zip(by)
        .map(|(name, (files, states))| Owed {
            name: name.to_string(),
            recordings: files.len(),
            state: state_of(states),
        })
        .collect()
}

/// The banner's line for [`others`]: "Still to arrive at the host: Greg, 2
/// recordings, sending 45%; Rachel, 1 recording, waiting to send."
pub fn others_text(owed: &[Owed]) -> String {
    let each: Vec<String> = owed
        .iter()
        .map(|o| {
            format!(
                "{}, {}, {}",
                o.name,
                crate::leftcall::recordings(o.recordings),
                o.state.label()
            )
        })
        .collect();
    format!("Still to arrive at the host: {}.", each.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_protocol::{SourceKind, TakeId, TakeTracks, TrackStatus};

    fn row(n: &str, d: Delivery) -> (String, Delivery) {
        (n.into(), d)
    }

    #[test]
    fn my_files_owed_count_waiting_and_uploading_only() {
        assert_eq!(mine(&[], None), None);
        assert_eq!(
            mine(
                &[row("a", Delivery::Recording), row("b", Delivery::Delivered)],
                None
            ),
            None
        );
        assert_eq!(
            mine(
                &[
                    row("a", Delivery::Waiting),
                    row("b", Delivery::Uploading(60)),
                    row("c", Delivery::Delivered),
                ],
                None
            ),
            Some((2, 30))
        );
        assert_eq!(
            mine_text(1, 0),
            "1 of your recordings is not with the host yet. Keep Castcorder open until every one says delivered."
        );
        assert!(
            mine_text(3, 30)
                .starts_with("3 of your recordings are not with the host yet (30% sent).")
        );
    }

    #[test]
    fn a_track_finished_mid_take_is_not_owed_until_the_take_stops() {
        let rows = [
            row("take0002-1-mic", Delivery::Waiting),
            row("take0002-9-mic", Delivery::Recording),
        ];
        assert_eq!(mine(&rows, Some(2)), None);
        assert_eq!(mine(&rows, None), Some((1, 0)));
        assert_eq!(
            mine(&rows, Some(3)),
            Some((1, 0)),
            "an earlier take is owed"
        );
        let state = TracksState {
            folder: None,
            takes: vec![TakeTracks {
                take: TakeId(2),
                dir: "take02".into(),
                tracks: vec![tr("Greg", TrackState::Pending)],
                length_s: None,
            }],
        };
        assert!(others(&state, "Ann", Some(2)).is_empty());
        assert_eq!(others(&state, "Ann", None).len(), 1);
    }

    fn tr(who: &str, state: TrackState) -> TrackStatus {
        TrackStatus {
            participant: who.into(),
            file: String::new(),
            kind: SourceKind::Audio,
            state,
        }
    }

    #[test]
    fn a_producer_sees_everyone_elses_files_still_owed_across_takes() {
        let take = |n: u32, tracks| TakeTracks {
            take: TakeId(n),
            dir: format!("take{n:02}"),
            tracks,
            length_s: Some(60),
        };
        let s = TracksState {
            folder: None,
            takes: vec![
                take(
                    1,
                    vec![
                        tr("Ann", TrackState::Pending),
                        tr("Greg", TrackState::Receiving { percent: 40 }),
                        tr("Rachel", TrackState::Verified),
                    ],
                ),
                take(
                    2,
                    vec![
                        tr("Greg", TrackState::Receiving { percent: 50 }),
                        tr("Rachel", TrackState::Pending),
                        tr("Bo", TrackState::Recording),
                    ],
                ),
            ],
        };
        let o = others(&s, "Ann", None);
        assert_eq!(
            o,
            vec![
                Owed {
                    name: "Greg".into(),
                    recordings: 2,
                    state: Saved::Sending(45)
                },
                Owed {
                    name: "Rachel".into(),
                    recordings: 1,
                    state: Saved::Waiting
                },
            ]
        );
        assert_eq!(
            others_text(&o),
            "Still to arrive at the host: Greg, 2 recordings, sending 45%; Rachel, 1 recording, waiting to send."
        );
        // A 24-bit copy and its original are one recording.
        let file = |name: &str| TrackStatus {
            file: name.into(),
            ..tr("Greg", TrackState::Pending)
        };
        let pair = TracksState {
            folder: None,
            takes: vec![take(
                1,
                vec![file("take01_Greg_mic.flac"), file("take01_Greg_mic.wav")],
            )],
        };
        assert_eq!(others(&pair, "Ann", None)[0].recordings, 1);
        // Gone, with nothing offered: owed all the same.
        let gone = TracksState {
            folder: None,
            takes: vec![take(1, vec![tr("Greg", TrackState::Offline)])],
        };
        assert_eq!(
            others_text(&others(&gone, "Ann", None)),
            "Still to arrive at the host: Greg, 1 recording, device offline."
        );
        let done = TracksState {
            folder: None,
            takes: vec![take(1, vec![tr("Greg", TrackState::Aligned)])],
        };
        assert!(others(&done, "Ann", None).is_empty());
    }
}
