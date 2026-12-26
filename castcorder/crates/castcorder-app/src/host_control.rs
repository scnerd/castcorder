//! The host the app runs in its own process: started with the app, kept
//! running while the window is hidden in the tray, stopped (its open files
//! finished) when the app quits. The person at the host joins and leaves the
//! call with a microphone captured natively at runtime ([`HostControl::join_native`];
//! the producer page does the same through the host's `/native` endpoints).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use castcorder_host::appupdate::{AppUpdate, AutoUpdates, BetaTrack, UpdateChecks};
use castcorder_host::library::{self, Moved, Relocate};
use castcorder_host::loginitem::StartAtLogin;
use castcorder_host::{Config, LiveStatus, NativeInput, NativeState, Running};

/// The file in the app's data folder that says where the library was moved
/// (cast-hs4).
const LIBRARY_FILE: &str = "library-folder.txt";

/// Where the library was moved to, as saved in `data_dir`, if it was.
pub fn moved_library(data_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(data_dir.join(LIBRARY_FILE)).ok()?;
    let path = PathBuf::from(text.trim());
    path.is_absolute().then_some(path)
}

/// Save where the library now is in `data_dir`.
pub fn save_moved_library(data_dir: &Path, library: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let tmp = data_dir.join(format!("{LIBRARY_FILE}.tmp"));
    std::fs::write(&tmp, library.display().to_string())?;
    std::fs::rename(tmp, data_dir.join(LIBRARY_FILE))
}

/// What the window and the tray show about the running host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostStatus {
    /// The default room's name.
    pub room: String,
    /// The producer page the window shows (`http://localhost:<port>/`).
    pub producer_url: String,
    /// The producer page's socket address.
    pub http_addr: SocketAddr,
    /// The LAN join links.
    pub lan_links: Vec<String>,
    /// The call's UDP address.
    pub udp_addr: SocketAddr,
    /// The call link for guests anywhere, once registered with a rendezvous.
    pub call_link: Option<String>,
}

/// One room in the tray's Rooms menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayRoom {
    /// The room's name (its folder).
    pub name: String,
    /// Its call is the live one.
    pub live: bool,
    /// It has a call link through a rendezvous.
    pub linked: bool,
}

/// The tray menu item that copies a room's call link (the live room marked;
/// without a link yet it says so).
pub fn tray_room_label(r: &TrayRoom) -> String {
    let live = if r.live { " (live)" } else { "" };
    if r.linked {
        format!("Copy call link: {}{live}", r.name)
    } else {
        format!("{}{live}: no call link yet", r.name)
    }
}

/// The rooms the tray lists: the host's rooms without the archived ones, which
/// the home's Rooms list also hides until shown (cast-66n): name, whether it
/// is the live one, and whether it has a call link to copy yet (cast-7jv).
pub fn tray_rooms_of(views: Vec<castcorder_host::RoomView>) -> Vec<TrayRoom> {
    views
        .into_iter()
        .filter(|v| !v.archived)
        .map(|v| TrayRoom {
            name: v.name,
            live: v.live,
            linked: v.link.is_some(),
        })
        .collect()
}

/// The room a tray menu item id (`room_copy:<name>`) copies, if it is one.
pub fn tray_room_of(id: &str) -> Option<&str> {
    id.strip_prefix("room_copy:")
}

/// Starts and stops the in-process host for one [`Config`].
pub struct HostControl {
    config: Mutex<Config>,
    running: Mutex<Option<Running>>,
}

impl HostControl {
    /// A control for `config`'s host; nothing runs until [`HostControl::start`].
    pub fn new(config: Config) -> Self {
        HostControl {
            config: Mutex::new(config),
            running: Mutex::new(None),
        }
    }

    /// The config the host starts with.
    pub fn config(&self) -> Config {
        self.config
            .lock()
            .map(|c| c.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    /// Start the host on `library` from now on (before [`HostControl::start`]:
    /// the folder the library was moved to).
    pub fn use_library(&self, library: PathBuf) {
        if let Ok(mut c) = self.config.lock() {
            c.library = library;
        }
    }

    /// Run the install's delivery service with the host from now on (before
    /// [`HostControl::start`]; cast-5vyz).
    pub fn use_delivery(&self, delivery: castcorder_host::delivery::Delivery) {
        if let Ok(mut c) = self.config.lock() {
            c.delivery = Some(delivery);
        }
    }

    /// Let Settings move the library (cast-hs4): the host's
    /// `POST /settings/library` checks the folder and that no call is on,
    /// then the move runs on a thread of its own and `done` hears where the
    /// library is after it (the old place if it failed).
    pub fn allow_moving(
        self: &Arc<Self>,
        done: impl Fn(&Path, Result<Moved, String>) + Send + Sync + 'static,
    ) {
        let me: Weak<Self> = Arc::downgrade(self);
        let done = Arc::new(done);
        let relocate = Relocate(Arc::new(move |to: PathBuf| {
            let host = me.upgrade().ok_or("the app is stopping")?;
            host.may_move(&to)?;
            let done = done.clone();
            std::thread::spawn(move || {
                let result = host.relocate(&to);
                done(&host.config().library, result);
            });
            Ok(())
        }));
        if let Ok(mut c) = self.config.lock() {
            c.relocate = Some(relocate);
        }
    }

    /// Let the home install the app's update (cast-b3k): `ready` names the
    /// version downloaded, `install` installs it and restarts the app. The
    /// host refuses while a call is on, before `install` runs.
    pub fn allow_updating(
        self: &Arc<Self>,
        ready: impl Fn() -> Option<String> + Send + Sync + 'static,
        install: impl Fn() -> Result<(), String> + Send + Sync + 'static,
    ) {
        let me: Weak<Self> = Arc::downgrade(self);
        let update = AppUpdate {
            ready: Arc::new(ready),
            install: Arc::new(move || {
                let host = me.upgrade().ok_or("the app is stopping")?;
                host.may_update()?;
                install()
            }),
            beta: None,
            auto: None,
            checks: None,
        };
        if let Ok(mut c) = self.config.lock() {
            c.update = Some(update);
        }
    }

    /// Let Settings turn beta updates on and off (docs/release.md, "Beta
    /// track"), after [`HostControl::allow_updating`]: `on` says whether
    /// they are on, `set` turns them on or off.
    pub fn allow_beta_updates(
        &self,
        on: impl Fn() -> bool + Send + Sync + 'static,
        set: impl Fn(bool) -> Result<(), String> + Send + Sync + 'static,
    ) {
        if let Ok(mut c) = self.config.lock()
            && let Some(u) = c.update.as_mut()
        {
            u.beta = Some(BetaTrack {
                on: Arc::new(on),
                set: Arc::new(set),
            });
        }
    }

    /// Let Settings turn automatic updates off and on (docs/release.md,
    /// "Updates"), after [`HostControl::allow_updating`].
    pub fn allow_auto_updates(
        &self,
        on: impl Fn() -> bool + Send + Sync + 'static,
        set: impl Fn(bool) -> Result<(), String> + Send + Sync + 'static,
    ) {
        if let Ok(mut c) = self.config.lock()
            && let Some(u) = c.update.as_mut()
        {
            u.auto = Some(AutoUpdates {
                on: Arc::new(on),
                set: Arc::new(set),
            });
        }
    }

    /// Let Settings check for an update now (as the tray menu does), after
    /// [`HostControl::allow_updating`]: `check` starts one in the background,
    /// `status` says what the last one found or is doing.
    pub fn allow_update_checks(
        &self,
        check: impl Fn() -> Result<(), String> + Send + Sync + 'static,
        status: impl Fn() -> Option<String> + Send + Sync + 'static,
    ) {
        if let Ok(mut c) = self.config.lock()
            && let Some(u) = c.update.as_mut()
        {
            u.checks = Some(UpdateChecks {
                check: Arc::new(check),
                status: Arc::new(status),
            });
        }
    }

    /// Let Settings turn start at login on and off, as the tray menu does:
    /// `on` asks the operating system, `set` changes it there.
    pub fn allow_start_at_login(
        &self,
        on: impl Fn() -> bool + Send + Sync + 'static,
        set: impl Fn(bool) -> Result<(), String> + Send + Sync + 'static,
    ) {
        if let Ok(mut c) = self.config.lock() {
            c.start_at_login = Some(StartAtLogin {
                on: Arc::new(on),
                set: Arc::new(set),
            });
        }
    }

    /// What the host is doing, for an automatic update
    /// ([`crate::autoupdate::blocker`]); the app adds its windows.
    pub fn activity(&self) -> crate::autoupdate::Activity {
        let live = self.live_status();
        crate::autoupdate::Activity {
            host_answered: live.is_some(),
            guests: live.as_ref().map_or(0, |l| l.guests),
            recording: live.as_ref().is_some_and(|l| l.recording.is_some()),
            syncing: live.as_ref().map_or(0, |l| l.syncing),
            native_joined: self.native_state().is_some_and(|n| n.joined.is_some()),
            ..Default::default()
        }
    }

    /// Why the app cannot restart into its update now, if it cannot.
    pub fn may_update(&self) -> Result<(), String> {
        if let Some(live) = self.live_status()
            && (live.guests > 0 || live.recording.is_some())
        {
            return Err("a call is on: update once everyone has left".into());
        }
        if self.native_state().is_some_and(|n| n.joined.is_some()) {
            return Err("you are in a call: leave it, then update".into());
        }
        Ok(())
    }

    /// Why the library cannot move to `to` now, if it cannot.
    fn may_move(&self, to: &Path) -> Result<(), String> {
        if let Some(live) = self.live_status()
            && (live.guests > 0 || live.recording.is_some())
        {
            return Err("a call is on: move the folder once everyone has left".into());
        }
        if self.native_state().is_some_and(|n| n.joined.is_some()) {
            return Err("you are in a call: leave it, then move the folder".into());
        }
        library::check_target(&self.config().library, to)
    }

    /// Stop the host, move its library to `to` and start it again there (on
    /// the old library if the move failed). The host is not running between.
    pub fn relocate(&self, to: &Path) -> Result<Moved, String> {
        self.may_move(to)?;
        let from = self.config().library;
        self.stop();
        let moved =
            library::move_library(&from, to).map_err(|e| format!("the folder did not move: {e}"));
        if moved.is_ok() {
            self.use_library(to.to_path_buf());
            tracing::info!(from = %from.display(), to = %to.display(), how = ?moved, "recordings folder moved");
        }
        if let Err(e) = self.start() {
            tracing::error!(error = %e, "the host did not start again after moving its folder");
            return Err(format!("the host did not start again: {e}"));
        }
        moved
    }

    /// Start the host, or report the one already running.
    pub fn start(&self) -> Result<HostStatus, String> {
        let mut running = self.running.lock().map_err(|_| "host lock poisoned")?;
        if running.is_none() {
            let config = self.config();
            let room = config.room.clone();
            let r = castcorder_host::start(config, move |link| {
                tracing::info!(room = %room, link = %link, "call link ready");
            })?;
            *running = Some(r);
        }
        Ok(status(running.as_ref().expect("just started")))
    }

    /// The running host, if any.
    pub fn status(&self) -> Option<HostStatus> {
        self.running.lock().ok()?.as_ref().map(status)
    }

    /// Join the call as the person at the host with `input`, captured
    /// natively (a build with `native-capture`); a take recording now is
    /// recorded from here on.
    pub fn join_native(&self, input: NativeInput) -> Result<(), String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .join_native(input)
    }

    /// [`HostControl::join_native`] under a display name.
    pub fn join_native_as(&self, input: NativeInput, name: &str) -> Result<(), String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .join_native_as(input, name)
    }

    /// Leave the call with the native input: the take recording now gets its
    /// microphone files finished, and the input is closed when this returns.
    /// False if it was not in the call.
    pub fn leave_native(&self) -> Result<bool, String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        match running.as_ref() {
            Some(r) => r.leave_native(),
            None => Ok(false),
        }
    }

    /// Mute (true) or unmute the native microphone in the call (call-only:
    /// its track keeps recording). False if it is not in the call.
    pub fn mute_native(&self, muted: bool) -> bool {
        self.running
            .lock()
            .ok()
            .and_then(|r| r.as_ref().map(|r| r.mute_native(muted)))
            .unwrap_or(false)
    }

    /// Also record `input` as a backup microphone beside the native one (see
    /// `Running::add_native_backup`); returns its source id.
    pub fn add_native_backup(&self, input: NativeInput) -> Result<String, String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .add_native_backup(input)
    }

    /// Stop recording the backup microphone labelled `label`. False if it
    /// was not a backup.
    pub fn remove_native_backup(&self, label: &str) -> Result<bool, String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .remove_native_backup(label)
    }

    /// The inputs the host can join with and whether it is joined, if running.
    pub fn native_state(&self) -> Option<NativeState> {
        self.running
            .lock()
            .ok()?
            .as_ref()
            .map(Running::native_state)
    }

    /// Where the open call's tracks are saved: `<library>/<room>/<call>`,
    /// absolute (else the default room's folder, else the library).
    pub fn recordings_folder(&self) -> PathBuf {
        let dir = self
            .running
            .lock()
            .ok()
            .and_then(|r| r.as_ref().map(|r| r.call_dir()))
            .unwrap_or_else(|| {
                let c = self.config();
                c.library.join(&c.room)
            });
        std::path::absolute(&dir).unwrap_or(dir)
    }

    /// Open the call's folder in the file manager.
    pub fn open_recordings_folder(&self) -> Result<(), String> {
        castcorder_host::open_folder(&self.recordings_folder())
    }

    /// The call as it is now (guests, recording take, syncing outboxes), if
    /// the host is running.
    pub fn live_status(&self) -> Option<LiveStatus> {
        self.running.lock().ok()?.as_ref()?.live_status()
    }

    /// The invites to a call from contacts shown now ("Ann invites you to
    /// show"), if the host is running.
    pub fn invites(&self) -> Option<Vec<castcorder_host::invite::Incoming>> {
        let running = self.running.lock().ok()?;
        Some(running.as_ref()?.contacts().invites)
    }

    /// The script the call window runs on every page (cast-40e.7): on the
    /// project's own pages (the rendezvous origin) it hands the page a link
    /// code approved in advance, so the window links itself to this
    /// install's person. Empty when the host is not running or not yet
    /// registered with a rendezvous.
    pub fn call_window_script(&self) -> String {
        let link = self
            .running
            .lock()
            .ok()
            .and_then(|r| r.as_ref()?.call_window_link());
        link.map(|(origins, fragment)| autolink_script(&origins, &fragment))
            .unwrap_or_default()
    }

    /// The origins of the project's pages on the rendezvous: the call window
    /// may reach this install's contacts only from there (cast-40e.10).
    /// Empty without a rendezvous.
    pub fn project_origins(&self) -> Vec<String> {
        let running = self.running.lock().ok();
        running
            .and_then(|r| r.as_ref().map(|r| r.project_origins()))
            .unwrap_or_default()
    }

    /// A contact code for `person` alone, accepted at once when they use it
    /// ("Add as contact" in a call): its first link.
    pub fn contact_code_for(&self, person: &str) -> Result<String, String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .contact_code_for(person)?
            .into_iter()
            .next()
            .ok_or_else(|| "no contact link".to_string())
    }

    /// Use a contact code another person's install made (accepting an offer
    /// in a call).
    pub fn add_contact(&self, code: &str) -> Result<(), String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .add_contact(code)
    }

    /// Every room of the host; none while it is stopped.
    pub fn rooms(&self) -> Vec<castcorder_host::RoomView> {
        let Ok(running) = self.running.lock() else {
            return vec![];
        };
        running.as_ref().map(|r| r.rooms()).unwrap_or_default()
    }

    /// A room's call link, once the host is registered with a rendezvous.
    pub fn room_link(&self, room: &str) -> Option<String> {
        self.running.lock().ok()?.as_ref()?.room_link(room)
    }

    /// Keep the call window's list of joined rooms for the home.
    pub fn save_joined_rooms(&self, json: &str) -> Result<(), String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .save_joined_rooms(json)
    }

    /// Rotate the call secret (the old call link stops admitting anyone) and
    /// return the new call link, if the host is reachable through a rendezvous.
    pub fn regenerate_link(&self) -> Result<Option<String>, String> {
        let running = self.running.lock().map_err(|_| "host lock poisoned")?;
        running
            .as_ref()
            .ok_or("the host is not running")?
            .regenerate_link()
    }

    /// Whether the app's windows may show `url` ([`page_allowed`]): this
    /// host's own pages or the configured rendezvous' only.
    pub fn page_allowed(&self, url: &str) -> bool {
        let Ok(running) = self.running.lock() else {
            return false;
        };
        let Some(r) = running.as_ref() else {
            return false;
        };
        let mut own = vec![r.producer_url()];
        own.extend(r.lan_links().iter().cloned());
        page_allowed(url, &r.project_origins(), &own)
    }

    /// Finish the host's open files and stop it; nothing happens if it is not
    /// running. Its ports are free when this returns.
    pub fn stop(&self) {
        let running = self.running.lock().ok().and_then(|mut r| r.take());
        if let Some(r) = running {
            r.stop();
        }
    }
}

impl Drop for HostControl {
    fn drop(&mut self) {
        self.stop();
    }
}

fn status(r: &Running) -> HostStatus {
    HostStatus {
        room: r.room().to_string(),
        producer_url: r.producer_url(),
        http_addr: r.http_addr(),
        lan_links: r.lan_links().to_vec(),
        udp_addr: r.udp_addr(),
        call_link: r.call_link(),
    }
}

/// The corner badge on the tray icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// A take is recording: red (the design's only red).
    Recording,
    /// Something needs a look: a device is short of disk or cannot meet the
    /// recording profile. Amber.
    NeedsAttention,
    /// Guests are still syncing their tracks to the library. Blue.
    Syncing,
}

impl Badge {
    /// The badge's colour: the client's `--rec`, `--warn` and `--accent` tokens.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Badge::Recording => [220, 38, 38],
            Badge::NeedsAttention => [251, 191, 36],
            Badge::Syncing => [138, 180, 248],
        }
    }
}

/// Which badge the tray icon wears for `live`, if any. When several apply the
/// most urgent wins: red recording, then amber needs a look, then blue syncing.
pub fn tray_badge(live: &LiveStatus) -> Option<Badge> {
    if live.recording.is_some() {
        Some(Badge::Recording)
    } else if live.attention > 0 {
        Some(Badge::NeedsAttention)
    } else if live.syncing > 0 {
        Some(Badge::Syncing)
    } else {
        None
    }
}

/// The one line the tray shows for `live`: guests, the recording take (or
/// idle) and outboxes still syncing.
pub fn tray_text(live: &LiveStatus) -> String {
    let guests = match live.guests {
        1 => "1 guest".to_string(),
        n => format!("{n} guests"),
    };
    let take = match live.recording {
        Some(t) => format!("recording take {t}"),
        None => "not recording".to_string(),
    };
    let mut text = format!("{guests}, {take}");
    if live.syncing > 0 {
        text.push_str(&format!(", syncing {}", live.syncing));
    }
    if live.attention > 0 {
        text.push_str(&format!(", {} to check", live.attention));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rooms_menu_names_each_room_marks_the_live_one_and_says_when_there_is_no_link() {
        let room = |name: &str, live, linked| TrayRoom {
            name: name.into(),
            live,
            linked,
        };
        assert_eq!(
            tray_room_label(&room("main-show", false, true)),
            "Copy call link: main-show"
        );
        assert_eq!(
            tray_room_label(&room("Late show", true, true)),
            "Copy call link: Late show (live)"
        );
        assert_eq!(
            tray_room_label(&room("lan", false, false)),
            "lan: no call link yet"
        );
        assert_eq!(tray_room_of("room_copy:Late show"), Some("Late show"));
        assert_eq!(tray_room_of("copy_link"), None);
    }

    #[test]
    fn the_rooms_menu_leaves_out_archived_rooms() {
        let view = |name: &str, archived| castcorder_host::RoomView {
            name: name.into(),
            title: name.into(),
            archived,
            link: None,
            open: false,
            locked: false,
            password: false,
            live: false,
            recording: None,
            current: None,
            calls: vec![],
            default: false,
            persons: vec![],
            producers: vec![],
            devices: vec![],
            waiting: vec![],
            here: vec![],
            incoming: vec![],
            keep_wav: None,
        };
        let rooms = tray_rooms_of(vec![view("a", false), view("old", true), view("b", false)]);
        let names: Vec<_> = rooms.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn tray_text_says_guests_take_and_sync() {
        let mut live = LiveStatus::default();
        assert_eq!(tray_text(&live), "0 guests, not recording");
        live.guests = 1;
        live.recording = Some(3);
        assert_eq!(tray_text(&live), "1 guest, recording take 3");
        live.guests = 2;
        live.recording = None;
        live.syncing = 1;
        assert_eq!(tray_text(&live), "2 guests, not recording, syncing 1");
    }

    #[test]
    fn the_badge_follows_the_most_urgent_state() {
        let mut live = LiveStatus::default();
        assert_eq!(tray_badge(&live), None);
        live.guests = 2;
        assert_eq!(tray_badge(&live), None);
        live.syncing = 1;
        assert_eq!(tray_badge(&live), Some(Badge::Syncing));
        live.attention = 1;
        assert_eq!(tray_badge(&live), Some(Badge::NeedsAttention));
        assert_eq!(
            tray_text(&live),
            "2 guests, not recording, syncing 1, 1 to check"
        );
        live.recording = Some(4);
        assert_eq!(tray_badge(&live), Some(Badge::Recording));
        live.syncing = 0;
        live.attention = 0;
        assert_eq!(tray_badge(&live), Some(Badge::Recording));
        live.recording = None;
        assert_eq!(tray_badge(&live), None);
    }

    #[test]
    fn badge_colours_are_distinct() {
        let all = [Badge::Recording, Badge::NeedsAttention, Badge::Syncing];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.rgb(), b.rgb());
            }
        }
    }
}

/// The call window's script for `origins` and the code's `fragment`: it sets
/// `window.__castcorderAutoLink` only on a page of those origins, so another
/// host's LAN page loaded in the window never sees the code.
pub fn autolink_script(origins: &[String], fragment: &str) -> String {
    // A JS string literal; anything but plain URL characters escaped.
    let q = |s: &str| {
        let body: String = s
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '/' | '_' | '-') {
                    c.to_string()
                } else {
                    format!("\\u{:04x}", c as u32)
                }
            })
            .collect();
        format!("\"{body}\"")
    };
    let origins: Vec<String> = origins.iter().map(|o| q(o)).collect();
    format!(
        "if ([{}].includes(window.location.origin)) {{ window.__castcorderAutoLink = {}; }}",
        origins.join(", "),
        q(fragment)
    )
}

/// Whether a page may use the call window's bridge to this install
/// (cast-40e.10): only the call window (`label` "call") showing the
/// project's own pages (`origins`, [`HostControl::project_origins`]). Tauri
/// grants the commands to that window and those origins alone; this checks again.
pub fn bridge_allows(label: &str, page_url: &str, origins: &[String]) -> bool {
    label == "call"
        && origins.iter().any(|origin| {
            page_url
                .strip_prefix(origin.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
        })
}

#[cfg(test)]
mod bridge_tests {
    use super::bridge_allows;

    #[test]
    fn only_the_call_window_on_the_project_s_pages_may_use_the_bridge() {
        let o = &[
            "https://cast.example".to_string(),
            "https://old.example".to_string(),
        ][..];
        assert!(bridge_allows("call", "https://old.example/v/1/#x.y", o));
        assert!(bridge_allows("call", "https://cast.example/#room.x", o));
        assert!(bridge_allows("call", "https://cast.example", o));
        assert!(!bridge_allows("main", "https://cast.example/", o));
        assert!(!bridge_allows("call", "https://cast.example.evil/", o));
        assert!(!bridge_allows("call", "https://cast.example:8443/", o));
        assert!(!bridge_allows("call", "http://cast.example/", o));
        assert!(!bridge_allows("call", "https://cast.example/", &[]));
    }
}

/// Whether the app's windows may show `url`: only the host itself (the
/// origins in `own`: loopback and its LAN addresses) or the configured
/// rendezvous (`rendezvous`, the origins of its project pages). Anything else
/// (a deep link or an invite naming another site, a link in a page) is not
/// loaded.
pub fn page_allowed(url: &str, rendezvous: &[String], own: &[String]) -> bool {
    let Some(origin) = page_origin(url) else {
        return false;
    };
    rendezvous
        .iter()
        .chain(own)
        .filter_map(|o| page_origin(o))
        .any(|o| o == origin)
}

/// `scheme://host[:port]`, lower case, of an http(s) URL with no user info.
fn page_origin(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '\\', ' ']) {
        return None;
    }
    Some(format!("{scheme}://{}", authority.to_ascii_lowercase()))
}

#[cfg(test)]
mod page_tests {
    use super::page_allowed;

    #[test]
    fn only_the_host_itself_and_the_configured_rendezvous_are_shown() {
        let own = vec![
            "http://127.0.0.1:27801".to_string(),
            "https://192.168.1.5:27800".to_string(),
        ];
        let rv = &[
            "https://cast.example".to_string(),
            "https://old.example".to_string(),
        ][..];
        for ok in [
            "https://cast.example/v/0.1.0/#abc.def",
            "https://old.example/v/0.1.0/#abc.def",
            "https://cast.example",
            "https://CAST.example/v/1/",
            "http://127.0.0.1:27801/",
            "http://127.0.0.1:27801/?room=x",
            "https://192.168.1.5:27800/#lan.abc",
        ] {
            assert!(page_allowed(ok, rv, &own), "{ok}");
        }
        for bad in [
            "https://evil.example/v/1/#abc.def",
            "https://cast.example.evil/",
            "https://cast.example:8443/",
            "http://cast.example/",
            "https://cast.example@evil.example/",
            "http://127.0.0.1:9999/",
            "http://localhost:27801/",
            "https://192.168.1.6:27800/",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "",
        ] {
            assert!(!page_allowed(bad, rv, &own), "{bad}");
        }
        // No rendezvous configured: the host itself only.
        assert!(!page_allowed("https://cast.example/", &[], &own));
        assert!(page_allowed("http://127.0.0.1:27801/", &[], &own));
    }
}

#[cfg(test)]
mod autolink_tests {
    #[test]
    fn the_script_names_the_origin_and_the_code() {
        let s = super::autolink_script(
            &["https://cast.example".into(), "https://old.example".into()],
            "link.h.s",
        );
        assert_eq!(
            s,
            r#"if (["https://cast.example", "https://old.example"].includes(window.location.origin)) { window.__castcorderAutoLink = "link.h.s"; }"#
        );
        assert!(super::autolink_script(&["x\"y".into()], "a</b").contains(r#""x\u0022y""#));
    }
}
