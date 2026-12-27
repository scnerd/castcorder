//! Automatic updates (docs/release.md, "Updates"): with them on (the
//! default), the app looks for a newer release in the background, downloads
//! it, and installs it by itself once the app has been quiet for [`QUIET`]:
//! no call hosted here or joined elsewhere, no recordings on their way in or
//! out, and the window in the tray. It then restarts into the new version in
//! the tray, as it was. Until then the home and the tray offer "Restart to
//! update", and Quit installs it. With them off, the app looks only when
//! asked (the tray's "Check for updates"); what that downloads installs on
//! Quit or on request, as before.
//!
//! The choice is saved in the app's data folder ([`FILE`]), beside the update
//! track ([`crate::track`]), which it respects: betas only reach a copy that
//! turned them on.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The file in the app's data folder; it holds `off` while automatic updates
/// are off.
pub const FILE: &str = "auto-update";

/// The marker an automatic update leaves so the new version starts in the
/// tray, as the old one was ([`start_hidden_once`]).
pub const START_HIDDEN: &str = "start-hidden-once";

/// How long the app must stay quiet before an update installs by itself: a
/// guest dropping out and rejoining, or a host between two calls, is not
/// "done".
pub const QUIET: Duration = Duration::from_secs(10 * 60);

/// How often the app asks whether it is quiet while an update waits.
pub const POLL: Duration = Duration::from_secs(30);

/// Whether automatic updates are on (on unless turned off).
pub fn on(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(FILE)).map_or(true, |t| t.trim() != "off")
}

/// Save the choice.
pub fn save(dir: &Path, on: bool) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, if on { "on\n" } else { "off\n" })?;
    std::fs::rename(tmp, dir.join(FILE))
}

/// How old a [`START_HIDDEN`] marker may be: one left by a restart that
/// never happened must not hide the window from a start days later.
pub const START_HIDDEN_FOR: Duration = Duration::from_secs(10 * 60);

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Leave the marker that starts the next run (within [`START_HIDDEN_FOR`])
/// in the tray.
pub fn mark_start_hidden(dir: &Path, now: SystemTime) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(START_HIDDEN), unix_secs(now).to_string())
}

/// Whether this run starts in the tray because an automatic update just
/// restarted it; takes the marker, so only the one run does.
pub fn start_hidden_once(dir: &Path, now: SystemTime) -> bool {
    let path = dir.join(START_HIDDEN);
    let Ok(at) = std::fs::read_to_string(&path) else {
        return false;
    };
    let _ = std::fs::remove_file(&path);
    at.trim()
        .parse::<u64>()
        .is_ok_and(|at| unix_secs(now).saturating_sub(at) <= START_HIDDEN_FOR.as_secs())
}

/// What the app is doing, as far as an automatic update cares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    /// The host is running and answered (`false`: stopped, moving its
    /// folder, or too busy to answer).
    pub host_answered: bool,
    /// Guests in the call hosted here.
    pub guests: usize,
    /// A take records here.
    pub recording: bool,
    /// Guests' recordings still on their way to this host's library.
    pub syncing: usize,
    /// The host machine's own microphone is in its call.
    pub native_joined: bool,
    /// The call window (another host's call) is on screen.
    pub call_window_shown: bool,
    /// The call window says it is in a call or still sending recordings.
    pub call_window_busy: bool,
    /// The app's own window is on screen (not in the tray or minimized).
    pub window_shown: bool,
    /// The install's delivery service is sending to a host now (cast-5vyz).
    pub delivering: bool,
    /// Items the install's outbox still owes other hosts.
    pub owed: usize,
}

impl Activity {
    /// Whether the person here is in a call, or a call is on here (assumed
    /// while the host does not answer).
    pub fn in_call(&self) -> bool {
        !self.host_answered
            || self.guests > 0
            || self.recording
            || self.native_joined
            || self.call_window_busy
    }
}

/// Why an update may not install by itself now, if it may not.
pub fn blocker(a: &Activity) -> Option<&'static str> {
    if !a.host_answered {
        Some("the host is not running")
    } else if a.guests > 0 || a.recording || a.native_joined {
        Some("a call is on here")
    } else if a.syncing > 0 {
        Some("recordings are still arriving")
    } else if a.delivering {
        Some("recordings are being sent to another host")
    } else if a.call_window_busy || a.call_window_shown {
        Some("you are in a call or sending recordings")
    } else if a.window_shown {
        Some("the window is open")
    } else {
        None
    }
}

/// Counts how long the app has been quiet without a break.
#[derive(Debug, Default)]
pub struct Quiet {
    since: Option<Instant>,
}

impl Quiet {
    /// Note whether the app is quiet `now`; true once it has been, without a
    /// break, for at least `QUIET`.
    pub fn observe(&mut self, now: Instant, quiet: bool) -> bool {
        if !quiet {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        now.duration_since(since) >= QUIET
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("castcorder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn automatic_updates_are_on_until_turned_off() {
        let dir = scratch("auto-update");
        assert!(on(&dir), "on by default");
        save(&dir, false).unwrap();
        assert!(!on(&dir));
        save(&dir, true).unwrap();
        assert!(on(&dir));
        std::fs::write(dir.join(FILE), "garbage").unwrap();
        assert!(on(&dir), "unreadable is the default");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_restart_starts_hidden_once() {
        let dir = scratch("start-hidden");
        let now = SystemTime::now();
        assert!(!start_hidden_once(&dir, now));
        mark_start_hidden(&dir, now).unwrap();
        assert!(start_hidden_once(&dir, now + Duration::from_secs(30)));
        assert!(!start_hidden_once(&dir, now), "only the next run");
        // A restart that never happened: a start much later shows the window.
        mark_start_hidden(&dir, now).unwrap();
        assert!(!start_hidden_once(&dir, now + START_HIDDEN_FOR * 3));
        assert!(!dir.join(START_HIDDEN).exists(), "the stale marker is gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn idle() -> Activity {
        Activity {
            host_answered: true,
            ..Activity::default()
        }
    }

    #[test]
    fn only_a_quiet_app_in_the_tray_updates_by_itself() {
        assert_eq!(blocker(&idle()), None);
        let busy = [
            Activity {
                host_answered: false,
                ..idle()
            },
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
            Activity {
                syncing: 2,
                ..idle()
            },
            Activity {
                call_window_shown: true,
                ..idle()
            },
            Activity {
                call_window_busy: true,
                ..idle()
            },
            Activity {
                window_shown: true,
                ..idle()
            },
            Activity {
                delivering: true,
                ..idle()
            },
        ];
        for a in busy {
            assert!(blocker(&a).is_some(), "{a:?} must wait");
        }
        // Items owed to a host that is offline do not hold an update off
        // for ever: only a delivery under way does (T14).
        assert_eq!(blocker(&Activity { owed: 4, ..idle() }), None);
    }

    #[test]
    fn being_in_a_call_is_told_from_an_open_window() {
        assert!(!idle().in_call());
        let shown = Activity {
            window_shown: true,
            syncing: 1,
            ..idle()
        };
        assert!(!shown.in_call());
        let joined = Activity {
            call_window_busy: true,
            ..idle()
        };
        let hosting = Activity {
            guests: 1,
            ..idle()
        };
        assert!(joined.in_call() && hosting.in_call());
    }

    #[test]
    fn quiet_must_last_without_a_break() {
        let t0 = Instant::now();
        let mut q = Quiet::default();
        assert!(!q.observe(t0, true));
        assert!(!q.observe(t0 + QUIET / 2, true));
        // A guest joins for a moment: the count starts over.
        assert!(!q.observe(t0 + QUIET / 2 + Duration::from_secs(1), false));
        assert!(!q.observe(t0 + QUIET, true));
        assert!(!q.observe(t0 + QUIET + QUIET / 2, true));
        assert!(q.observe(t0 + QUIET * 2, true));
    }
}
