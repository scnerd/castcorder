//! The words for a connection that is being tried again (pure, so native
//! tests cover them). A guest who opens the link before the host has started
//! Castcorder read "Last attempt: reconnecting... (attempt 7 in 10 s)" and
//! could not tell a host who is not there yet from a fault of their own
//! (walkthrough, 2026-12-23).

/// In the connection line while the host's computer is not registered.
const HOST_OFF: &str = "reconnecting... the host is not online";

/// Whether a failed attempt's reason says the host is not online.
pub fn host_off(reason: &str) -> bool {
    reason.contains("host_offline")
}

/// The connection line for attempt `n` (from 1), `in_s` seconds away if it
/// is still to come; `off` if the last one found the host not online.
pub fn line(n: u32, in_s: Option<u32>, off: bool) -> String {
    let head = if off { HOST_OFF } else { "reconnecting..." };
    match in_s {
        Some(s) => format!("{head} (attempt {n} in {s} s)"),
        None => format!("{head} (attempt {n})"),
    }
}

/// The lobby's words for the connection line `c`.
pub fn lobby(c: &str) -> String {
    match c {
        "idle" | "left" => String::new(),
        c if c.starts_with(HOST_OFF) => {
            "The host isn't online yet. Keep this page open: you'll join by yourself once they are."
                .into()
        }
        c if c.starts_with("reconnecting") => {
            "Couldn't connect to the host yet. Still trying.".into()
        }
        _ => format!("Last attempt: {c}"),
    }
}

/// The call view's headline for the connection line `c` while there is no
/// connection.
pub fn headline(c: &str) -> &'static str {
    if c.starts_with(HOST_OFF) {
        "The host isn't online. You'll join by yourself once they are."
    } else if c.starts_with("reconnecting") || c.starts_with("disconnected") {
        "Lost connection to the host. Reconnecting..."
    } else {
        "Connecting to the call..."
    }
}

/// The banner's two parts when take `n` ended while this page had no
/// connection: everyone goes on talking as if it still recorded.
pub fn ended_unseen(n: u32, producer: bool) -> (String, &'static str) {
    (
        format!("Take {n} ended while you were disconnected. You are not being recorded now."),
        if producer {
            " What was recorded is safe. Press Start take to go on."
        } else {
            " What you recorded is safe."
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_who_is_not_there_yet_is_told_from_a_fault() {
        assert!(host_off("host_offline: that host is not online"));
        assert!(!host_off("timed out"));
        let off = line(7, Some(10), true);
        assert!(off.starts_with("reconnecting"), "{off}");
        assert!(lobby(&off).starts_with("The host isn't online yet."));
        assert!(headline(&off).starts_with("The host isn't online."));
        assert_eq!(
            lobby(&line(8, None, true)),
            lobby(&off),
            "steady while it tries"
        );

        let lost = line(2, Some(1), false);
        assert_eq!(lost, "reconnecting... (attempt 2 in 1 s)");
        assert!(lobby(&lost).starts_with("Couldn't connect"));
        assert!(headline(&lost).starts_with("Lost connection"));
        assert_eq!(lobby("idle"), "");
        assert_eq!(lobby("failed"), "Last attempt: failed");
        assert_eq!(headline("connecting"), "Connecting to the call...");
    }
}
