//! The embedding app's own update (cast-b3k): the app checks for a newer
//! signed release and downloads it in the background; the home says one is
//! ready (`GET /settings` `update_ready`) and installs it on request
//! (`POST /settings/update`, the host machine's own page only). Settings
//! can also turn on beta updates (`GET /settings` `beta_updates`,
//! `POST /settings/beta`, the host machine's own page only) where the app
//! can follow the beta track (docs/release.md, "Beta track"), and turn
//! automatic updates off and on (`GET /settings` `auto_updates`,
//! `POST /settings/auto-updates`, the host machine's own page only), and
//! check for an update now, as the tray menu can (`GET /settings`
//! `update_status`, `POST /settings/update-check`, the host machine's own
//! page only).

use std::fmt;
use std::sync::Arc;

/// What the app embedding the host tells it about its update.
#[derive(Clone)]
pub struct AppUpdate {
    /// The version downloaded and ready to install, if any.
    pub ready: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    /// Install it and restart the app: refused (with why) while a call is
    /// on, or when nothing is ready. It answers before the app restarts.
    pub install: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    /// Whether the app follows the beta track, where it can; `None` hides the
    /// choice (a development build, or an MSI install, which betas skip).
    pub beta: Option<BetaTrack>,
    /// Whether updates install by themselves once the app is quiet; `None`
    /// hides the choice.
    pub auto: Option<AutoUpdates>,
    /// Checking for an update on request; `None` hides the button.
    pub checks: Option<UpdateChecks>,
}

/// Checking for an update on request, from Settings as from the tray menu.
#[derive(Clone)]
pub struct UpdateChecks {
    /// Look for a newer release now and download it, in the background.
    pub check: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    /// What the last check found, or is doing, in words; `None` before any.
    pub status: Arc<dyn Fn() -> Option<String> + Send + Sync>,
}

impl fmt::Debug for UpdateChecks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UpdateChecks(..)")
    }
}

/// The app's choice of update track: stable releases only, or betas too.
#[derive(Clone)]
pub struct BetaTrack {
    /// Beta updates are on.
    pub on: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Turn them on or off (saved across restarts).
    pub set: Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>,
}

/// Automatic updates: on, the app installs a downloaded update by itself
/// once it is quiet (no call, nothing syncing, the window in the tray).
#[derive(Clone)]
pub struct AutoUpdates {
    /// Automatic updates are on.
    pub on: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Turn them on or off (saved across restarts).
    pub set: Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>,
}

impl fmt::Debug for AutoUpdates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AutoUpdates(..)")
    }
}

impl fmt::Debug for BetaTrack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BetaTrack(..)")
    }
}

impl fmt::Debug for AppUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AppUpdate(..)")
    }
}
