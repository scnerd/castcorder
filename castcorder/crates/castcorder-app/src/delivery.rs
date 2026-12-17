//! What the app tells the install's delivery service (docs/transfers.md,
//! slice 3, cast-5vyz; the service is `castcorder_host::delivery`): every
//! host's latest call link ([`crate::remembered::links`]), the call window's
//! delegations ([`crate::install_key::load`]) and the holds.
//!
//! - While a take records in the call window, nothing is sent to any host
//!   (T5.1); while it is in a call, the service sends at the pace its page
//!   reports for the link (`upload_pace`, its share), or slowly when it has
//!   not said lately (T6; cast-5udb.3).
//! - The host the call window's page is on is left to that page until the
//!   page says it hands its items over (`outbox_ready`, cast-5udb.6): a page
//!   of an older client delivers there itself, and two deliveries of one
//!   item to one host at once must not happen.
//! - Whether a delivery is under way, for the automatic update's quiet
//!   check.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use castcorder_host::delivery::{Hold, Owed};
use castcorder_link::identity::Delegation;

/// The slowest the service sends in a call: 12 KB/s, half the page's own
/// floor (its share).
pub const MIN_PACE: u64 = 12 * 1024;
/// The fastest it sends in a call: half the page's ceiling.
pub const MAX_PACE: u64 = 512 * 1024;
/// A reported pace older than this is not trusted; the service falls back
/// to [`MIN_PACE`].
const PACE_FRESH: std::time::Duration = std::time::Duration::from_secs(5);

/// The app's side of the service.
pub struct AppOwed {
    dir: PathBuf,
    in_call: AtomicBool,
    recording: AtomicBool,
    /// The pace the call window's page reported last (bytes/s), and when.
    pace: Mutex<Option<(u64, Instant)>>,
    window_host: Mutex<Option<String>>,
    hands_over: AtomicBool,
    delivering: AtomicBool,
}

impl AppOwed {
    /// For the app data folder `dir`.
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            in_call: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            pace: Mutex::new(None),
            window_host: Mutex::new(None),
            hands_over: AtomicBool::new(false),
            delivering: AtomicBool::new(false),
        }
    }

    /// The call window is in a call, or no longer.
    pub fn set_in_call(&self, on: bool) {
        self.in_call.store(on, Ordering::SeqCst);
    }

    /// A take records in the call window, or no longer.
    pub fn set_recording(&self, on: bool) {
        self.recording.store(on, Ordering::SeqCst);
    }

    /// The call window's page measured the link: the service may send
    /// `rate` bytes per second while in the call.
    pub fn set_pace(&self, rate: f64) {
        if let Ok(mut p) = self.pace.lock() {
            *p = Some((rate.clamp(0.0, MAX_PACE as f64) as u64, Instant::now()));
        }
    }

    fn pace_at(&self, now: Instant) -> Option<u64> {
        if !self.in_call.load(Ordering::SeqCst) {
            return None;
        }
        let reported = self.pace.lock().ok().and_then(|p| *p);
        Some(match reported {
            Some((rate, at)) if now.duration_since(at) <= PACE_FRESH => rate.max(MIN_PACE),
            _ => MIN_PACE,
        })
    }

    /// The call window shows `url` (`None`: it is gone): a call link's host
    /// is left to it until its page hands over.
    pub fn set_window_url(&self, url: Option<&str>) {
        self.hands_over.store(false, Ordering::SeqCst);
        let host = url
            .and_then(|u| castcorder_link::CallLink::parse(u).ok())
            .map(|l| l.host.short());
        if let Ok(mut h) = self.window_host.lock() {
            *h = host;
        }
    }

    /// The call window's page hands what it records over to the install
    /// and delivers nothing itself outside a call.
    pub fn window_hands_over(&self) {
        self.hands_over.store(true, Ordering::SeqCst);
    }

    /// A delivery is under way.
    pub fn is_delivering(&self) -> bool {
        self.delivering.load(Ordering::SeqCst)
    }
}

impl Owed for AppOwed {
    fn links(&self) -> Vec<String> {
        crate::remembered::links(&self.dir)
    }

    fn delegations(&self) -> Vec<Delegation> {
        crate::install_key::load(&self.dir).into_values().collect()
    }

    fn hold(&self) -> Hold {
        Hold {
            all: self.recording.load(Ordering::SeqCst),
            pace: self.pace_at(Instant::now()),
            host: if self.hands_over.load(Ordering::SeqCst) {
                None
            } else {
                self.window_host.lock().ok().and_then(|h| h.clone())
            },
        }
    }

    fn delivering(&self, on: bool) {
        self.delivering.store(on, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_s_host_and_its_calls_are_held() {
        let o = AppOwed::new(Path::new("/nonexistent"));
        assert_eq!(o.hold(), Hold::default());
        let link = castcorder_link::CallLink {
            host: castcorder_link::HostKey::from_secret([7; 32]).id(),
            secret: castcorder_link::CallSecret([5; 16]),
        };
        o.set_window_url(Some(&link.url("https://rv.example.org", "1")));
        assert_eq!(o.hold().host, Some(link.host.short()));
        // cast-5udb.6: once its page hands over, that host is the service's.
        o.window_hands_over();
        assert_eq!(o.hold().host, None);
        // A new page starts out delivering itself again.
        o.set_window_url(Some(&link.url("https://rv.example.org", "1")));
        assert_eq!(o.hold().host, Some(link.host.short()));
        o.set_window_url(Some("https://10.0.0.2:27800/?room=show"));
        assert_eq!(o.hold().host, None, "a LAN page names no call link host");
        o.set_in_call(true);
        assert!(!o.hold().all, "a call alone holds nothing");
        o.set_recording(true);
        assert!(o.hold().all, "a take holds everything");
    }

    /// cast-5udb.3: in a call the service is paced: at what the page last
    /// measured, slowly when that is stale or missing; unpaced out of one.
    // transfers: T6
    #[test]
    fn in_a_call_the_service_sends_at_the_page_s_pace() {
        let o = AppOwed::new(Path::new("/nonexistent"));
        assert_eq!(o.hold().pace, None);
        o.set_in_call(true);
        assert_eq!(o.hold().pace, Some(MIN_PACE), "no word from the page yet");
        o.set_pace(200_000.0);
        assert_eq!(o.hold().pace, Some(200_000));
        assert_eq!(
            o.pace_at(Instant::now() + std::time::Duration::from_secs(6)),
            Some(MIN_PACE),
            "a stale pace is not trusted"
        );
        o.set_pace(1e9);
        assert_eq!(o.hold().pace, Some(MAX_PACE));
        o.set_in_call(false);
        assert_eq!(o.hold().pace, None);
    }
}
