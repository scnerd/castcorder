//! The Recordings panel's words (cast-n56.8; pure, so native tests cover
//! it): each take as "Take 1 - 12:34 - saved" and each person's delivery,
//! from the takes and tracks the host reports.

use castcorder_protocol::{TakeTracks, TrackState, TrackStatus};

/// Where a take, or one person's part of it, stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// Still being recorded.
    Recording,
    /// Finished; nothing of it is on the host yet.
    Waiting,
    /// On its way to the host: how much is there, 0 to 99.
    Sending(u8),
    /// Finished and not all on the host, and the device is not connected: it
    /// goes on once they are back.
    Offline,
    /// Finished and not all on the host, whose disk has no room for it.
    NoRoom,
    /// Nothing was recorded, and nothing will come.
    NotRecorded,
    /// Every track is on the host, verified.
    Saved,
}

impl Saved {
    /// A machine-readable name (`data-state`).
    pub fn key(self) -> &'static str {
        match self {
            Saved::Recording => "recording",
            Saved::Waiting => "waiting",
            Saved::Sending(_) => "sending",
            Saved::Offline => "offline",
            Saved::NoRoom => "no-room",
            Saved::NotRecorded => "not-recorded",
            Saved::Saved => "saved",
        }
    }

    /// The text the panel shows.
    pub fn label(self) -> String {
        match self {
            Saved::Recording => "recording".into(),
            Saved::Waiting => "waiting to send".into(),
            Saved::Sending(p) => format!("sending {p}%"),
            Saved::Offline => "device offline".into(),
            Saved::NoRoom => "no room on the host's disk".into(),
            Saved::NotRecorded => "not recorded".into(),
            Saved::Saved => "saved".into(),
        }
    }

    /// How far along, 0 to 100 (for a bar).
    pub fn percent(self) -> u8 {
        match self {
            Saved::Recording
            | Saved::Waiting
            | Saved::Offline
            | Saved::NoRoom
            | Saved::NotRecorded => 0,
            Saved::Sending(p) => p,
            Saved::Saved => 100,
        }
    }
}

fn track_percent(s: TrackState) -> Option<u8> {
    match s {
        TrackState::Recording => None,
        TrackState::Pending
        | TrackState::Offline
        | TrackState::NoRoom
        | TrackState::NotRecorded => Some(0),
        TrackState::Receiving { percent } => Some(percent.min(99)),
        TrackState::Verified | TrackState::Aligned => Some(100),
    }
}

/// Where a set of tracks stands together: recording while any records, without
/// room while the host's disk has none for one of them,
/// offline while any waits for a device that is not connected, saved once
/// every one is here, otherwise sending (the mean of how far each is)
/// or waiting while none has started. No tracks yet counts as waiting. Who was
/// not recorded holds nothing up, and is all there is to say with nobody else.
pub fn state_of<'a>(states: impl IntoIterator<Item = &'a TrackState>) -> Saved {
    let mut n = 0u32;
    let mut sum = 0u32;
    let mut done = true;
    let mut started = false;
    let mut offline = false;
    let mut no_room = false;
    let mut not_recorded = false;
    for s in states {
        if *s == TrackState::NotRecorded {
            not_recorded = true;
            continue;
        }
        let Some(p) = track_percent(*s) else {
            return Saved::Recording;
        };
        offline |= *s == TrackState::Offline;
        no_room |= *s == TrackState::NoRoom;
        n += 1;
        sum += u32::from(p);
        done &= p == 100;
        // Its first piece may take a while on a slow link: it is on its way.
        started |= p > 0 || matches!(s, TrackState::Receiving { .. });
    }
    if n == 0 && not_recorded {
        Saved::NotRecorded
    } else if n == 0 {
        Saved::Waiting
    } else if no_room {
        Saved::NoRoom
    } else if offline {
        Saved::Offline
    } else if done {
        Saved::Saved
    } else if started {
        Saved::Sending(((sum / n) as u8).min(99))
    } else {
        Saved::Waiting
    }
}

/// One person's part of a take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    /// Their display name.
    pub name: String,
    /// How many tracks of theirs the take has.
    pub tracks: usize,
    /// Where they stand together.
    pub state: Saved,
}

/// Whether `tr` is a WAV on its way whose 24-bit FLAC copy the host holds
/// already (a guest sends the copy first): nobody needs to wait for it to edit
/// the take.
pub fn copy_is_here(t: &TakeTracks, tr: &TrackStatus) -> bool {
    let Some(stem) = tr.file.strip_suffix(".wav") else {
        return false;
    };
    let here = |s: &TrackState| matches!(s, TrackState::Verified | TrackState::Aligned);
    !here(&tr.state)
        && t.tracks.iter().any(|o| {
            o.participant == tr.participant
                && here(&o.state)
                && o.file.strip_suffix(".flac") == Some(stem)
        })
}

/// The tracks a take waits for or has: all but originals whose copy is here.
fn needed(t: &TakeTracks) -> impl Iterator<Item = &TrackStatus> {
    t.tracks.iter().filter(|tr| !copy_is_here(t, tr))
}

/// Where a take stands: [`state_of`] what an editor needs of it.
pub fn state(t: &TakeTracks) -> Saved {
    state_of(needed(t).map(|tr| &tr.state))
}

/// Each person's part of a take, in the host's order (by name).
pub fn people(t: &TakeTracks) -> Vec<Person> {
    let mut names: Vec<&str> = Vec::new();
    for tr in &t.tracks {
        if !names.contains(&tr.participant.as_str()) {
            names.push(&tr.participant);
        }
    }
    names
        .into_iter()
        .map(|name| {
            let mine: Vec<&TrackState> = needed(t)
                .filter(|tr| tr.participant == name)
                .map(|tr| &tr.state)
                .collect();
            Person {
                name: name.to_string(),
                tracks: mine.len(),
                state: state_of(mine),
            }
        })
        .collect()
}

/// A length as "12:34", or "1:02:03" from an hour.
pub fn clock(secs: u32) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "Take 1 \u{b7} 12:34 \u{b7} saved" (the length left out while unknown).
pub fn line(t: &TakeTracks) -> String {
    let state = state(t);
    let words = match state {
        Saved::Saved if t.tracks.iter().any(|tr| tr.state == TrackState::NoRoom) => {
            "ready to edit, no room on the host's disk for the originals".into()
        }
        Saved::Saved if t.tracks.iter().any(|tr| copy_is_here(t, tr)) => {
            "ready to edit, originals still arriving".into()
        }
        Saved::Offline => {
            let mut who: Vec<&str> = needed(t)
                .filter(|tr| tr.state == TrackState::Offline)
                .map(|tr| tr.participant.as_str())
                .collect();
            who.dedup();
            format!("waiting for {}", crate::dropouts::list(&who))
        }
        s => s.label(),
    };
    let mut without: Vec<&str> = t
        .tracks
        .iter()
        .filter(|tr| tr.state == TrackState::NotRecorded)
        .map(|tr| tr.participant.as_str())
        .collect();
    without.dedup();
    let words = match state {
        Saved::Recording | Saved::NotRecorded => words,
        _ if without.is_empty() => words,
        _ => format!("{words}, {} not recorded", crate::dropouts::list(&without)),
    };
    match t.length_s {
        Some(s) if state != Saved::Recording => {
            format!("Take {} \u{b7} {} \u{b7} {}", t.take.0, clock(s), words)
        }
        _ => format!("Take {} \u{b7} {}", t.take.0, words),
    }
}

/// Where this device's own part of a take that stopped stands: `left` if any
/// of its tracks is still here, `there` if any reached the host. Neither for
/// a moment as the take stops, before its tracks are listed as finished:
/// "saved" then would send people away with nothing delivered.
pub fn own(left: bool, there: bool) -> Option<Saved> {
    match (left, there) {
        (true, _) => Some(Saved::Waiting),
        (false, true) => Some(Saved::Saved),
        (false, false) => None,
    }
}

/// The note shown when a take stops, until it is saved and for a moment
/// after: "Take 3 saved", or "Take 3 stopped" while tracks are still on
/// their way (everyone's for a producer, else this device's own).
pub fn toast(take: u32, state: Saved, everyone: bool) -> String {
    match state {
        Saved::Saved => format!("Take {take} saved"),
        Saved::Offline => {
            format!("Take {take} stopped \u{b7} some recordings wait for a device that is offline")
        }
        Saved::NoRoom => {
            format!("Take {take} stopped \u{b7} the host's disk has no room for every recording")
        }
        _ if everyone => format!("Take {take} stopped \u{b7} saving everyone's tracks"),
        _ => format!("Take {take} stopped \u{b7} sending your tracks to the host"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_protocol::{SourceKind, TakeId};

    fn tr(who: &str, state: TrackState) -> TrackStatus {
        TrackStatus {
            participant: who.into(),
            file: String::new(),
            kind: SourceKind::Audio,
            state,
        }
    }

    fn take(tracks: Vec<TrackStatus>, length_s: Option<u32>) -> TakeTracks {
        TakeTracks {
            take: TakeId(3),
            dir: "take03".into(),
            tracks,
            length_s,
        }
    }

    #[test]
    fn a_set_of_tracks_reads_as_one_state() {
        use TrackState::*;
        assert_eq!(state_of(&[]), Saved::Waiting);
        assert_eq!(state_of(&[Verified, Recording]), Saved::Recording);
        assert_eq!(state_of(&[Verified, Aligned]), Saved::Saved);
        assert_eq!(state_of(&[Pending, Pending]), Saved::Waiting);
        assert_eq!(state_of(&[Verified, Offline]), Saved::Offline);
        assert_eq!(state_of(&[Offline, Recording]), Saved::Recording);
        assert_eq!(state_of(&[Verified, Pending]), Saved::Sending(50));
        assert_eq!(
            state_of(&[Receiving { percent: 40 }, Pending]),
            Saved::Sending(20)
        );
        // On its way, though its first piece is not whole yet.
        assert_eq!(
            state_of(&[Receiving { percent: 0 }, Pending]),
            Saved::Sending(0)
        );
        // Never 100 until every track is verified.
        assert_eq!(
            state_of(&[Receiving { percent: 99 }, Verified]),
            Saved::Sending(99)
        );
    }

    /// Somebody whose microphone never recorded: the take is saved, and says who
    /// it lacks.
    #[test]
    fn who_was_not_recorded_is_said_and_holds_nothing_up() {
        let t = take(
            vec![
                tr("Ann", TrackState::Aligned),
                tr("Greg", TrackState::NotRecorded),
            ],
            Some(61),
        );
        assert_eq!(state(&t), Saved::Saved);
        assert_eq!(
            line(&t),
            "Take 3 \u{b7} 1:01 \u{b7} saved, Greg not recorded"
        );
        assert_eq!(people(&t)[1].state.label(), "not recorded");
        let nobody = take(vec![tr("Greg", TrackState::NotRecorded)], None);
        assert_eq!(state(&nobody), Saved::NotRecorded);
        assert_eq!(line(&nobody), "Take 3 \u{b7} not recorded");
    }

    #[test]
    fn each_person_is_one_row() {
        let t = take(
            vec![
                tr("A", TrackState::Verified),
                tr("A", TrackState::Aligned),
                tr("B", TrackState::Receiving { percent: 30 }),
                tr("B", TrackState::Verified),
            ],
            Some(754),
        );
        let p = people(&t);
        assert_eq!(p.len(), 2);
        assert_eq!(
            (p[0].name.as_str(), p[0].tracks, p[0].state),
            ("A", 2, Saved::Saved)
        );
        assert_eq!(
            (p[1].name.as_str(), p[1].tracks, p[1].state),
            ("B", 2, Saved::Sending(65))
        );
        assert_eq!(line(&t), "Take 3 \u{b7} 12:34 \u{b7} sending 82%");
    }

    /// A guest's 24-bit copy comes first, then the WAV (walkthrough,
    /// 2026-12-23): the producer read "waiting to send" of a take they could edit.
    #[test]
    fn a_take_is_ready_to_edit_once_every_copy_is_in() {
        let file = |f: &str, state| TrackStatus {
            file: f.into(),
            ..tr("B", state)
        };
        let copy = |c, o| {
            take(
                vec![
                    file("take03_B_mic.flac", c),
                    file("take03_B_mic.wav", o),
                    tr("A", TrackState::Aligned),
                ],
                Some(65),
            )
        };
        let t = copy(TrackState::Aligned, TrackState::Pending);
        assert_eq!(state(&t), Saved::Saved);
        assert_eq!(people(&t)[0].state, Saved::Saved);
        assert_eq!(
            line(&t),
            "Take 3 \u{b7} 1:05 \u{b7} ready to edit, originals still arriving"
        );
        let t = copy(TrackState::Verified, TrackState::Offline);
        assert_eq!(state(&t), Saved::Saved, "their device left: still editable");
        let t = copy(TrackState::Receiving { percent: 50 }, TrackState::Pending);
        assert_ne!(state(&t), Saved::Saved);
        let t = copy(TrackState::Aligned, TrackState::Verified);
        assert_eq!(line(&t), "Take 3 \u{b7} 1:05 \u{b7} saved");
    }

    #[test]
    fn a_take_is_saved_only_once_something_of_it_reached_the_host() {
        assert_eq!(own(false, false), None, "nothing known yet is not saved");
        assert_eq!(own(true, false), Some(Saved::Waiting));
        assert_eq!(own(true, true), Some(Saved::Waiting));
        assert_eq!(own(false, true), Some(Saved::Saved));
    }

    #[test]
    fn lines_and_lengths() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(754), "12:34");
        assert_eq!(clock(3723), "1:02:03");
        let saved = take(vec![tr("A", TrackState::Verified)], Some(65));
        assert_eq!(line(&saved), "Take 3 \u{b7} 1:05 \u{b7} saved");
        let gone = take(
            vec![
                tr("A", TrackState::Verified),
                tr("Greg", TrackState::Offline),
                tr("Greg", TrackState::Offline),
            ],
            Some(65),
        );
        assert_eq!(line(&gone), "Take 3 \u{b7} 1:05 \u{b7} waiting for Greg");
        // No length while it records, or when the host never saw the stop.
        let rec = take(vec![tr("A", TrackState::Recording)], Some(65));
        assert_eq!(line(&rec), "Take 3 \u{b7} recording");
        let unknown = take(vec![tr("A", TrackState::Verified)], None);
        assert_eq!(line(&unknown), "Take 3 \u{b7} saved");
        assert_eq!(toast(3, Saved::Saved, true), "Take 3 saved");
        assert!(toast(3, Saved::Sending(10), true).ends_with("saving everyone's tracks"));
        assert!(toast(3, Saved::Waiting, false).ends_with("sending your tracks to the host"));
    }
}
