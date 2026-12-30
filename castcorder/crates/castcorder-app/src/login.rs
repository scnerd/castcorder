//! Start at login: off until the person turns it on, in the tray menu or in
//! Settings. The operating system keeps the choice (on Windows, Task Manager
//! can change it too), so both ask it rather than remember an answer. It is
//! on only when it starts this copy of the app
//! ([`castcorder_app::loginentry`]).

use tauri::AppHandle;

/// Whether the operating system starts this copy of the app at login.
pub fn on(app: &AppHandle) -> bool {
    #[cfg(windows)]
    {
        windows(app).is_ok_and(|(login, exe)| login.entries().on(&exe))
    }
    #[cfg(not(windows))]
    {
        use tauri_plugin_autostart::ManagerExt;
        app.autolaunch().is_enabled().unwrap_or(false) && starts_this(app)
    }
}

/// Windows's startup entries, and this executable's path.
#[cfg(windows)]
fn windows(
    app: &AppHandle,
) -> Result<(castcorder_app::loginentry::registry::Login, String), String> {
    let exe = tauri::utils::platform::current_exe()
        .map_err(|e| e.to_string())?
        .display()
        .to_string();
    let name = &app.package_info().name;
    Ok((
        castcorder_app::loginentry::registry::Login::new(name, &exe),
        exe,
    ))
}

/// Whether the startup file the autostart plugin keeps names this copy. A
/// file that cannot be read is taken at the plugin's word.
#[cfg(not(windows))]
fn starts_this(app: &AppHandle) -> bool {
    use tauri::Manager;
    let Ok(home) = app.path().home_dir() else {
        return true;
    };
    let name = &app.package_info().name;
    let file = if cfg!(target_os = "macos") {
        home.join(format!("Library/LaunchAgents/{name}.plist"))
    } else {
        home.join(format!(".config/autostart/{name}.desktop"))
    };
    // The path the plugin writes: the AppImage's own, or the executable's.
    #[cfg(target_os = "linux")]
    let appimage = app.env().appimage.map(std::path::PathBuf::from);
    #[cfg(not(target_os = "linux"))]
    let appimage: Option<std::path::PathBuf> = None;
    let exe = appimage.or_else(|| {
        let exe = tauri::utils::platform::current_exe().ok()?;
        if cfg!(target_os = "macos") {
            exe.canonicalize().ok()
        } else {
            Some(exe)
        }
    });
    match (std::fs::read_to_string(file), exe) {
        (Ok(text), Some(exe)) => {
            castcorder_app::loginentry::file_starts(&text, &exe.display().to_string())
        }
        _ => true,
    }
}

/// Log the other copy that login starts, if it does (Windows): that copy
/// would keep this one from hosting after the next restart.
pub fn warn_of_another(app: &AppHandle) {
    #[cfg(windows)]
    if let Ok((login, exe)) = windows(app)
        && let Some(other) = login.entries().other(&exe)
    {
        tracing::warn!(other = %other, "another copy of the app starts at login");
    }
    #[cfg(not(windows))]
    let _ = app;
}

#[cfg(windows)]
fn change(app: &AppHandle, want: bool) -> Result<(), String> {
    windows(app)?.0.set(want)
}

#[cfg(not(windows))]
fn change(app: &AppHandle, want: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let login = app.autolaunch();
    if want {
        login.enable()
    } else {
        login.disable()
    }
    .map_err(|e| format!("start at login did not change: {e}"))
}

/// Turn start at login on or off. The tray's check mark follows by itself
/// (its poll reads [`on`]): setting it here would wait for the main thread,
/// which may be waiting for the host that is asking.
pub fn set(app: &AppHandle, want: bool) -> Result<(), String> {
    if let Err(e) = change(app, want) {
        tracing::warn!(on = want, error = %e, "start at login not changed");
        return Err(e);
    }
    if on(app) != want {
        tracing::warn!(on = want, "the system kept start at login as it was");
        return Err("start at login did not change: the system kept it as it was".into());
    }
    tracing::info!(on = want, "start at login changed");
    Ok(())
}
