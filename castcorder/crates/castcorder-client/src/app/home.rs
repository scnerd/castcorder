//! The host machine's home: what its own page (the desktop app's window,
//! `http://localhost:<port>/` with no query) shows before anyone joins
//! (docs/design.md "UI layout v2", cast-n56.1). A left nav (Rooms, Contacts,
//! Settings) with the person and how reachable this install is at its foot.
//! Rooms: per room one primary Join (the room's lobby, `/?room=NAME`), a
//! copy-link icon and a ... menu (Start a fresh call, People and settings,
//! Open recordings folder, Replace link), live status, and past calls folded
//! under a disclosure (Continue this call, Open folder). Talks to the host's
//! `/rooms` endpoints, which answer only this machine's own page
//! (castcorder-host `http`).

use serde::Deserialize;

use super::native::NATIVE_HEADER;
use super::person::flash;
use super::view::{Icon, Mark};
use super::*;

/// One call of a room, as `GET /rooms` says.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct HomeCall {
    id: String,
    started_ms: u64,
    takes: u32,
    live: bool,
    /// Hidden until "Show archived" (cast-bc4).
    #[serde(default)]
    archived: bool,
}

/// One recording the host still expects (offered, not yet whole), in any
/// call of the room, as `GET /rooms` says.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct HomeIncoming {
    #[serde(default)]
    call: String,
    take: u32,
    participant: String,
    #[serde(default)]
    file: String,
    /// How much is on the host, 0 to 99.
    #[serde(default)]
    percent: u8,
    /// `receiving`, `queued` (device connected) or `offline`.
    #[serde(default)]
    state: String,
    /// An original whose full-quality copy is on the host.
    #[serde(default)]
    copy: bool,
}

/// One room, as `GET /rooms` says.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub(super) struct HomeRoom {
    pub(super) name: String,
    /// The name it shows (cast-66n); older hosts: none, so `name`.
    #[serde(default)]
    pub(super) title: String,
    /// Hidden until "Show archived rooms" (cast-66n).
    #[serde(default)]
    archived: bool,
    link: Option<String>,
    /// The room's call secret, for the LAN link (`#lan.<secret>`).
    #[serde(default)]
    lan_secret: Option<String>,
    open: bool,
    locked: bool,
    password: bool,
    pub(super) live: bool,
    /// Who is in its call now.
    #[serde(default)]
    pub(super) here: Vec<String>,
    /// The take recording there now; older hosts: never said.
    #[serde(default)]
    pub(super) recording: Option<HomeTake>,
    current: Option<String>,
    calls: Vec<HomeCall>,
    default: bool,
    /// Persons trusted in it, by id.
    #[serde(default)]
    persons: Vec<String>,
    /// Of those, the producers there.
    #[serde(default)]
    producers: Vec<String>,
    /// Devices that joined with its link.
    #[serde(default)]
    devices: Vec<super::person::JoinedDev>,
    /// Who waits for a producer to join it now (cast-n56.9).
    #[serde(default)]
    waiting: Vec<String>,
    /// Recordings of its current call still arriving from their devices.
    #[serde(default)]
    incoming: Vec<HomeIncoming>,
    /// Keep WAVs after a verified FLAC; `None`: the host's default
    /// (cast-yztg).
    #[serde(default)]
    keep_wav: Option<bool>,
}

/// A take under way (the host's `RecordingTake`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub(super) struct HomeTake {
    pub(super) take: u32,
    started_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub(super) struct HomeData {
    pub(super) rooms: Vec<HomeRoom>,
    lan: Vec<String>,
    /// The host's reachability self-check: "yes", "no", or empty (unknown).
    #[serde(default)]
    reachable: String,
    /// Registered with the rendezvous now (an older host does not say).
    #[serde(default)]
    registered: Option<bool>,
}

/// One `/rooms` or `/folder/open` request; the answer's text, or the host's
/// reason.
pub(super) async fn home_request(
    method: &str,
    path: &str,
    body: Option<String>,
) -> Result<String, String> {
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
    let read = call(&resp, "text", &[])
        .map(Promise::from)
        .map_err(|e| describe(&e))?;
    let text = JsFuture::from(read)
        .await
        .map_err(|e| describe(&e))?
        .as_string()
        .unwrap_or_default();
    if get(&resp, "ok").is_truthy() {
        Ok(text)
    } else {
        Err(text)
    }
}

/// The name the host machine gave `room` (empty: none), for its lobby on
/// the host machine's own page, before the call says it.
pub(super) async fn local_room_title(room: &str) -> String {
    let Ok(t) = home_request("GET", "/rooms", None).await else {
        return String::new();
    };
    serde_json::from_str::<HomeData>(&t)
        .ok()
        .and_then(|d| d.rooms.into_iter().find(|r| r.name == room))
        .map(|r| r.title)
        .filter(|t| t != room)
        .unwrap_or_default()
}

/// `GET /person`, as far as the nav's foot needs it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct Who {
    #[serde(default)]
    name: String,
    #[serde(default)]
    device_name: String,
    /// The host app's version and operating system, for a bug report.
    #[serde(default)]
    version: String,
    #[serde(default)]
    os: String,
}

/// An invite to a call from a contact (`GET /contacts`, `invites`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct InviteIn {
    id: u64,
    from: String,
    room: String,
    link: String,
    #[serde(default)]
    in_call: Vec<String>,
    /// The room as the inviting host machine names it (cast-e29x).
    #[serde(default)]
    title: String,
}

/// An invite this install sent (`GET /contacts`, `invited`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct InviteOut {
    person: String,
    room: String,
    /// The host it is on, for a room joined elsewhere.
    #[serde(default)]
    host: Option<String>,
    delivered: bool,
}

/// `GET /contacts`, as far as the home's invites need it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct Invites {
    #[serde(default)]
    contacts: Vec<super::person::ContactItem>,
    #[serde(default)]
    invites: Vec<InviteIn>,
    #[serde(default)]
    invited: Vec<InviteOut>,
}

/// One room a contact's install shares with this person (`GET
/// /contacts/rooms`), for "Shared with you" (cast-journey).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct SharedIn {
    room: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    live: bool,
    #[serde(default)]
    in_call: Vec<String>,
    #[serde(default)]
    link: Option<String>,
}

/// One install's answer (`GET /contacts/rooms`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct SharedInstall {
    #[serde(default)]
    rooms: Vec<SharedIn>,
}

/// `GET /contacts/rooms`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct SharedAnswer {
    #[serde(default)]
    installs: Vec<SharedInstall>,
}

/// A room shared with this person, with whose it is.
#[derive(Clone, Debug, Default, PartialEq)]
struct SharedRoomCard {
    owner: String,
    room: SharedIn,
}

/// How often "Shared with you" asks contacts again (each ask opens a contact
/// link, so not every refresh).
const SHARED_EVERY_MS: i32 = 20_000;

/// How often the home asks whether the app downloaded an update (cast-b3k).
const UPDATE_EVERY_MS: i32 = 60_000;

/// The app's update as `GET /settings` tells it.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
struct UpdateView {
    /// The version downloaded and ready to install.
    #[serde(default)]
    update_ready: Option<String>,
}

/// The app's own link for a call link: `castcorder://` in place of the
/// scheme, which opens the app's call window on that room's lobby.
pub(super) fn app_link(link: &str) -> String {
    match link.split_once("://") {
        Some((_, rest)) => format!("castcorder://{rest}"),
        None => link.to_string(),
    }
}

/// "Ann and 2 others are in the call", or nothing.
fn in_call_line(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => format!("{one} is in the call"),
        [one, rest @ ..] => format!(
            "{one} and {} other{} are in the call",
            rest.len(),
            if rest.len() == 1 { "" } else { "s" }
        ),
    }
}

/// Where the home is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Rooms,
    Contacts,
    Settings,
}

fn local(ms: u64) -> crate::dates::Local {
    let d = js_sys::Date::new(&JsValue::from_f64(ms as f64));
    crate::dates::Local {
        year: d.get_full_year(),
        month: d.get_month(),
        date: d.get_date(),
        weekday: d.get_day(),
        hours: d.get_hours(),
        minutes: d.get_minutes(),
    }
}

/// "N take(s)".
fn takes(n: u32) -> String {
    format!("{n} take{}", if n == 1 { "" } else { "s" })
}

/// The line under a room's name: live, or its last call, or none yet.
fn room_line(r: &HomeRoom) -> String {
    if let Some(t) = &r.recording {
        let time = local(t.started_ms).clock();
        return format!("Recording take {} since {time}", t.take);
    }
    if r.live {
        return crate::endcall::live_now(&r.here);
    }
    match r.calls.iter().max_by_key(|c| c.started_ms) {
        Some(c) => format!("Last call {} - {}", when(c.started_ms), takes(c.takes)),
        None => "No calls yet".into(),
    }
}

/// A call's start as this machine's local date and time ("Mon, Nov 17, 09:05").
pub(super) fn when(ms: u64) -> String {
    local(ms).when(js_sys::Date::new_0().get_full_year())
}

/// A call by its start, or by its id when that is not known.
pub(super) fn call_name(started_ms: Option<u64>, id: &str) -> String {
    started_ms
        .filter(|ms| *ms > 0)
        .map_or_else(|| id.to_string(), when)
}

/// One recording of an earlier call the host still waits for, as the call
/// view lists it ([`owed_from_earlier`]).
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Earlier {
    /// The call, take and person.
    pub(super) what: String,
    /// Where it stands, in words.
    pub(super) label: String,
    /// The same, machine-readable (`data-state`).
    pub(super) key: &'static str,
}

/// What this host still waits for from every call but `call` of `room` (ids
/// are dates: two rooms' calls of a day share one), in any room
/// (cast-avuu): the call view otherwise shows its own call only, just when the
/// person who owes last week's recording may be in it. Host machine only.
pub(super) async fn owed_from_earlier(room: &str, call: &str) -> Result<Vec<Earlier>, String> {
    let text = home_request("GET", "/rooms", None).await?;
    let data: HomeData = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for r in &data.rooms {
        let earlier = |t: &&HomeIncoming| r.name != room || t.call != call;
        for t in r.incoming.iter().filter(earlier) {
            let started = r.calls.iter().find(|c| c.id == t.call);
            rows.push(Earlier {
                what: format!(
                    "{}, {}, take {}: {}",
                    if r.title.is_empty() {
                        &r.name
                    } else {
                        &r.title
                    },
                    call_name(started.map(|c| c.started_ms), &t.call),
                    t.take,
                    t.participant
                ),
                label: crate::incoming::label(&t.state, t.percent, !t.file.is_empty(), t.copy),
                key: crate::incoming::key(&t.state),
            });
        }
    }
    Ok(rows)
}

/// The link guests open for a room: through the rendezvous when there is
/// one, else the LAN link (with `?room=` but for the default room).
fn room_link(r: &HomeRoom, lan: &[String]) -> String {
    if let Some(l) = &r.link {
        return l.clone();
    }
    let frag = match r.lan_secret.as_deref() {
        Some(s) if !s.is_empty() => format!("#lan.{s}"),
        _ => String::new(),
    };
    match lan.first() {
        Some(base) if r.default => format!("{base}{frag}"),
        Some(base) => format!("{base}?room={}{frag}", r.name),
        None => String::new(),
    }
}

/// Whether this page is the host machine's home: its own page, opened with
/// no query and no call link.
pub(super) fn is_home_page() -> bool {
    let loc = window().location();
    is_local_page()
        && loc.search().unwrap_or_default().is_empty()
        && loc.hash().unwrap_or_default().len() <= 1
}

/// Whether this page was opened on the host machine itself.
pub(super) fn is_local_page() -> bool {
    let host = window().location().hostname().unwrap_or_default();
    matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

/// The home.
#[component]
pub(super) fn Home(ui: Ui) -> impl IntoView {
    let data = RwSignal::new(HomeData::default());
    let message = RwSignal::new(String::new());
    let new_name = RwSignal::new(String::new());
    let contacts = RwSignal::new(Vec::<super::person::ContactItem>::new());
    let who = RwSignal::new(Who::default());
    // Whether `GET /person` answered yet: the name prompt waits for it, so a
    // named person never sees it flash by (cast-evgr).
    let who_loaded = RwSignal::new(false);
    let first_name = RwSignal::new(String::new());
    let place = RwSignal::new(Place::Rooms);
    let invites = RwSignal::new(Invites::default());
    // Rooms contacts share with this person and can let them into (they hold
    // its call link), asked of their installs online (cast-journey).
    let shared = RwSignal::new(Vec::<SharedRoomCard>::new());
    // The rooms the app's call window joined on other hosts, as it last saved
    // them (cast-n56.9); empty in a plain browser.
    let joined = RwSignal::new(Vec::<super::rejoin::Room>::new());
    // Which rooms show their people and their past calls: kept across the
    // re-render a changed room gets.
    let open = Opened {
        people: RwSignal::new(Default::default()),
        past: RwSignal::new(Default::default()),
        invite: RwSignal::new(Default::default()),
        replace: RwSignal::new(Default::default()),
        end: RwSignal::new(Default::default()),
        archived: RwSignal::new(Default::default()),
        rename: RwSignal::new(Default::default()),
        rename_text: RwSignal::new(Default::default()),
        deleting: RwSignal::new(Default::default()),
        archived_rooms: RwSignal::new(false),
    };
    let refresh = move || {
        spawn_local(async move {
            match home_request("GET", "/rooms", None).await {
                Ok(t) => match serde_json::from_str::<HomeData>(&t) {
                    Ok(mut d) => {
                        d.rooms.sort_by_cached_key(|r| {
                            let latest = r.calls.iter().map(|c| c.started_ms).max();
                            let shown = if r.title.is_empty() {
                                &r.name
                            } else {
                                &r.title
                            };
                            (
                                crate::roomorder::rank(r.live, r.default, latest),
                                shown.to_lowercase(),
                            )
                        });
                        if data.get_untracked() != d {
                            data.set(d)
                        }
                    }
                    Err(e) => flash(message, format!("rooms not readable: {e}")),
                },
                Err(e) => flash(message, e),
            }
            if let Ok(t) = home_request("GET", "/contacts", None).await
                && let Ok(v) = serde_json::from_str::<Invites>(&t)
                && invites.get_untracked() != v
            {
                invites.set(v);
            }
            if let Ok(t) = home_request("GET", "/joined-rooms", None).await
                && let Ok(v) = serde_json::from_str::<Vec<super::rejoin::Room>>(&t)
                && joined.get_untracked() != v
            {
                joined.set(v);
            }
            if let Ok(t) = home_request("GET", "/person", None).await
                && let Ok(w) = serde_json::from_str::<Who>(&t)
            {
                if who.get_untracked() != w {
                    who.set(w);
                }
                if !who_loaded.get_untracked() {
                    who_loaded.set(true);
                }
            }
        })
    };
    refresh();
    let timer = every(2000, refresh);
    let ask_shared = move || {
        spawn_local(async move {
            // Contacts online now, once /contacts has been read.
            let online: Vec<(String, String)> = invites.with_untracked(|v| {
                v.contacts
                    .iter()
                    .filter(|c| !c.online.is_empty())
                    .map(|c| (c.id.clone(), c.label()))
                    .collect()
            });
            let mut cards = Vec::new();
            for (id, owner) in online {
                let path = format!(
                    "/contacts/rooms?person={}",
                    String::from(js_sys::encode_uri_component(&id))
                );
                if let Ok(t) = home_request("GET", &path, None).await
                    && let Ok(a) = serde_json::from_str::<SharedAnswer>(&t)
                {
                    for room in a.installs.into_iter().flat_map(|i| i.rooms) {
                        if room.link.is_some() {
                            cards.push(SharedRoomCard {
                                owner: owner.clone(),
                                room,
                            });
                        }
                    }
                }
            }
            if shared.get_untracked() != cards {
                shared.set(cards);
            }
        })
    };
    // How the joined rooms are now, asked of their hosts: each ask goes to
    // every host, so only while this page is looked at.
    let joined_said = RwSignal::new(Vec::<JoinedNow>::new());
    let asking_joined = StoredValue::new(false);
    let ask_joined = move || {
        let looked_at = window()
            .document()
            .is_some_and(|d| string(&d, "visibilityState") == "visible");
        if asking_joined.get_value()
            || !looked_at
            || place.get_untracked() != Place::Rooms
            || joined.with_untracked(|l| l.is_empty())
        {
            return;
        }
        asking_joined.set_value(true);
        spawn_local(async move {
            if let Ok(t) = home_request("GET", "/joined-rooms/status", None).await
                && let Ok(v) = serde_json::from_str::<Vec<JoinedNow>>(&t)
                && joined_said.get_untracked() != v
            {
                joined_said.set(v);
            }
            asking_joined.set_value(false);
        })
    };
    // At once when the list changes (this app just joined or left one) and
    // when the Rooms page is shown again.
    Effect::new(move |_| {
        joined.track();
        place.track();
        ask_joined();
    });
    let joined_timer = every(SHARED_EVERY_MS, ask_joined);
    let joined_now = move || {
        let said = joined_said.get();
        joined
            .get()
            .into_iter()
            .map(|r| {
                let now = said
                    .iter()
                    .find(|s| s.host == r.host && s.room == r.room)
                    .cloned()
                    .unwrap_or_default();
                (r, now)
            })
            .collect::<Vec<_>>()
    };
    // Not a second card for a room listed under "Rooms you joined".
    let shared_new = move || {
        let there = joined_now();
        let listed = |link: &Option<String>| {
            there.iter().any(|(r, now)| {
                let link_now = now.status.as_ref().and_then(|s| s.link.as_ref());
                !r.removed && link.as_ref() == Some(link_now.unwrap_or(&r.url))
            })
        };
        let mut cards = shared.get();
        cards.retain(|c| !listed(&c.room.link));
        cards
    };
    // The first ask once /contacts has answered, then every 20 s.
    let first_ask = window().set_timeout_with_callback_and_timeout_and_arguments_0(
        &wasm_bindgen::closure::Closure::once_into_js(ask_shared).into(),
        1500,
    );
    let shared_timer = every(SHARED_EVERY_MS, ask_shared);
    // An update the app downloaded (cast-b3k): offered until it installs.
    let update = RwSignal::new(None::<String>);
    let update_note = RwSignal::new(String::new());
    let ask_update = move || {
        spawn_local(async move {
            if let Ok(t) = home_request("GET", "/settings", None).await
                && let Ok(v) = serde_json::from_str::<UpdateView>(&t)
                && update.get_untracked() != v.update_ready
            {
                update.set(v.update_ready);
            }
        })
    };
    ask_update();
    let update_timer = every(UPDATE_EVERY_MS, ask_update);
    let install_update = move |_| {
        update_note.set("Restarting into the update...".into());
        spawn_local(async move {
            if let Err(e) = home_request("POST", "/settings/update", Some("{}".into())).await {
                update_note.set(e);
            }
        })
    };
    on_cleanup(move || {
        for t in [timer, shared_timer, joined_timer, update_timer]
            .into_iter()
            .flatten()
        {
            window().clear_interval_with_handle(t);
        }
        if let Ok(t) = first_ask {
            window().clear_timeout_with_handle(t);
        }
    });
    // Run a request, say what happened, then show the rooms afresh.
    let act = move |path: &'static str, body: serde_json::Value, done: &'static str| {
        spawn_local(async move {
            match home_request("POST", path, Some(body.to_string())).await {
                Ok(_) => flash(message, done.into()),
                Err(e) => flash(message, e),
            }
            refresh();
        })
    };
    // A fresh install has no name (cast-evgr): until one is saved, contacts
    // see "Someone without a name", so the Rooms page asks for it.
    let save_first_name = move || {
        let name = first_name.get_untracked();
        if name.trim().is_empty() {
            return;
        }
        spawn_local(async move {
            let body = serde_json::json!({ "name": name }).to_string();
            match home_request("POST", "/person", Some(body)).await {
                Ok(_) => {
                    first_name.set(String::new());
                    flash(message, "Saved. You can change it in Settings.".into());
                }
                Err(e) => flash(message, e),
            }
            refresh();
        })
    };
    // Trusted people picked for the new room (cast-40e.14).
    let new_people = RwSignal::new(Vec::<String>::new());
    let create_room = move || {
        let name = new_name.get_untracked();
        if name.trim().is_empty() {
            return;
        }
        new_name.set(String::new());
        let people = new_people.get_untracked();
        new_people.set(Vec::new());
        spawn_local(async move {
            let body = serde_json::json!({ "name": name }).to_string();
            match home_request("POST", "/rooms", Some(body)).await {
                Ok(t) => {
                    let room = serde_json::from_str::<serde_json::Value>(&t)
                        .ok()
                        .and_then(|v| v["room"].as_str().map(String::from))
                        .unwrap_or_default();
                    let mut failed = Vec::new();
                    for person in &people {
                        let body =
                            serde_json::json!({ "room": room, "person": person, "trust": true });
                        if let Err(e) =
                            home_request("POST", "/rooms/trust", Some(body.to_string())).await
                        {
                            failed.push(e);
                        }
                    }
                    flash(
                        message,
                        match (people.len(), failed.is_empty()) {
                            (0, _) => "Room made.".into(),
                            (n, true) => format!(
                                "Room made; it trusts {n} {}.",
                                if n == 1 { "person" } else { "people" }
                            ),
                            (_, false) => format!(
                                "Room made, but not every person was trusted: {}",
                                failed.join("; ")
                            ),
                        },
                    );
                }
                Err(e) => flash(message, e),
            }
            refresh();
        })
    };
    let contact_name = move |id: &str| {
        contacts.with(|l| {
            l.iter()
                .find(|c| c.id == id)
                .map(|c| c.label())
                .unwrap_or_default()
        })
    };
    let copied = RwSignal::new(String::new());
    let copy = move |room: String, link: String| {
        spawn_local(async move {
            let ok = copy_text(&link).await;
            // "!room" when the browser refused.
            copied.set(if ok { room } else { format!("!{room}") });
            crate::mailbox::sleep_ms(2000).await;
            copied.set(String::new());
        });
    };
    // Through the rendezvous once any room has a link there; else the LAN.
    let reach = move || {
        let d = data.get();
        if d.reachable == "no" {
            // The self-check found the rendezvous does not deliver to it.
            "Others can't reach this computer right now"
        } else if d.registered == Some(false) && d.rooms.iter().any(|r| r.link.is_some()) {
            "Not online: guests can't join by link yet"
        } else if d.rooms.iter().any(|r| r.link.is_some()) {
            "Reachable from anywhere"
        } else {
            "Reachable on this network only"
        }
    };
    // Rooms to invite a contact to, by name and the name they show; not
    // archived ones.
    let room_names = leptos::prelude::Signal::derive(move || {
        data.with(|d| {
            d.rooms
                .iter()
                .filter(|r| !r.archived)
                .map(|r| {
                    let shown = if r.title.is_empty() {
                        &r.name
                    } else {
                        &r.title
                    };
                    (r.name.clone(), shown.clone())
                })
                .collect::<Vec<_>>()
        })
    });
    let nav = move |p: Place, id: &'static str, label: &'static str, icon: &'static str| {
        view! {
            <button id=id class="home-nav-item" class:on=move || place.get() == p
                aria-current=move || if place.get() == p { "page" } else { "false" }
                on:click=move |_| place.set(p)>
                <Icon name=icon small=true/>{label}
            </button>
        }
    };
    view! {
        <div class="lobby home">
            <div class="home-shell">
                <nav class="home-nav" aria-label="Home">
                    <div class="brand"><Mark/> "Castcorder"</div>
                    {nav(Place::Rooms, "nav-rooms", "Rooms", "folder")}
                    {nav(Place::Contacts, "nav-contacts", "Contacts", "people")}
                    {nav(Place::Settings, "nav-settings", "Settings", "sliders")}
                    <Show when=move || place.get() == Place::Settings>
                        <div class="home-subnav" aria-label="Settings sections">
                            {[("person", "You and your devices"), ("settings-appearance", "Appearance"), ("settings-app", "App"),
                              ("settings-storage", "Recordings folder"), ("settings-updates", "Updates"), ("settings-connection", "Connection")]
                                .into_iter().map(|(id, label)| view! {
                                    <button class="home-subnav-item" data-section=id on:click=move |_| {
                                        if let Some(e) = window().document().and_then(|d| d.get_element_by_id(id)) {
                                            e.scroll_into_view();
                                        }
                                    }>{label}</button>
                                }).collect_view()}
                        </div>
                    </Show>
                    <div class="home-nav-foot">
                        <span id="home-who" class="home-who">{move || {
                            let w = who.get();
                            if w.name.is_empty() { "You".to_string() } else { w.name }
                        }}</span>
                        <span class="small muted">{move || who.get().device_name}</span>
                        <span id="reachability" class="small muted">{reach}</span>
                        <a id="report-bug" class="small" target="_blank" rel="noopener noreferrer"
                            href=move || castcorder_core::bugreport::url(&who.get().version, &who.get().os)>"Report a bug"</a>
                    </div>
                </nav>
                <div class="home-main">
                    <div id="update-ready" class="room-card update-ready" hidden=move || update.with(Option::is_none)>
                        <div class="room-head">
                            <div class="room-title"><h2>{move || format!("Castcorder {} is ready", update.get().unwrap_or_default())}</h2></div>
                            <span class="small muted room-line" id="update-note">{move || {
                                let n = update_note.get();
                                if n.is_empty() { "It installs when you restart the app or quit it.".to_string() } else { n }
                            }}</span>
                            <span class="room-actions">
                                <button id="install-update" class="btn primary" on:click=install_update>"Restart to update"</button>
                            </span>
                        </div>
                    </div>
                    <div id="ask-name" class="room-card ask-name"
                        hidden=move || place.get() != Place::Rooms || !who_loaded.get() || !who.with(|w| w.name.trim().is_empty())>
                        <div class="room-head">
                            <div class="room-title"><h2>"What's your name?"</h2></div>
                            <span class="small muted room-line">"Your contacts and the people you call see it."</span>
                        </div>
                        <div class="row">
                            <label class="sr-only" for="first-name">"Your name"</label>
                            <input id="first-name" placeholder="Your name" prop:value=move || first_name.get()
                                on:input=move |ev| first_name.set(event_target_value(&ev))
                                on:keydown=move |ev| if ev.key() == "Enter" { save_first_name() } />
                            <button id="save-first-name" class="btn primary" disabled=move || first_name.get().trim().is_empty()
                                on:click=move |_| save_first_name()>"Save"</button>
                        </div>
                    </div>
                    {move || {
                        // Every recording the host still expects, in any room
                        // or call: obvious on arrival, not only on its room's card.
                        let all: Vec<HomeIncoming> = data.with(|d| d.rooms.iter().flat_map(|r| r.incoming.clone()).collect());
                        let offline = all.iter().filter(|t| crate::incoming::key(&t.state) == "offline").count();
                        let originals = all.iter().filter(|t| t.copy).count();
                        crate::incoming::summary(all.len(), offline, originals).map(|line| view! {
                            <div id="still-to-arrive" class="room-card still-to-arrive" role="status" hidden=move || place.get() != Place::Rooms>
                                <div class="room-head">
                                    <div class="room-title"><h2>{line}</h2></div>
                                    <span class="small muted room-line">"Each room below lists them, with how much is here."</span>
                                </div>
                            </div>
                        })
                    }}
                    <ul id="invites" class="list" hidden=move || invites.get().invites.is_empty()>
                        <For each=move || invites.get().invites key=|i| i.id let:i>
                            {
                                let id = i.id;
                                view! {
                                    <li class="room-card invite" data-room=i.room.clone()>
                                        <div class="room-head">
                                            <div class="room-title"><h2>{format!("{} invites you to {}", i.from, if i.title.is_empty() { &i.room } else { &i.title })}</h2></div>
                                            <span class="small muted room-line">{in_call_line(&i.in_call)}</span>
                                            <span class="room-actions">
                                                <button class="btn dismiss-invite" on:click=move |_| act("/contacts/invite/dismiss", serde_json::json!({ "id": id }), "Dismissed.")>"Dismiss"</button>
                                                <a class="btn primary join-invite" href=app_link(&i.link)>"Join"</a>
                                            </span>
                                        </div>
                                    </li>
                                }
                            }
                        </For>
                    </ul>
                    <section id="shared-rooms" class="home-place" hidden=move || place.get() != Place::Rooms || shared_new().is_empty()>
                        <div class="home-head">
                            <h2>"Shared with you"</h2>
                        </div>
                        <ul class="list">
                            <For each=shared_new key=|c| format!("{c:?}") let:c>
                                {
                                    let shown = c.room.title.clone().unwrap_or_else(|| c.room.room.clone());
                                    let link = c.room.link.clone().unwrap_or_default();
                                    let live = c.room.live;
                                    let line = if live { in_call_line(&c.room.in_call) } else { String::new() };
                                    view! {
                                        <li class="room-card shared-room" class:live=live data-room=c.room.room.clone() data-owner=c.owner.clone()>
                                            <div class="room-head">
                                                <div class="room-title">
                                                    <h2>{shown}</h2>
                                                    <Show when=move || live><span class="chip ok">"Live"</span></Show>
                                                </div>
                                                <span class="small muted room-line">{format!("{}'s room", c.owner)}{if line.is_empty() { String::new() } else { format!(" \u{b7} {line}") }}</span>
                                                <span class="room-actions">
                                                    <a class="btn primary join-shared" href=app_link(&link)>"Join"</a>
                                                </span>
                                            </div>
                                        </li>
                                    }
                                }
                            </For>
                        </ul>
                    </section>
                    <section id="home-rooms" class="home-place" hidden=move || place.get() != Place::Rooms>
                        <div class="home-head">
                            <h1>"Rooms"</h1>
                            <super::hints::Hint id="rooms-link">"Each room keeps one link. Guests join with it; joining continues the room's call, or starts a new one if nobody has been in it for a while."</super::hints::Hint>
                        </div>
                        <div class="row">
                            <label class="sr-only" for="new-room-name">"New room name"</label>
                            <input id="new-room-name" placeholder="New room name" prop:value=move || new_name.get()
                                on:input=move |ev| new_name.set(event_target_value(&ev))
                                on:keydown=move |ev| if ev.key() == "Enter" { create_room() } />
                            <button id="create-room" class="btn" disabled=move || new_name.get().trim().is_empty() on:click=move |_| create_room()>"New room"</button>
                            <span id="home-message" class="small muted">{move || message.get()}</span>
                        </div>
                        <Show when=move || !new_name.get().trim().is_empty() && !contacts.with(|l| l.is_empty())>
                            <div id="new-room-people" class="new-room-people">
                                <span class="field">"Trusted people (optional)"</span>
                                <span class="small muted">"Contacts you add can always get in and see this room in their list. Anyone else joins with the link."</span>
                                <div class="row">
                                    {move || new_people.get().into_iter().map(|id| {
                                        let i2 = id.clone();
                                        view! {
                                            <span class="chip new-room-person" data-person=id.clone()>{contact_name(&id)}
                                                <button class="btn tiny ghost" aria-label="Take out" title="Take out"
                                                    on:click=move |_| new_people.update(|l| l.retain(|x| *x != i2))><Icon name="x" small=true/></button>
                                            </span>
                                        }
                                    }).collect_view()}
                                    <label class="sr-only" for="new-room-pick">"Add a contact"</label>
                                    <select id="new-room-pick" prop:value="" on:change=move |ev| {
                                        let v = event_target_value(&ev);
                                        if !v.is_empty() { new_people.update(|l| if !l.contains(&v) { l.push(v) }); }
                                    }>
                                        <option value="">"Add a contact..."</option>
                                        {move || contacts.get().into_iter().filter(|c| !new_people.with(|l| l.contains(&c.id))).map(|c| view! {
                                            <option value=c.id.clone()>{c.label()}</option>
                                        }).collect_view()}
                                    </select>
                                </div>
                            </div>
                        </Show>
                        <ul id="rooms" class="list">
                            <For each=move || data.get().rooms key=card_key let:r>
                                {room_card(r, data, contacts, invites, open, copied, copy, act)}
                            </For>
                        </ul>
                        {move || {
                            let hidden = data.with(|d| d.rooms.iter().filter(|r| r.archived).count());
                            (hidden != 0).then(|| view! {
                                <button id="toggle-archived-rooms" class="btn tiny outline" on:click=move |_| open.archived_rooms.update(|v| *v = !*v)>
                                    {move || if open.archived_rooms.get() { format!("Hide archived rooms ({hidden})") } else { format!("Show archived rooms ({hidden})") }}
                                </button>
                            })
                        }}
                        // Nothing to list, nothing to show: the section appears once this app has joined a room.
                        <Show when=move || !joined.get().is_empty()>
                        <div class="home-head joined">
                            <h2>"Rooms you joined"</h2>
                            // The rooms this app joined on other hosts live in its
                            // call window's lobby (docs/design.md "Rejoining").
                            <span class="small muted">"On other people's computers: " <a id="joined-rooms" href="castcorder://rooms" on:click=move |ev: web_sys::MouseEvent| {
                                // Firefox leaves the page ignoring later clicks after a
                                // navigation to a custom scheme (cast-qhv), so it stays
                                // put and the message below says what the link opens.
                                if is_firefox() {
                                    ev.prevent_default();
                                }
                                // The link opens the app's call window; say so, and what
                                // an empty answer means, where the click happened.
                                flash(message, "Rooms you joined opens in the app's call window; it lists calls once this app has joined one.".into());
                                super::person::show_element("home-message");
                            }>"Rooms you joined"</a></span>
                        </div>
                        <ul id="joined-cards" class="list">
                            <For each=joined_now key=|r| format!("{r:?}") let:r>
                                {joined_card(r.0, r.1, invites, open, copied, copy, act)}
                            </For>
                        </ul>
                        </Show>
                    </section>
                    <section id="home-contacts" class="home-place" hidden=move || place.get() != Place::Contacts>
                        <super::person::ContactsCard list=contacts rooms=room_names/>
                    </section>
                    <section id="home-settings" class="home-place" hidden=move || place.get() != Place::Settings>
                        <div class="home-head"><h1>"Settings"</h1></div>
                        <super::settings::SettingsPage ui=ui/>
                    </section>
                </div>
            </div>
        </div>
    }
}

/// What a joined room's host says of it now (`GET /joined-rooms/status`,
/// castcorder-host `joined`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct JoinedNow {
    host: String,
    room: String,
    /// `online`, `offline`, `link_changed` or `unknown`; empty until asked.
    state: String,
    /// The room as this person sees it there, if the host knows them.
    #[serde(default)]
    status: Option<castcorder_link::wire::RoomStatus>,
}

/// The app's link to a joined room, naming the call to rejoin or `new`.
fn call_link_to(link: &str, call: &str) -> String {
    app_link(&link.replacen("/#", &format!("/?call={call}#"), 1))
}

/// A room the app joined on another host, as a card like this host's own
/// rooms: Join and Copy link for everyone, and what a producer there may do
/// from here. What its host says of it (`now`) decides; until it answers, or
/// while it is offline, the card shows what this app last saw.
fn joined_card(
    r: super::rejoin::Room,
    now: JoinedNow,
    invites: RwSignal<Invites>,
    open: Opened,
    copied: RwSignal<String>,
    copy: impl Fn(String, String) + Copy + Send + Sync + 'static,
    act: impl Fn(&'static str, serde_json::Value, &'static str) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let status = now.status.unwrap_or_default();
    let removed = r.removed || status.removed;
    let link_changed = now.state == "link_changed";
    let live = status.live && !removed;
    // A trusted person is given the room's new link when it was replaced.
    let link = status.link.clone().unwrap_or_else(|| r.url.clone());
    let link = (!removed && !link_changed && link.contains("/#")).then_some(link);
    let line = if removed {
        "A producer removed you from this room.".to_string()
    } else if link_changed {
        "This room's link has changed. Ask its host for the new link.".to_string()
    } else if live {
        crate::endcall::live_now(&status.in_call)
    } else if r.last_ms > 0 {
        format!("You were last in it {}", when(r.last_ms))
    } else {
        String::new()
    };
    let chip = if removed {
        Some(("chip warn", "Removed"))
    } else if link_changed {
        Some(("chip warn", "Link changed"))
    } else if live {
        Some(("chip ok", "Live"))
    } else if now.state == "offline" {
        Some(("chip", "Host offline"))
    } else if status.busy {
        Some(("chip", "Host busy in another room"))
    } else {
        None
    };
    // The key its open panels are kept under; own rooms use their name alone.
    let key = format!("{}/{}", r.host, r.room);
    let mut calls: Vec<_> = r.calls.iter().filter(|c| !c.archived).cloned().collect();
    calls.reverse();
    let current = status.current.clone();
    let next = (link.is_some() && now.state == "online" && !status.room.is_empty()).then(|| {
        let name = current.as_deref().map(|id| {
            call_name(
                r.calls.iter().find(|c| c.id == id).map(|c| c.started_ms),
                id,
            )
        });
        crate::dates::next_call(live, name.as_deref())
    });
    let producer = status.producer && link.is_some();
    let menu = NodeRef::<leptos::html::Details>::new();
    let close_menu = move || {
        if let Some(d) = menu.get_untracked() {
            d.set_open(false);
        }
    };
    let (k1, k2, k3, k4) = (key.clone(), key.clone(), key.clone(), key.clone());
    let fresh = link
        .as_deref()
        .filter(|_| producer && status.fresh)
        .map(|l| call_link_to(l, castcorder_link::wire::NEW_CALL));
    let actions = link.clone().map(|link| {
        view! {
            <span class="room-actions">
                <a class="btn primary join-joined" href=app_link(&link)>"Join"</a>
                {copy_button(key.clone(), link, copied, copy)}
                {producer.then(|| view! {
                    <details class="room-menu" data-popup node_ref=menu>
                        <summary class="btn icon" title="More for this room" aria-label="More for this room">"..."</summary>
                        <div class="room-menu-items">
                            {fresh.map(|href| view! {
                                <a class="menu-item new-call" href=href title="Opens the room; the call starts when you join"
                                    on:click=move |_| close_menu()>"Start a fresh call"</a>
                            })}
                            <button class="menu-item invite-toggle" on:click=move |_| {
                                close_menu();
                                flip(open.invite, &k1, !open.invite.with_untracked(|s| s.contains(&k1)));
                            }>"Invite to a call now..."</button>
                        </div>
                    </details>
                })}
            </span>
        }
    });
    let count = calls.len();
    let rows = calls
        .into_iter()
        .map(|c| {
            let is_current = current.as_deref() == Some(c.id.as_str());
            let go_on = link
                .as_deref()
                .filter(|_| producer && !live && !status.busy && !is_current)
                .map(|l| call_link_to(l, &c.id));
            view! {
                <li class="call-row" data-call=c.id.clone() class:next=is_current>
                    <span class="call-when">{call_name(Some(c.started_ms), &c.id)}</span>
                    <span class="small call-takes">{takes(c.takes)}</span>
                    <span class="small muted call-id">{c.id.clone()}</span>
                    {(is_current && live).then(|| view! { <span class="chip ok">"Live"</span> })}
                    {(is_current && !live).then(|| view! { <span class="chip">"Next join"</span> })}
                    <span class="call-actions">
                        {go_on.map(|href| view! {
                            <a class="btn tiny continue-call" href=href title="Opens the room; the call goes on when you join">"Continue this call"</a>
                        })}
                    </span>
                </li>
            }
        })
        .collect_view();
    view! {
        <li class="room-card joined-card" data-joined-room=r.room.clone() data-state=now.state class:live=live>
            <div class="room-head">
                <div class="room-title">
                    <h2>{r.shown().to_string()}</h2>
                    {chip.map(|(class, words)| view! { <span class=class>{words}</span> })}
                </div>
                <span class="small muted room-line">{line}</span>
                {actions}
            </div>
            {next.map(|n| view! { <span class="small muted next-call">{n}</span> })}
            {producer.then(|| view! {
                <div class="room-people room-invite" hidden=move || !open.invite.with(|s| s.contains(&k2))>
                    {invite_list(r.room.clone(), Some(r.host.clone()), invites, act)}
                </div>
            })}
            {(count != 0).then(|| view! {
                <details class="past-calls" prop:open=move || open.past.with(|s| s.contains(&k3))
                    on:toggle=move |ev| flip(open.past, &k4, event_target::<web_sys::HtmlDetailsElement>(&ev).open())>
                    <summary class="small">{format!("Calls you were in ({count})")}</summary>
                    <ul class="list calls">{rows}</ul>
                </details>
            })}
        </li>
    }
}

/// Copies a room's call link; `key` tells which card's button says "Copied".
fn copy_button(
    key: String,
    link: String,
    copied: RwSignal<String>,
    copy: impl Fn(String, String) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let shown = key.clone();
    view! {
        <button class="btn icon copy-room-link" title="Copy the call link" on:click=move |_| copy(key.clone(), link.clone())>
            <Icon name="link" small=true/>
            {move || {
                let c = copied.get();
                if c == shown {
                    view! { <span class="copy-state">"Copied"</span> }.into_any()
                } else if c.strip_prefix('!') == Some(shown.as_str()) {
                    view! { <span class="copy-state bad">"Could not copy"</span> }.into_any()
                } else {
                    view! { <span class="sr-only">"Copy link"</span> }.into_any()
                }
            }}
        </button>
    }
}

/// The contacts to invite to `room`'s call: a room of this host, or one the
/// app joined on `host`.
fn invite_list(
    room: String,
    host: Option<String>,
    invites: RwSignal<Invites>,
    act: impl Fn(&'static str, serde_json::Value, &'static str) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <span class="small muted">"Invite contacts to this room's call. Someone offline gets it when back online."</span>
        <ul class="list invite-list">
            <For each=move || invites.get().contacts key=|c| c.id.clone() let:c>
                {
                    let (person, room, host) = (c.id.clone(), room.clone(), host.clone());
                    let body = serde_json::json!({ "person": person.clone(), "room": room.clone(), "host": host.clone() });
                    let state = move || {
                        let v = invites.get();
                        let online = v.contacts.iter().find(|x| x.id == person).is_some_and(|x| !x.online.is_empty());
                        match v.invited.iter().find(|o| o.person == person && o.room == room && o.host == host) {
                            Some(o) if o.delivered => "Invited".to_string(),
                            Some(_) => "Gets it when back online".to_string(),
                            None if online => "Online".to_string(),
                            None => "Offline".to_string(),
                        }
                    };
                    view! {
                        <li class="call-row invite-contact" data-person=c.id.clone()>
                            <span class="contact-name">{c.label()}</span>
                            <span class="small muted invite-state">{state}</span>
                            <span class="call-actions">
                                <button class="btn tiny send-invite" on:click=move |_| act("/contacts/invite", body.clone(), "Invite sent.")>"Invite"</button>
                            </span>
                        </li>
                    }
                }
            </For>
        </ul>
        <Show when=move || invites.get().contacts.is_empty()><span class="small muted">"No contacts yet: add one under Contacts."</span></Show>
    }
}

/// Which rooms show their people and their past calls, by name.
#[derive(Clone, Copy)]
struct Opened {
    people: RwSignal<std::collections::BTreeSet<String>>,
    past: RwSignal<std::collections::BTreeSet<String>>,
    invite: RwSignal<std::collections::BTreeSet<String>>,
    /// Rooms asking "replace the link?" (cast-7jv).
    replace: RwSignal<std::collections::BTreeSet<String>>,
    /// Rooms asking whether to end their live call.
    end: RwSignal<std::collections::BTreeSet<String>>,
    /// Rooms showing their archived calls too (cast-bc4).
    archived: RwSignal<std::collections::BTreeSet<String>>,
    /// Rooms being renamed (cast-66n).
    rename: RwSignal<std::collections::BTreeSet<String>>,
    /// What is typed as their new names: a card is drawn again when anything
    /// it shows changes, and must not lose it.
    rename_text: RwSignal<std::collections::BTreeMap<String, String>>,
    /// Calls ("room/call") asking "delete for good?", kept for the same reason.
    deleting: RwSignal<std::collections::BTreeSet<String>>,
    /// The Rooms list shows archived rooms too (cast-66n).
    archived_rooms: RwSignal<bool>,
}

/// Show or hide `room` in `set`.
fn flip(set: RwSignal<std::collections::BTreeSet<String>>, room: &str, on: bool) {
    if set.with_untracked(|s| s.contains(room)) != on {
        set.update(|s| {
            if on {
                s.insert(room.to_string());
            } else {
                s.remove(room);
            }
        });
    }
}

/// A room's card is drawn again when this changes: everything it shows but
/// who waits and what is still arriving, which change every few seconds while
/// files transfer (a card drawn again loses its focus, 2026-12-23).
fn card_key(r: &HomeRoom) -> String {
    let still = HomeRoom {
        waiting: Vec::new(),
        incoming: Vec::new(),
        ..r.clone()
    };
    format!("{still:?}")
}

/// One room on the home.
#[allow(clippy::too_many_arguments)]
fn room_card(
    r: HomeRoom,
    data: RwSignal<HomeData>,
    contacts: RwSignal<Vec<super::person::ContactItem>>,
    invites: RwSignal<Invites>,
    open: Opened,
    copied: RwSignal<String>,
    copy: impl Fn(String, String) + Copy + Send + Sync + 'static,
    act: impl Fn(&'static str, serde_json::Value, &'static str) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let name = r.name.clone();
    let title = if r.title.is_empty() {
        name.clone()
    } else {
        r.title.clone()
    };
    let room_archived = r.archived;
    let link = room_link(&r, &data.get_untracked().lan);
    let (n2, n3, n4) = (name.clone(), name.clone(), name.clone());
    let current = r.current.clone();
    let live = r.live;
    let line = room_line(&r);
    // What changes by the second is read from the list, not drawn with the
    // card ([`card_key`]).
    let of_room = {
        let name = name.clone();
        move |d: &HomeData| d.rooms.iter().find(|r| r.name == name).cloned()
    };
    let of_room2 = of_room.clone();
    let waiting = Memo::new(move |_| data.with(&of_room).map(|r| r.waiting).unwrap_or_default());
    let incoming = Memo::new(move |_| data.with(&of_room2).map(|r| r.incoming).unwrap_or_default());
    let summary = format!(
        "{}{}{}",
        if r.open {
            "Always open"
        } else {
            "Producer-gated"
        },
        if r.locked { ", locked" } else { "" },
        if r.password { ", password" } else { "" }
    );
    let mut calls = r.calls.clone();
    calls.reverse();
    let count = calls.len();
    let hidden = calls.iter().filter(|c| c.archived).count();
    let nm = StoredValue::new(name.clone());
    let ask_link = link.clone();
    let archived_shown = move || open.archived.with(|s| s.contains(&nm.get_value()));
    let (p1, p2, p3, p4) = (name.clone(), name.clone(), name.clone(), name.clone());
    let (i1, i2) = (name.clone(), name.clone());
    let inviting = move || open.invite.with(|s| s.contains(&i1));
    let (r1, r2, r3) = (name.clone(), name.clone(), name.clone());
    let live_take = r.recording.as_ref().map(|t| t.take);
    let (x1, x2, x3, x4) = (name.clone(), name.clone(), name.clone(), name.clone());
    let ending = move || live && open.end.with(|s| s.contains(&x1));
    let replacing = move || open.replace.with(|s| s.contains(&r1));
    let people = move || open.people.with(|s| s.contains(&p1));
    let (e1, e2, e3, e4) = (name.clone(), name.clone(), name.clone(), name.clone());
    let renaming = move || open.rename.with(|s| s.contains(&e1));
    let new_title = {
        let (n, t) = (name.clone(), title.clone());
        move || {
            open.rename_text
                .with(|m| m.get(&n).cloned())
                .unwrap_or_else(|| t.clone())
        }
    };
    let typed_title = new_title.clone();
    let started = StoredValue::new(
        r.calls
            .iter()
            .map(|c| (c.id.clone(), c.started_ms))
            .collect::<std::collections::BTreeMap<_, _>>(),
    );
    let menu = NodeRef::<leptos::html::Details>::new();
    let close_menu = move || {
        if let Some(d) = menu.get_untracked() {
            d.set_open(false);
        }
    };
    view! {
        <li class="room-card" data-room=name.clone() class:live=live class:archived=room_archived
            hidden=move || room_archived && !open.archived_rooms.get()>
            <div class="room-head">
                <div class="room-title">
                    <h2>{title.clone()}</h2>
                    <Show when=move || live><span class="chip ok">"Live"</span></Show>
                    <Show when=move || room_archived><span class="chip">"Archived"</span></Show>
                </div>
                <span class="small muted room-line">{line}</span>
                {move || crate::waiting::line(&waiting.get()).map(|w| view! {
                    <span class="room-waiting" role="status"><Icon name="people" small=true/>{w}</span>
                })}
                {move || (!incoming.with(Vec::is_empty)).then(|| {
                    let rows = incoming.get();
                    let mut away: Vec<&str> = rows.iter()
                        .filter(|t| crate::incoming::key(&t.state) == "offline")
                        .map(|t| t.participant.as_str())
                        .collect();
                    away.sort_unstable();
                    away.dedup();
                    let ask = crate::incoming::ask(&away).map(|line| {
                        let (key, text) = (format!("{}/ask", nm.get_value()), crate::incoming::message(&ask_link));
                        let shown = key.clone();
                        view! {
                            <p class="small incoming-ask">{line}" "
                                <button class="btn tiny outline copy-ask" on:click=move |_| copy(key.clone(), text.clone())>
                                    {move || {
                                        let c = copied.get();
                                        if c == shown { "Copied" }
                                        else if c.strip_prefix('!') == Some(shown.as_str()) { "Could not copy" }
                                        else { "Copy a message for them" }
                                    }}
                                </button>
                            </p>
                        }
                    });
                    view! {
                        <div class="room-incoming" role="status">
                            <h3>"Still to arrive"</h3>
                            <p class="small muted">"These recordings are safe on each person's device. Each finishes by itself while Castcorder (or the call page) is open on both ends."</p>
                            {ask}
                            <ul>
                                {rows.into_iter().map(|t| {
                                    let label = crate::incoming::label(&t.state, t.percent, !t.file.is_empty(), t.copy);
                                    let key = crate::incoming::key(&t.state);
                                    let body = serde_json::json!({ "room": nm.get_value(), "call": t.call.clone(), "take": t.take, "participant": t.participant.clone() });
                                    let stop = (key == "offline").then(|| view! {
                                        <button class="btn tiny ghost stop-waiting"
                                            title="Take it off this list. If it arrives after all, it is still saved."
                                            on:click=move |_| act("/rooms/stop-waiting", body.clone(), "No longer waiting for it. If it arrives after all, it is still saved.")>"Stop waiting"</button>
                                    });
                                    view! {
                                        <li class="incoming-track" data-take=t.take data-call=t.call.clone() data-state=key title=t.file.clone()>
                                            <span class="incoming-who">{format!("{} - take {} - {}", call_name(started.with_value(|s| s.get(&t.call).copied()), &t.call), t.take, t.participant)}</span>
                                            <progress max="100" value=t.percent></progress>
                                            <span class="incoming-pct">{label}</span>
                                            {stop}
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        </div>
                    }
                })}
                <span class="room-actions">
                    // Also when no producer is left in the call to stop it.
                    {r.recording.map(|t| view! {
                        <button class="take-btn stop home-stop-take" title="Stops the take for everyone in the call"
                            on:click=move |_| act("/take/stop", serde_json::json!({}), "Take stopped.")>{format!("Stop take {}", t.take)}</button>
                    })}
                    <a class="btn primary join-room" href=format!("/?room={}", name)>"Join"</a>
                    {copy_button(name.clone(), link.clone(), copied, copy)}
                    <details class="room-menu" data-popup node_ref=menu>
                        <summary class="btn icon" title="More for this room" aria-label="More for this room">"..."</summary>
                        <div class="room-menu-items">
                            <button class="menu-item new-call" on:click=move |_| { close_menu(); act("/rooms/call", serde_json::json!({ "room": n2.clone(), "call": null }), "New call started: the next to join lands in it."); }>"Start a fresh call"</button>
                            {live.then(|| view! {
                                <button class="menu-item end-room-call" on:click=move |_| { close_menu(); flip(open.end, &x2, true); }>"End call for everyone..."</button>
                            })}
                            <button class="menu-item invite-toggle" on:click=move |_| { close_menu(); flip(open.invite, &i2, !open.invite.with_untracked(|s| s.contains(&i2))); }>"Invite to a call now..."</button>
                            <button class="menu-item room-people-toggle" on:click=move |_| { close_menu(); flip(open.people, &p2, !open.people.with_untracked(|s| s.contains(&p2))); }>"People and settings..."</button>
                            <button class="menu-item open-room-folder" on:click=move |_| { close_menu(); act("/folder/open", serde_json::json!({ "room": n3.clone() }), "Folder opened."); }>"Open recordings folder"</button>
                            <button class="menu-item regen-room-link" title="The old link stops working; people in the call stay"
                                on:click=move |_| { close_menu(); flip(open.replace, &r2, true); }>"Replace link..."</button>
                            <button class="menu-item rename-room" on:click=move |_| { close_menu(); flip(open.rename, &e2, true); }>"Rename..."</button>
                            <button class="menu-item archive-room"
                                title=if room_archived { "Show this room in the list again" } else { "Hide this room from the list; its link and recordings stay" }
                                on:click=move |_| {
                                    close_menu();
                                    act("/rooms/archive", serde_json::json!({ "room": e3.clone(), "archived": !room_archived }),
                                        if room_archived { "Room back in the list." } else { "Room archived: \"Show archived rooms\" brings it back." });
                                }>{if room_archived { "Unarchive room" } else { "Archive room" }}</button>
                        </div>
                    </details>
                </span>
            </div>
            <span class="small muted next-call">{crate::dates::next_call(live, current.as_deref().map(|id| {
                call_name(r.calls.iter().find(|c| c.id == id).map(|c| c.started_ms), id)
            }).as_deref())}</span>
            <form class="room-people room-rename" hidden=move || !renaming()
                on:submit=move |ev: web_sys::SubmitEvent| {
                    ev.prevent_default();
                    let title = untrack(&typed_title);
                    flip(open.rename, &e4, false);
                    open.rename_text.update(|m| { m.remove(&e4); });
                    act("/rooms/rename", serde_json::json!({ "room": e4.clone(), "title": title }), "Room renamed.");
                }>
                <label class="small muted" for=format!("rename-{name}")>"Room name (its link and folder stay the same)"</label>
                <input class="rename-input" id=format!("rename-{name}") maxlength="80" prop:value=new_title
                    on:input={let n = name.clone(); move |ev| { let v = event_target_value(&ev); open.rename_text.update(|m| { m.insert(n.clone(), v); }) }}/>
                <span class="room-actions">
                    <button type="button" class="btn cancel-rename" on:click={let n = name.clone(); move |_| { flip(open.rename, &n, false); open.rename_text.update(|m| { m.remove(&n); }) }}>"Cancel"</button>
                    <button type="submit" class="btn primary save-rename">"Save"</button>
                </span>
            </form>
            <div class="room-people room-end" role="alertdialog" hidden=move || !ending()>
                <span class="small">{crate::endcall::consequence(live_take)}</span>
                <span class="room-actions">
                    <button class="btn cancel-end" on:click=move |_| flip(open.end, &x3, false)>"Cancel"</button>
                    <button class="btn danger confirm-end"
                        on:click=move |_| { flip(open.end, &x4, false); act("/rooms/end", serde_json::json!({ "room": x4.clone() }), "Call ended for everyone."); }>"End call"</button>
                </span>
            </div>
            <div class="room-people room-replace" role="alertdialog" hidden=move || !replacing()>
                <span class="small">"Replace this room's call link? The old link stops working for everyone, including copies pasted into invites or calendars. People already in the call stay."</span>
                <span class="room-actions">
                    <button class="btn cancel-replace" on:click=move |_| flip(open.replace, &r3, false)>"Cancel"</button>
                    <button class="btn primary confirm-replace" on:click={
                        let n = n4.clone();
                        let r = name.clone();
                        move |_| { flip(open.replace, &r, false); act("/rooms/link", serde_json::json!({ "room": n.clone() }), "New call link made; the old one no longer works."); }
                    }>"Replace link"</button>
                </span>
            </div>
            <div class="room-people room-invite" hidden=move || !inviting()>
                {invite_list(name.clone(), None, invites, act)}
            </div>
            <div class="room-people" hidden=move || !people()>
                <div class="linkbar">
                    <span class="small muted">"Call link"</span>
                    <code class="room-link" title="The link guests open to join this room">{link.clone()}</code>
                </div>
                <span class="small muted">{summary}</span>
                <span class="room-keep-wav-line">
                    <label class="small muted" for=format!("keep-wav-{name}")>"WAV copies"</label>
                    <select class="room-keep-wav" id=format!("keep-wav-{name}")
                        title="Every track is also saved as FLAC. Delete a WAV once its FLAC matches it exactly, keep it, or do as Settings says."
                        on:change={let n = name.clone(); move |ev| {
                            let keep = match event_target_value(&ev).as_str() {
                                "keep" => serde_json::json!(true),
                                "drop" => serde_json::json!(false),
                                _ => serde_json::Value::Null,
                            };
                            act("/rooms/keep-wav", serde_json::json!({ "room": n.clone(), "keep_wav": keep }), "WAV copies setting saved.");
                        }}>
                        <option value="" selected=r.keep_wav.is_none()>"As in Settings"</option>
                        <option value="keep" selected=r.keep_wav == Some(true)>"Keep"</option>
                        <option value="drop" selected=r.keep_wav == Some(false)>"Delete once the FLAC matches"</option>
                    </select>
                </span>
                <super::person::RoomTrust room=name.clone() trusted=r.persons.clone() producers=r.producers.clone()
                    devices=r.devices.clone() contacts=contacts/>
            </div>
            <Show when=move || count != 0>
                <details class="past-calls" prop:open={let p = p3.clone(); move || open.past.with(|s| s.contains(&p))}
                    on:toggle={let p = p4.clone(); move |ev| flip(open.past, &p, event_target::<web_sys::HtmlDetailsElement>(&ev).open())}>
                    <summary class="small">{format!("Calls ({})", count - hidden)}</summary>
                    <Show when=move || hidden != 0>
                        <button class="btn tiny outline toggle-archived" on:click=move |_| flip(open.archived, &nm.get_value(), !archived_shown())>
                            {move || if archived_shown() { format!("Hide archived ({hidden})") } else { format!("Show archived ({hidden})") }}
                        </button>
                    </Show>
                    <ul class="list calls">
                        {calls.clone().into_iter().map(|c| {
                            let (room_a, room_b, room_c, id_a, id_b, id_c) = (r.name.clone(), r.name.clone(), r.name.clone(), c.id.clone(), c.id.clone(), c.id.clone());
                            let (room_d, id_d) = (r.name.clone(), c.id.clone());
                            let ask_key = StoredValue::new(format!("{}/{}", r.name, c.id));
                            let asking = move || ask_key.with_value(|k| open.deleting.with(|s| s.contains(k)));
                            let ask = move |on: bool| ask_key.with_value(|k| flip(open.deleting, k, on));
                            let keep = NodeRef::<leptos::html::Button>::new();
                            let next = current.as_deref() == Some(c.id.as_str());
                            let clive = c.live;
                            let is_archived = c.archived;
                            let call_id = c.id.clone();
                            let shown = move || !is_archived || archived_shown();
                            view! {
                                <li class="call-row" data-call=c.id.clone() class:next=next class:archived=is_archived hidden=move || !shown()>
                                    <span class="call-when">{when(c.started_ms)}</span>
                                    <span class="small call-takes">{takes(c.takes)}</span>
                                    <span class="small muted call-id" title="Its folder in the room's recordings">{c.id.clone()}</span>
                                    {move || {
                                        let (missing, originals) = incoming.with(|l| {
                                            let here = l.iter().filter(|t| t.call == call_id);
                                            (here.clone().count(), here.filter(|t| t.copy).count())
                                        });
                                        crate::incoming::call_state(c.takes, missing, originals, clive).map(|words| view! {
                                            <span class="chip call-state" class:ok=missing == 0 class:warn={missing > 0}>{words}</span>
                                        })
                                    }}
                                    <Show when=move || clive><span class="chip ok">"Live"</span></Show>
                                    <Show when=move || next && !clive><span class="chip">"Next join"</span></Show>
                                    <Show when=move || is_archived><span class="chip">"Archived"</span></Show>
                                    <span class="call-actions">
                                        <button class="btn tiny continue-call" hidden=move || next || asking()
                                            on:click=move |_| act("/rooms/call", serde_json::json!({ "room": room_a.clone(), "call": id_a.clone() }), "This call continues: the next to join lands in it.")>"Continue this call"</button>
                                        <button class="btn tiny outline open-call-folder" hidden=asking
                                            on:click=move |_| act("/folder/open", serde_json::json!({ "room": room_b.clone(), "call": id_b.clone() }), "Folder opened.")>"Open folder"</button>
                                        <button class="btn tiny outline archive-call" disabled=clive hidden=asking
                                            title=if is_archived { "Show this call in the list again" } else { "Hide this call from the list; its recordings stay" }
                                            on:click=move |_| act("/rooms/archive", serde_json::json!({ "room": room_c.clone(), "call": id_c.clone(), "archived": !is_archived }),
                                                if is_archived { "Call restored to the list." } else { "Call archived: its recordings stay on disk." })>
                                            {if is_archived { "Unarchive" } else { "Archive" }}
                                        </button>
                                        <button class="btn tiny outline delete-call" disabled=clive hidden=asking
                                            title="Delete this call's recordings from this computer for good"
                                            on:click=move |_| {
                                                ask(true);
                                                request_animation_frame(move || if let Some(b) = keep.get_untracked() { let _ = b.focus(); });
                                            }>"Delete..."</button>
                                        <span class="delete-call-confirm" role="alertdialog" hidden=move || !asking()
                                            on:keydown=move |ev| if ev.key() == "Escape" { ask(false) }>
                                            <span class="small">"Delete every recording of this call from this computer? This cannot be undone."</span>
                                            <button class="btn tiny cancel-delete-call" node_ref=keep on:click=move |_| ask(false)>"Cancel"</button>
                                            <button class="btn tiny danger confirm-delete-call"
                                                on:click=move |_| {
                                                    ask(false);
                                                    act("/rooms/delete", serde_json::json!({ "room": room_d.clone(), "call": id_d.clone() }), "Call deleted.");
                                                }>"Delete forever"</button>
                                        </span>
                                    </span>
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                </details>
            </Show>
        </li>
    }
}

/// Whether this browser is Firefox (cast-qhv: it cannot be handed a
/// custom-scheme link by navigating).
fn is_firefox() -> bool {
    window()
        .navigator()
        .user_agent()
        .is_ok_and(|ua| ua.contains("Firefox/"))
}
