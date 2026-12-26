//! Start at login: off until the person turns it on, in the tray menu or in
//! Settings. The operating system keeps the choice (on Windows, Task Manager
//! can change it too), so both ask it rather than remember an answer.

use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

/// Whether the operating system starts the app at login.
pub fn on(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

/// Turn start at login on or off. The tray's check mark follows by itself
/// (its poll reads [`on`]): setting it here would wait for the main thread,
/// which may be waiting for the host that is asking.
pub fn set(app: &AppHandle, want: bool) -> Result<(), String> {
    let login = app.autolaunch();
    let changed = if want {
        login.enable()
    } else {
        login.disable()
    };
    if let Err(e) = changed {
        tracing::warn!(on = want, error = %e, "start at login not changed");
        return Err(format!("start at login did not change: {e}"));
    }
    if on(app) != want {
        tracing::warn!(on = want, "the system kept start at login as it was");
        return Err("start at login did not change: the system kept it as it was".into());
    }
    tracing::info!(on = want, "start at login changed");
    Ok(())
}
