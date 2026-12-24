//! The home's "Still to arrive" words (2026-12-16; pure, so native tests
//! cover it): every recording the host was offered and does not yet hold
//! whole, in any call, with where it stands. Until then the home said
//! nothing once a call had closed, so three half-received tracks looked
//! like a finished call.

/// One recording's line: where it stands and how much of it is here.
/// `state` is the host's `receiving`, `queued`, `held` or `offline`;
/// `offered` is false for one whose device dropped out before it could offer
/// it; `copy` is true for an original whose full-quality copy is here.
pub fn label(state: &str, percent: u8, offered: bool, copy: bool) -> String {
    if copy {
        return format!(
            "ready to edit; the original: {}",
            label(state, percent, offered, false)
        );
    }
    match state {
        _ if !offered => "nothing sent yet: their device dropped out while recording".into(),
        "receiving" => format!("receiving, {percent}% here"),
        "queued" if percent > 0 => format!("{percent}% here; device connected, next in line"),
        "queued" => "device connected, next in line".into(),
        "held" if percent > 0 => format!("{percent}% here; goes on when the take stops"),
        "held" => "arrives once the take stops".into(),
        "no-room" if percent > 0 => {
            format!("{percent}% here; this disk has no room for the rest. It goes on once there is")
        }
        "no-room" => "this disk has no room for it. It arrives once there is".into(),
        _ if percent > 0 => {
            format!("{percent}% here; paused until their device is back online")
        }
        _ => "paused until their device is back online".into(),
    }
}

/// What to do about recordings waiting for a device that is not connected:
/// ask their people (`who`). `None` when there is nobody to ask.
pub fn ask(who: &[&str]) -> Option<String> {
    (!who.is_empty()).then(|| {
        format!(
            "Ask {} to open Castcorder, or the call link in the same browser as before, and keep it open until it says everything is delivered.",
            crate::dropouts::list(who)
        )
    })
}

/// The message to send them, with the room's call link.
pub fn message(link: &str) -> String {
    format!(
        "Part of your Castcorder recording has not reached me yet. Please open the Castcorder app, or this link in the same browser you used for our call, and keep it open until it says everything is delivered. You do not need to join: {link}"
    )
}

/// A call's recordings in its row: how many are still to arrive, or that it
/// is ready to edit; `originals` of them are originals whose copies are here.
/// `None` for a call with no takes, or one still going.
pub fn call_state(takes: u32, missing: usize, originals: usize, live: bool) -> Option<String> {
    match (takes, missing) {
        (0, _) => None,
        (_, 0) if live => None,
        (_, 0) => Some("All recordings here".into()),
        (_, n) if n == originals => Some(format!(
            "Ready to edit, {n} original{} still to arrive",
            if n == 1 { "" } else { "s" }
        )),
        (_, n) => Some(format!("{n} still to arrive")),
    }
}

/// A machine-readable name for a state (`data-state`): the host's own, or
/// `offline` for anything else.
pub fn key(state: &str) -> &'static str {
    match state {
        "receiving" => "receiving",
        "queued" => "queued",
        "held" => "held",
        "no-room" => "no-room",
        _ => "offline",
    }
}

/// The banner over the rooms: how many recordings are still to arrive and
/// how many of them wait for a device that is not connected. While all that is
/// missing are `originals` whose copies are here, it says that much. `None`
/// when nothing is expected.
pub fn summary(total: usize, offline: usize, originals: usize) -> Option<String> {
    if total > 0 && total == originals {
        return summary(total, offline, 0).map(|s| {
            format!(
                "Every take is ready to edit. {}",
                s.replacen("recording", "original", 1)
            )
        });
    }
    let plural = |n: usize| if n == 1 { "recording" } else { "recordings" };
    match (total, offline) {
        (0, _) => None,
        (t, 0) => Some(format!("{t} {} still arriving", plural(t))),
        (t, o) if o == t => Some(format!(
            "{t} {} not here yet: {} until {} back online",
            plural(t),
            if t == 1 { "it waits" } else { "they wait" },
            if o == 1 {
                "its device is"
            } else {
                "their devices are"
            },
        )),
        (t, o) => Some(format!(
            "{t} {} not here yet: {o} {} until {} back online",
            plural(t),
            if o == 1 { "waits" } else { "wait" },
            if o == 1 {
                "its device is"
            } else {
                "their devices are"
            },
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_recording_says_where_it_stands() {
        assert_eq!(label("receiving", 42, true, false), "receiving, 42% here");
        assert_eq!(
            label("queued", 0, true, false),
            "device connected, next in line"
        );
        assert_eq!(
            label("queued", 14, true, false),
            "14% here; device connected, next in line"
        );
        assert_eq!(
            label("offline", 0, true, false),
            "paused until their device is back online"
        );
        assert_eq!(
            label("offline", 13, true, false),
            "13% here; paused until their device is back online"
        );
        assert_eq!(label("held", 0, true, false), "arrives once the take stops");
        assert_eq!(
            label("held", 14, true, false),
            "14% here; goes on when the take stops"
        );
        assert_eq!(key("held"), "held");
        assert_eq!(key("receiving"), "receiving");
        assert_eq!(key("something new"), "offline");
    }

    #[test]
    fn a_recording_never_offered_says_so_and_what_to_do() {
        assert_eq!(
            label("offline", 0, false, false),
            "nothing sent yet: their device dropped out while recording"
        );
        assert_eq!(ask(&[]), None);
        assert!(
            ask(&["Greg", "Rachel"])
                .unwrap()
                .starts_with("Ask Greg and Rachel to open Castcorder")
        );
        assert!(message("https://x/#c").ends_with("https://x/#c"));
        assert_eq!(call_state(0, 0, 0, false), None);
        assert_eq!(call_state(2, 0, 0, true), None);
        assert_eq!(
            call_state(2, 0, 0, false).as_deref(),
            Some("All recordings here")
        );
        assert_eq!(
            call_state(2, 1, 0, true).as_deref(),
            Some("1 still to arrive")
        );
    }

    #[test]
    fn the_banner_counts_what_is_missing() {
        assert_eq!(summary(0, 0, 0), None);
        assert_eq!(summary(2, 0, 0).unwrap(), "2 recordings still arriving");
        assert_eq!(
            summary(1, 1, 0).unwrap(),
            "1 recording not here yet: it waits until its device is back online"
        );
        assert_eq!(
            summary(3, 3, 0).unwrap(),
            "3 recordings not here yet: they wait until their devices are back online"
        );
        assert_eq!(
            summary(3, 1, 0).unwrap(),
            "3 recordings not here yet: 1 waits until its device is back online"
        );
    }

    #[test]
    fn originals_whose_copies_are_here_hold_nobody_up() {
        assert_eq!(
            label("receiving", 42, true, true),
            "ready to edit; the original: receiving, 42% here"
        );
        assert_eq!(
            summary(2, 0, 2).unwrap(),
            "Every take is ready to edit. 2 originals still arriving"
        );
        assert_eq!(
            summary(1, 1, 1).unwrap(),
            "Every take is ready to edit. 1 original not here yet: it waits until its device is back online"
        );
        assert_eq!(
            summary(2, 0, 1).unwrap(),
            "2 recordings still arriving",
            "one is no original"
        );
        assert_eq!(
            call_state(2, 1, 1, false).as_deref(),
            Some("Ready to edit, 1 original still to arrive")
        );
        assert_eq!(
            call_state(2, 2, 1, false).as_deref(),
            Some("2 still to arrive")
        );
    }
}
