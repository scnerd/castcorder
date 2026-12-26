//! Whether the app embedding the host starts when the person logs in: the
//! tray menu's "Start at login", which Settings has too (`GET /settings`
//! `start_at_login`, `POST /settings/start-at-login`, the host machine's own
//! page only). The operating system keeps the choice, so neither the tray nor
//! the page has a copy that could disagree with it.

use std::fmt;
use std::sync::Arc;

/// The embedding app's start at login.
#[derive(Clone)]
pub struct StartAtLogin {
    /// The operating system starts the app at login.
    pub on: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Turn it on or off; an error says why it did not change.
    pub set: Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>,
}

impl fmt::Debug for StartAtLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StartAtLogin(..)")
    }
}
