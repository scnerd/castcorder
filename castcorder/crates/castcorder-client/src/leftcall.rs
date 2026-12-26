//! The words and numbers of the page shown after Leave (cast-n56.4; pure,
//! so native tests cover it).

/// What the "You left" page says about the call just left.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    /// The room's name (empty when the page never learned it).
    pub room: String,
    /// Whole minutes in the call, rounded.
    pub minutes: u64,
    /// Takes this device recorded in the call.
    pub takes: usize,
    /// A take was still recording: the host asks for no files until it stops.
    pub mid_take: bool,
    /// Whose recordings had not all reached the host (a producer knows).
    pub others: Vec<String>,
    /// Who ended the call for everyone, in words, if it was not Leave.
    pub ended: Option<String>,
}

/// The "You left" page's line on everyone else's recordings, for a producer;
/// `rooms` if this person's own rooms page follows them.
pub fn others_line(names: &[String], rooms: bool) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let who: Vec<&str> = names.iter().map(String::as_str).collect();
    let after = if rooms {
        "Your rooms page shows what is still missing."
    } else {
        "The host's rooms page shows what is still missing."
    };
    Some(format!(
        "Not everything was here when you left: recordings from {} were still to arrive. {after}",
        crate::dropouts::list(&who)
    ))
}

/// "1 recording", "3 recordings".
pub fn recordings(n: usize) -> String {
    format!("{n} recording{}", if n == 1 { "" } else { "s" })
}

/// The lobby's line while this page sends recordings; `state` is the
/// connection's ("connected", or empty while there is none). `left` counts
/// recordings; 0 while only what goes with them (logs) is on its way.
pub fn sending_line(left: usize, state: &str) -> String {
    let how = if state == "connected" {
        ""
    } else {
        " (connecting to the host)"
    };
    if left == 0 {
        return format!("Finishing up{how}. Keep this page open.");
    }
    format!(
        "Sending your recordings to the host: {} left{how}. Keep this page open.",
        recordings(left)
    )
}

/// The "You left" page's count under the bar (`left` as in [`sending_line`],
/// which the bar's percentage is finer than). `stays` says the files keep
/// going without this page (the host machine's rooms page, or the app).
pub fn left_line(left: usize, stays: bool) -> String {
    let then = if stays {
        "You can go back to your rooms; this goes on by itself."
    } else {
        "Keep this tab open until it says done."
    };
    if left == 0 {
        return format!("Finishing up. {then}");
    }
    format!("{} still to send. {then}", recordings(left))
}

/// What the background sync knows besides how many files are left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncInfo {
    /// The outbox was listed since Leave, with every track of the call closed.
    /// Until then "nothing left" means nothing.
    pub known: bool,
    /// All that is left still waits for its FLAC copy: nothing to send yet.
    pub preparing: bool,
    /// The host refused files; they stay on this device.
    pub kept: bool,
}

/// Whether a guest whose page is all that sends their recordings can go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goodbye {
    /// Not known yet what is left.
    Checking,
    /// Files are left, this many recordings among them.
    Sending(usize),
    /// Nothing more will be sent, but the host does not have everything.
    Kept,
    /// The host has everything.
    Done,
}

impl Goodbye {
    /// `left` counts files, `recordings` the recordings among them.
    pub fn of(info: SyncInfo, left: usize, recordings: usize) -> Self {
        if left > 0 {
            Goodbye::Sending(recordings)
        } else if !info.known {
            Goodbye::Checking
        } else if info.kept {
            Goodbye::Kept
        } else {
            Goodbye::Done
        }
    }

    /// The large line on the "You left" page.
    pub fn headline(self) -> &'static str {
        match self {
            Goodbye::Checking => "Please wait, checking your recordings",
            Goodbye::Sending(0) => "Please wait, finishing up",
            Goodbye::Sending(1) => "Please wait, sending your recording",
            Goodbye::Sending(_) => "Please wait, sending your recordings",
            Goodbye::Kept => "Some of your recordings were not sent",
            Goodbye::Done => "All done. You can close this page.",
        }
    }

    /// For styles and tests.
    pub fn key(self) -> &'static str {
        match self {
            Goodbye::Checking => "checking",
            Goodbye::Sending(_) => "sending",
            Goodbye::Kept => "kept",
            Goodbye::Done => "done",
        }
    }
}

/// Why nothing moves yet, or empty: the call left was mid-take and no file
/// has started, or the page is still reaching the host.
pub fn waiting_line(mid_take: bool, moving: bool, info: SyncInfo, state: &str) -> &'static str {
    if info.preparing {
        return "Getting your recording ready to send...";
    }
    match (state, moving) {
        ("connected", false) if mid_take => {
            "The take is still recording. Your files are sent once it stops."
        }
        ("connected", _) => "",
        _ => "Connecting to the host...",
    }
}

/// "You were in the call for 48 min, dot, 3 takes recorded".
pub fn line(s: &Summary) -> String {
    let time = match s.minutes {
        0 => "less than a minute".to_string(),
        m if m < 60 => format!("{m} min"),
        m => format!("{} h {} min", m / 60, m % 60),
    };
    let takes = match s.takes {
        0 => "no takes recorded".to_string(),
        1 => "1 take recorded".to_string(),
        n => format!("{n} takes recorded"),
    };
    format!("You were in the call for {time} \u{b7} {takes}")
}

/// What leaving means for the take under way, for the question a producer is
/// asked first: `producers` are the others in the call who can stop it,
/// `host_machine` whether this is the host machine (its rooms page can too).
/// Until 2026-12-23 the last producer left without a word and nobody in the
/// call could stop the take.
pub fn take_goes_on(producers: &[String], host_machine: bool) -> String {
    match (producers, host_machine) {
        ([], true) => "If you leave it recording, nobody left in the call can stop it. \
            You still can, from your rooms page."
            .into(),
        ([], false) => "If you leave it recording, nobody left in the call can stop it \
            until you come back."
            .into(),
        (p, _) => format!("If you leave it recording, {} can stop it.", p.join(" or ")),
    }
}

/// Files sent of the whole, and the percentage, from what is left now and
/// the most that was left at once.
pub fn progress(left: usize, most: usize) -> (usize, usize, u8) {
    let whole = most.max(left);
    if whole == 0 {
        return (0, 0, 100);
    }
    let sent = whole - left;
    (sent, whole, (sent * 100 / whole) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_for_a_take_to_stop_is_explained() {
        let info = SyncInfo::default();
        assert!(waiting_line(true, false, info, "connected").contains("once it stops"));
        assert_eq!(waiting_line(true, true, info, "connected"), "");
        assert_eq!(waiting_line(false, false, info, "connected"), "");
        assert_eq!(
            waiting_line(true, false, info, ""),
            "Connecting to the host..."
        );
        let preparing = SyncInfo {
            preparing: true,
            ..info
        };
        assert!(waiting_line(false, false, preparing, "").contains("ready to send"));
    }

    // transfers: T13
    #[test]
    fn a_guest_is_told_to_go_only_once_nothing_is_owed() {
        let unknown = SyncInfo::default();
        let known = SyncInfo {
            known: true,
            ..unknown
        };
        let kept = SyncInfo {
            kept: true,
            ..known
        };
        assert_eq!(Goodbye::of(unknown, 0, 0), Goodbye::Checking);
        assert_eq!(Goodbye::of(unknown, 2, 1), Goodbye::Sending(1));
        assert_eq!(Goodbye::of(kept, 2, 1), Goodbye::Sending(1));
        assert_eq!(Goodbye::of(kept, 0, 0), Goodbye::Kept);
        assert_eq!(Goodbye::of(known, 0, 0), Goodbye::Done);
        let all = [
            Goodbye::Checking,
            Goodbye::Sending(0),
            Goodbye::Sending(1),
            Goodbye::Sending(3),
            Goodbye::Kept,
            Goodbye::Done,
        ];
        for g in all {
            assert_eq!(
                g.headline().contains("You can close"),
                g == Goodbye::Done,
                "{g:?}"
            );
        }
    }

    #[test]
    fn recordings_are_counted_in_plain_words() {
        assert_eq!(
            sending_line(1, "connected"),
            "Sending your recordings to the host: 1 recording left. Keep this page open."
        );
        assert!(sending_line(3, "").contains("3 recordings left (connecting to the host)"));
        assert!(sending_line(0, "connected").starts_with("Finishing up."));
        assert!(left_line(2, false).starts_with("2 recordings still to send. Keep this tab open"));
        assert!(!left_line(2, true).contains("Keep this tab open"));
        assert!(left_line(0, false).starts_with("Finishing up. Keep this tab open"));
    }

    #[test]
    fn leaving_mid_take_says_who_can_still_stop_it() {
        let two = ["Rachel".to_string(), "Greg".to_string()];
        assert!(take_goes_on(&two, true).contains("Rachel or Greg can stop it"));
        assert!(take_goes_on(&[], true).contains("from your rooms page"));
        assert!(take_goes_on(&[], false).contains("until you come back"));
    }

    #[test]
    fn the_summary_line_reads_plainly() {
        let s = |minutes, takes| Summary {
            room: "r".into(),
            minutes,
            takes,
            mid_take: false,
            others: Vec::new(),
            ended: None,
        };
        assert_eq!(
            line(&s(48, 3)),
            "You were in the call for 48 min \u{b7} 3 takes recorded"
        );
        assert_eq!(
            line(&s(0, 1)),
            "You were in the call for less than a minute \u{b7} 1 take recorded"
        );
        assert_eq!(
            line(&s(125, 0)),
            "You were in the call for 2 h 5 min \u{b7} no takes recorded"
        );
    }

    #[test]
    fn progress_counts_against_the_most_left() {
        assert_eq!(progress(3, 5), (2, 5, 40));
        assert_eq!(progress(0, 5), (5, 5, 100));
        assert_eq!(progress(4, 0), (0, 4, 0));
        assert_eq!(progress(0, 0), (0, 0, 100));
    }
}
