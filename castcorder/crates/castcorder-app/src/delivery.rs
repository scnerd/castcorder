//! What the app tells the install's delivery service (docs/transfers.md,
//! slice 3, cast-5vyz; the service is `castcorder_host::delivery`): every
//! host's latest call link ([`crate::remembered::links`]), the call window's
//! delegations ([`crate::install_key::load`]) and the holds.
//!
//! - While the call window is in a call, nothing is sent (until device-wide
//!   pacing, cast-5udb.3).
//! - The host the call window's page is on is left to that page until the
//!   page says it hands its items over (`outbox_ready`, cast-5udb.6): a page
//!   of an older client delivers there itself, and two deliveries of one
//!   item to one host at once must not happen.
//! - Whether a delivery is under way, for the automatic update's quiet
//!   check.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use castcorder_host::delivery::{Hold, Owed};
use castcorder_link::identity::Delegation;

/// The app's side of the service.
pub struct AppOwed {
    dir: PathBuf,
    in_call: AtomicBool,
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
            window_host: Mutex::new(None),
            hands_over: AtomicBool::new(false),
            delivering: AtomicBool::new(false),
        }
    }

    /// The call window is in a call, or no longer.
    pub fn set_in_call(&self, on: bool) {
        self.in_call.store(on, Ordering::SeqCst);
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
            all: self.in_call.load(Ordering::SeqCst),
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
        assert!(o.hold().all);
    }
}
