//! What tray Quit asks first (cast-4su3). Quitting stops the host and the
//! call window, so recordings still on their way to or from this computer
//! pause until the app starts again, and a call hosted here ends. Closing
//! the window never does that (it hides to the tray), so Quit is the one
//! place that asks, the way a browser page still sending asks before it
//! closes (#285).

use crate::autoupdate::Activity;

/// The confirmation's title.
pub const TITLE: &str = "Quit Castcorder?";
/// The button that quits regardless.
pub const QUIT_ANYWAY: &str = "Quit anyway";
/// The button that keeps the app running (the default).
pub const KEEP_RUNNING: &str = "Keep running";

/// What Quit should warn about, if anything: one line per thing that
/// quitting would interrupt, then what happens to it. None when nothing is
/// on and nothing is being sent, so Quit just quits.
pub fn warning(a: &Activity) -> Option<String> {
    let mut lines = Vec::new();
    if a.host_answered && (a.guests > 0 || a.recording || a.native_joined) {
        lines.push("A call is on here. Quitting ends it for everyone.".to_string());
    }
    if a.host_answered && a.syncing > 0 {
        let from = if a.syncing == 1 {
            "1 device".to_string()
        } else {
            format!("{} devices", a.syncing)
        };
        lines.push(format!(
            "Recordings from {from} are still on their way to this computer."
        ));
    }
    if a.call_window_busy {
        lines.push(
            "You are in another host's call or still sending your recordings to it.".to_string(),
        );
    }
    if lines.is_empty() {
        return None;
    }
    lines.push(String::new());
    lines.push(
        "Nothing is lost: recordings pick up where they stopped the next time \
         Castcorder runs. To keep them going now, close the window instead; \
         Castcorder keeps working from the tray."
            .to_string(),
    );
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> Activity {
        Activity {
            host_answered: true,
            ..Activity::default()
        }
    }

    #[test]
    fn an_idle_app_quits_without_asking() {
        assert_eq!(warning(&idle()), None);
        // The window being open is no reason to ask.
        let shown = Activity {
            window_shown: true,
            call_window_shown: true,
            ..idle()
        };
        assert_eq!(warning(&shown), None);
        // Neither is a host that is not running.
        assert_eq!(warning(&Activity::default()), None);
    }

    #[test]
    fn devices_still_sending_to_this_host_are_counted() {
        let one = warning(&Activity {
            syncing: 1,
            ..idle()
        })
        .expect("must ask");
        assert!(
            one.contains("Recordings from 1 device are still on their way"),
            "{one}"
        );
        let two = warning(&Activity {
            syncing: 2,
            ..idle()
        })
        .expect("must ask");
        assert!(
            two.contains("Recordings from 2 devices are still on their way"),
            "{two}"
        );
        assert!(two.contains("close the window instead"), "{two}");
    }

    #[test]
    fn this_computer_still_sending_to_another_host_asks() {
        let w = warning(&Activity {
            call_window_busy: true,
            ..idle()
        })
        .expect("must ask");
        assert!(w.contains("still sending your recordings"), "{w}");
        // Even with this computer's own host stopped.
        assert!(
            warning(&Activity {
                call_window_busy: true,
                ..Activity::default()
            })
            .is_some()
        );
    }

    #[test]
    fn a_call_hosted_here_asks() {
        for a in [
            Activity {
                guests: 1,
                ..idle()
            },
            Activity {
                recording: true,
                ..idle()
            },
            Activity {
                native_joined: true,
                ..idle()
            },
        ] {
            let w = warning(&a).unwrap_or_else(|| panic!("{a:?} must ask"));
            assert!(w.contains("A call is on here"), "{w}");
        }
    }

    #[test]
    fn every_reason_is_listed() {
        let w = warning(&Activity {
            guests: 2,
            syncing: 3,
            call_window_busy: true,
            ..idle()
        })
        .expect("must ask");
        assert!(w.contains("A call is on here"), "{w}");
        assert!(w.contains("from 3 devices"), "{w}");
        assert!(w.contains("another host's call"), "{w}");
    }

    #[test]
    fn the_text_is_ascii() {
        let w = warning(&Activity {
            guests: 1,
            syncing: 1,
            call_window_busy: true,
            ..idle()
        })
        .expect("must ask");
        assert!(w.is_ascii());
        assert!(TITLE.is_ascii() && QUIT_ANYWAY.is_ascii() && KEEP_RUNNING.is_ascii());
    }
}
