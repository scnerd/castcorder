//! Home > Settings (docs/design.md "UI layout v2", cast-n56.2): you and
//! your devices ([`super::person::PersonCard`]), appearance, the app itself
//! (start at login, reporting a bug), the recordings folder with its free space, and how this host is reachable, in plain
//! words with the technical details folded.

use serde::Deserialize;

use super::hints::Info;
use super::home::home_request;
use super::view::ThemeToggle;
use super::*;

/// `GET /settings`, `health`: the rendezvous connection now.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct Health {
    #[serde(default)]
    connected: bool,
    #[serde(default)]
    relay: String,
    #[serde(default)]
    relay_detail: String,
    /// The reachability self-check: "yes", "no" (see `reachable_detail`),
    /// or empty while unknown.
    #[serde(default)]
    reachable: String,
    #[serde(default)]
    reachable_detail: String,
}

/// `GET /settings`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct SettingsView {
    #[serde(default)]
    library: String,
    /// The app can move the folder (cast-hs4).
    #[serde(default)]
    library_movable: bool,
    free_bytes: Option<u64>,
    total_bytes: Option<u64>,
    audio_secs_left: Option<u64>,
    video_secs_left: Option<u64>,
    rendezvous: Option<String>,
    #[serde(default)]
    health: Health,
    #[serde(default)]
    lan: Vec<String>,
    #[serde(default)]
    host: String,
    #[serde(default)]
    presence: bool,
    #[serde(default)]
    appear_offline: bool,
    #[serde(default)]
    contacts: usize,
    /// Beta updates on or off; `None` where this app cannot take them
    /// (docs/release.md, "Beta track"), which hides the choice.
    #[serde(default)]
    beta_updates: Option<bool>,
    /// Updates install by themselves once the app is quiet; `None` where the
    /// app does not update itself, which hides the choice.
    #[serde(default)]
    auto_updates: Option<bool>,
    /// The app checks for an update on request (the button shows).
    #[serde(default)]
    update_checks: bool,
    /// What the last check found, or is doing, in words.
    #[serde(default)]
    update_status: Option<String>,
    /// The version downloaded and ready to install.
    #[serde(default)]
    update_ready: Option<String>,
    /// Keep each track's WAV once its FLAC verifies, where a room does not
    /// say (cast-yztg); `None`: an older host without the setting.
    #[serde(default)]
    keep_wav: Option<bool>,
    /// The version running here; empty from a host older than the field.
    #[serde(default)]
    version: String,
    /// The operating system the host runs on, for a bug report.
    #[serde(default)]
    os: String,
    /// The app starts at login; `None` where no app embeds the host, which
    /// hides the choice.
    #[serde(default)]
    start_at_login: Option<bool>,
    /// The speech model the app downloads; `None` where it does not.
    #[serde(default)]
    speech_model: Option<SpeechModel>,
}

/// How far the speech model is (`GET /settings` `speech_model`).
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
struct SpeechModel {
    /// `downloading`, `failed` or `ready`.
    state: String,
    done_bytes: u64,
    total_bytes: u64,
    /// Why it failed.
    why: Option<String>,
}

/// How a status row reads: fine, needs a look, or off.
#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Ok,
    Warn,
    Off,
}

/// One status row: a dot, a headline and a plain explanation.
fn status_row(id: &'static str, tone: Tone, head: String, detail: String) -> impl IntoView {
    let class = match tone {
        Tone::Ok => "dot ok",
        Tone::Warn => "dot warn",
        Tone::Off => "dot off",
    };
    view! {
        <div id=id class="status-row">
            <span class=class aria-hidden="true"></span>
            <span class="status-text"><strong>{head}</strong>{(!detail.is_empty()).then(|| view! { <span class="small muted">{detail}</span> })}</span>
        </div>
    }
}

/// Bytes as gigabytes, one decimal under 10 GB.
fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g < 10.0 {
        format!("{g:.1} GB")
    } else {
        format!("{g:.0} GB")
    }
}

/// Seconds as whole hours, or minutes under two hours.
fn span(secs: u64) -> String {
    if secs < 7200 {
        format!("{} min", secs / 60)
    } else {
        format!("{} h", secs / 3600)
    }
}

/// The settings sections (each has an id the nav scrolls to).
#[component]
pub(super) fn SettingsPage(ui: Ui) -> impl IntoView {
    let data = RwSignal::new(SettingsView::default());
    let message = RwSignal::new(String::new());
    // Moving the recordings folder (cast-hs4): where to, and how many answers
    // since still named the old one.
    let moving = RwSignal::new(None::<(String, u32)>);
    let changing = RwSignal::new(false);
    let new_place = RwSignal::new(String::new());
    let refresh = move || {
        spawn_local(async move {
            match home_request("GET", "/settings", None).await {
                Ok(t) => match serde_json::from_str::<SettingsView>(&t) {
                    Ok(v) => {
                        match moving.get_untracked() {
                            Some((to, _)) if to == v.library => {
                                moving.set(None);
                                changing.set(false);
                                message.set("Recordings folder moved.".into());
                            }
                            // The host came back on the old folder: the move failed.
                            Some((_, n)) if n >= 3 => {
                                moving.set(None);
                                message.set("The folder could not be moved. Everything is still in the old one; the log has the details.".into());
                            }
                            Some((to, n)) => moving.set(Some((to, n + 1))),
                            None => {}
                        }
                        if data.get_untracked() != v {
                            data.set(v);
                        }
                    }
                    Err(e) => message.set(format!("settings not readable: {e}")),
                },
                // While the folder moves the host is away for a moment.
                Err(_) if moving.get_untracked().is_some() => {}
                Err(e) => message.set(e),
            }
        })
    };
    refresh();
    let timer = every(3000, refresh);
    on_cleanup(move || {
        if let Some(t) = timer {
            window().clear_interval_with_handle(t);
        }
    });
    let move_folder = move || {
        let to = new_place.get_untracked().trim().to_string();
        if to.is_empty() {
            return;
        }
        spawn_local(async move {
            let body = serde_json::json!({ "path": to.clone() }).to_string();
            match home_request("POST", "/settings/library", Some(body)).await {
                Ok(_) => {
                    moving.set(Some((to, 0)));
                    message.set("Moving the recordings folder...".into());
                }
                Err(e) => message.set(e),
            }
        })
    };
    let open_folder = move |_| {
        spawn_local(async move {
            match home_request("POST", "/folder/open", Some(r#"{"library":true}"#.into())).await {
                Ok(_) => message.set("Folder opened.".into()),
                Err(e) => message.set(e),
            }
        })
    };
    let set_beta = move |on: bool| {
        spawn_local(async move {
            let body = serde_json::json!({ "on": on }).to_string();
            match home_request("POST", "/settings/beta", Some(body)).await {
                Ok(_) => {
                    data.update(|d| d.beta_updates = Some(on));
                    message.set(if on {
                        "Beta updates on. Checking for one now.".into()
                    } else {
                        "Beta updates off.".into()
                    });
                }
                Err(e) => message.set(e),
            }
        })
    };
    let set_auto = move |on: bool| {
        spawn_local(async move {
            let body = serde_json::json!({ "on": on }).to_string();
            match home_request("POST", "/settings/auto-updates", Some(body)).await {
                Ok(_) => {
                    data.update(|d| d.auto_updates = Some(on));
                    message.set(if on {
                        "Automatic updates on.".into()
                    } else {
                        "Automatic updates off.".into()
                    });
                }
                Err(e) => message.set(e),
            }
        })
    };
    let set_login = move |input: web_sys::HtmlInputElement| {
        let on = input.checked();
        spawn_local(async move {
            let body = serde_json::json!({ "on": on }).to_string();
            match home_request("POST", "/settings/start-at-login", Some(body)).await {
                Ok(_) => {
                    data.update(|d| d.start_at_login = Some(on));
                    message.set(if on {
                        "Start at login on.".into()
                    } else {
                        "Start at login off.".into()
                    });
                }
                Err(e) => {
                    // The switch goes back to what is so.
                    input.set_checked(!on);
                    message.set(e);
                }
            }
        })
    };
    // Check for an update now, as the tray menu does (the status line says
    // what it finds), or install the one downloaded.
    let check_updates = move |_| {
        spawn_local(async move {
            data.update(|d| d.update_status = Some("Checking for updates...".into()));
            if let Err(e) = home_request("POST", "/settings/update-check", Some("{}".into())).await
            {
                message.set(e);
            }
            refresh();
        })
    };
    let install_update = move |_| {
        spawn_local(async move {
            match home_request("POST", "/settings/update", Some("{}".into())).await {
                Ok(_) => {
                    data.update(|d| d.update_status = Some("Restarting into the update...".into()))
                }
                Err(e) => message.set(e),
            }
        })
    };
    let set_keep_wav = move |on: bool| {
        spawn_local(async move {
            let body = serde_json::json!({ "keep_wav": on }).to_string();
            match home_request("POST", "/settings/storage", Some(body)).await {
                Ok(_) => {
                    data.update(|d| d.keep_wav = Some(on));
                    message.set(if on {
                        "WAV copies are kept.".into()
                    } else {
                        "WAV copies are deleted once their FLAC is verified.".into()
                    });
                }
                Err(e) => message.set(e),
            }
        })
    };
    let used = move || {
        let v = data.get();
        match (v.free_bytes, v.total_bytes) {
            (Some(f), Some(t)) if t > 0 => Some(100 - (f.min(t) * 100 / t)),
            _ => None,
        }
    };
    let reach = move || {
        let v = data.get();
        match (&v.rendezvous, v.health.connected) {
            (Some(_), true) if v.health.reachable == "no" => status_row(
                "status-reach",
                Tone::Warn,
                "Others can't reach this computer right now".into(),
                "Call links and contacts don't work for now. Castcorder keeps retrying.".into(),
            ),
            (Some(_), true) => status_row(
                "status-reach",
                Tone::Ok,
                "Guests can join from anywhere".into(),
                String::new(),
            ),
            (Some(_), false) => status_row(
                "status-reach",
                Tone::Warn,
                "Not connected to the server".into(),
                "Only guests on your network can join until it reconnects.".into(),
            ),
            (None, _) => status_row(
                "status-reach",
                Tone::Off,
                "Guests on your network only".into(),
                "Call links don't work over the internet: no server is set.".into(),
            ),
        }
    };
    let speech = move || {
        let m = data.get().speech_model.unwrap_or_default();
        match m.state.as_str() {
            "ready" => status_row(
                "status-speech",
                Tone::Ok,
                "Speech model downloaded".into(),
                "Calls you host are transcribed on this computer.".into(),
            ),
            "failed" => status_row(
                "status-speech",
                Tone::Warn,
                "The speech model did not download".into(),
                format!(
                    "{} Calls you host have no transcript until it is here.",
                    m.why.unwrap_or_default()
                ),
            ),
            _ => status_row(
                "status-speech",
                Tone::Off,
                format!(
                    "Downloading the speech model: {}% of {} MB",
                    m.done_bytes * 100 / m.total_bytes.max(1),
                    m.total_bytes / 1_000_000
                ),
                "Calls you host are transcribed once it is here.".into(),
            ),
        }
    };
    let retry_speech = move |_| {
        spawn_local(async move {
            if let Err(e) = home_request("POST", "/settings/speech-model", Some("{}".into())).await
            {
                message.set(e);
            }
            refresh();
        })
    };
    let relay = move || {
        let v = data.get();
        v.rendezvous.as_ref()?;
        Some(match v.health.relay.as_str() {
            "ready" => status_row(
                "status-relay",
                Tone::Ok,
                "Relay available".into(),
                "Used when a direct connection fails.".into(),
            ),
            "none" => status_row(
                "status-relay",
                Tone::Off,
                "No relay".into(),
                "Guests behind a strict firewall may not be able to join.".into(),
            ),
            "unavailable" => status_row(
                "status-relay",
                Tone::Warn,
                "Relay unavailable".into(),
                "Guests behind a strict firewall may not be able to join.".into(),
            ),
            _ => status_row(
                "status-relay",
                Tone::Off,
                "Relay not checked yet".into(),
                String::new(),
            ),
        })
    };
    let presence = move || {
        let v = data.get();
        let n = v.contacts;
        let contacts = format!("{n} contact{}", if n == 1 { "" } else { "s" });
        match (v.presence, v.appear_offline) {
            (true, false) => status_row(
                "status-presence",
                Tone::Ok,
                "Contacts see you as online".into(),
                contacts,
            ),
            (true, true) => status_row(
                "status-presence",
                Tone::Off,
                "You appear offline to your contacts".into(),
                format!("Change it under Contacts \u{b7} {contacts}"),
            ),
            (false, _) => status_row(
                "status-presence",
                Tone::Off,
                "Contacts can't see when you are online".into(),
                "No server is set.".into(),
            ),
        }
    };
    view! {
        <div class="settings-page">
            <span id="settings-message" class="small muted" role="status">{move || message.get()}</span>
            <super::person::PersonCard/>
            <section id="settings-appearance" class="settings-card" aria-labelledby="h-appearance">
                <h2 id="h-appearance">"Appearance"</h2>
                <div class="settings-line start">
                    <span class="settings-key">"Theme"</span>
                    <ThemeToggle ui=ui/>
                </div>
            </section>
            <section id="settings-app" class="settings-card" aria-labelledby="h-app">
                <h2 id="h-app">"App"</h2>
                <Show when=move || data.get().start_at_login.is_some()>
                    <label class="settings-line start">
                        <input id="start-at-login" type="checkbox" role="switch" class="switch"
                            prop:checked=move || data.get().start_at_login == Some(true)
                            on:change=move |ev| set_login(event_target(&ev))/>
                        <span class="settings-key">"Start at login"</span>
                    </label>
                    <span class="small muted">"Opens in the tray, so call links work and contacts can reach you."</span>
                </Show>
                <div class="settings-line start">
                    <a id="settings-report-bug" class="btn tiny outline" title="Opens a GitHub form in your browser" target="_blank" rel="noopener noreferrer"
                        href=move || data.with(|d| castcorder_core::bugreport::url(&d.version, &d.os))>"Report a bug"</a>
                </div>
            </section>
            <section id="settings-storage" class="settings-card" aria-labelledby="h-storage">
                <h2 id="h-storage">"Recordings folder"</h2>
                <div class="settings-line">
                    <code id="library-path" class="settings-path">{move || data.get().library}</code>
                    <button id="open-library" class="btn tiny" on:click=open_folder>"Open"</button>
                    <Show when=move || data.get().library_movable>
                        <button id="change-library" class="btn tiny outline" on:click=move |_| {
                            if !changing.get_untracked() {
                                new_place.set(data.get_untracked().library);
                            }
                            changing.update(|c| *c = !*c);
                        }>"Change..."</button>
                    </Show>
                </div>
                <form id="move-library" class="settings-move" hidden=move || !changing.get()
                    on:submit=move |ev: web_sys::SubmitEvent| { ev.prevent_default(); move_folder(); }>
                    <div class="settings-line start">
                        <label class="small muted" for="library-new">"Full path of a new or empty folder. Rooms, recordings and contacts all move."</label>
                        <Info id="move-library-info" about="moving the folder">"Moving to another drive makes a copy. Delete the old folder yourself afterwards."</Info>
                    </div>
                    <input id="library-new" class="settings-path-input" prop:value=move || new_place.get()
                        on:input=move |ev| new_place.set(event_target_value(&ev))/>
                    <span class="row">
                        <button type="button" class="btn tiny" on:click=move |_| changing.set(false)>"Cancel"</button>
                        <button id="move-library-go" type="submit" class="btn tiny primary" disabled=move || moving.get().is_some()>
                            {move || if moving.get().is_some() { "Moving..." } else { "Move here" }}
                        </button>
                    </span>
                </form>
                <Show when=move || used().is_some()>
                    <div class="disk-bar" role="img" aria-label=move || format!("{}% of the disk used", used().unwrap_or(0))>
                        <span style=move || format!("width: {}%", used().unwrap_or(0))></span>
                    </div>
                </Show>
                <div id="disk-free" class="settings-line small">
                    <span>{move || {
                        let v = data.get();
                        match (v.free_bytes, v.video_secs_left, v.audio_secs_left) {
                            (Some(f), Some(video), Some(audio)) => format!(
                                "{} free \u{b7} about {} of recording with video, {} audio only",
                                gb(f), span(video), span(audio)
                            ),
                            _ => "Free space not known".into(),
                        }
                    }}</span>
                    <span class="muted">{move || used().map(|u| format!("{u}% used")).unwrap_or_default()}</span>
                </div>
                <Show when=move || data.get().keep_wav.is_some()>
                    <div class="settings-line start">
                        <label class="settings-switch">
                            <input id="keep-wav" type="checkbox" role="switch" class="switch"
                                prop:checked=move || data.get().keep_wav != Some(false)
                                on:change=move |ev| set_keep_wav(event_target_checked(&ev))/>
                            <span class="settings-key">"Keep WAV copies"</span>
                        </label>
                        <Info id="keep-wav-info" about="WAV copies">"Every track is also saved as FLAC, which is lossless and about half the size. A room can have its own setting."</Info>
                    </div>
                    <span class="small muted">"Off: each WAV is deleted once its FLAC copy is verified."</span>
                </Show>
            </section>
            <Show when=move || data.get().speech_model.is_some()>
                <section id="settings-transcript" class="settings-card" aria-labelledby="h-transcript">
                    <h2 id="h-transcript">"Transcript"</h2>
                    {speech}
                    <Show when=move || data.get().speech_model.is_some_and(|m| m.state == "failed")>
                        <div class="settings-line start">
                            <button id="retry-speech" class="btn tiny outline" on:click=retry_speech>"Try again"</button>
                        </div>
                    </Show>
                </section>
            </Show>
            <Show when=move || !data.get().version.is_empty() || data.get().auto_updates.is_some() || data.get().beta_updates.is_some() || data.get().update_checks>
                <section id="settings-updates" class="settings-card" aria-labelledby="h-updates">
                    <h2 id="h-updates">"Updates"</h2>
                    <Show when=move || !data.get().version.is_empty()>
                        <div class="settings-line start">
                            <span class="settings-key">"Installed version"</span>
                            <span id="app-version" class="mono" title=move || data.get().version>{move || crate::version::label(&data.get().version)}</span>
                        </div>
                    </Show>
                    <Show when=move || data.get().update_checks>
                        <div class="settings-line start">
                            <Show when=move || data.get().update_ready.is_some()
                                fallback=move || view! {
                                    <button id="check-updates" class="btn tiny outline"
                                        on:click=check_updates>"Check for updates"</button>
                                }>
                                <button id="settings-install-update" class="btn tiny primary" on:click=install_update>
                                    {move || format!("Restart to update to {}", data.get().update_ready.unwrap_or_default())}
                                </button>
                            </Show>
                            <span id="update-status" class="small muted" aria-live="polite">{move || data.get().update_status.unwrap_or_default()}</span>
                        </div>
                    </Show>
                    <Show when=move || data.get().auto_updates.is_some()>
                        <div class="settings-line start">
                            <label class="settings-switch">
                                <input id="auto-updates" type="checkbox" role="switch" class="switch"
                                    prop:checked=move || data.get().auto_updates != Some(false)
                                    on:change=move |ev| set_auto(event_target_checked(&ev))/>
                                <span class="settings-key">"Automatic updates"</span>
                            </label>
                            <Info id="auto-updates-info" about="automatic updates">"Updates install while the window is closed, and Castcorder restarts in the tray. When this is off, an update you download installs when you quit."</Info>
                        </div>
                        <span class="small muted">"Never installs during a call or while recordings are being sent."</span>
                    </Show>
                    <Show when=move || data.get().beta_updates.is_some()>
                        <div class="settings-line start">
                            <label class="settings-switch">
                                <input id="beta-updates" type="checkbox" role="switch" class="switch"
                                    prop:checked=move || data.get().beta_updates == Some(true)
                                    on:change=move |ev| set_beta(event_target_checked(&ev))/>
                                <span class="settings-key">"Beta updates"</span>
                            </label>
                            <Info id="beta-updates-info" about="beta updates">"Turning this off keeps the version you have until a newer stable release is out."</Info>
                        </div>
                        <span class="small muted">"New versions about once a day, less tested than stable releases."</span>
                    </Show>
                </section>
            </Show>
            <section id="settings-connection" class="settings-card" aria-labelledby="h-connection">
                <h2 id="h-connection">"Connection"</h2>
                {reach}
                {relay}
                {presence}
                <details class="tech-details">
                    <summary>"Technical details"</summary>
                    <div class="small muted mono">
                        {move || data.get().lan.into_iter().map(|l| view! { <div>{format!("Local address {l}")}</div> }).collect_view()}
                        <div>{move || {
                            let v = data.get();
                            match v.rendezvous {
                                Some(r) => format!("Rendezvous {r} ({})", if v.health.connected { "connected" } else { "not connected" }),
                                None => "No rendezvous".into(),
                            }
                        }}</div>
                        // Why the server or the relay is not working, as the host was told.
                        {move || data.with(|v| [
                            ("Reachability", v.health.reachable_detail.clone()),
                            ("Relay", v.health.relay_detail.clone()),
                        ]).into_iter().filter(|(_, d)| !d.is_empty()).map(|(k, d)| view! { <div>{format!("{k}: {d}")}</div> }).collect_view()}
                        <div>{move || format!("Host key {}", data.get().host)}</div>
                    </div>
                </details>
            </section>
        </div>
    }
}
