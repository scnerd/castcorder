//! A deliberately small blocking HTTP/1.1 server: one thread per connection,
//! one request per connection (`Connection: close`), over plain TCP or rustls.
//! It serves the client build and carries signaling and producer commands.
//!
//! - `GET /role` answers `{"producer":bool,"host":HOST}`: `producer` is true
//!   only on the localhost listener, i.e. for a page opened on the host
//!   machine itself; HOST is this host's id (castcorder-link `HostId`,
//!   encoded), the audience LAN pages sign their offers for.
//!   On the localhost listener it also carries `"link"` (the rendezvous call
//!   link or null) and `"lan"` (the LAN https links the host prints), so the
//!   host machine's page can show the call link before anyone joins.
//! - `POST /offer?name=X` takes `{"type":"offer","sdp":...,"device":ID,
//!   "password":P?,"proof":PROOF,"sync":B?,"cert":CERT?}` (any content
//!   type; CERT is castcorder-link `person::DeviceCert`; PROOF is
//!   castcorder-link `identity::DeviceProof` with audience HOST; required) and
//!   returns the answer in the same
//!   shape. The room decides first (castcorder-host `room`): an offer on the
//!   localhost listener is at the host machine; a refusal is 403 (`kicked:`,
//!   `locked:`, `wrong_password:`, `bad_device:`) or 503 (`waiting:` a
//!   producer-gated call with no producer in it yet). `"sync":true` asks for
//!   a sync-only connection (docs/design.md "Background sync");
//!   `"call":ID` rejoins that call; `"status":true` is a status query (the
//!   proof signs a nonce in `sdp`) answered with castcorder-link
//!   `HostStatus` JSON (docs/design.md "Rejoining").
//! - `POST /link` (any listener) takes a sealed link request (castcorder-link
//!   `person`; base64url text) and answers the sealed answer as text, or 400
//!   if it does not open with this host's key (castcorder-host `person`).
//! - `POST /contact` (any listener) takes a sealed contact request the same
//!   way (castcorder-host `contact`).
//! - Contacts, for the host machine's own page only (the same guard):
//!   `GET /contacts` answers [`crate::contact::View`] (`?look=1`: the home
//!   is open, so presence pings every contact install, at most every few
//!   minutes); `POST /contacts/code` `{"minutes":M?,"once":B?,"name":N?}` (a day and
//!   single use unless given) answers `{"links":[...],"code":FRAGMENT}`, a
//!   new contact code (with `"id":N`: a listed one again, no new link); `POST /contacts/code/cancel` `{"id":N}` stops one;
//!   `POST /contacts/add` `{"code":CODE}` asks the code's person in the
//!   background (the first install to use a code is added at once);
//!   `POST /contacts/nickname` `{"person":ID,"nickname":N}`;
//!   `POST /contacts/remove` `{"person":ID}`; `POST /contacts/presence`
//!   `{"appear_offline":B}`. Each answers the view, or 409
//!   with why. `POST /rooms/trust` `{"room":R,"person":ID,"trust":B}` trusts
//!   a contact's whole person in a room (or stops), answering `{}` or 409.
//! - The person, for the host machine's own page only (the same guard as
//!   `/native`): `GET /person` answers [`crate::person::View`] (never the
//!   key); `POST /person` `{"name":N?,"device_name":D?}` renames;
//!   `POST /person/code` answers `{"links":[...],"code":FRAGMENT}`, a new
//!   one-time link; `POST /person/decide` `{"device":ID,"approve":B}`;
//!   `POST /person/join` `{"code":LINK}` links this install to another
//!   person in the background; `POST /person/revoke` `{"device":ID}` removes
//!   one of the person's devices; `POST /person/leave` takes this install
//!   out of its person (it starts over as a new one, cast-cs9). Each answers the view, or 409 with why.
//! - Producer controls go over the control channel (castcorder-protocol
//!   `Request::StartTake`, `Request::Room`), authorized per device role. For
//!   scripts on the host machine only (403 elsewhere): `POST /take/start` and `POST /take/stop`
//!   answer `{"take":N,"hostUs":T}` (T: when, on the host timeline, in us)
//!   or 409; `GET /status` answers
//!   `{"take":"...","guests":["name (guest N)",...]}`.
//! - The host machine's own participant, for the producer page on the host
//!   machine only: the localhost listener, a loopback `Host` header and the
//!   `X-Castcorder-Native` header (else 403). `GET /native` answers
//!   [`crate::NativeState`] as JSON (`available`, `joined`, `devices`,
//!   `error`); `POST /native/join` takes `{"device":NAME|null}` (null: the
//!   default input; optional `"name"`: whom it joins as) and `POST /native/leave` leaves; both answer the state,
//!   or 409 with the reason. `POST /native/backup` takes
//!   `{"device":NAME,"on":true|false}`: record that input as a backup
//!   microphone beside the joined one (a track of its own), or stop; it
//!   answers the state (its `backups`), or 409 with the reason.
//! - `POST /folder/open`, under the same guard: opens the call's folder
//!   (`<library>/<call>`) in the host machine's file manager; 204, or 409
//!   with the reason. It takes no path: only that folder is ever opened.
//! - Any other `GET` serves a file from the client build (flat directory;
//!   `/` is `index.html`).

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use tracing::{debug, info, warn};

use crate::call::Command;

const MAX_HEAD: usize = 64 * 1024;
const MAX_BODY: usize = 1024 * 1024;
/// How often a listener checks whether the host is stopping.
const ACCEPT_POLL: Duration = Duration::from_millis(20);

/// What every listener shares.
pub struct App {
    /// Commands to the host thread.
    pub tx: Mutex<mpsc::Sender<Command>>,
    /// The client build (trunk dist directory).
    pub dist: PathBuf,
    /// This host's id (castcorder-link `HostId`, encoded): the audience
    /// offers are signed for.
    pub host_id: String,
    /// The host key, to open sealed offers sent straight to this install on
    /// the LAN (`POST /mailbox`, castcorder-host `lan`).
    pub host_key: Arc<castcorder_link::HostKey>,
    /// The host's own participant (`/native`).
    pub native: Arc<crate::participant::NativeCtl>,
    /// The library (`/folder/open`, `/rooms`).
    pub library: PathBuf,
    /// Every room's call link through the rendezvous, once registered.
    pub call_links: crate::rendezvous::Links,
    /// The LAN join links (`https://<ip>:<port>/`), as the host prints them.
    pub lan_links: Vec<String>,
    /// This install's person (`/person...`, `/link`).
    pub persons: crate::person::Persons,
    /// This install's contacts (`/contacts...`, `/contact`).
    pub contacts: crate::contact::Contacts,
    /// Contact links (`/contacts/rooms`), with a rendezvous.
    pub contact_links: Option<crate::contact_link::Links>,
    /// Moves the library for the app embedding the host (cast-hs4).
    pub relocate: Option<crate::library::Relocate>,
    /// The embedding app's update (cast-b3k).
    pub update: Option<crate::appupdate::AppUpdate>,
    /// The embedding app's start at login (Settings, App).
    pub start_at_login: Option<crate::loginitem::StartAtLogin>,
    /// The speech models the app downloads (Settings, Transcript).
    pub speech: Option<crate::speech::SpeechModels>,
    /// The host's default for keeping WAVs after a verified FLAC (cast-yztg).
    pub keep_wav: crate::wavpolicy::KeepWav,
    /// Asks the hosts of the rooms joined elsewhere (`/joined-rooms/status`).
    pub joined: Arc<crate::joined::Asks>,
}

/// `GET /person`: the person as the home shows it (never the key).
/// `GET /settings` (cast-n56.2): the recordings folder and its volume, and
/// how this host is reachable, and the version running (Settings, Updates).
fn settings_json(app: &App) -> String {
    use castcorder_core::diskspace;
    let disk = castcorder_port_disk::FsStorage::new(&app.library).ok();
    let free = disk
        .as_ref()
        .and_then(|d| castcorder_port_disk::Storage::free_space(d).ok());
    let total = disk.as_ref().and_then(|d| d.volume_total_space().ok());
    let contacts = app.contacts.view(crate::wall_ms());
    let health = app
        .call_links
        .health
        .lock()
        .map(|h| h.clone())
        .unwrap_or_default();
    serde_json::json!({
        "library": std::path::absolute(&app.library).unwrap_or_else(|_| app.library.clone()).display().to_string(),
        "library_movable": app.relocate.is_some(),
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "start_at_login": app.start_at_login.as_ref().map(|s| (s.on)()),
        "speech_model": app.speech.as_ref().map(|m| m.view()),
        "update_ready": app.update.as_ref().and_then(|u| (u.ready)()),
        "beta_updates": app.update.as_ref().and_then(|u| u.beta.as_ref()).map(|b| (b.on)()),
        "auto_updates": app.update.as_ref().and_then(|u| u.auto.as_ref()).map(|a| (a.on)()),
        "update_checks": app.update.as_ref().is_some_and(|u| u.checks.is_some()),
        "update_status": app.update.as_ref().and_then(|u| u.checks.as_ref()).and_then(|c| (c.status)()),
        "keep_wav": app.keep_wav.get(),
        "free_bytes": free,
        "total_bytes": total,
        "audio_secs_left": free.map(|f| diskspace::seconds_left(f, false)),
        "video_secs_left": free.map(|f| diskspace::seconds_left(f, true)),
        "rendezvous": app.call_links.base.as_ref().map(|b| b.base.clone()),
        "health": health,
        "lan": app.lan_links,
        "host": app.host_id,
        "presence": contacts.presence,
        "appear_offline": contacts.appear_offline,
        "contacts": contacts.contacts.len(),
    })
    .to_string()
}

fn person_json(app: &App) -> String {
    let mut v = serde_json::to_value(app.persons.view(crate::wall_ms())).unwrap_or_default();
    // Where a bug report starts: the home's "Report a bug" link prefills them.
    if let Some(o) = v.as_object_mut() {
        o.insert("version".into(), env!("CARGO_PKG_VERSION").into());
        o.insert("os".into(), std::env::consts::OS.into());
    }
    v.to_string()
}

/// A link or contact code's links (its `fragment`): through the rendezvous
/// once registered, and to each LAN listener.
pub fn code_links(
    app_links: &crate::rendezvous::Links,
    lan: &[String],
    fragment: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(b) = app_links.base.as_ref()
        && app_links
            .registered
            .load(std::sync::atomic::Ordering::SeqCst)
    {
        out.push(format!(
            "{}/v/{}/#{fragment}",
            b.base.trim_end_matches('/'),
            b.version
        ));
    }
    out.extend(
        lan.iter()
            .map(|l| format!("{}/#{fragment}", l.trim_end_matches('/'))),
    );
    out
}

/// A contact code's links: the public one alone once there is one. A contact
/// is someone elsewhere, for whom a LAN address (`10.0.0.x`) never works and
/// only confuses; with no rendezvous the LAN links are all there is, so they
/// stay (cast-6no).
pub fn contact_links(
    app_links: &crate::rendezvous::Links,
    lan: &[String],
    fragment: &str,
) -> Vec<String> {
    let mut links = code_links(app_links, lan, fragment);
    let public = app_links.base.is_some()
        && app_links
            .registered
            .load(std::sync::atomic::Ordering::SeqCst);
    if public {
        links.truncate(1);
    }
    links
}

/// `GET /contacts`: the contacts as the home shows them.
fn contacts_json(app: &App) -> String {
    serde_json::to_string(&app.contacts.view(crate::wall_ms())).unwrap_or_default()
}

/// The body of the home's contact requests (`/contacts...`).
#[derive(serde::Deserialize, Default)]
struct ContactRequest {
    #[serde(default)]
    code: Option<String>,
    /// `/contacts/code`: how long it lasts, in minutes (cast-ek4).
    #[serde(default)]
    minutes: Option<u64>,
    /// `/contacts/code`: only the first person to use it is added.
    #[serde(default)]
    once: Option<bool>,
    /// `/contacts/code`: what its maker calls it.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    person: Option<String>,
    #[serde(default)]
    nickname: Option<String>,
    #[serde(default)]
    appear_offline: bool,
    #[serde(default)]
    room: Option<String>,
    /// `/contacts/invite`: the host `room` is on, when joined elsewhere.
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    id: Option<u64>,
}

/// `POST /rooms/trust`.
#[derive(serde::Deserialize)]
struct TrustRequest {
    room: String,
    person: String,
    trust: bool,
    /// Also set their role there: producer (`true`) or guest.
    #[serde(default)]
    producer: Option<bool>,
}

fn contact_post(app: &App, path: &str, r: ContactRequest) -> Response {
    let done = |res: Result<(), String>| match res {
        Ok(()) => json(200, contacts_json(app)),
        Err(e) => text(409, e),
    };
    let person = || r.person.clone().ok_or_else(|| "no person".to_string());
    match path {
        // With `person`: for that person, chosen in a call (cast-40e.10).
        "/contacts/code" => match r.person.as_deref().map_or_else(
            || {
                let mut terms = crate::contact::Terms::default();
                if let Some(m) = r.minutes {
                    terms.ttl_ms = m.saturating_mul(60_000);
                }
                if let Some(once) = r.once {
                    terms.once = once;
                }
                match r.id {
                    // Copy a listed link again.
                    Some(id) => app
                        .contacts
                        .code_by_id(id, crate::wall_ms())
                        .ok_or_else(|| io::Error::other("no such contact link")),
                    None => app.contacts.new_code_named(
                        terms,
                        r.name.as_deref().unwrap_or(""),
                        crate::wall_ms(),
                    ),
                }
            },
            |p| app.contacts.new_code_for(p, crate::wall_ms()),
        ) {
            Ok(code) => json(
                200,
                serde_json::json!({
                    "links": contact_links(&app.call_links, &app.lan_links, &code.fragment()),
                    "code": code.fragment(),
                })
                .to_string(),
            ),
            Err(e) => text(409, e.to_string()),
        },
        "/contacts/code/cancel" => done(
            r.id.ok_or_else(|| "no contact link".to_string())
                .and_then(|id| app.contacts.cancel_code(id)),
        ),
        "/contacts/add" => done(
            r.code
                .clone()
                .ok_or_else(|| "no contact code".to_string())
                .and_then(|c| {
                    app.contacts
                        .add(&c, app.call_links.base.as_ref().map(|b| b.base.clone()))
                }),
        ),
        "/contacts/nickname" => done(person().and_then(|p| {
            app.contacts
                .set_nickname(&p, r.nickname.as_deref().unwrap_or_default())
        })),
        "/contacts/presence" => done(app.contacts.set_appear_offline(r.appear_offline)),
        "/contacts/invite" => done(person().and_then(|p| {
            let room = r.room.clone().ok_or("no room")?;
            // A room joined on another host.
            if let Some(host) = &r.host {
                let invite = app.joined.invite(&app.library, host, &room)?;
                return app.contacts.invite(&p, invite, crate::wall_ms());
            }
            let in_call = ask(app, |reply| Command::InCall {
                room: room.clone(),
                reply,
            })
            .unwrap_or_default();
            let (in_call, title) = in_call;
            let invite = crate::invite::make(&app.call_links, &room, title, in_call)?;
            app.contacts.invite(&p, invite, crate::wall_ms())
        })),
        "/contacts/invite/dismiss" => done(
            r.id.ok_or_else(|| "no invite".to_string())
                .and_then(|id| app.contacts.dismiss_invite(id)),
        ),
        _ => done(person().and_then(|p| app.contacts.remove(&p))),
    }
}

fn person_post(app: &App, path: &str, r: PersonRequest) -> Response {
    let now = crate::wall_ms();
    let done = |res: Result<(), String>| match res {
        Ok(()) => json(200, person_json(app)),
        Err(e) => text(409, e),
    };
    match path {
        "/person" => done(
            app.persons
                .set_names(r.name.as_deref(), r.device_name.as_deref())
                .map_err(|e| e.to_string()),
        ),
        "/person/code" => match app.persons.new_code(now) {
            Ok(code) => json(
                200,
                serde_json::json!({
                    "links": code_links(&app.call_links, &app.lan_links, &code.fragment()),
                    "code": code.fragment(),
                })
                .to_string(),
            ),
            Err(e) => text(409, e.to_string()),
        },
        "/person/decide" => done(
            r.device
                .ok_or_else(|| "no device".to_string())
                .and_then(|d| app.persons.decide(&d, r.approve)),
        ),
        "/person/revoke" => done(
            r.device
                .ok_or_else(|| "no device".to_string())
                .and_then(|d| app.persons.revoke(&d, now)),
        ),
        "/person/leave" => done(crate::leave_person(
            &app.persons,
            &app.contacts,
            app.call_links.base.as_ref().map(|b| b.base.as_str()),
        )),
        _ => done(
            r.code
                .ok_or_else(|| "no link code".to_string())
                .and_then(|c| {
                    app.contacts
                        .join_person(&c, app.call_links.base.as_ref().map(|b| b.base.clone()))
                }),
        ),
    }
}

/// The header a `/native` request must carry. A page on another origin
/// cannot add it without a CORS preflight, which this server never grants.
const NATIVE_HEADER: &str = "x-castcorder-native";

struct Request {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
    /// The `Host` header's host, without the port.
    host: String,
    /// It carried [`NATIVE_HEADER`].
    native_header: bool,
    /// The `Host` header as sent (with its port).
    host_port: String,
    /// The `Origin` header, if any.
    origin: Option<String>,
    /// The `Sec-Fetch-Site` header, if any.
    fetch_site: Option<String>,
}

/// Whether a request to the localhost listener comes from the host machine's
/// own page (or a plain navigation or script), not from another website:
/// a loopback `Host` (no DNS rebinding), no `Sec-Fetch-Site` saying the page
/// is cross-site, and an `Origin`, if sent, that is this listener's own.
/// Without this any page the user visits could read the call link from
/// `/role`, join as the host machine through `/offer`, or start takes.
fn local_origin_ok(req: &Request) -> bool {
    let loopback = |h: &str| matches!(h, "" | "localhost" | "127.0.0.1" | "[::1]");
    if !loopback(req.host.as_str()) {
        return false;
    }
    if let Some(site) = req.fetch_site.as_deref()
        && !matches!(site, "same-origin" | "none")
    {
        return false;
    }
    match req.origin.as_deref() {
        None => true,
        Some(o) => o
            .strip_prefix("http://")
            .is_some_and(|h| h == req.host_port && !req.host_port.is_empty()),
    }
}

/// The `/native` guard: the localhost listener, a loopback `Host` (no DNS
/// rebinding), and [`NATIVE_HEADER`] (no cross-site requests).
fn native_allowed(req: &Request, producer: bool) -> bool {
    producer
        && req.native_header
        && matches!(req.host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

#[derive(Default, serde::Deserialize)]
struct NativeJoin {
    /// The input's display name; absent or null: the default input.
    #[serde(default)]
    device: Option<String>,
    /// The room to join (absent: the live room, else the default room).
    #[serde(default)]
    room: Option<String>,
    /// The name to join as (absent: the host's own `--name`).
    #[serde(default)]
    name: Option<String>,
}

/// The body of the home's requests (`/rooms...`, `/folder/open`).
#[derive(Default, serde::Deserialize)]
struct HomeRequest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    room: Option<String>,
    #[serde(default)]
    call: Option<String>,
    /// `/rooms/archive`: hide the call, or the room when no call is named
    /// (else bring it back).
    #[serde(default)]
    archived: bool,
    /// `/rooms/rename`: the room's new name (blank: its folder name).
    #[serde(default)]
    title: Option<String>,
    /// `/rooms/stop-waiting`: the take, and whose recordings of it.
    /// `/folder/open`: a take's lined-up tracks (its folder until there are
    /// any); 0: the whole call.
    #[serde(default)]
    take: u32,
    #[serde(default)]
    participant: Option<String>,
    /// `/folder/open`: the whole recordings folder (Settings).
    #[serde(default)]
    library: bool,
    /// `/rooms/keep-wav`: keep WAVs after a verified FLAC, delete them, or
    /// (`null`) follow the host's default (cast-yztg).
    #[serde(default)]
    keep_wav: Option<bool>,
}

/// A room's call secret as a LAN page carries it (`#lan.<secret>`), if the
/// room has one.
fn lan_secret(app: &App, room: &str) -> Option<String> {
    app.call_links
        .secrets
        .lock()
        .ok()?
        .rooms
        .get(room)
        .map(|s| s.encode())
}

/// `rooms` as JSON, each with its `lan_secret`.
fn with_lan_secrets(app: &App, rooms: &impl serde::Serialize) -> serde_json::Value {
    let mut v = serde_json::to_value(rooms).unwrap_or_default();
    if let Some(list) = v.as_array_mut() {
        for r in list {
            let secret = r["name"].as_str().and_then(|n| lan_secret(app, n));
            r["lan_secret"] = serde_json::json!(secret);
        }
    }
    v
}

/// The room a LAN offer is for: LAN changes how a guest is routed, not what
/// it needs, so it must show the call secret like any joiner. `room` is the
/// page's `?room=` (the secret's own room when absent); the room's name, or
/// the `wrong_secret:` refusal.
fn lan_room(
    secrets: &crate::rendezvous::Secrets,
    room: Option<&str>,
    secret: Option<&str>,
) -> Result<String, String> {
    let refused = || {
        "wrong_secret: this call needs its link (the secret in it); ask the host for a fresh one"
            .to_string()
    };
    let by_secret = secret
        .and_then(|s| secrets.room_of(s))
        .ok_or_else(refused)?;
    match room {
        Some(r) if r != by_secret => Err(refused()),
        _ => Ok(by_secret),
    }
}

/// The folder `/folder/open` opens: a room's call (`room` and `call`), a
/// room (`room`), else the open call, else the default room. Names are
/// checked to be folder names, so nothing outside the library opens.
fn folder(app: &App, pick: &HomeRequest) -> Result<PathBuf, String> {
    let safe = |s: &str| crate::rooms::room_slug(s) == s && !s.is_empty();
    if pick.library {
        return Ok(app.library.clone());
    }
    match (&pick.room, &pick.call) {
        (Some(r), Some(c)) if safe(r) && safe(c) => Ok(app.library.join(r).join(c)),
        (Some(r), None) if safe(r) => Ok(app.library.join(r)),
        (None, None) => Ok(ask(app, |reply| Command::Current { reply })
            .flatten()
            .map(|(_, _, d)| d)
            .unwrap_or_else(|| app.library.join(app.call_links.default_room()))),
        _ => Err("not a room or call of this host".into()),
    }
}

/// The folder of a take's tracks to edit in `call`: the lined-up ones once
/// there are any, else the take's own, else the call's.
fn take_to_edit(call: &Path, take: u32) -> PathBuf {
    let take = call.join(format!("take{take:02}"));
    let aligned = take.join(castcorder_align::ALIGNED_DIR);
    // Empty while the take is still being aligned.
    let any = std::fs::read_dir(&aligned).is_ok_and(|mut d| d.next().is_some());
    [any.then_some(aligned), Some(take)]
        .into_iter()
        .flatten()
        .find(|d| d.is_dir())
        .unwrap_or_else(|| call.to_path_buf())
}

/// A query parameter, percent-decoded; `None` if absent or empty.
fn query_param(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
        .map(percent_decode)
        .filter(|v| !v.is_empty())
}

struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

fn text(status: u16, body: impl Into<String>) -> Response {
    Response {
        status,
        content_type: "text/plain; charset=utf-8",
        body: body.into().into_bytes(),
    }
}

fn json(status: u16, body: String) -> Response {
    Response {
        status,
        content_type: "application/json",
        body: body.into_bytes(),
    }
}

/// Serve `listener` on a new thread until `stop` is set; the listener is
/// closed when the thread ends. `tls` makes it HTTPS; `producer` marks
/// requests as coming from the host machine's own browser.
pub fn serve(
    listener: TcpListener,
    app: Arc<App>,
    tls: Option<Arc<rustls::ServerConfig>>,
    producer: bool,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    // Non-blocking accepts, so the thread sees `stop` within a poll.
    if let Err(e) = listener.set_nonblocking(true) {
        warn!(error = %e, "listener stays blocking: stopping the host waits for one more connection");
    }
    thread::Builder::new()
        .name(if producer { "http-local" } else { "https" }.into())
        .spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let stream = match listener.accept() {
                    Ok((s, _)) => s,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(ACCEPT_POLL);
                        continue;
                    }
                    Err(_) => continue,
                };
                // Accepted sockets may inherit non-blocking mode (Windows).
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let app = app.clone();
                let tls = tls.clone();
                let _ = thread::Builder::new().name("conn".into()).spawn(move || {
                    let peer = stream
                        .peer_addr()
                        .map(|a| a.to_string())
                        .unwrap_or_default();
                    if let Err(e) = connection(stream, &app, tls, producer) {
                        debug!(peer = %peer, error = %e, "http connection ended with an error");
                    }
                });
            }
        })
        .expect("spawn http thread")
}

fn connection(
    stream: TcpStream,
    app: &App,
    tls: Option<Arc<rustls::ServerConfig>>,
    producer: bool,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    match tls {
        None => exchange(stream, app, producer),
        Some(cfg) => {
            let conn = rustls::ServerConnection::new(cfg).map_err(io::Error::other)?;
            let mut s = rustls::StreamOwned::new(conn, stream);
            exchange(&mut s, app, producer)?;
            s.conn.send_close_notify();
            s.flush()
        }
    }
}

fn exchange(mut stream: impl Read + Write, app: &App, producer: bool) -> io::Result<()> {
    let req = read_request(&mut stream)?;
    let resp = handle(app, &req, producer);
    if resp.status >= 400 {
        info!(method = %req.method, path = %req.path, status = resp.status, "http request refused");
    }
    let reason = match resp.status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        421 => "Misdirected Request",
        503 => "Service Unavailable",
        _ => "Error",
    };
    // Browser guests on other origins reach the LAN listener (CORS); the
    // localhost listener is for the host machine's own page and grants no
    // other origin anything.
    let cors = if producer {
        ""
    } else {
        "Access-Control-Allow-Origin: *\r\n"
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{cors}Connection: close\r\n\r\n",
        resp.status,
        resp.content_type,
        resp.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()
}

fn read_request(stream: impl Read) -> io::Result<Request> {
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "bad request line",
        ));
    };
    let (method, target) = (method.to_string(), target.to_string());
    let mut length = 0usize;
    let mut host = String::new();
    let mut native_header = false;
    let mut host_port = String::new();
    let mut origin = None;
    let mut fetch_site = None;
    let mut head = line.len();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        head += line.len();
        if head > MAX_HEAD {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "head too long"));
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            if k.eq_ignore_ascii_case("content-length") {
                length = v.parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("host") {
                host = host_without_port(v).to_ascii_lowercase();
                host_port = v.to_ascii_lowercase();
            } else if k.eq_ignore_ascii_case("origin") {
                origin = Some(v.to_ascii_lowercase());
            } else if k.eq_ignore_ascii_case("sec-fetch-site") {
                fetch_site = Some(v.to_ascii_lowercase());
            } else if k.eq_ignore_ascii_case(NATIVE_HEADER) {
                native_header = true;
            }
        }
    }
    if length > MAX_BODY {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "body too long"));
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body)?;
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    Ok(Request {
        method,
        path: path.to_string(),
        query: query.to_string(),
        body,
        host,
        native_header,
        host_port,
        origin,
        fetch_site,
    })
}

/// `localhost:27801` -> `localhost`, `[::1]:1` -> `[::1]`.
fn host_without_port(v: &str) -> &str {
    if v.starts_with('[') {
        return v.find(']').map(|i| &v[..=i]).unwrap_or(v);
    }
    v.rsplit_once(':').map(|(h, _)| h).unwrap_or(v)
}

#[derive(serde::Deserialize)]
struct Sdp {
    sdp: String,
    /// The browser profile's device id.
    #[serde(default)]
    device: String,
    /// The call password, if the guest typed one.
    #[serde(default)]
    password: Option<String>,
    /// The room's call secret (a LAN page carries it in its fragment).
    #[serde(default)]
    secret: Option<String>,
    /// The device key proof (audience: the host id).
    #[serde(default)]
    proof: Option<castcorder_link::DeviceProof>,
    /// A sync-only connection (data channels only, not a participant).
    #[serde(default)]
    sync: bool,
    /// A status query (`sdp` is then the nonce the proof signs).
    #[serde(default)]
    status: bool,
    /// Rejoin this call of the room.
    #[serde(default)]
    call: Option<String>,
    /// The person certificate for the proof's key, if linked.
    #[serde(default)]
    cert: Option<castcorder_link::DeviceCert>,
}

/// The body of the home's person requests (`/person...`).
#[derive(Default, serde::Deserialize)]
struct PersonRequest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    device_name: Option<String>,
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    approve: bool,
    #[serde(default)]
    code: Option<String>,
}

/// The HTTP status of an offer refusal: 503 while waiting for a producer,
/// 403 for a security refusal (kicked, locked, wrong password, bad device),
/// 400 for anything else (a bad offer).
fn refusal_status(message: &str) -> u16 {
    let code = message.split_once(':').map(|(c, _)| c).unwrap_or_default();
    match code {
        "waiting" => 503,
        "kicked" | "locked" | "wrong_password" | "bad_device" | "not_current" | "wrong_secret" => {
            403
        }
        // A room this host does not have: the guest's page stops asking.
        "unknown_room" => 404,
        _ => 400,
    }
}

fn ask<T>(app: &App, make: impl FnOnce(mpsc::Sender<T>) -> Command) -> Option<T> {
    let (reply, rx) = mpsc::channel();
    app.tx.lock().ok()?.send(make(reply)).ok()?;
    rx.recv_timeout(Duration::from_secs(10)).ok()
}

/// A guest's display name as the host keeps it (tiles, `room.json`, logs):
/// any text, cleaned by [`castcorder_core::names::display_name`]; `guest` if
/// nothing is left. Not a file name: those use `file_slug`.
pub fn clean_label(raw: &str) -> String {
    castcorder_core::names::display_name(raw)
}

/// [`clean_label`], `guest` if nothing is left.
pub fn clean_name(raw: &str) -> String {
    let name = castcorder_core::names::display_name(raw);
    if name.is_empty() {
        "guest".into()
    } else {
        name
    }
}

/// A guest's name as stream ids and logs-by-stream use it: ASCII letters and
/// digits only (`-` separates the id's parts), at most 16, `guest` if none
/// are left. Not unique; the id carries a guest number.
pub fn stream_name(display: &str) -> String {
    let name: String = display
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(16)
        .collect();
    if name.is_empty() {
        "guest".into()
    } else {
        name
    }
}

/// The name in a `/offer` query: the `name=` value, percent-decoded.
fn query_name(query: &str) -> String {
    clean_name(&percent_decode(
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix("name="))
            .unwrap_or("guest"),
    ))
}

/// Percent-decode a URL component (`+` stays a plus). Bytes that are not
/// valid UTF-8 become U+FFFD; a stray `%` is kept.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (
            b[i],
            b.get(i + 1).and_then(|c| hex(*c)),
            b.get(i + 2).and_then(|c| hex(*c)),
        ) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn handle(app: &App, req: &Request, producer: bool) -> Response {
    // The localhost listener answers the host machine's own page only.
    if producer && !local_origin_ok(req) {
        return text(
            403,
            "the host machine's page answers only requests from itself",
        );
    }
    let gone = || text(500, "host thread not answering");
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/role") => {
            let mut role = serde_json::json!({ "producer": producer, "host": app.host_id });
            if producer {
                // The host machine's page only: the room's call link to show
                // and copy (`?room=`, else the default room).
                let room = query_param(&req.query, "room")
                    .unwrap_or_else(|| app.call_links.default_room());
                role["link"] = serde_json::json!(app.call_links.link(&room));
                role["lan"] = serde_json::json!(app.lan_links);
                // What a LAN guest must show to join this room (its page's
                // `#lan.<secret>`): the same call secret as any other joiner.
                role["lan_secret"] = serde_json::json!(lan_secret(app, &room));
                role["room"] = serde_json::json!(room);
            }
            json(200, role.to_string())
        }
        ("POST", "/offer") => {
            let name = query_name(&req.query);
            let room = query_param(&req.query, "room");
            let offer = match serde_json::from_slice::<Sdp>(&req.body) {
                Ok(o) => o,
                Err(e) => return text(400, format!("bad offer json: {e}")),
            };
            if offer.status {
                // A status query: the rooms this device was in, no call.
                return match ask(app, |reply| Command::HostStatus {
                    device: offer.device,
                    proof: offer.proof,
                    cert: offer.cert,
                    nonce: offer.sdp,
                    audience: app.host_id.clone(),
                    via: None,
                    reply,
                }) {
                    Some(Ok(st)) => json(200, castcorder_link::wire::to_json(&st)),
                    Some(Err(e)) => text(refusal_status(&e), e),
                    None => gone(),
                };
            }
            // The host machine's own page is the host; everyone else, on the
            // LAN or not, shows the call secret.
            let room = if producer {
                room
            } else {
                let secrets = app
                    .call_links
                    .secrets
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                match lan_room(&secrets, room.as_deref(), offer.secret.as_deref()) {
                    Ok(r) => Some(r),
                    Err(e) => {
                        crate::room::decision(&offer.device, "guest", "enter", false, "wrong call secret (LAN)");
                        return text(refusal_status(&e), e);
                    }
                }
            };
            match ask(app, |reply| Command::Offer {
                room,
                name,
                offer_sdp: offer.sdp,
                device: offer.device,
                password: offer.password,
                proof: offer.proof,
                cert: offer.cert,
                audience: app.host_id.clone(),
                at_host: producer,
                sync_only: offer.sync,
                call: offer.call,
                reply,
            }) {
                Some(Ok(sdp)) => json(
                    200,
                    serde_json::json!({ "type": "answer", "sdp": sdp }).to_string(),
                ),
                Some(Err(e)) => text(refusal_status(&e), e),
                None => gone(),
            }
        }
        ("POST", "/take/start" | "/take/stop") | ("GET", "/status") if !producer => text(
            403,
            "producer controls are only available on the host machine (http://localhost)",
        ),
        ("POST", "/take/start" | "/take/stop") => {
            let start = req.path == "/take/start";
            let r = ask(app, |reply| {
                if start {
                    Command::StartTake { reply }
                } else {
                    Command::StopTake { reply }
                }
            });
            match r {
                Some(Ok((take, host_us))) => {
                    json(200, format!("{{\"take\":{},\"hostUs\":{host_us}}}", take.0))
                }
                Some(Err(e)) => text(409, e),
                None => gone(),
            }
        }
        ("GET", "/status") => match ask(app, |reply| Command::Status { reply }) {
            Some(s) => json(200, s),
            None => gone(),
        },
        // A sealed link request, on any listener (castcorder-host `person`).
        ("POST", "/link") => {
            match app
                .persons
                .answer_sealed(&String::from_utf8_lossy(&req.body), crate::wall_ms())
            {
                Some(sealed) => Response {
                    status: 200,
                    content_type: "text/plain",
                    body: sealed.into_bytes(),
                },
                None => text(400, "not a sealed link request for this host"),
            }
        }
        // Any sealed offer another install would send through the rendezvous
        // mailbox, sent straight here because it found this one on the LAN
        // (castcorder-host `lan`). The rendezvous's own handler answers it,
        // so it may do exactly what it could through the rendezvous: the
        // LAN is a route, never a permission. Nothing told back (only a
        // contact's install is answered) is 204; an offer this host cannot
        // open is 421, so the sender tries the rendezvous instead.
        ("POST", "/mailbox") => {
            let answerer = crate::rendezvous::Answerer {
                key: &app.host_key,
                secret: &app.call_links.secrets,
                persons: &app.persons,
                contacts: &app.contacts,
            };
            let mut send = |c: Command| app.tx.lock().is_ok_and(|tx| tx.send(c).is_ok());
            match crate::rendezvous::answer_offer(
                &answerer,
                &mut send,
                0,
                &String::from_utf8_lossy(&req.body),
            ) {
                crate::rendezvous::Answered::Sealed(sealed) => Response {
                    status: 200,
                    content_type: "text/plain",
                    body: sealed.into_bytes(),
                },
                crate::rendezvous::Answered::Silent => Response {
                    status: 204,
                    content_type: "text/plain",
                    body: Vec::new(),
                },
                crate::rendezvous::Answered::NotMine => {
                    text(421, "not a sealed offer for this host")
                }
            }
        }
        // A sealed contact request, on any listener (castcorder-host `contact`).
        ("POST", "/contact") => {
            match app
                .contacts
                .answer_sealed(&String::from_utf8_lossy(&req.body), crate::wall_ms())
            {
                Some(sealed) => Response {
                    status: 200,
                    content_type: "text/plain",
                    body: sealed.into_bytes(),
                },
                None => text(400, "not a sealed contact request for this host"),
            }
        }
        // Contacts and room trust for a person: the host machine's own page.
        ("GET", "/contacts" | "/contacts/rooms")
        | (
            "POST",
            "/contacts/code"
            | "/contacts/code/cancel"
            | "/contacts/add"
            | "/contacts/nickname"
            | "/contacts/remove"
            | "/contacts/presence"
            | "/contacts/invite"
            | "/contacts/invite/dismiss"
            | "/rooms/trust",
        ) if !native_allowed(req, producer) => text(
            403,
            "contacts are only available to the host machine's own page",
        ),
        // The rooms a contact shares, asked over contact links.
        ("GET", "/contacts/rooms") => {
            let Some(person) = query_param(&req.query, "person") else {
                return text(400, "no person");
            };
            if app.contacts.get(&person).is_none() {
                return text(404, "not a contact");
            }
            match app.contact_links.as_ref() {
                Some(links) => json(
                    200,
                    serde_json::to_string(&links.shared_rooms(&app.contacts, &person))
                        .unwrap_or_default(),
                ),
                None => text(409, "contact links need a rendezvous"),
            }
        }
        ("GET", "/contacts") => {
            if query_param(&req.query, "look").as_deref() == Some("1") {
                app.contacts.look(crate::wall_ms());
            }
            json(200, contacts_json(app))
        }
        (
            "POST",
            "/contacts/code"
            | "/contacts/code/cancel"
            | "/contacts/add"
            | "/contacts/nickname"
            | "/contacts/remove"
            | "/contacts/presence"
            | "/contacts/invite"
            | "/contacts/invite/dismiss",
        ) => {
            let r = match serde_json::from_slice::<ContactRequest>(&req.body) {
                Ok(r) => r,
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            contact_post(app, &req.path, r)
        }
        ("POST", "/rooms/trust") => {
            let r = match serde_json::from_slice::<TrustRequest>(&req.body) {
                Ok(r) => r,
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            // Only a contact can be picked; taking trust back works for anyone.
            if r.trust && app.contacts.get(&r.person).is_none() {
                return text(409, "only a contact can be trusted in a room");
            }
            match ask(app, |reply| Command::TrustPerson {
                room: r.room,
                person: r.person,
                trust: r.trust,
                producer: r.producer,
                reply,
            }) {
                Some(Ok(())) => json(200, "{}".into()),
                Some(Err(e)) => text(409, e),
                None => gone(),
            }
        }
        (
            "GET",
            "/native" | "/rooms" | "/person" | "/settings" | "/joined-rooms"
            | "/joined-rooms/status",
        )
        | (
            "POST",
            "/settings/library" | "/settings/update" | "/settings/update-check" | "/settings/beta"
            | "/settings/auto-updates" | "/settings/start-at-login" | "/settings/storage"
            | "/settings/speech-model",
        )
        | (
            "POST",
            "/native/join" | "/native/leave" | "/native/mute" | "/native/switch" | "/native/backup"
            | "/rooms" | "/rooms/link" | "/rooms/call" | "/rooms/archive" | "/rooms/rename"
            | "/rooms/delete" | "/rooms/keep-wav" | "/rooms/stop-waiting" | "/rooms/end"
            | "/person" | "/person/code" | "/person/decide" | "/person/join" | "/person/revoke"
            | "/person/leave",
        ) if !native_allowed(req, producer) => text(
            403,
            "the native microphone and the rooms are only available to the host machine's own page",
        ),
        ("POST", "/folder/open") if !native_allowed(req, producer) => text(
            403,
            "the recordings folder opens only from the host machine's own page",
        ),
        ("POST", "/folder/open") => {
            let pick = serde_json::from_slice::<HomeRequest>(&req.body).unwrap_or_default();
            let dir = match folder(app, &pick) {
                Ok(d) if pick.take > 0 => take_to_edit(&d, pick.take),
                Ok(d) => d,
                Err(e) => return text(409, e),
            };
            match crate::open_folder(&dir) {
                Ok(()) => Response {
                    status: 204,
                    content_type: "text/plain",
                    body: Vec::new(),
                },
                Err(e) => text(409, e),
            }
        }
        ("GET", "/person") => json(200, person_json(app)),
        ("GET", "/settings") => json(200, settings_json(app)),
        // The app's update (cast-b3k): install the one downloaded; the app
        // restarts right after this answer.
        ("POST", "/settings/update") => match &app.update {
            None => text(409, "this host's app does not update itself".to_string()),
            Some(u) => match (u.install)() {
                Ok(()) => json(200, "{\"installing\":true}".into()),
                Err(e) => text(409, e),
            },
        },
        // Check for an update now, as the tray menu does; the answer comes
        // before the check ends (`GET /settings` `update_status`).
        ("POST", "/settings/update-check") => {
            match app.update.as_ref().and_then(|u| u.checks.as_ref()) {
                None => text(409, "this host's app does not update itself".to_string()),
                Some(c) => match (c.check)() {
                    Ok(()) => json(200, "{\"checking\":true}".into()),
                    Err(e) => text(409, e),
                },
            }
        }
        // The update track (docs/release.md, "Beta track"): betas on or off.
        ("POST", "/settings/beta") => {
            #[derive(serde::Deserialize)]
            struct Beta {
                on: bool,
            }
            let on = match serde_json::from_slice::<Beta>(&req.body) {
                Ok(b) => b.on,
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            match app.update.as_ref().and_then(|u| u.beta.as_ref()) {
                None => text(409, "this app cannot take beta updates".to_string()),
                Some(b) => match (b.set)(on) {
                    Ok(()) => json(200, serde_json::json!({ "beta_updates": on }).to_string()),
                    Err(e) => text(409, e),
                },
            }
        }
        // Automatic updates (docs/release.md, "Updates"): on or off.
        ("POST", "/settings/auto-updates") => {
            #[derive(serde::Deserialize)]
            struct Auto {
                on: bool,
            }
            let on = match serde_json::from_slice::<Auto>(&req.body) {
                Ok(a) => a.on,
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            match app.update.as_ref().and_then(|u| u.auto.as_ref()) {
                None => text(409, "this app does not update itself".to_string()),
                Some(a) => match (a.set)(on) {
                    Ok(()) => json(200, serde_json::json!({ "auto_updates": on }).to_string()),
                    Err(e) => text(409, e),
                },
            }
        }
        // Try the speech model's download again now.
        ("POST", "/settings/speech-model") => match &app.speech {
            None => text(409, "this host does not download a speech model".to_string()),
            Some(m) => {
                m.retry();
                json(200, serde_json::json!({ "speech_model": m.view() }).to_string())
            }
        },
        // Start the app at login, as the tray menu's item does.
        ("POST", "/settings/start-at-login") => {
            #[derive(serde::Deserialize)]
            struct Login {
                on: bool,
            }
            let on = match serde_json::from_slice::<Login>(&req.body) {
                Ok(l) => l.on,
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            match &app.start_at_login {
                None => text(409, "this host has no app to start at login".to_string()),
                Some(s) => match (s.set)(on) {
                    Ok(()) => json(200, serde_json::json!({ "start_at_login": on }).to_string()),
                    Err(e) => text(409, e),
                },
            }
        }
        ("POST", "/settings/library") => {
            #[derive(serde::Deserialize)]
            struct Move {
                path: String,
            }
            let to = match serde_json::from_slice::<Move>(&req.body) {
                Ok(m) => PathBuf::from(m.path.trim()),
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            let Some(relocate) = &app.relocate else {
                return text(
                    409,
                    "this host cannot move its recordings folder: start it with --library instead"
                        .to_string(),
                );
            };
            if let Err(e) = crate::library::check_target(&app.library, &to) {
                return text(409, e);
            }
            match (relocate.0)(to) {
                Ok(()) => json(200, "{\"moving\":true}".into()),
                Err(e) => text(409, e),
            }
        }
        ("GET", "/joined-rooms") => json(200, crate::joined::read(&app.library)),
        ("GET", "/joined-rooms/status") => json(
            200,
            serde_json::to_string(&app.joined.ask(&app.library, &app.contacts))
                .unwrap_or_default(),
        ),
        (
            "POST",
            "/person" | "/person/code" | "/person/decide" | "/person/join" | "/person/revoke"
            | "/person/leave",
        ) => {
            let r = match serde_json::from_slice::<PersonRequest>(&req.body) {
                Ok(r) => r,
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            person_post(app, &req.path, r)
        }
        ("GET", "/rooms") => match ask(app, |reply| Command::Rooms { reply }) {
            Some(rooms) => json(
                200,
                serde_json::json!({
                    "rooms": with_lan_secrets(app, &rooms),
                    "lan": app.lan_links,
                    // The reachability self-check (castcorder-host `reach`).
                    "reachable": app.call_links.health.lock().map(|h| h.reachable.clone()).unwrap_or_default(),
                    "registered": app.call_links.health.lock().map(|h| h.connected).unwrap_or_default(),
                    "library": std::path::absolute(&app.library)
                        .unwrap_or_else(|_| app.library.clone())
                        .display()
                        .to_string(),
                })
                .to_string(),
            ),
            None => gone(),
        },
        ("POST", "/settings/storage") => {
            #[derive(serde::Deserialize)]
            struct Storage {
                keep_wav: bool,
            }
            match serde_json::from_slice::<Storage>(&req.body) {
                Ok(s) => match app.keep_wav.set(s.keep_wav) {
                    Ok(()) => json(200, serde_json::json!({ "keep_wav": s.keep_wav }).to_string()),
                    Err(e) => text(500, format!("the setting was not saved: {e}")),
                },
                Err(e) => text(400, format!("bad json: {e}")),
            }
        }
        (
            "POST",
            "/rooms" | "/rooms/link" | "/rooms/call" | "/rooms/archive" | "/rooms/rename"
            | "/rooms/delete" | "/rooms/keep-wav" | "/rooms/stop-waiting" | "/rooms/end",
        ) => {
            let r = match serde_json::from_slice::<HomeRequest>(&req.body) {
                Ok(r) => r,
                Err(e) => return text(400, format!("bad json: {e}")),
            };
            let answer = match req.path.as_str() {
                "/rooms" => ask(app, |reply| Command::CreateRoom {
                    name: r.name.unwrap_or_default(),
                    reply,
                })
                .map(|a| a.map(|room| serde_json::json!({ "room": room }))),
                "/rooms/link" => ask(app, |reply| Command::RegenerateLink {
                    room: r.room,
                    reply,
                })
                .map(|a| a.map(|link| serde_json::json!({ "link": link }))),
                "/rooms/archive" if r.call.is_none() => ask(app, |reply| Command::EditRoom {
                    room: r.room.unwrap_or_default(),
                    title: None,
                    archived: Some(r.archived),
                    keep_wav: None,
                    reply,
                })
                .map(|a| a.map(|()| serde_json::json!({}))),
                "/rooms/rename" => ask(app, |reply| Command::EditRoom {
                    room: r.room.unwrap_or_default(),
                    title: Some(r.title.unwrap_or_default()),
                    archived: None,
                    keep_wav: None,
                    reply,
                })
                .map(|a| a.map(|()| serde_json::json!({}))),
                "/rooms/keep-wav" => ask(app, |reply| Command::EditRoom {
                    room: r.room.unwrap_or_default(),
                    title: None,
                    archived: None,
                    keep_wav: Some(r.keep_wav),
                    reply,
                })
                .map(|a| a.map(|()| serde_json::json!({}))),
                "/rooms/stop-waiting" => ask(app, |reply| Command::StopWaiting {
                    room: r.room.unwrap_or_default(),
                    call: r.call.unwrap_or_default(),
                    take: r.take,
                    participant: r.participant.unwrap_or_default(),
                    reply,
                })
                .map(|a| a.map(|()| serde_json::json!({}))),
                "/rooms/end" => ask(app, |reply| Command::EndCall {
                    room: r.room.unwrap_or_default(),
                    reply,
                })
                .map(|a| a.map(|()| serde_json::json!({}))),
                "/rooms/delete" => ask(app, |reply| Command::DeleteCall {
                    room: r.room.unwrap_or_default(),
                    call: r.call.unwrap_or_default(),
                    reply,
                })
                .map(|a| a.map(|()| serde_json::json!({}))),
                "/rooms/archive" => ask(app, |reply| Command::ArchiveCall {
                    room: r.room.unwrap_or_default(),
                    call: r.call.unwrap_or_default(),
                    archived: r.archived,
                    reply,
                })
                .map(|a| a.map(|()| serde_json::json!({}))),
                _ => ask(app, |reply| Command::ChooseCall {
                    room: r.room.unwrap_or_default(),
                    call: r.call,
                    reply,
                })
                .map(|a| a.map(|call| serde_json::json!({ "call": call }))),
            };
            match answer {
                Some(Ok(v)) => json(200, v.to_string()),
                Some(Err(e)) => text(409, e),
                None => gone(),
            }
        }
        ("GET", "/native") => json(
            200,
            serde_json::to_string(&app.native.state()).unwrap_or_default(),
        ),
        ("POST", "/native/join") => {
            let join = if req.body.iter().all(u8::is_ascii_whitespace) {
                NativeJoin::default()
            } else {
                match serde_json::from_slice::<NativeJoin>(&req.body) {
                    Ok(j) => j,
                    Err(e) => return text(400, format!("bad join json: {e}")),
                }
            };
            match app.native.join_room(
                crate::NativeInput::Device(join.device),
                join.room,
                join.name.as_deref(),
            ) {
                Ok(()) => json(
                    200,
                    serde_json::to_string(&app.native.state()).unwrap_or_default(),
                ),
                Err(e) => text(409, e),
            }
        }
        ("POST", "/native/switch") => {
            let device = serde_json::from_slice::<serde_json::Value>(&req.body)
                .ok()
                .map(|v| v["device"].as_str().map(str::to_string));
            match device {
                None => text(400, "send {\"device\": name or null}"),
                Some(d) => match app.native.switch(d) {
                    Ok(()) => json(
                        200,
                        serde_json::to_string(&app.native.state()).unwrap_or_default(),
                    ),
                    Err(e) => text(409, e),
                },
            }
        }
        ("POST", "/native/backup") => {
            let v = serde_json::from_slice::<serde_json::Value>(&req.body).ok();
            let device = v
                .as_ref()
                .and_then(|v| v["device"].as_str().map(str::to_string));
            let on = v.as_ref().and_then(|v| v["on"].as_bool());
            let (Some(device), Some(on)) = (device, on) else {
                return text(400, "send {\"device\": name, \"on\": true or false}");
            };
            let r = if on {
                app.native
                    .add_backup(crate::NativeInput::Device(Some(device)))
                    .map(|_| ())
            } else {
                app.native.remove_backup(&device).map(|_| ())
            };
            match r {
                Ok(()) => json(
                    200,
                    serde_json::to_string(&app.native.state()).unwrap_or_default(),
                ),
                Err(e) => text(409, e),
            }
        }
        ("POST", "/native/mute") => {
            let muted = serde_json::from_slice::<serde_json::Value>(&req.body)
                .ok()
                .and_then(|v| v["muted"].as_bool());
            match muted {
                None => text(400, "send {\"muted\": true or false}"),
                Some(m) if app.native.set_muted(m) => json(
                    200,
                    serde_json::to_string(&app.native.state()).unwrap_or_default(),
                ),
                Some(_) => text(409, "the host microphone is not in the call"),
            }
        }
        ("POST", "/native/leave") => match app.native.leave() {
            Ok(_) => json(
                200,
                serde_json::to_string(&app.native.state()).unwrap_or_default(),
            ),
            Err(e) => text(409, e),
        },
        ("GET", path) => serve_file(&app.dist, path),
        _ => text(404, "not found"),
    }
}

/// One file from the client build (flat; no subdirectories).
fn serve_file(dir: &Path, path: &str) -> Response {
    let name = path.trim_start_matches('/');
    let name = if name.is_empty() { "index.html" } else { name };
    if name.contains("..") || name.contains('/') || name.contains('\\') || name.contains(':') {
        return missing_page();
    }
    let content_type = match name.rsplit_once('.').map(|(_, e)| e) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    };
    match std::fs::read(dir.join(name)) {
        Ok(body) => Response {
            status: 200,
            content_type,
            body,
        },
        Err(e) => {
            if name == "index.html" {
                warn!(dist = %dir.display(), error = %e, "client build missing");
            }
            missing_page()
        }
    }
}

/// What a browser sees at an address this host does not serve: plain words,
/// not a bare "not found".
fn missing_page() -> Response {
    let body = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<title>Page not found - Castcorder</title></head><body>\
<main id=\"page-missing\" style=\"font-family:sans-serif;max-width:32em;margin:3em auto;padding:0 1em\">\
<h1>This page doesn't exist</h1>\
<p>The address may have a typo, or the link may be old. Open the call link the host sent you, \
or ask them for a new one.</p>\
<p><a href=\"/\">Go to the start page</a></p></main></body></html>";
    Response {
        status: 404,
        content_type: "text/html; charset=utf-8",
        body: body.as_bytes().to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A person of its own, in a fresh folder.
    fn test_persons() -> crate::person::Persons {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("castcorder-http-person-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = castcorder_link::HostKey::from_secret([4; 32]);
        crate::person::Persons::load_or_create(&dir, &key, 1).unwrap()
    }

    /// Contacts of a person of their own, in a fresh folder.
    fn test_contacts() -> crate::contact::Contacts {
        let persons = test_persons();
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "castcorder-http-contacts-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key = castcorder_link::HostKey::from_secret([4; 32]);
        crate::contact::Contacts::load(&dir, &key, persons, 1).unwrap()
    }

    /// Two rooms' links through a rendezvous, registered.
    fn test_links() -> crate::rendezvous::Links {
        use castcorder_link::{CallSecret, HostKey};
        crate::rendezvous::Links {
            secrets: Arc::new(Mutex::new(crate::rendezvous::Secrets {
                rooms: [
                    ("show".to_string(), CallSecret([1; 16])),
                    ("other".to_string(), CallSecret([2; 16])),
                ]
                .into(),
                default: "show".into(),
            })),
            base: Some(crate::rendezvous::LinkBase {
                base: "https://rv".into(),
                host: HostKey::from_secret([3; 32]).id(),
                version: "1".into(),
            }),
            registered: Arc::new(AtomicBool::new(true)),
            health: Default::default(),
        }
    }
    use castcorder_link::identity;

    #[test]
    fn a_contact_code_links_the_public_address_alone_and_the_lan_only_without_one() {
        let lan = vec!["http://10.0.0.7:7000".to_string()];
        let links = test_links();
        let all = code_links(&links, &lan, "FRAG");
        assert_eq!(all.len(), 2, "{all:?}");
        let contact = contact_links(&links, &lan, "FRAG");
        assert_eq!(contact, vec!["https://rv/v/1/#FRAG".to_string()]);
        // Not registered (or no rendezvous): the LAN link is all there is.
        links
            .registered
            .store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            contact_links(&links, &lan, "FRAG"),
            vec!["http://10.0.0.7:7000/#FRAG".to_string()]
        );
    }

    #[test]
    fn offer_query_names_are_percent_decoded_display_names() {
        assert_eq!(
            query_name("name=Ann%20Lee%20Zo%C3%AB&x=1"),
            "Ann Lee Zo\u{eb}"
        );
        assert_eq!(query_name("name=C%2B%2B"), "C++");
        assert_eq!(query_name("name=100%"), "100%");
        assert_eq!(query_name("x=1"), "guest");
        assert_eq!(query_name("name=%20%20"), "guest");
        assert_eq!(clean_name("Zo\u{eb} Lee"), "Zo\u{eb} Lee");
    }
    /// One request over real TCP; the status and body.
    fn request(addr: std::net::SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let status = out[9..12].parse().unwrap();
        let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
        (status, body)
    }

    /// One request with extra header lines; the status and body.
    fn request_with(addr: std::net::SocketAddr, path: &str, headers: &str) -> (u16, String) {
        request_method_with(addr, "GET", path, headers)
    }

    fn request_method_with(
        addr: std::net::SocketAddr,
        method: &str,
        path: &str,
        headers: &str,
    ) -> (u16, String) {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\n{headers}Content-Length: 0\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let status = out[9..12].parse().unwrap();
        let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
        (status, body)
    }

    /// `/native` answers only the host machine's own page: the localhost
    /// listener, a loopback Host header and the native header; anything
    /// else (another site, DNS rebinding, the LAN listener) is refused.
    #[test]
    fn native_controls_answer_only_the_host_machines_own_page() {
        let (tx, _rx) = mpsc::channel();
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: "h".into(),
            host_key: Arc::new(castcorder_link::HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: std::env::temp_dir(),
            call_links: test_links(),
            lan_links: Vec::new(),
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let lan = TcpListener::bind("127.0.0.1:0").unwrap();
        let (local_addr, lan_addr) = (local.local_addr().unwrap(), lan.local_addr().unwrap());
        let stop: Arc<AtomicBool> = Default::default();
        serve(local, app.clone(), None, true, stop.clone());
        serve(lan, app, None, false, stop.clone());
        let ok = "Host: localhost:1\r\nX-Castcorder-Native: 1\r\n";
        let (status, body) = request_with(local_addr, "/native", ok);
        assert_eq!(status, 200, "{body}");
        let state: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(state["available"], crate::NATIVE_CAPTURE, "{body}");
        assert_eq!(state["joined"], serde_json::Value::Null, "{body}");
        let (status, _) = request_with(
            local_addr,
            "/native",
            "Host: [::1]:1\r\nX-Castcorder-Native: 1\r\n",
        );
        assert_eq!(status, 200);
        for (addr, headers) in [
            (local_addr, "Host: localhost:1\r\n"),
            (
                local_addr,
                "Host: evil.example:1\r\nX-Castcorder-Native: 1\r\n",
            ),
            (
                local_addr,
                "Host: localhost.evil.example\r\nX-Castcorder-Native: 1\r\n",
            ),
            (lan_addr, ok),
        ] {
            let (status, body) = request_with(addr, "/native", headers);
            assert_eq!(status, 403, "{headers}: {body}");
            // The folder opens under the same guard (the allowed case would
            // open a window, so it is not exercised here).
            let (status, body) = request_method_with(addr, "POST", "/folder/open", headers);
            assert_eq!(status, 403, "{headers}: {body}");
            // Settings (the folder's path, the host's addresses) likewise.
            let (status, body) = request_with(addr, "/settings", headers);
            assert_eq!(status, 403, "{headers}: {body}");
            // So do the rooms the app's call window joined elsewhere.
            let (status, body) = request_with(addr, "/joined-rooms", headers);
            assert_eq!(status, 403, "{headers}: {body}");
            // And the backup microphones.
            let (status, body) = request_method_with(addr, "POST", "/native/backup", headers);
            assert_eq!(status, 403, "{headers}: {body}");
        }
        // Allowed, but nothing is joined: a backup is refused with the reason.
        let (status, body) = request_method_with(local_addr, "POST", "/native/backup", ok);
        assert_eq!(status, 400, "no body: {body}");
        stop.store(true, Ordering::SeqCst);
    }

    /// A LAN guest is admitted on the same terms as any other: the room's
    /// call secret. Without it (or with another room's, or a stale one) the
    /// LAN listener refuses before the host thread hears of the offer.
    #[test]
    fn a_lan_offer_needs_the_rooms_call_secret() {
        let (tx, _rx) = mpsc::channel();
        let links = test_links();
        let show = links
            .secrets
            .lock()
            .unwrap()
            .rooms
            .get("show")
            .unwrap()
            .encode();
        let secrets = links.secrets.lock().unwrap().clone();
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: "h".into(),
            host_key: Arc::new(castcorder_link::HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: std::env::temp_dir(),
            call_links: links,
            lan_links: Vec::new(),
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let lan = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = lan.local_addr().unwrap();
        let stop: Arc<AtomicBool> = Default::default();
        serve(lan, app, None, false, stop.clone());
        let wrong = castcorder_link::CallSecret([9; 16]).encode();
        for (path, body) in [
            ("/offer?room=show", r#"{"sdp":"x"}"#.to_string()),
            ("/offer", r#"{"sdp":"x"}"#.to_string()),
            (
                "/offer?room=show",
                format!(r#"{{"sdp":"x","secret":"{wrong}"}}"#),
            ),
            (
                "/offer?room=show",
                r#"{"sdp":"x","secret":"garbage"}"#.to_string(),
            ),
            // Sync-only is a way in too.
            ("/offer?room=show", r#"{"sdp":"x","sync":true}"#.to_string()),
        ] {
            let (status, text) = request(addr, "POST", path, &body);
            assert_eq!(status, 403, "{path} {body}: {text}");
            assert!(text.starts_with("wrong_secret:"), "{text}");
        }
        // The secret of another room does not open this one.
        let other = castcorder_link::CallSecret([2; 16]).encode();
        let (status, text) = request(
            addr,
            "POST",
            "/offer?room=show",
            &format!(r#"{{"sdp":"x","secret":"{other}"}}"#),
        );
        assert_eq!(status, 403, "{text}");
        // The right one is admitted to its room (the room it names, or the
        // one the secret belongs to).
        assert_eq!(
            super::lan_room(&secrets, Some("show"), Some(&show)),
            Ok("show".to_string())
        );
        assert_eq!(
            super::lan_room(&secrets, None, Some(&show)),
            Ok("show".to_string())
        );
        assert!(super::lan_room(&secrets, Some("other"), Some(&show)).is_err());
        stop.store(true, Ordering::SeqCst);
    }

    /// The raw answer (head and body) to a request with `headers`.
    fn raw(addr: std::net::SocketAddr, method: &str, path: &str, headers: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\n{headers}Content-Length: 0\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    /// Another website must get nothing from the localhost listener: no call
    /// link from `/role`, no host-machine seat from `/offer`, no take
    /// controls, and no CORS grant; the host machine's own page still works.
    #[test]
    fn another_website_gets_nothing_from_the_localhost_listener() {
        let (tx, _rx) = mpsc::channel();
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: "h".into(),
            host_key: Arc::new(castcorder_link::HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: std::env::temp_dir(),
            call_links: test_links(),
            lan_links: Vec::new(),
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let lan = TcpListener::bind("127.0.0.1:0").unwrap();
        let (local_addr, lan_addr) = (local.local_addr().unwrap(), lan.local_addr().unwrap());
        let stop: Arc<AtomicBool> = Default::default();
        serve(local, app.clone(), None, true, stop.clone());
        serve(lan, app, None, false, stop.clone());
        let own = "Host: localhost:27801\r\nOrigin: http://localhost:27801\r\nSec-Fetch-Site: same-origin\r\n";
        let foreign = [
            "Host: localhost:27801\r\nOrigin: https://evil.example\r\n",
            "Host: localhost:27801\r\nSec-Fetch-Site: cross-site\r\n",
            "Host: localhost:27801\r\nSec-Fetch-Site: same-site\r\n",
            "Host: evil.example:27801\r\n",
        ];
        for headers in foreign {
            for (method, path) in [
                ("GET", "/role"),
                ("POST", "/offer"),
                ("POST", "/take/start"),
                ("POST", "/take/stop"),
                ("GET", "/status"),
            ] {
                let out = raw(local_addr, method, path, headers);
                assert!(
                    out.starts_with("HTTP/1.1 403"),
                    "{method} {path} {headers}: {out}"
                );
                assert!(!out.contains("https://rv"), "link leaked: {out}");
            }
        }
        // The host machine's own page still gets the link, and no CORS grant.
        let out = raw(local_addr, "GET", "/role", own);
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert!(out.contains("\"link\""), "{out}");
        assert!(
            !out.to_ascii_lowercase()
                .contains("access-control-allow-origin"),
            "{out}"
        );
        // The LAN listener keeps CORS (browser guests on other origins) and
        // never shows the link.
        let out = raw(
            lan_addr,
            "GET",
            "/role",
            "Host: 192.168.1.2:27800\r\nOrigin: https://cast.example\r\n",
        );
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert!(out.contains("Access-Control-Allow-Origin: *"), "{out}");
        assert!(!out.contains("\"link\""), "{out}");
        stop.store(true, Ordering::SeqCst);
    }

    /// `GET /settings` (cast-n56.2) tells the host machine's own page the
    /// recordings folder with its free space and how long it lasts, and how
    /// the rendezvous connection and its relay stand.
    #[test]
    fn a_take_opens_at_its_lined_up_tracks_once_there_are_any() {
        let call = std::env::temp_dir().join(format!("take-to-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&call);
        let aligned = call.join("take02").join("aligned");
        std::fs::create_dir_all(&aligned).unwrap();
        std::fs::create_dir_all(call.join("take03")).unwrap();
        assert_eq!(take_to_edit(&call, 2), call.join("take02"), "none yet");
        std::fs::write(aligned.join("take02_Ann_mic.aligned.flac"), b"x").unwrap();
        assert_eq!(take_to_edit(&call, 2), aligned);
        assert_eq!(take_to_edit(&call, 3), call.join("take03"));
        assert_eq!(take_to_edit(&call, 9), call, "no such take");
        let _ = std::fs::remove_dir_all(&call);
    }

    #[test]
    fn settings_tell_the_folder_its_space_and_the_connection() {
        let (tx, _rx) = mpsc::channel();
        let links = test_links();
        *links.health.lock().unwrap() = crate::rendezvous::Health {
            connected: true,
            relay: "unavailable".into(),
            relay_detail: "relay_quota: over budget".into(),
            reachable: "no".into(),
            reachable_detail: "host_offline: that host is not online".into(),
            stun: None,
        };
        let library = std::env::temp_dir();
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: "h".into(),
            host_key: Arc::new(castcorder_link::HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: library.clone(),
            call_links: links,
            lan_links: vec!["https://10.0.0.2:1/".into()],
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = local.local_addr().unwrap();
        let stop: Arc<AtomicBool> = Default::default();
        serve(local, app, None, true, stop.clone());
        let (status, body) = request_with(
            addr,
            "/settings",
            "Host: localhost:1\r\nX-Castcorder-Native: 1\r\n",
        );
        assert_eq!(status, 200, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["library"], library.display().to_string(), "{body}");
        // The version running, for Settings to show.
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"), "{body}");
        let (free, total) = (
            v["free_bytes"].as_u64().unwrap(),
            v["total_bytes"].as_u64().unwrap(),
        );
        assert!(free > 0 && free <= total, "{body}");
        let (audio, video) = (
            v["audio_secs_left"].as_u64().unwrap(),
            v["video_secs_left"].as_u64().unwrap(),
        );
        assert!(video < audio, "video fills the disk sooner: {body}");
        assert_eq!(v["health"]["connected"], true, "{body}");
        assert_eq!(v["health"]["relay"], "unavailable", "{body}");
        assert_eq!(
            v["health"]["relay_detail"], "relay_quota: over budget",
            "{body}"
        );
        assert_eq!(v["health"]["reachable"], "no", "{body}");
        assert_eq!(v["lan"][0], "https://10.0.0.2:1/", "{body}");
        stop.store(true, Ordering::SeqCst);
    }

    /// `GET /joined-rooms` (cast-n56.9) gives the host machine's own page the
    /// list the app's call window last saved, `[]` before one.
    #[test]
    fn joined_rooms_are_read_back_for_the_host_machine_s_page() {
        let (tx, _rx) = mpsc::channel();
        let library = std::env::temp_dir().join(format!("cc-joined-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&library);
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: "h".into(),
            host_key: Arc::new(castcorder_link::HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: library.clone(),
            call_links: test_links(),
            lan_links: vec![],
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = local.local_addr().unwrap();
        let stop: Arc<AtomicBool> = Default::default();
        serve(local, app, None, true, stop.clone());
        let headers = "Host: localhost:1\r\nX-Castcorder-Native: 1\r\n";
        let (status, body) = request_with(addr, "/joined-rooms", headers);
        assert_eq!((status, body.as_str()), (200, "[]"));
        crate::joined::save(&library, r#"[{"room":"Late-show"}]"#).unwrap();
        let (status, body) = request_with(addr, "/joined-rooms", headers);
        assert_eq!((status, body.as_str()), (200, r#"[{"room":"Late-show"}]"#));
        stop.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_dir_all(&library);
    }

    /// `GET /role` carries the call link and the LAN links on the host
    /// machine's own listener only: LAN guests are not handed the link.
    #[test]
    fn role_shows_the_call_links_to_the_host_machine_only() {
        let (tx, _rx) = mpsc::channel();
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: "h".into(),
            host_key: Arc::new(castcorder_link::HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: std::env::temp_dir(),
            call_links: test_links(),
            lan_links: vec!["https://192.168.1.5:27800/".into()],
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let lan = TcpListener::bind("127.0.0.1:0").unwrap();
        let (local_addr, lan_addr) = (local.local_addr().unwrap(), lan.local_addr().unwrap());
        let stop: Arc<AtomicBool> = Default::default();
        serve(local, app.clone(), None, true, stop.clone());
        serve(lan, app, None, false, stop);
        let (_, body) = request(local_addr, "GET", "/role", "");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        let links = test_links();
        assert_eq!(v["link"], links.link("show").unwrap());
        assert_eq!(v["room"], "show");
        // Another room's link, for the home's lobby of that room.
        let (_, body) = request(local_addr, "GET", "/role?room=other", "");
        let o: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(o["link"], links.link("other").unwrap());
        assert_ne!(o["link"], v["link"]);
        assert_eq!(v["lan"][0], "https://192.168.1.5:27800/");
        let (_, body) = request(lan_addr, "GET", "/role", "");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(v.get("link").is_none() && v.get("lan").is_none(), "{body}");
    }

    /// A LAN page learns the host id from `GET /role` and signs its offer
    /// for it; the offer reaches the host thread with that audience, and a
    /// proof signed for anything else (the old constant `lan`) is refused.
    #[test]
    fn lan_offers_are_signed_for_the_host_id_from_role() {
        let host_id = castcorder_link::HostKey::from_secret([7; 32]).id().encode();
        let (tx, rx) = mpsc::channel();
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: host_id.clone(),
            host_key: Arc::new(castcorder_link::HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: std::env::temp_dir(),
            call_links: test_links(),
            lan_links: Vec::new(),
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        serve(listener, app, None, false, Default::default());
        // The host thread: the real room checks each offer's proof.
        thread::spawn(move || {
            let mut room = crate::room::Room::new(true);
            while let Ok(c) = rx.recv() {
                if let Command::Offer {
                    offer_sdp,
                    device,
                    proof,
                    audience,
                    reply,
                    ..
                } = c
                {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;
                    let r = room
                        .verify(&device, proof.as_ref(), &audience, &offer_sdp, now)
                        .map(|id| format!("answer for {id} to {audience}"))
                        .map_err(|e| e.message().to_string());
                    let _ = reply.send(r);
                }
            }
        });

        let (status, role) = request(addr, "GET", "/role", "");
        assert_eq!(status, 200);
        let role: serde_json::Value = serde_json::from_str(&role).unwrap();
        assert_eq!(role["producer"], false);
        let host = role["host"].as_str().unwrap();
        assert_eq!(host, host_id);

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let offer = |audience: &str, sdp: &str| {
            let proof = identity::sign_offer(&[3; 32], audience, None, now, sdp);
            serde_json::json!({
                "type": "offer",
                "sdp": sdp,
                "secret": castcorder_link::CallSecret([1; 16]).encode(),
                "proof": serde_json::from_str::<serde_json::Value>(
                    &castcorder_link::wire::to_json(&proof)
                ).unwrap(),
            })
            .to_string()
        };
        let (status, body) = request(addr, "POST", "/offer?name=A", &offer(host, "v=0 a"));
        assert_eq!(status, 200, "{body}");
        let answer: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(
            answer["sdp"]
                .as_str()
                .unwrap()
                .ends_with(&format!("to {host_id}")),
            "{answer}"
        );
        let (status, body) = request(addr, "POST", "/offer?name=A", &offer("lan", "v=0 b"));
        assert_eq!(status, 403, "{body}");
        assert!(body.starts_with("bad_device:"), "{body}");
    }

    /// `POST /mailbox` (castcorder-host `lan`) answers a sealed offer with
    /// the rendezvous mailbox's own handler: on the LAN listener and on the
    /// host machine's own listener alike, an offer may do exactly what it
    /// could through the rendezvous and nothing more. A wrong call secret is
    /// refused before the host thread hears of it; a right one reaches the
    /// host thread as a guest, never at the host; a stranger's presence ping
    /// is told nothing (204, the rendezvous's silence); an offer sealed to
    /// another key is 421, so the sender tries the rendezvous.
    #[test]
    fn lan_mailbox_is_a_route_never_a_permission() {
        use castcorder_link::wire::{AnswerPlain, OfferPlain, PresencePing, b64, to_json, unb64};
        use castcorder_link::{CallSecret, GuestSeal, HostKey};
        let key = HostKey::from_secret([4; 32]);
        let (tx, rx) = mpsc::channel();
        let app = Arc::new(App {
            tx: Mutex::new(tx.clone()),
            dist: std::env::temp_dir(),
            host_id: key.id().encode(),
            host_key: Arc::new(HostKey::from_secret([4; 32])),
            native: Arc::new(crate::participant::NativeCtl::for_test(tx)),
            library: std::env::temp_dir(),
            call_links: test_links(),
            lan_links: Vec::new(),
            persons: test_persons(),
            contacts: test_contacts(),
            contact_links: None,
            relocate: None,
            update: None,
            start_at_login: None,
            speech: None,
            keep_wav: crate::wavpolicy::KeepWav::fixed(true),
            joined: Default::default(),
        });
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let lan = TcpListener::bind("127.0.0.1:0").unwrap();
        let listeners = [lan.local_addr().unwrap(), local.local_addr().unwrap()];
        let stop: Arc<AtomicBool> = Default::default();
        serve(lan, app.clone(), None, false, stop.clone());
        serve(local, app.clone(), None, true, stop.clone());
        // The rendezvous's own answer to the same offer, for comparison.
        let rendezvous = |sealed: &[u8]| {
            let answerer = crate::rendezvous::Answerer {
                key: &app.host_key,
                secret: &app.call_links.secrets,
                persons: &app.persons,
                contacts: &app.contacts,
            };
            crate::rendezvous::answer_offer(&answerer, &mut |_| false, 1, &b64(sealed))
        };
        let offer = |secret: String, presence: bool| OfferPlain {
            secret,
            name: "B".into(),
            sdp: "v=0".into(),
            device: "dev-b".into(),
            password: None,
            proof: Some(castcorder_link::identity::sign_offer(
                &[9; 32],
                &key.id().encode(),
                None,
                1,
                "v=0",
            )),
            sync_only: false,
            status: false,
            call: None,
            cert: None,
            link: None,
            contact: None,
            contact_link: false,
            presence: presence.then(|| PresencePing {
                device: "Laptop".into(),
                revoked: vec![],
                sync: None,
                leaving: false,
            }),
        };
        let open = |g: &GuestSeal, body: &str| -> AnswerPlain {
            serde_json::from_slice(&g.open_reply(&unb64(body.trim()).unwrap()).unwrap()).unwrap()
        };
        for (n, addr) in listeners.into_iter().enumerate() {
            let eph = |i: u8| [i + 10 * n as u8 + 1; 32];
            // A wrong call secret: refused, and the host thread never asked.
            let (sealed, guest) = GuestSeal::seal(
                &key.id(),
                eph(1),
                to_json(&offer(CallSecret([8; 16]).encode(), false)).as_bytes(),
            )
            .unwrap();
            let (status, body) = request(addr, "POST", "/mailbox", &b64(&sealed));
            assert_eq!(status, 200, "{body}");
            let lan_answer = open(&guest, &body);
            assert!(
                matches!(&lan_answer, AnswerPlain::Rejected(r) if r.contains("wrong call secret")),
                "{lan_answer:?}"
            );
            let crate::rendezvous::Answered::Sealed(rv) = rendezvous(&sealed) else {
                panic!("the rendezvous answers it")
            };
            assert_eq!(open(&guest, &rv), lan_answer, "the same answer either way");
            assert!(rx.try_recv().is_err(), "a refused offer reaches no one");

            // The right secret: the host thread decides it as a guest's
            // offer, at the host machine's own listener too.
            let (sealed, guest) = GuestSeal::seal(
                &key.id(),
                eph(2),
                to_json(&offer(CallSecret([1; 16]).encode(), false)).as_bytes(),
            )
            .unwrap();
            let request_thread =
                thread::spawn(move || request(addr, "POST", "/mailbox", &b64(&sealed)));
            match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                Command::Offer {
                    room,
                    at_host,
                    audience,
                    reply,
                    ..
                } => {
                    assert_eq!(room.as_deref(), Some("show"));
                    assert!(
                        !at_host,
                        "an offer through the mailbox is never at the host"
                    );
                    assert_eq!(audience, key.id().encode());
                    reply
                        .send(Err("waiting: decided by the room".into()))
                        .unwrap();
                }
                _ => panic!("expected an offer"),
            }
            let (status, body) = request_thread.join().unwrap();
            assert_eq!(status, 200, "{body}");
            assert_eq!(
                open(&guest, &body),
                AnswerPlain::Rejected("waiting: decided by the room".into())
            );

            // A stranger's presence ping: nothing told back, as through the
            // rendezvous.
            let (sealed, _) = GuestSeal::seal(
                &key.id(),
                eph(3),
                to_json(&offer(String::new(), true)).as_bytes(),
            )
            .unwrap();
            let (status, body) = request(addr, "POST", "/mailbox", &b64(&sealed));
            assert_eq!((status, body.as_str()), (204, ""));
            assert_eq!(rendezvous(&sealed), crate::rendezvous::Answered::Silent);

            // Sealed to another host: this one cannot open it.
            let (sealed, _) = GuestSeal::seal(
                &HostKey::from_secret([5; 32]).id(),
                eph(4),
                to_json(&offer(CallSecret([1; 16]).encode(), false)).as_bytes(),
            )
            .unwrap();
            let (status, _) = request(addr, "POST", "/mailbox", &b64(&sealed));
            assert_eq!(status, 421);
            assert_eq!(rendezvous(&sealed), crate::rendezvous::Answered::NotMine);
            let (status, _) = request(addr, "POST", "/mailbox", "not base64!");
            assert_eq!(status, 421);
        }
        stop.store(true, Ordering::SeqCst);
    }
}
