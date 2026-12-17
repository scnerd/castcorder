//! Quitting with work under way (cast-4su3): the tray's Quit asks first
//! when quitting would stop something. A browser page with files still to
//! send asks before it closes (2026-12-16); the app used to quit silently
//! with recordings still arriving or still to send, which then waited until
//! the app ran again (David, 2026-12-16: only whether both apps run
//! matters, so quitting is the one thing that does stop a transfer).
//!
//! [`warning`] says what Quit would stop, from the same [`Activity`] the
//! automatic update reads; with nothing, Quit quits at once. The shell asks
//! "Quit anyway?" with that text.

use crate::autoupdate::Activity;

/// What quitting now would stop, in words for the confirmation, if anything.
pub fn warning(a: &Activity) -> Option<String> {
    let mut stops = Vec::new();
    if a.recording {
        stops.push("A take is recording here: quitting finishes it now.".to_string());
    } else if a.guests > 0 || a.native_joined {
        stops.push("A call is on here: quitting ends it for everyone in it.".to_string());
    }
    if a.syncing > 0 {
        stops.push(format!(
            "Recordings are still arriving from {} {}: they stop until Castcorder runs again.",
            a.syncing,
            if a.syncing == 1 { "device" } else { "devices" }
        ));
    }
    if a.call_window_busy {
        stops.push(
            "You are in another host's call or still sending your recordings to them: \
             they wait until Castcorder runs again."
                .to_string(),
        );
    }
    if a.owed > 0 && !a.call_window_busy {
        stops.push(format!(
            "{} {} still to send to other hosts: {} until Castcorder runs again.",
            a.owed,
            if a.owed == 1 {
                "recording is"
            } else {
                "recordings are"
            },
            if a.owed == 1 { "it waits" } else { "they wait" }
        ));
    }
    if stops.is_empty() {
        None
    } else {
        Some(stops.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> Activity {
        Activity {
            host_answered: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_quiet_app_quits_without_asking() {
        assert_eq!(warning(&quiet()), None);
        // An open window or a shown call window alone stops nothing.
        let a = Activity {
            window_shown: true,
            call_window_shown: true,
            ..quiet()
        };
        assert_eq!(warning(&a), None);
        // A stopped host has nothing to stop.
        assert_eq!(warning(&Activity::default()), None);
    }

    /// cast-4su3: recordings still arriving at this host, or still to send
    /// from this app, are named before Quit stops them.
    #[test]
    fn quitting_with_uploads_pending_asks_first() {
        let arriving = Activity {
            syncing: 2,
            ..quiet()
        };
        let w = warning(&arriving).expect("asks");
        assert!(w.contains("still arriving from 2 devices"), "{w}");
        let one = warning(&Activity {
            syncing: 1,
            ..quiet()
        })
        .unwrap();
        assert!(one.contains("from 1 device:"), "{one}");
        let sending = warning(&Activity {
            call_window_busy: true,
            ..quiet()
        })
        .expect("asks");
        assert!(sending.contains("sending your recordings"), "{sending}");
        // cast-5vyz: what the install's own outbox still owes other hosts.
        let owed = warning(&Activity { owed: 3, ..quiet() }).expect("asks");
        assert!(owed.contains("3 recordings are still to send"), "{owed}");
    }

    #[test]
    fn a_call_or_a_take_is_named_with_the_uploads() {
        let w = warning(&Activity {
            guests: 1,
            recording: true,
            syncing: 1,
            ..quiet()
        })
        .unwrap();
        assert!(w.starts_with("A take is recording here"), "{w}");
        assert!(!w.contains("A call is on"), "the take says it: {w}");
        assert!(w.contains("still arriving"), "{w}");
        let call = warning(&Activity {
            native_joined: true,
            ..quiet()
        })
        .unwrap();
        assert!(call.starts_with("A call is on here"), "{call}");
    }
}
