//! Desktop notifications (cast-ogcq): a contact's invite to their call, as
//! the operating system shows it, so an app in the tray is heard from when a
//! show starts. The home window also comes to the front with Join.
//!
//! And the end of the wait for recordings (2026-12-23): when the last one a
//! finished call was still waiting for lands, so nobody starts editing with
//! a track missing, or keeps opening the home to look.

use std::collections::BTreeMap;

use castcorder_host::RoomView;
use castcorder_host::invite::Incoming;

/// Looks a call must stay complete for before it is announced: between two
/// tracks of one device the host can expect nothing for a moment.
const SETTLED: u32 = 3;

/// One call of a room, as far as its recordings go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owed {
    /// The room (its folder) and the call's id.
    pub key: (String, String),
    /// The name the room shows.
    pub title: String,
    /// How many takes it has.
    pub takes: u32,
    /// Someone is in it: the call window says how the recordings stand.
    pub live: bool,
    /// Recordings still on their way.
    pub tracks: usize,
}

/// Every call of every room, for [`Arrivals::update`].
pub fn owed(rooms: &[RoomView]) -> Vec<Owed> {
    rooms
        .iter()
        .flat_map(|r| {
            r.calls.iter().map(|c| Owed {
                key: (r.name.clone(), c.id.clone()),
                title: r.title.clone(),
                takes: c.takes,
                live: c.live,
                tracks: r.incoming.iter().filter(|t| t.call == c.id).count(),
            })
        })
        .collect()
}

/// The calls whose people have left and whose recordings are still arriving.
#[derive(Debug, Default)]
pub struct Arrivals {
    /// The call, and for how many looks nothing has been missing from it.
    waiting: BTreeMap<(String, String), u32>,
}

impl Arrivals {
    /// How the calls stand now: the notification (title and body) of each
    /// one that became complete after everyone had left it.
    pub fn update(&mut self, calls: &[Owed]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        // An empty list is a host that is stopped or did not answer.
        if calls.is_empty() {
            return out;
        }
        self.waiting
            .retain(|k, _| calls.iter().any(|c| c.key == *k));
        for c in calls {
            if c.live {
                self.waiting.remove(&c.key);
            } else if c.tracks > 0 {
                self.waiting.insert(c.key.clone(), 0);
            } else if let Some(looks) = self.waiting.get_mut(&c.key) {
                *looks += 1;
                if *looks >= SETTLED {
                    self.waiting.remove(&c.key);
                    out.push((
                        format!("{}: every recording is here", c.title),
                        format!(
                            "{} of the call {}, ready to edit.",
                            match c.takes {
                                1 => "1 take".to_string(),
                                n => format!("{n} takes"),
                            },
                            c.key.1
                        ),
                    ));
                }
            }
        }
        out
    }
}

/// The tray's line for the newest invite: "Ann invites you to show".
pub fn tray_line(i: &Incoming) -> String {
    format!("{} invites you to {}", i.from, i.title)
}

/// The notification for an invite: its title and body.
pub fn invite(i: &Incoming) -> (String, String) {
    let title = format!("{} invites you to {}", i.from, i.title);
    let body = match i.in_call.as_slice() {
        [] => "Open Castcorder to join the call.".to_string(),
        [one] => format!("{one} is in the call. Open Castcorder to join."),
        [a, b] => format!("{a} and {b} are in the call. Open Castcorder to join."),
        [a, b, rest @ ..] => format!(
            "{a}, {b} and {} more are in the call. Open Castcorder to join.",
            rest.len()
        ),
    };
    (title, body)
}

/// The invites among `now` that `shown` (ids already notified) has not
/// seen, oldest first; `shown` then holds every id in `now`.
pub fn fresh<'a>(now: &'a [Incoming], shown: &mut Vec<u64>) -> Vec<&'a Incoming> {
    let mut out: Vec<&Incoming> = now.iter().filter(|i| !shown.contains(&i.id)).collect();
    out.sort_by_key(|i| i.at_ms);
    *shown = now.iter().map(|i| i.id).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inv(id: u64, in_call: &[&str]) -> Incoming {
        Incoming {
            id,
            person: "p".into(),
            from: "Ann".into(),
            room: "show".into(),
            link: "https://rv.test/v/1/#h.x".into(),
            in_call: in_call.iter().map(|s| s.to_string()).collect(),
            title: "The Show".into(),
            at_ms: id,
        }
    }

    fn call(live: bool, tracks: usize) -> Vec<Owed> {
        vec![Owed {
            key: ("show".into(), "2026-12-23".into()),
            title: "The Show".into(),
            takes: 2,
            live,
            tracks,
        }]
    }

    #[test]
    fn the_last_recording_of_a_finished_call_is_announced_once() {
        let mut a = Arrivals::default();
        assert!(a.update(&call(false, 2)).is_empty());
        // Nothing expected for a moment between two tracks is not the end.
        assert!(a.update(&call(false, 0)).is_empty());
        assert!(a.update(&call(false, 1)).is_empty());
        // The host restarting is not the end either.
        assert!(a.update(&[]).is_empty());
        assert!(a.update(&call(false, 0)).is_empty());
        assert!(a.update(&call(false, 0)).is_empty());
        assert_eq!(
            a.update(&call(false, 0)),
            [(
                "The Show: every recording is here".to_string(),
                "2 takes of the call 2026-12-23, ready to edit.".to_string()
            )]
        );
        assert!((0..5).all(|_| a.update(&call(false, 0)).is_empty()));
    }

    #[test]
    fn a_call_people_are_in_or_that_was_never_waited_for_says_nothing() {
        let mut a = Arrivals::default();
        assert!((0..5).all(|_| a.update(&call(false, 0)).is_empty()));
        assert!(a.update(&call(true, 2)).is_empty());
        assert!((0..5).all(|_| a.update(&call(true, 0)).is_empty()));
        assert!((0..5).all(|_| a.update(&call(false, 0)).is_empty()));
        // Deleted while it waited: nothing arrived.
        assert!(a.update(&call(false, 1)).is_empty());
        let mut other = call(false, 0);
        other[0].key.1 = "2026-12-24".into();
        assert!((0..5).all(|_| a.update(&other).is_empty()));
    }

    #[test]
    fn an_invite_says_who_and_who_is_there() {
        assert_eq!(
            invite(&inv(1, &["Greg"])),
            (
                "Ann invites you to The Show".to_string(),
                "Greg is in the call. Open Castcorder to join.".to_string()
            )
        );
        assert_eq!(invite(&inv(1, &[])).1, "Open Castcorder to join the call.");
        assert_eq!(
            invite(&inv(1, &["A", "B"])).1,
            "A and B are in the call. Open Castcorder to join."
        );
        assert_eq!(
            invite(&inv(1, &["A", "B", "C", "D"])).1,
            "A, B and 2 more are in the call. Open Castcorder to join."
        );
        assert_eq!(tray_line(&inv(1, &[])), "Ann invites you to The Show");
    }

    #[test]
    fn each_invite_is_notified_once() {
        let mut shown = Vec::new();
        let a = vec![inv(2, &[]), inv(1, &[])];
        let ids: Vec<u64> = fresh(&a, &mut shown).iter().map(|i| i.id).collect();
        assert_eq!(ids, [1, 2]);
        assert!(fresh(&a, &mut shown).is_empty());
        // One dismissed, a new one: only the new one.
        let b = vec![inv(2, &[]), inv(3, &[])];
        let ids: Vec<u64> = fresh(&b, &mut shown).iter().map(|i| i.id).collect();
        assert_eq!(ids, [3]);
    }
}
