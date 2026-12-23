//! The home's "Still to arrive" words (2026-12-16; pure, so native tests
//! cover it): every recording the host was offered and does not yet hold
//! whole, in any call, with where it stands. Until then the home said
//! nothing once a call had closed, so three half-received tracks looked
//! like a finished call.

/// One recording's line: where it stands and how much of it is here.
/// `state` is the host's `receiving`, `queued`, `held` or `offline`.
pub fn label(state: &str, percent: u8) -> String {
    match state {
        "receiving" => format!("receiving, {percent}% here"),
        "queued" if percent > 0 => format!("{percent}% here; device connected, next in line"),
        "queued" => "device connected, next in line".into(),
        "held" if percent > 0 => format!("{percent}% here; goes on when the take stops"),
        "held" => "arrives once the take stops".into(),
        _ if percent > 0 => {
            format!("{percent}% here; paused until their device is back online")
        }
        _ => "paused until their device is back online".into(),
    }
}

/// A machine-readable name for a state (`data-state`): the host's own, or
/// `offline` for anything else.
pub fn key(state: &str) -> &'static str {
    match state {
        "receiving" => "receiving",
        "queued" => "queued",
        "held" => "held",
        _ => "offline",
    }
}

/// The banner over the rooms: how many recordings are still to arrive and
/// how many of them wait for a device that is not connected. `None` when
/// nothing is expected.
pub fn summary(total: usize, offline: usize) -> Option<String> {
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
        assert_eq!(label("receiving", 42), "receiving, 42% here");
        assert_eq!(label("queued", 0), "device connected, next in line");
        assert_eq!(
            label("queued", 14),
            "14% here; device connected, next in line"
        );
        assert_eq!(
            label("offline", 0),
            "paused until their device is back online"
        );
        assert_eq!(
            label("offline", 13),
            "13% here; paused until their device is back online"
        );
        assert_eq!(label("held", 0), "arrives once the take stops");
        assert_eq!(label("held", 14), "14% here; goes on when the take stops");
        assert_eq!(key("held"), "held");
        assert_eq!(key("receiving"), "receiving");
        assert_eq!(key("something new"), "offline");
    }

    #[test]
    fn the_banner_counts_what_is_missing() {
        assert_eq!(summary(0, 0), None);
        assert_eq!(summary(2, 0).unwrap(), "2 recordings still arriving");
        assert_eq!(
            summary(1, 1).unwrap(),
            "1 recording not here yet: it waits until its device is back online"
        );
        assert_eq!(
            summary(3, 3).unwrap(),
            "3 recordings not here yet: they wait until their devices are back online"
        );
        assert_eq!(
            summary(3, 1).unwrap(),
            "3 recordings not here yet: 1 waits until its device is back online"
        );
    }
}
