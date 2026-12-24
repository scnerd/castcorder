//! The host machine's own page: join and leave the call with a microphone the
//! host captures natively (castcorder-host `/native`), instead of this page's
//! microphone. Shown only on a localhost page of a host built with native
//! capture (the desktop app's window, `task host`). While joined, the other
//! inputs can each be recorded as a backup microphone (`/native/backup`): a
//! track of its own, recorded only, like a browser guest's backups.

use super::*;

/// The header every `/native` request carries (the host refuses others).
pub(super) const NATIVE_HEADER: &str = "X-Castcorder-Native";

/// What `GET /native` said.
#[derive(Clone, Debug, Default, PartialEq)]
struct NativeView {
    available: bool,
    joined: Option<String>,
    /// Display name and whether it is the default input.
    devices: Vec<(String, bool)>,
    error: String,
    /// Muted in the call (call-only: the host keeps recording it).
    muted: bool,
    /// The inputs recording as backup microphones.
    backups: Vec<String>,
}

/// The inputs that can be a backup beside `joined`: every listed device but
/// the one in the call (`default input` is the default device).
fn backup_choices(v: &NativeView) -> Vec<String> {
    let Some(joined) = &v.joined else {
        return vec![];
    };
    v.devices
        .iter()
        .filter(|(name, default)| name != joined && !(joined == "default input" && *default))
        .map(|(name, _)| name.clone())
        .collect()
}

fn parse(v: &JsValue) -> NativeView {
    let devices = get(v, "devices")
        .dyn_into::<Array>()
        .map(|a| {
            a.iter()
                .map(|d| (string(&d, "name"), get(&d, "default").is_truthy()))
                .collect()
        })
        .unwrap_or_default();
    NativeView {
        available: get(v, "available").is_truthy(),
        joined: get(v, "joined").as_string(),
        devices,
        error: string(v, "error"),
        muted: get(v, "muted").is_truthy(),
        backups: get(v, "backups")
            .dyn_into::<Array>()
            .map(|a| a.iter().filter_map(|b| b.as_string()).collect())
            .unwrap_or_default(),
    }
}

/// One `/native` request; the state it answers, or the host's reason.
async fn native_request(
    method: &str,
    path: &str,
    body: Option<String>,
) -> Result<NativeView, String> {
    let init = object();
    set(&init, "method", method);
    let headers = object();
    set(&headers, NATIVE_HEADER, "1");
    set(&init, "headers", headers);
    if let Some(b) = body {
        set(&init, "body", b);
    }
    let fetch =
        call(&window(), "fetch", &[&JsValue::from_str(path), &init]).map_err(|e| describe(&e))?;
    let resp = JsFuture::from(Promise::from(fetch))
        .await
        .map_err(|e| describe(&e))?;
    let read = |what: &str| {
        call(&resp, what, &[])
            .map(Promise::from)
            .map_err(|e| describe(&e))
    };
    if !get(&resp, "ok").is_truthy() {
        let text = JsFuture::from(read("text")?)
            .await
            .map_err(|e| describe(&e))?;
        return Err(text.as_string().unwrap_or_default());
    }
    let v = JsFuture::from(read("json")?)
        .await
        .map_err(|e| describe(&e))?;
    Ok(parse(&v))
}

/// Join or leave with the native microphone; on the host machine only.
#[component]
pub(super) fn NativeMic(
    /// The room to join (empty: the live room, else the default room).
    room: String,
    /// The lobby's name field: the name to join as. None in a call, where
    /// this page's own tile has that name already.
    #[prop(optional)]
    name: Option<RwSignal<String>>,
) -> impl IntoView {
    let typed = name;
    let state = RwSignal::new(NativeView::default());
    let device = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let message = RwSignal::new(String::new());
    let host = window().location().hostname().unwrap_or_default();
    if matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]") {
        spawn_local(async move {
            // A host without native capture, or an older one, hides this.
            if let Ok(s) = native_request("GET", "/native", None).await {
                info!(
                    available = s.available,
                    devices = s.devices.len(),
                    "native microphone"
                );
                state.set(s);
            }
        });
    }
    let joined = move || state.get().joined.is_some();
    let room = StoredValue::new(room);
    let act = move |join: bool| {
        busy.set(true);
        message.set(String::new());
        spawn_local(async move {
            let r = if join {
                let name = device.get_untracked();
                let room = room.get_value();
                let who = typed
                    .map(|n| castcorder_core::names::display_name(&n.get_untracked()))
                    .filter(|n| !n.is_empty());
                let body = serde_json::json!({
                    "device": (!name.is_empty()).then_some(name),
                    "room": (!room.is_empty()).then_some(room),
                    "name": who,
                });
                let r = native_request("POST", "/native/join", Some(body.to_string())).await;
                if let (Ok(_), Some(who)) = (&r, who) {
                    person::name_from_join(who);
                }
                r
            } else {
                native_request("POST", "/native/leave", None).await
            };
            match r {
                Ok(s) => state.set(s),
                Err(e) => {
                    warn!(error = %e, join, "native microphone");
                    message.set(e);
                }
            }
            busy.set(false);
        });
    };
    let mute = move |muted: bool| {
        spawn_local(async move {
            let body = serde_json::json!({ "muted": muted }).to_string();
            match native_request("POST", "/native/mute", Some(body)).await {
                Ok(s) => state.set(s),
                Err(e) => message.set(e),
            }
        });
    };
    // Changing the input while in the call switches it mid-take.
    let pick = move |name: String| {
        device.set(name.clone());
        if !state.get_untracked().joined.is_some() {
            return;
        }
        busy.set(true);
        message.set(String::new());
        spawn_local(async move {
            let body = serde_json::json!({ "device": (!name.is_empty()).then_some(name) });
            match native_request("POST", "/native/switch", Some(body.to_string())).await {
                Ok(s) => state.set(s),
                Err(e) => message.set(e),
            }
            busy.set(false);
        });
    };
    // A backup microphone on (recorded beside the joined one) or off.
    let backup = move |name: String, on: bool| {
        busy.set(true);
        message.set(String::new());
        spawn_local(async move {
            let body = serde_json::json!({ "device": name, "on": on }).to_string();
            match native_request("POST", "/native/backup", Some(body)).await {
                Ok(s) => state.set(s),
                Err(e) => {
                    warn!(error = %e, on, "backup microphone");
                    message.set(e);
                }
            }
            busy.set(false);
        });
    };
    view! {
        <Show when=move || state.get().available>
            <div class="native">
            <h2>"Or use the microphone on this machine"</h2>
            <span class="small muted">"The host records it directly, at full quality."</span>
            <div class="native-row">
                <label class="sr-only" for="native-device">"Microphone on this machine"</label>
                <select id="native-device" disabled=move || busy.get()
                    on:change=move |ev| pick(event_target_value(&ev))>
                    <option value="">"Default input"</option>
                    <For each=move || state.get().devices key=|d| d.0.clone() let:d>
                        <option value=d.0.clone()>{format!("{}{}", d.0, if d.1 { " (default)" } else { "" })}</option>
                    </For>
                </select>
                <button id="native-join" class="btn" disabled=move || joined() || busy.get() on:click=move |_| act(true)>
                    "Join with this microphone"</button>
                <button id="native-leave" class="btn outline" disabled=move || !joined() || busy.get() on:click=move |_| act(false)>
                    "Leave"</button>
                // Call-only, as in the dock: the track keeps recording.
                <button id="native-mute" class="btn"
                    aria-pressed=move || if state.get().muted { "true" } else { "false" }
                    title="Mute in the call only: the host keeps recording this microphone"
                    disabled=move || !joined() || busy.get() on:click=move |_| mute(!state.get_untracked().muted)>
                    {move || if state.get().muted { "Unmute" } else { "Mute" }}</button>
            </div>
            <Show when=move || !backup_choices(&state.get()).is_empty()>
                <fieldset id="native-backups" class="native-backups">
                    <legend class="small">"Backup microphones (recorded only, each a track of its own)"</legend>
                    <For each=move || backup_choices(&state.get()) key=|d| d.clone() let:d>
                        {
                            let name = StoredValue::new(d.clone());
                            view! {
                                <label class="small check">
                                    <input type="checkbox" role="switch" class="switch native-backup" data-device=d.clone()
                                        disabled=move || busy.get()
                                        prop:checked=move || state.get().backups.contains(&name.get_value())
                                        on:change=move |ev| backup(name.get_value(), event_target_checked(&ev)) />
                                    " " {d.clone()}
                                </label>
                            }
                        }
                    </For>
                </fieldset>
            </Show>
            <span class="small muted"><span id="native-state">{move || match state.get().joined {
                    Some(j) => format!("in the call with {j}"),
                    None => "not in the call".to_string(),
                }}</span>
                " " <code id="native-result">{move || {
                    let e = state.get().error;
                    let m = message.get();
                    if m.is_empty() { e } else { m }
                }}</code></span>
            </div>
        </Show>
    }
}
