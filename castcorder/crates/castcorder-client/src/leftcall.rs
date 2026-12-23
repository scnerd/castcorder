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

/// "1 file", "3 files".
pub fn files(n: usize) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// The lobby's line while this page sends recordings; `state` is the
/// connection's ("connected", or empty while there is none).
pub fn sending_line(left: usize, state: &str) -> String {
    let how = if state == "connected" {
        ""
    } else {
        " (connecting to the host)"
    };
    format!(
        "Sending your recordings to the host: {} left{how}. Keep this page open.",
        files(left)
    )
}

/// The "You left" page's count under the bar. `stays` says the files keep
/// going without this page (the host machine's rooms page, or the app).
pub fn sent_line(sent: usize, whole: usize, stays: bool) -> String {
    let then = if stays {
        "You can go back to your rooms; this goes on by itself."
    } else {
        "Keep this tab open until it says done."
    };
    format!("{sent} of {} sent. {then}", files(whole))
}

/// Why nothing moves yet, or empty: the call left was mid-take and no file
/// has started, or the page is still reaching the host.
pub fn waiting_line(mid_take: bool, moving: bool, state: &str) -> &'static str {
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
        assert!(waiting_line(true, false, "connected").contains("once it stops"));
        assert_eq!(waiting_line(true, true, "connected"), "");
        assert_eq!(waiting_line(false, false, "connected"), "");
        assert_eq!(waiting_line(true, false, ""), "Connecting to the host...");
    }

    #[test]
    fn files_are_counted_in_plain_words() {
        assert_eq!(
            sending_line(1, "connected"),
            "Sending your recordings to the host: 1 file left. Keep this page open."
        );
        assert!(sending_line(3, "").contains("3 files left (connecting to the host)"));
        assert!(sent_line(0, 5, false).starts_with("0 of 5 files sent. Keep this tab open"));
        assert!(!sent_line(0, 5, true).contains("Keep this tab open"));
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
