//! `castcorder-app`: the desktop shell (Tauri 2). It starts the host in this
//! process ([`castcorder_app::host_control`]) and shows its producer page in
//! the window, where the person at the host joins the call explicitly.
//! Closing the window hides it to the tray; the host keeps serving the call
//! until Quit in the tray menu, which finishes the open files and stops it.
//! "Start at login" in the tray menu is off until turned on there. The tray
//! lists every room with its own "Copy call link"; replacing a link is in the
//! room's menu on the home, which asks first (cast-7jv).
//! `castcorder://` links (at startup, or handed over by a second launch) open
//! the https call link in a call window. Closing that window leaves the call
//! and hides it, so its page goes on delivering the recordings over a
//! sync-only connection; every host's link is remembered, the last reopens
//! hidden at the next start (at login too) and every other host gets a
//! hidden sync window, so each host's files go (cast-5vyz).
//!
//! Usage: `castcorder-app [host flags] [--hidden] [--smoke] [--no-register]
//! [castcorder://LINK]`; the host flags are `castcorder-host`'s. `--smoke`
//! starts on a throwaway library and OS-picked loopback ports, waits for the
//! hidden window to load the producer page, prints `APP_READY`, then stops
//! the host and exits (exit code 1 if that takes over a minute).
//! `castcorder-app --smoke-gst` only checks GStreamer (see `smoke_gst`); an
//! installer's bundled GStreamer is found beside the executable.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::Duration;

mod updates;

use castcorder_app::AppArgs;
use castcorder_app::host_control::{
    Badge, HostControl, TrayRoom, bridge_allows, busy_report_allows, tray_badge, tray_room_label,
    tray_room_of, tray_text,
};
use castcorder_app::sync_windows::{self, Act, SyncWindows};
use castcorder_app::{deeplink, external, remembered};
use tauri::ipc::CapabilityBuilder;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::{
    AppHandle, Manager, RunEvent, State, Webview, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_deep_link::DeepLinkExt;

/// The window with the host's producer page.
const MAIN: &str = "main";
/// The window with a call joined through a call link.
const CALL: &str = "call";

/// What the shell keeps in Tauri's state.
struct Shell {
    host: Arc<HostControl>,
    smoke: bool,
    /// The host the call window shows, the hidden sync windows of the hosts
    /// it left (cast-5vyz), and whether their pages are busy ([`call_busy`]):
    /// an automatic update waits while any is.
    sync: std::sync::Mutex<SyncWindows>,
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--smoke-gst") {
        std::process::exit(smoke_gst());
    }
    if std::env::args().nth(1).as_deref() == Some("--smoke-whisper") {
        std::process::exit(smoke_whisper());
    }
    let mut args = AppArgs::parse(std::env::args().skip(1)).unwrap_or_else(|e| {
        eprintln!("castcorder-app: {e}");
        eprintln!(
            "usage: castcorder-app {} {}",
            castcorder_host::USAGE,
            castcorder_app::USAGE
        );
        std::process::exit(2);
    });
    if args.smoke {
        smoke_dist(&mut args);
        // The smoke run never hangs a CI job.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(60));
            eprintln!("castcorder-app: smoke run timed out");
            std::process::exit(1);
        });
    }
    let host = Arc::new(HostControl::new(args.config.clone()));
    // A smoke run's throwaway library goes when the app exits.
    let scratch = args.smoke.then(|| args.config.library.clone());
    let mut builder = tauri::Builder::default();
    if !args.smoke {
        // First, so a second launch (a clicked castcorder:// link) is handed to
        // this process instead of starting a second host on the same ports.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            show(app, MAIN);
        }));
    }
    let app = builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .manage(Shell {
            host: host.clone(),
            smoke: args.smoke,
            sync: Default::default(),
        })
        .invoke_handler(tauri::generate_handler![
            contact_code,
            contact_add,
            joined_rooms_save,
            show_home,
            call_busy
        ])
        .setup(move |app| {
            if !args.smoke {
                updates::register(app.handle());
            }
            setup(app.handle(), &args);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing hides to the tray; the host keeps serving the call.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == MAIN
            {
                api.prevent_close();
                let _ = window.hide();
            }
            // Closing a call window leaves the call (as its Leave button
            // does) and hides it: its page goes on delivering the recordings
            // over a sync-only connection from the tray.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == CALL
                && let Some(w) = window.app_handle().get_webview_window(CALL)
            {
                api.prevent_close();
                let _ = w.eval("document.getElementById('leave')?.click()");
                let _ = w.hide();
            }
            if let WindowEvent::Destroyed = event
                && sync_windows::is_sync_label(window.label())
            {
                sync_state(window.app_handle()).gone(window.label());
            }
        })
        .on_page_load(|webview, payload| {
            // The call window on a host's call page, whichever way it got
            // there (a link, Rejoin of another host's room, a reload).
            if webview.label() == CALL && payload.event() == PageLoadEvent::Finished {
                call_shows(webview.app_handle(), payload.url().as_str());
            }
            if webview.label() == MAIN
                && payload.event() == PageLoadEvent::Finished
                && webview.state::<Shell>().smoke
            {
                // Ready only once the window shows the running host's page.
                let host = webview.state::<Shell>().host.status();
                let url = payload.url();
                let ours = host.is_some_and(|h| {
                    url.scheme() == "http" && url.port() == Some(h.http_addr.port())
                });
                if !ours {
                    eprintln!("castcorder-app: smoke run loaded {url}, not the host's page");
                    std::process::exit(1);
                }
                // The tray's status snapshot answers: nobody is in the call.
                match webview.state::<Shell>().host.live_status() {
                    Some(live) if live.guests == 0 && live.recording.is_none() => {
                        println!("APP_STATUS {}", tray_text(&live));
                    }
                    other => {
                        eprintln!("castcorder-app: smoke run got status {other:?}");
                        std::process::exit(1);
                    }
                }
                println!("APP_READY url={url}");
                quit(webview.app_handle());
            }
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            eprintln!("castcorder-app: {e}");
            std::process::exit(1);
        });
    app.run(move |_app, event| {
        if let RunEvent::Exit = event {
            host.stop();
            if let Some(dir) = &scratch {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    });
}

/// `--smoke-gst`: GStreamer initialises and every element native capture
/// needs is found. Prints `GST_ELEMENT <name> <plugin file>` or
/// `GST_MISSING <name>` per element, then `GST_OK`; exit code 1 if a required
/// element is missing or the build has no native capture.
/// `castcorder-app --smoke-whisper`: load the bundled transcription model that
/// suits this machine (the CPU one where there is no usable GPU or Vulkan
/// driver) and print `WHISPER_OK <model>`.
fn smoke_whisper() -> i32 {
    let Some(models) = castcorder_app::default_models() else {
        eprintln!("castcorder-app: no transcription models found");
        return 1;
    };
    match castcorder_host::transcribe_check(&models) {
        Ok(model) => {
            println!("WHISPER_OK {model}");
            0
        }
        Err(e) => {
            eprintln!("castcorder-app: transcription: {e}");
            1
        }
    }
}

fn smoke_gst() -> i32 {
    let elements = match castcorder_host::native_capture_check() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("castcorder-app: GStreamer: {e}");
            return 1;
        }
    };
    let mut ok = true;
    for e in &elements {
        match &e.plugin {
            Some(p) => println!("GST_ELEMENT {} {}", e.name, p.display()),
            None => {
                let optional = if e.required { "" } else { " (optional)" };
                println!("GST_MISSING {}{optional}", e.name);
                ok &= !e.required;
            }
        }
    }
    if ok {
        println!("GST_OK");
        0
    } else {
        1
    }
}

/// A smoke run without a client build serves a stand-in page from its
/// throwaway library.
fn smoke_dist(args: &mut AppArgs) {
    if args.config.dist.join("index.html").exists() {
        return;
    }
    let dist = args.config.library.join("dist");
    if std::fs::create_dir_all(&dist)
        .and_then(|()| {
            std::fs::write(
                dist.join("index.html"),
                "<!doctype html><title>Castcorder smoke</title>",
            )
        })
        .is_ok()
    {
        args.config.dist = dist;
    }
}

fn setup(app: &AppHandle, args: &AppArgs) {
    let shell = app.state::<Shell>();
    // The recordings folder Settings moved the library to (cast-hs4), unless
    // `--library` names one; and Settings may move it again.
    if !args.smoke
        && let Some(dir) = data_dir(app)
    {
        if args.config.library == castcorder_host::default_library()
            && let Some(moved) = castcorder_app::host_control::moved_library(&dir)
        {
            shell.host.use_library(moved);
        }
        shell.host.allow_moving(move |library, result| match result {
            Ok(how) => match castcorder_app::host_control::save_moved_library(&dir, library) {
                Ok(()) => tracing::info!(library = %library.display(), ?how, "recordings folder saved"),
                Err(e) => tracing::error!(error = %e, "where the recordings folder moved was not saved"),
            },
            Err(e) => tracing::warn!(error = %e, "recordings folder not moved"),
        });
    }
    // The home offers a downloaded update (cast-b3k).
    if updates::configured(app) {
        let (a, b) = (app.clone(), app.clone());
        shell.host.allow_updating(
            move || updates::ready(&a),
            move || updates::restart_into_update(&b),
        );
        // Automatic updates, on unless turned off (docs/release.md).
        let (a, b) = (app.clone(), app.clone());
        shell.host.allow_auto_updates(
            move || updates::auto_on(&a),
            move |on| updates::set_auto(&b, on),
        );
        // Beta updates, where this copy can take them (docs/release.md).
        if updates::beta_available(app) {
            let (a, b) = (app.clone(), app.clone());
            shell.host.allow_beta_updates(
                move || updates::beta_on(&a),
                move |on| updates::set_beta(&b, on),
            );
        }
    }
    let url = match shell.host.start() {
        Ok(status) => {
            tracing::info!(room = %status.room, producer = %status.producer_url, "app host running");
            println!(
                "HOST_READY http={}",
                status.producer_url.trim_end_matches('/')
            );
            bridge(app, &shell.host);
            WebviewUrl::External(status.producer_url.parse().expect("producer url"))
        }
        Err(e) => {
            eprintln!("castcorder-app: the host could not start: {e}");
            if args.smoke {
                std::process::exit(1);
            }
            WebviewUrl::App(format!("index.html?error={}", query_escape(&e)).into())
        }
    };
    // An automatic update restarts into the tray, where the app was.
    let hidden = args.hidden
        || (!args.smoke
            && data_dir(app).is_some_and(|d| {
                castcorder_app::autoupdate::start_hidden_once(&d, std::time::SystemTime::now())
            }));
    let nav = app.clone();
    let window = WebviewWindowBuilder::new(app, MAIN, url)
        // The home's castcorder:// links (Rooms you joined) open here, not in the OS.
        .on_navigation(move |u| {
            if u.scheme().eq_ignore_ascii_case(deeplink::SCHEME) {
                open_link(&nav, u.as_str());
                return false;
            }
            // Only this host's own pages (and the app's error page) load
            // here: nothing a link or a contact sends may replace the home.
            let ok = u.scheme() == "tauri"
                || u.as_str().starts_with("http://tauri.localhost")
                || u.as_str().starts_with("https://tauri.localhost")
                || nav.state::<Shell>().host.page_allowed(u.as_str());
            if !ok {
                tracing::warn!(url = %u, "navigation refused: not this host or its rendezvous");
            }
            ok
        })
        // The home's "Report a bug" link and links in a call's chat open in
        // the system browser, never in this window.
        .on_new_window(|u, _| new_window(u))
        .title("Castcorder")
        .inner_size(1100.0, 760.0)
        .visible(!hidden)
        .build();
    if let Err(e) = window {
        eprintln!("castcorder-app: no window: {e}");
    }
    if let Err(e) = tray(app, args.smoke) {
        tracing::warn!(error = %e, "no tray icon: close the window to quit");
    }
    if !args.no_register {
        // Installers will register the scheme; until then the app registers
        // itself (per user) for castcorder:// links.
        #[cfg(any(windows, target_os = "linux"))]
        if let Err(e) = app.deep_link().register_all() {
            tracing::warn!(error = %e, "castcorder:// links not registered");
        }
    }
    let handle = app.clone();
    app.deep_link().on_open_url(move |event| {
        for url in event.urls() {
            open_link(&handle, url.as_str());
        }
    });
    let all = match data_dir(app) {
        Some(d) if !args.smoke => remembered::recall_all(&d),
        _ => Vec::new(),
    };
    let call = if let Some(link) = &args.link {
        open_link(app, link);
        remembered::host_of(link)
            .zip(deeplink::call_link(link).ok())
            .map(|(host, url)| remembered::Remembered { host, url })
    } else if let Some(last) = all.first() {
        // The last call's page, hidden: it delivers what its outbox still
        // holds (at login too), without joining.
        tracing::info!("reopening the last call link hidden, to finish syncing");
        call_window(app, &last.url, false);
        Some(last.clone())
    } else {
        None
    };
    // Every other host this app has called: a hidden sync window each, so
    // files owed to an earlier host go too (cast-5vyz).
    let acts = sync_state(app).at_start(&all, call.as_ref());
    if !acts.is_empty() {
        tracing::info!(
            hosts = acts.len(),
            "checking what earlier hosts are still owed"
        );
    }
    apply(app, acts);
}

/// The sync windows' state.
fn sync_state(app: &AppHandle) -> std::sync::MutexGuard<'_, SyncWindows> {
    let shell: &Shell = app.state::<Shell>().inner();
    shell.sync.lock().unwrap_or_else(|e| e.into_inner())
}

/// The app's data folder (the last call link is kept there).
fn data_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_data_dir().ok()
}

fn tray(app: &AppHandle, smoke: bool) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Castcorder", true, None::<&str>)?;
    // Never read or written in a smoke run: it is per-user OS state.
    let at_login = !smoke && app.autolaunch().is_enabled().unwrap_or(false);
    let login = CheckMenuItem::with_id(
        app,
        "login",
        "Start at login",
        !smoke,
        at_login,
        None::<&str>,
    )?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit (stop hosting)", true, None::<&str>)?;
    let status_item = MenuItem::with_id(app, "status", "Starting", false, None::<&str>)?;
    // One "Copy call link" per room (cast-7jv); filled by the poll below.
    let rooms_menu = Submenu::with_id(app, "rooms", "Rooms", true)?;
    let folder = MenuItem::with_id(
        app,
        "open_folder",
        "Open recordings folder",
        true,
        None::<&str>,
    )?;
    let report = MenuItem::with_id(app, "report_bug", "Report a bug", true, None::<&str>)?;
    let update_item = updates::item(app, smoke);
    let menu = Menu::with_items(
        app,
        &[
            &status_item,
            &PredefinedMenuItem::separator(app)?,
            &open,
            &folder,
            &rooms_menu,
            &report,
            &login,
        ],
    )?;
    if let Some(u) = &update_item {
        menu.append(u)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&quit_item)?;
    let mut tray = TrayIconBuilder::with_id("castcorder")
        .tooltip("Castcorder: hosting")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "open" => show(app, MAIN),
            "login" => {
                let autostart = app.autolaunch();
                let on = autostart.is_enabled().unwrap_or(false);
                let r = if on {
                    autostart.disable()
                } else {
                    autostart.enable()
                };
                if let Err(e) = r {
                    tracing::warn!(error = %e, "start at login not changed");
                }
                let _ = login.set_checked(autostart.is_enabled().unwrap_or(false));
            }
            "open_folder" => {
                if let Err(e) = app.state::<Shell>().host.open_recordings_folder() {
                    tracing::warn!(error = %e, "recordings folder not opened");
                }
            }
            "report_bug" => {
                if !external::open_bug_report(&external::bug_report_url()) {
                    tracing::warn!("the bug report page could not be opened");
                }
            }
            updates::ID => updates::clicked(app),
            "quit" => quit(app),
            id => {
                if let Some(room) = tray_room_of(id) {
                    copy_room_link(app, room);
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(tray.app_handle(), MAIN);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    let tray = tray.build(app)?;
    // One icon per badge, painted once.
    let badge_icon = |badge: Badge| {
        app.default_window_icon()
            .map(|i| badge_variant(i, badge.rgb()))
    };
    let recording_icon = badge_icon(Badge::Recording);
    let attention_icon = badge_icon(Badge::NeedsAttention);
    let syncing_icon = badge_icon(Badge::Syncing);
    let idle_icon = app
        .default_window_icon()
        .map(|i| tauri::image::Image::new_owned(i.rgba().to_vec(), i.width(), i.height()));
    let app = app.clone();
    // Poll the host once a second; touch the OS only when something changed.
    std::thread::spawn(move || {
        let mut last = None;
        let mut invites: Vec<castcorder_host::invite::Incoming> = Vec::new();
        let mut notified: Vec<u64> = Vec::new();
        let mut listed: Vec<TrayRoom> = Vec::new();
        let mut tick = 0u32;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            // The rooms menu follows the host's rooms (every few seconds: the
            // host answers on its own thread).
            tick = tick.wrapping_add(1);
            if tick % 4 == 1 {
                let rooms = app.state::<Shell>().host.tray_rooms();
                if rooms != listed {
                    if let Err(e) = fill_rooms_menu(&app, &rooms_menu, &rooms) {
                        tracing::warn!(error = %e, "the tray's rooms menu was not updated");
                    }
                    listed = rooms;
                }
            }
            // An invite from a contact shows as a desktop notification
            // (cast-ogcq) and brings the home (which shows it with Join and
            // Dismiss) to the front, and the tray says so.
            let now = app.state::<Shell>().host.invites().unwrap_or_default();
            let changed = now != invites;
            let fresh = castcorder_app::notify::fresh(&now, &mut notified);
            for i in &fresh {
                let (title, body) = castcorder_app::notify::invite(i);
                use tauri_plugin_notification::NotificationExt;
                if let Err(e) = app.notification().builder().title(title).body(body).show() {
                    tracing::warn!(error = %e, "invite notification not shown");
                }
            }
            if !fresh.is_empty() {
                show(&app, MAIN);
            }
            invites = now;
            let Some(live) = app.state::<Shell>().host.live_status() else {
                continue;
            };
            if last == Some(live) && !changed {
                continue;
            }
            last = Some(live);
            let newest = invites.iter().max_by_key(|i| i.at_ms);
            let text = match newest {
                Some(invite) => format!(
                    "{}; {}",
                    tray_text(&live),
                    castcorder_app::notify::tray_line(invite)
                ),
                None => tray_text(&live),
            };
            let _ = status_item.set_text(&text);
            let _ = tray.set_tooltip(Some(format!("Castcorder: {text}")));
            let _ = tray.set_title(live.recording.map(|t| format!("REC {t}")));
            let icon = match tray_badge(&live) {
                Some(Badge::Recording) => recording_icon.clone(),
                Some(Badge::NeedsAttention) => attention_icon.clone(),
                Some(Badge::Syncing) => syncing_icon.clone(),
                None => idle_icon.clone(),
            };
            if icon.is_some() {
                let _ = tray.set_icon(icon);
            }
        }
    });
    Ok(())
}

/// `icon` with a dot of colour `rgb` in its lower right corner: the tray's
/// state badge (red recording, amber needs a look, blue syncing).
fn badge_variant(icon: &tauri::image::Image<'_>, rgb: [u8; 3]) -> tauri::image::Image<'static> {
    let (w, h) = (icon.width() as i64, icon.height() as i64);
    let mut rgba = icon.rgba().to_vec();
    let r = (w.min(h) / 3).max(2);
    let (cx, cy) = (w - r - 1, h - r - 1);
    for y in 0..h {
        for x in 0..w {
            if (x - cx).pow(2) + (y - cy).pow(2) <= r * r {
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
    }
    tauri::image::Image::new_owned(rgba, w as u32, h as u32)
}

/// Put the running host's call link on the clipboard.
/// Copy `room`'s call link (the tray's Rooms menu).
fn copy_room_link(app: &AppHandle, room: &str) {
    match app.state::<Shell>().host.room_link(room) {
        Some(link) => write_clipboard(app, &link),
        None => tracing::warn!(
            room,
            "no call link yet: the host is not registered with a rendezvous"
        ),
    }
}

/// Replace the Rooms submenu's items with one per room.
fn fill_rooms_menu(
    app: &AppHandle,
    menu: &Submenu<tauri::Wry>,
    rooms: &[TrayRoom],
) -> tauri::Result<()> {
    for item in menu.items()? {
        menu.remove(&item)?;
    }
    if rooms.is_empty() {
        menu.append(&MenuItem::with_id(
            app,
            "no_rooms",
            "No rooms yet",
            false,
            None::<&str>,
        )?)?;
    }
    for r in rooms {
        let id = format!("room_copy:{}", r.name);
        menu.append(&MenuItem::with_id(
            app,
            id,
            tray_room_label(r),
            r.linked,
            None::<&str>,
        )?)?;
    }
    Ok(())
}

fn write_clipboard(app: &AppHandle, text: &str) {
    if let Err(e) = app.clipboard().write_text(text) {
        tracing::warn!(error = %e, "call link not copied");
    }
}

fn show(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Finish the host's open files and stop it, then exit.
fn quit(app: &AppHandle) {
    let app = app.clone();
    // Stopping waits for the take to finish; not on the event loop.
    std::thread::spawn(move || {
        app.state::<Shell>().host.stop();
        updates::install_on_quit(&app);
        app.exit(0);
    });
}

/// Open a `castcorder://` link's call in the call window.
fn open_link(app: &AppHandle, link: &str) {
    if deeplink::is_rooms_link(link) {
        // "Rooms you joined": the call window's lobby lists them (its browser
        // profile holds the list and the device key).
        if app.get_webview_window(CALL).is_some() {
            show(app, CALL);
        } else if let Some(url) = data_dir(app).and_then(|d| remembered::recall(&d)) {
            call_window(app, &url, true);
        } else {
            tracing::info!("no rooms to list yet: this app has not joined a call");
        }
        return;
    }
    let url = match deeplink::call_link(link) {
        Ok(url) => url,
        Err(e) => {
            tracing::warn!(error = %e, "not opening a castcorder:// link");
            return;
        }
    };
    tracing::info!("opening a call link");
    if let Some(dir) = data_dir(app)
        && let Err(e) = remembered::remember(&dir, link)
    {
        tracing::warn!(error = %e, "call link not remembered; it will not sync after a restart");
    }
    call_window(app, &url, true);
    call_shows(app, &url);
}

/// The call window shows `url`. A host's call page is remembered, and the
/// host the window showed before gets a hidden sync window, since its page
/// is gone (cast-5vyz).
fn call_shows(app: &AppHandle, url: &str) {
    if !app.state::<Shell>().host.page_allowed(url) {
        return;
    }
    let (Some(host), Some(sync_url)) = (remembered::host_of(url), remembered::sync_url(url)) else {
        return;
    };
    if let Some(dir) = data_dir(app)
        && let Err(e) = remembered::remember(&dir, url)
    {
        tracing::warn!(error = %e, "call link not remembered; it will not sync after a restart");
    }
    let acts = sync_state(app).call_moved(remembered::Remembered {
        host,
        url: sync_url,
    });
    apply(app, acts);
}

/// Make and close sync windows, off the caller's thread: on Windows, making
/// a window from a synchronous command or event handler deadlocks.
fn apply(app: &AppHandle, acts: Vec<Act>) {
    if acts.is_empty() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        for act in acts {
            match act {
                Act::Open { label, url } => sync_window(&app, &label, &url),
                Act::Close { label } => {
                    if let Some(w) = app.get_webview_window(&label) {
                        tracing::info!(window = %label, "sync window done");
                        let _ = w.destroy();
                    }
                }
            }
        }
    });
}

/// A hidden window on a host's call link whose page delivers what the
/// outbox still holds for that host, without joining; it closes once it
/// has nothing to send ([`SyncWindows::report`]).
fn sync_window(app: &AppHandle, label: &str, url: &str) {
    let Ok(parsed) = url.parse() else { return };
    if !app.state::<Shell>().host.page_allowed(url) || app.get_webview_window(label).is_some() {
        sync_state(app).gone(label);
        return;
    }
    tracing::info!(window = %label, "syncing with an earlier host in a hidden window");
    let nav = app.clone();
    if let Err(e) = WebviewWindowBuilder::new(app, label, WebviewUrl::External(parsed))
        .on_navigation(move |u| nav.state::<Shell>().host.page_allowed(u.as_str()))
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .title("Castcorder sync")
        .visible(false)
        .build()
    {
        tracing::warn!(error = %e, window = %label, "no sync window");
        sync_state(app).gone(label);
    }
}

/// Show `url` in the call window (made if needed), or load it hidden.
fn call_window(app: &AppHandle, url: &str, visible: bool) {
    let Ok(parsed) = url.parse() else { return };
    // Only this host's own pages or the configured rendezvous' (a deep link,
    // an invite or a remembered link may name anything).
    if !app.state::<Shell>().host.page_allowed(url) {
        tracing::warn!(url = %url, "not opening a page that is neither this host nor its rendezvous");
        return;
    }
    if let Some(w) = app.get_webview_window(CALL) {
        let _ = w.navigate(parsed);
        if visible {
            show(app, CALL);
        }
        return;
    }
    // Links the window to this install's person on the project's pages
    // (cast-40e.7), so the app joins its person's rooms as a producer.
    let script = app.state::<Shell>().host.call_window_script();
    let nav = app.clone();
    if let Err(e) = WebviewWindowBuilder::new(app, CALL, WebviewUrl::External(parsed))
        .initialization_script(&script)
        .on_navigation(move |u| {
            // A page in the window (a link, a redirect) may not take it to
            // another site either.
            nav.state::<Shell>().host.page_allowed(u.as_str())
        })
        // Links in the call's chat open in the system browser.
        .on_new_window(|u, _| new_window(u))
        .title("Castcorder call")
        .inner_size(1100.0, 760.0)
        .visible(visible)
        .build()
    {
        tracing::warn!(error = %e, "no call window");
    }
}

/// A page asked for a new window (a link with `target="_blank"`): a web
/// page or mail address opens in the system browser; the app opens no
/// window of its own for it.
fn new_window(u: tauri::Url) -> tauri::webview::NewWindowResponse<tauri::Wry> {
    if !external::open_link(u.as_str()) {
        tracing::warn!(url = %u, "a page asked for a new window; refused");
    }
    tauri::webview::NewWindowResponse::Deny
}

/// Let the call window reach this install's contacts from the project's own
/// pages (cast-40e.10): "Add as contact" and accepting an offer in a call.
/// Remote pages reach no command unless a capability names their origin.
fn bridge(app: &AppHandle, host: &HostControl) {
    let Some(origin) = host.project_origin() else {
        return;
    };
    let capability = CapabilityBuilder::new("call-window-contacts")
        .local(false)
        .window(CALL)
        .remote(format!("{origin}/*"))
        .permission("allow-contact-code")
        .permission("allow-contact-add")
        .permission("allow-joined-rooms-save")
        .permission("allow-show-home")
        .permission("allow-call-busy");
    match app.add_capability(capability) {
        Ok(()) => tracing::info!(%origin, "the call window may reach the contacts"),
        Err(e) => tracing::warn!(error = %e, "the call window cannot reach the contacts"),
    }
    // Sync windows (cast-5vyz) only say whether they still send.
    let sync = CapabilityBuilder::new("sync-window-busy")
        .local(false)
        .window(format!("{}*", sync_windows::PREFIX))
        .remote(format!("{origin}/*"))
        .permission("allow-call-busy");
    if let Err(e) = app.add_capability(sync) {
        tracing::warn!(error = %e, "sync windows cannot say when they are done");
    }
}

/// The host, if `webview` may use the bridge ([`bridge_allows`]).
fn bridged<'a>(webview: &Webview, shell: &'a State<'_, Shell>) -> Result<&'a HostControl, String> {
    let url = webview.url().map_err(|e| e.to_string())?;
    let origin = shell.host.project_origin();
    if bridge_allows(webview.label(), url.as_str(), origin.as_deref()) {
        Ok(&shell.host)
    } else {
        Err("only the call window on the project's pages may do that".into())
    }
}

/// The call window's "Add as contact": a code for `person` alone.
#[tauri::command]
fn contact_code(
    webview: Webview,
    shell: State<'_, Shell>,
    person: String,
) -> Result<String, String> {
    bridged(&webview, &shell)?.contact_code_for(&person)
}

/// The call window's Accept on an offer: use its contact code.
#[tauri::command]
fn contact_add(webview: Webview, shell: State<'_, Shell>, code: String) -> Result<(), String> {
    bridged(&webview, &shell)?.add_contact(&code)
}

/// The call window's list of rooms it joined on other hosts, for the home to
/// show (cast-n56.9).
#[tauri::command]
fn joined_rooms_save(
    webview: Webview,
    shell: State<'_, Shell>,
    rooms: String,
) -> Result<(), String> {
    bridged(&webview, &shell)?.save_joined_rooms(&rooms)
}

/// The call window or a sync window says whether it is in a call or still
/// sending its recordings: an automatic update waits while one is
/// (docs/release.md), and a sync window with nothing to send closes
/// (cast-5vyz). `checked`: its outbox was listed (pages before cast-5vyz
/// do not say).
#[tauri::command]
fn call_busy(
    webview: Webview,
    shell: State<'_, Shell>,
    busy: bool,
    checked: Option<bool>,
) -> Result<(), String> {
    let url = webview.url().map_err(|e| e.to_string())?;
    let origin = shell.host.project_origin();
    if !busy_report_allows(webview.label(), url.as_str(), origin.as_deref()) {
        return Err("only the call window on the project's pages may do that".into());
    }
    let label = webview.label();
    let acts = {
        let mut sync = shell.sync.lock().unwrap_or_else(|e| e.into_inner());
        if label == CALL {
            sync.call_report(busy);
            Vec::new()
        } else {
            sync.report(label, busy, checked)
        }
    };
    apply(webview.app_handle(), acts);
    Ok(())
}

/// What the app is doing, for an automatic update: the host's calls and
/// syncs, and its windows.
fn activity(app: &AppHandle) -> castcorder_app::autoupdate::Activity {
    let shell = app.state::<Shell>();
    let shown = |label: &str| {
        app.get_webview_window(label)
            .is_some_and(|w| w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false))
    };
    castcorder_app::autoupdate::Activity {
        call_window_shown: shown(CALL),
        call_window_busy: shell.sync.lock().unwrap_or_else(|e| e.into_inner()).busy(),
        window_shown: shown(MAIN),
        ..shell.host.activity()
    }
}

/// The call window's "Back to your rooms" once its person left the call
/// (cast-n56.12 for a call joined from a link): hide the call window, which
/// goes on delivering the recordings as closing it does, and bring the home
/// to the front.
#[tauri::command]
fn show_home(webview: Webview, shell: State<'_, Shell>) -> Result<(), String> {
    bridged(&webview, &shell)?;
    let app = webview.app_handle();
    if let Some(w) = app.get_webview_window(CALL) {
        let _ = w.hide();
    }
    show(app, MAIN);
    Ok(())
}

/// Percent-encode everything but unreserved characters.
fn query_escape(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
