//! Desktop notifications (cast-ogcq): a contact's invite to their call, as
//! the operating system shows it, so an app in the tray is heard from when a
//! show starts. The home window also comes to the front with Join.

use castcorder_host::invite::Incoming;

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
