//! The words around ending a call for everyone, and around a room that waits
//! for another room's call to end (pure, so native tests cover them).

/// The connection state while the host is in another room's call.
pub const ELSEWHERE: &str = "waiting: the host is in another call";

/// The connection state while the room waits for a producer.
pub const FOR_PRODUCER: &str = "waiting for the host or a producer to join";

/// The waiting state for the host's refusal `why`.
pub fn waiting_state(why: &str) -> &'static str {
    if why.contains("in another call") {
        ELSEWHERE
    } else {
        FOR_PRODUCER
    }
}

/// The waiting banner's headline and the rest. A guest is not told which
/// room the host is in.
pub fn waiting_words(state: &str, at_host: bool) -> (&'static str, &'static str) {
    match (state == ELSEWHERE, at_host) {
        (false, _) => (
            "Waiting for a producer to let you in.",
            "You'll join automatically when one arrives.",
        ),
        (true, false) => (
            "The host is in another call right now.",
            "You'll join automatically when it is over.",
        ),
        (true, true) => (
            "Another of your rooms has a call going.",
            "Only one call runs at a time. You'll join automatically when it is over.",
        ),
    }
}

/// Which room's call is still going, and who is in it.
pub fn still_live(room: &str, here: &[String]) -> String {
    let who: Vec<&str> = here.iter().map(String::as_str).collect();
    match who.len() {
        0 => format!("{room} is still live."),
        1 => format!("{room} is still live: {} is in it.", who[0]),
        _ => format!(
            "{room} is still live: {} are in it.",
            crate::dropouts::list(&who)
        ),
    }
}

/// A live room's line on the home: who is in its call.
pub fn live_now(here: &[String]) -> String {
    let who: Vec<&str> = here.iter().map(String::as_str).collect();
    match who.len() {
        0 => "Live now".into(),
        1 => format!("Live now: {} is in the call", who[0]),
        _ => format!("Live now: {} are in the call", crate::dropouts::list(&who)),
    }
}

/// What ending the call does, for its question.
pub fn consequence(take: Option<u32>) -> String {
    let stops = take.map_or(String::new(), |t| format!("Take {t} stops and "));
    let everyone = if stops.is_empty() {
        "Everyone"
    } else {
        "everyone"
    };
    format!("{stops}{everyone} leaves the call. Recordings still being sent go on.")
}

/// The number of the take a page's take line says is recording
/// ("recording take 3 with video").
pub fn take_number(line: &str) -> Option<u32> {
    let rest = line.strip_prefix("recording take ")?;
    rest.split_whitespace().next()?.parse().ok()
}

/// Who ended the call, on the page of someone who was in it.
pub fn ended_line(by: &str, me: &str) -> String {
    match by {
        "" => "The host ended the call for everyone.".into(),
        b if b == me => "You ended the call for everyone.".into(),
        b => format!("{b} ended the call for everyone."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_host_is_not_a_missing_producer() {
        let busy = "waiting: the host is in another call right now; you join when it is free";
        assert_eq!(waiting_state(busy), ELSEWHERE);
        let gated = "waiting: the call opens when a producer joins";
        assert_eq!(waiting_state(gated), FOR_PRODUCER);
        assert!(waiting_words(ELSEWHERE, false).0.contains("another call"));
        assert!(waiting_words(ELSEWHERE, true).0.contains("your rooms"));
        assert!(waiting_words(FOR_PRODUCER, true).0.contains("a producer"));
        // Every waiting state reads as one to the rest of the page.
        assert!(ELSEWHERE.starts_with("waiting") && FOR_PRODUCER.starts_with("waiting"));
    }

    #[test]
    fn the_live_room_names_who_is_in_it() {
        let two = ["Rachel".to_string(), "Greg".to_string()];
        assert_eq!(live_now(&[]), "Live now");
        assert_eq!(live_now(&two[..1]), "Live now: Rachel is in the call");
        assert_eq!(live_now(&two), "Live now: Rachel and Greg are in the call");
        assert_eq!(still_live("HTZ", &[]), "HTZ is still live.");
        assert_eq!(
            still_live("HTZ", &two[..1]),
            "HTZ is still live: Rachel is in it."
        );
        assert_eq!(
            still_live("HTZ", &two),
            "HTZ is still live: Rachel and Greg are in it."
        );
    }

    #[test]
    fn ending_says_what_happens_and_who_did_it() {
        assert_eq!(
            consequence(None),
            "Everyone leaves the call. Recordings still being sent go on."
        );
        assert!(consequence(Some(3)).starts_with("Take 3 stops and everyone leaves"));
        assert_eq!(ended_line("Pat", "Gus"), "Pat ended the call for everyone.");
        assert_eq!(ended_line("Pat", "Pat"), "You ended the call for everyone.");
        assert_eq!(take_number("recording take 3 with video"), Some(3));
        assert_eq!(take_number("idle"), None);
        assert!(ended_line("", "Pat").starts_with("The host ended"));
    }
}
