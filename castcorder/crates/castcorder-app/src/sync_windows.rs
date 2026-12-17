//! Hidden sync windows (cast-5vyz): one per host the app's call window owes
//! files to but no longer shows. The call window is a single page, so it
//! delivers to one host at a time: opening host B's link in it used to
//! unload host A's page and hold A's files until A's link was opened again,
//! and at start only the last link reopened. Now:
//!
//! - At start the newest remembered link reopens in the call window, as
//!   before, and every other remembered host gets a hidden sync window on its
//!   link ([`SyncWindows::at_start`]).
//! - When the call window moves to another host (a `castcorder://` link, or
//!   the page itself going to another host's room), the host it leaves gets a
//!   sync window, and the host it arrives at loses its own: its page in the
//!   call window takes over ([`SyncWindows::call_moved`]).
//! - Each page reports whether it is busy (in a call, or files still to
//!   send) and, from pages that know it, whether its outbox was listed yet
//!   (`checked`). A sync window closes once it has nothing to send: it said
//!   busy and then idle, or idle after its outbox was listed
//!   ([`SyncWindows::report`]). A page too old to report keeps its window
//!   until the app quits, since nothing tells the app it is done.
//!
//! This holds the decisions only; the Tauri shell makes and closes the
//! windows.
//!
//! Not yet: pacing and the recording hold are still decided per page, so a
//! sync window's upload to host A is neither paced nor held while the call
//! window is in host B's live call or records there (docs/transfers.md).
//! This is the one place that knows every sync window: the hook for that is
//! [`SyncWindows::call_report`] (the call window's state, here only `busy`)
//! plus [`SyncWindows::labels`] (whom to tell).

use std::collections::BTreeMap;

use crate::remembered::Remembered;

/// Label prefix of a sync window; the host id follows.
pub const PREFIX: &str = "sync-";

/// The label of `host`'s sync window.
pub fn label(host: &str) -> String {
    format!("{PREFIX}{host}")
}

/// Whether `label` is a sync window's.
pub fn is_sync_label(label: &str) -> bool {
    label.starts_with(PREFIX) && label.len() > PREFIX.len()
}

/// What the shell does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Make a hidden sync window on a host's call link.
    Open {
        /// The window's label ([`label`]).
        label: String,
        /// The https call link.
        url: String,
    },
    /// Close a sync window.
    Close {
        /// The window's label.
        label: String,
    },
}

#[derive(Clone, Debug, Default)]
struct Window {
    /// The page said it was busy at least once.
    was_busy: bool,
    /// Its last report: busy.
    busy: bool,
}

/// The sync windows and the host the call window shows.
#[derive(Debug, Default)]
pub struct SyncWindows {
    /// Open sync windows, by host.
    open: BTreeMap<String, Window>,
    /// The host the call window shows, and its page's URL.
    call: Option<Remembered>,
    /// The call window's last report: busy.
    call_busy: bool,
}

impl SyncWindows {
    /// At start: the call window shows `call` (the newest remembered link,
    /// if any); every other remembered host gets a sync window.
    pub fn at_start(&mut self, remembered: &[Remembered], call: Option<&Remembered>) -> Vec<Act> {
        self.call = call.cloned();
        let mut acts = Vec::new();
        for r in remembered {
            if Some(&r.host) == self.call.as_ref().map(|c| &c.host) {
                continue;
            }
            acts.extend(self.open_for(r));
        }
        acts
    }

    /// The call window now shows `to` (a call page of a host). The host it
    /// showed before gets a sync window; `to`'s own sync window closes.
    /// Nothing changes while it stays on the same host.
    pub fn call_moved(&mut self, to: Remembered) -> Vec<Act> {
        let mut acts = Vec::new();
        let from = self.call.replace(to.clone());
        if from.as_ref().is_some_and(|f| f.host == to.host) {
            return acts;
        }
        if self.open.remove(&to.host).is_some() {
            acts.push(Act::Close {
                label: label(&to.host),
            });
        }
        if let Some(from) = from {
            // Its page is gone (the window was navigated): it reports again
            // from the new page.
            self.call_busy = false;
            acts.extend(self.open_for(&from));
        }
        acts
    }

    /// The call window's page reported.
    pub fn call_report(&mut self, busy: bool) {
        self.call_busy = busy;
    }

    /// A sync window's page reported: close it once it has nothing to send.
    /// `checked` is `None` from a page that does not say.
    pub fn report(&mut self, label_: &str, busy: bool, checked: Option<bool>) -> Vec<Act> {
        let Some(host) = label_.strip_prefix(PREFIX) else {
            return Vec::new();
        };
        let Some(w) = self.open.get_mut(host) else {
            return Vec::new();
        };
        w.busy = busy;
        w.was_busy |= busy;
        if !busy && (w.was_busy || checked == Some(true)) {
            self.open.remove(host);
            return vec![Act::Close {
                label: label_.to_string(),
            }];
        }
        Vec::new()
    }

    /// A sync window went away (closed by the app or by the OS).
    pub fn gone(&mut self, label_: &str) {
        if let Some(host) = label_.strip_prefix(PREFIX) {
            self.open.remove(host);
        }
    }

    /// Whether any page (the call window's or a sync window's) is in a call
    /// or still sending: an automatic update waits.
    pub fn busy(&self) -> bool {
        self.call_busy || self.open.values().any(|w| w.busy)
    }

    /// The host the call window shows.
    pub fn call_host(&self) -> Option<&str> {
        self.call.as_ref().map(|c| c.host.as_str())
    }

    /// Open sync windows' labels.
    pub fn labels(&self) -> Vec<String> {
        self.open.keys().map(|h| label(h)).collect()
    }

    fn open_for(&mut self, r: &Remembered) -> Option<Act> {
        if self.open.contains_key(&r.host) {
            return None;
        }
        self.open.insert(r.host.clone(), Window::default());
        Some(Act::Open {
            label: label(&r.host),
            url: r.url.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(host: &str) -> Remembered {
        Remembered {
            host: host.into(),
            url: format!("https://rv.example.org/v/1/#{host}.secret"),
        }
    }

    fn open(host: &str) -> Act {
        Act::Open {
            label: label(host),
            url: r(host).url,
        }
    }

    fn close(host: &str) -> Act {
        Act::Close { label: label(host) }
    }

    /// cast-5vyz: after a restart every remembered host is synced, not only
    /// the last one the call window reopens.
    #[test]
    fn at_start_every_host_but_the_call_window_s_gets_a_sync_window() {
        let mut s = SyncWindows::default();
        let all = [r("b"), r("a"), r("c")];
        let acts = s.at_start(&all, Some(&all[0]));
        assert_eq!(acts, vec![open("a"), open("c")]);
        assert_eq!(s.call_host(), Some("b"));
        assert_eq!(s.labels(), vec![label("a"), label("c")]);
        // Nothing remembered: nothing to do.
        assert!(SyncWindows::default().at_start(&[], None).is_empty());
    }

    /// cast-5vyz: opening host B's link in the call window keeps host A's
    /// files moving in a sync window of A's own.
    #[test]
    fn moving_the_call_window_to_another_host_keeps_syncing_the_one_it_left() {
        let mut s = SyncWindows::default();
        assert!(s.call_moved(r("a")).is_empty(), "first link: nothing left");
        s.call_report(true);
        assert!(s.busy());
        assert_eq!(s.call_moved(r("b")), vec![open("a")]);
        assert!(!s.busy(), "the new page reports for itself");
        // Back to A: its sync window gives way to the call window, and B's
        // page gets one.
        assert_eq!(s.call_moved(r("a")), vec![close("a"), open("b")]);
        // The same host again (another room of it, a reload): nothing.
        assert!(s.call_moved(r("a")).is_empty());
    }

    #[test]
    fn a_sync_window_closes_once_it_has_nothing_to_send() {
        let mut s = SyncWindows::default();
        s.at_start(&[r("b"), r("a")], Some(&r("b")));
        let a = label("a");
        // Loaded, outbox not listed yet: stays.
        assert!(s.report(&a, false, Some(false)).is_empty());
        assert!(s.report(&a, true, Some(true)).is_empty());
        assert!(s.busy(), "an update waits while it sends");
        assert_eq!(s.report(&a, false, Some(true)), vec![close("a")]);
        assert!(!s.busy());
        assert!(s.labels().is_empty());
        // A late report from the closed window does nothing.
        assert!(s.report(&a, false, Some(true)).is_empty());
    }

    #[test]
    fn a_sync_window_with_nothing_owed_closes_after_its_outbox_is_listed() {
        let mut s = SyncWindows::default();
        s.at_start(&[r("b"), r("a")], Some(&r("b")));
        assert_eq!(s.report(&label("a"), false, Some(true)), vec![close("a")]);
    }

    #[test]
    fn a_page_that_does_not_say_closes_only_after_it_was_busy() {
        let mut s = SyncWindows::default();
        s.at_start(&[r("b"), r("a")], Some(&r("b")));
        let a = label("a");
        assert!(
            s.report(&a, false, None).is_empty(),
            "may not have listed yet"
        );
        assert!(s.report(&a, true, None).is_empty());
        assert_eq!(s.report(&a, false, None), vec![close("a")]);
    }

    #[test]
    fn labels_are_told_apart() {
        assert!(is_sync_label(&label("abc")));
        assert!(!is_sync_label("sync-"));
        assert!(!is_sync_label("call"));
        assert!(!is_sync_label("main"));
        let mut s = SyncWindows::default();
        assert!(s.report("call", false, Some(true)).is_empty());
        s.at_start(&[r("a")], None);
        s.gone(&label("a"));
        assert!(s.labels().is_empty());
    }
}
