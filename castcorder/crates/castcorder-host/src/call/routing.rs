//! Many rooms, one live call (docs/design.md "Rooms and calls"; the disk side
//! is crate::rooms).
//!
//! The host thread has one room loaded (its security, `Call::room`) and at
//! most one of its calls open (`Call::library`). The call is live while
//! anyone is in it: a guest connection or the host's own participant. Then:
//!
//! - An offer for the loaded room enters as before. An offer for another
//!   room waits (`waiting:`, the page asks again) until the live call
//!   empties; once nothing is live, an offer for any room loads that room
//!   and is judged by its security.
//! - The first one admitted into a room that is not live opens the room's
//!   current call: the most recently active one if it was active less than
//!   the idle gap ago, else a new call ([`crate::rooms::route`]). A gated
//!   room admits only a producer (or the host machine) first, so it becomes
//!   live when a producer opens it; an open room becomes live with anyone.
//! - A producer moves everyone into a new or a past call of the room
//!   (`RoomAction::NewCall`, `ContinueCall`; the home's "Start new call" and
//!   "Continue") while no take records and every device has synced. Each
//!   device is told the call it is in (`Event::Call`) and keeps its tracks
//!   per call.
//! - The open call is marked active every minute while live and when it
//!   empties, so the idle gap counts from the last person leaving and
//!   survives a restart.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use castcorder_core::expected::Expected;
use castcorder_core::library::{Library, Puller, read_entries, unfinished};
use castcorder_core::safety::{self, SafetyRecorder, SafetyWriter};
use castcorder_core::sync::SyncConfig;
use castcorder_port_clock::Clock;
use castcorder_port_disk::{FsStorage, Storage};
use castcorder_protocol::{
    CallRef, CallSummary, ErrorKind, Event, Response, TakeId, TakeStatus, TrackOffer,
};
use castcorder_transport::GuestId;
use serde::Serialize;
use tracing::{info, warn};

use super::Call;
use super::marks::CallMarks;
use crate::rendezvous::{LinkBase, SharedSecrets};
use crate::room::Room;
use crate::rooms;

/// How often a live call is marked active (host timeline, us).
const TOUCH_EVERY_US: i64 = 60_000_000;

/// The refusal for an offer to a room while another room's call is live.
pub const WAITING_OTHER: &str =
    "waiting: the host is in another call right now; you join when it is free";

/// Where the rooms live and how joiners are routed.
pub struct Rooms {
    /// The library root.
    pub library: PathBuf,
    /// Every room's call secret (the rendezvous thread reads it).
    pub secrets: SharedSecrets,
    /// The rest of every call link, when reachable through a rendezvous.
    pub link: Option<LinkBase>,
    /// What "now" is for routing (the clock port; a test drives it).
    pub clock: Arc<dyn Clock>,
    /// How long a room's last call stays current after everyone left.
    pub gap: Duration,
    /// The host's own device id (its microphone tracks' manifest device).
    pub host_device: String,
    /// The host's default for keeping WAVs after a verified FLAC (rooms
    /// may override it; cast-yztg).
    pub keep_wav: crate::wavpolicy::KeepWav,
    /// This install's person: whose certificate makes a device the rooms'
    /// owner's (castcorder-host `person`).
    pub persons: crate::person::Persons,
    /// This install's contacts (invites arrive over contact links).
    pub contacts: crate::contact::Contacts,
}

/// The Ed25519 key a device proof presents, if well-formed.
pub(crate) fn proof_key(proof: Option<&castcorder_link::DeviceProof>) -> Option<[u8; 32]> {
    proof
        .and_then(|p| castcorder_link::wire::unb64(&p.key))
        .and_then(|k| k.try_into().ok())
}

impl Rooms {
    /// Wall time now, ms since the Unix epoch.
    pub fn now_ms(&self) -> u64 {
        self.clock.wall().as_millis() as u64
    }

    /// A room's folder.
    pub fn room_dir(&self, room: &str) -> PathBuf {
        self.library.join(room)
    }

    /// The room `--room` names (its link is printed at start).
    pub fn default_room(&self) -> String {
        self.secrets
            .lock()
            .map(|s| s.default.clone())
            .unwrap_or_default()
    }

    /// Whether the room exists; its secret is loaded if it was not yet.
    pub fn exists(&self, room: &str) -> bool {
        if rooms::room_slug(room) != room || room.is_empty() || room == rooms::LOGS {
            return false;
        }
        let dir = self.room_dir(room);
        if !dir.is_dir() {
            return false;
        }
        let Ok(mut s) = self.secrets.lock() else {
            return false;
        };
        if !s.rooms.contains_key(room) {
            match crate::rendezvous::call_secret(&dir) {
                Ok(secret) => {
                    s.rooms.insert(room.to_string(), secret);
                }
                Err(e) => {
                    warn!(room = %room, error = %e, "room has no readable call secret");
                    return false;
                }
            }
        }
        true
    }

    /// A room's call link, if the host is reachable through a rendezvous.
    pub fn link(&self, room: &str) -> Option<String> {
        let secret = self.secrets.lock().ok()?.rooms.get(room)?.clone();
        Some(self.link.as_ref()?.link(&secret))
    }

    /// Make an empty room named after `name`; its folder name, or why not.
    pub fn create_room(&self, name: &str) -> Result<String, String> {
        let slug = rooms::room_slug(name);
        if slug.is_empty() || slug == rooms::LOGS {
            return Err("a room needs a name with letters or digits".into());
        }
        let dir = self.room_dir(&slug);
        if dir.exists() {
            return Err(format!("there is already a room named {slug}"));
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make the room: {e}"))?;
        if !self.exists(&slug) {
            return Err("the room has no call secret".into());
        }
        info!(room = %slug, "room made");
        Ok(slug)
    }

    /// Free bytes on the library's volume.
    pub fn free_space(&self) -> std::io::Result<u64> {
        FsStorage::new(&self.library)?.free_space()
    }
}

/// One call of a room, for the host machine's home.
#[derive(Clone, Debug, Serialize)]
pub struct CallView {
    /// Its folder name in the room.
    pub id: String,
    /// When it was made, ms since the Unix epoch.
    pub started_ms: u64,
    /// When someone was last in it, ms since the Unix epoch.
    pub last_active_ms: u64,
    /// How many takes it has.
    pub takes: u32,
    /// Someone is in it now.
    pub live: bool,
    /// Hidden from the home's list until shown (cast-bc4).
    pub archived: bool,
}

/// A device that joined a room with its link (Room settings > People).
#[derive(Clone, Debug, Serialize)]
pub struct JoinedDevice {
    /// Its device id.
    pub device: String,
    /// The name it last joined with.
    pub name: String,
    /// The person its certificate named, if any.
    pub person: Option<String>,
    /// Trusted in the room (joined with a producer present).
    pub trusted: bool,
    /// Kicked: it cannot rejoin.
    pub banned: bool,
}

/// A take under way, for the host machine's home.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RecordingTake {
    /// Its number.
    pub take: u32,
    /// When it started (ms since the Unix epoch).
    pub started_ms: u64,
}

/// One room, for the host machine's home.
#[derive(Clone, Debug, Serialize)]
pub struct RoomView {
    /// Its folder name: what every request names it by.
    pub name: String,
    /// The name it shows: the one the host machine gave it, else its folder
    /// name (cast-66n).
    pub title: String,
    /// Hidden from the Rooms list until shown (cast-66n).
    pub archived: bool,
    /// Its call link through the rendezvous, if any.
    pub link: Option<String>,
    /// Always open (else producer-gated).
    pub open: bool,
    /// Only trusted devices may enter.
    pub locked: bool,
    /// A password is set.
    pub password: bool,
    /// Its call is the live one.
    pub live: bool,
    /// The take recording in its call now, if any: the home says so and can
    /// stop it, also when no producer is left in the call.
    pub recording: Option<RecordingTake>,
    /// The call a join lands in now (the live one, or the routed one);
    /// `None`: joining starts a new call.
    pub current: Option<String>,
    /// Its calls, oldest first.
    pub calls: Vec<CallView>,
    /// It is the room `--room` names.
    pub default: bool,
    /// Persons trusted in it, by id (ADR 0005).
    pub persons: Vec<String>,
    /// Of those, the ones who are producers there.
    pub producers: Vec<String>,
    /// Devices that joined with its link, but this person's own.
    pub devices: Vec<JoinedDevice>,
    /// Who waits for a producer to join it now, by name (cast-n56.9).
    pub waiting: Vec<String>,
    /// Who is in its call now, by name (empty unless it is live).
    pub here: Vec<String>,
    /// Tracks of any of its calls still on their way to the host (offered,
    /// not yet verified), newest call first, so the home shows what it still
    /// expects whether or not anyone is connected (2026-12-16).
    pub incoming: Vec<Incoming>,
    /// Keep WAVs after a verified FLAC; `None`: the host's default
    /// (cast-yztg).
    pub keep_wav: Option<bool>,
}

/// One track still on its way to the host's library, for the home.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Incoming {
    /// The call (its folder name).
    pub call: String,
    /// The take.
    pub take: u32,
    /// Whose it is.
    pub participant: String,
    /// Its file name; empty if its device recorded the take, dropped out and
    /// has not offered the track yet.
    pub file: String,
    /// Its size in bytes.
    pub size: u64,
    /// How much is on the host now (0 to 99): from the transfer under way,
    /// else from its journal on disk.
    pub percent: u8,
    /// Where it stands: [`Incoming::RECEIVING`], [`Incoming::QUEUED`],
    /// [`Incoming::HELD`] or [`Incoming::OFFLINE`].
    pub state: &'static str,
    /// It is an original whose full-quality copy is here: the take can be
    /// edited without it.
    pub copy: bool,
}

impl Incoming {
    /// Arriving now.
    pub const RECEIVING: &'static str = "receiving";
    /// Its device is connected; it waits behind another of its tracks.
    pub const QUEUED: &'static str = "queued";
    /// Its device is connected; nothing is asked for while a take records.
    pub const HELD: &'static str = "held";
    /// Its device is not connected to this host.
    pub const OFFLINE: &'static str = "offline";
    /// `state`: this disk has no room for it; it comes once there is.
    pub const NO_ROOM: &'static str = "no-room";
}

/// What the call thread knows of transfers now, for the home: each track
/// being received (by device and offered name) and how far, and every
/// device connected (in a call or sync-only).
#[derive(Clone, Debug, Default)]
pub struct LiveSync {
    /// (device, offered name) -> percent on the host.
    pub receiving: BTreeMap<(String, String), u8>,
    /// Devices with a connection to this host.
    pub connected: BTreeSet<String>,
    /// A take is recording: nothing is asked for until it stops.
    pub recording: bool,
    /// (device, offered name) of what this disk has no room for.
    pub no_room: BTreeSet<(String, String)>,
}

/// Every track a call folder still expects (offered and not verified, or
/// recorded by a device that dropped out before it could offer it), with
/// where each stands, given what is live now. Oldest take first.
pub fn incoming_in_call(call_dir: &Path, call: &str, live: &LiveSync) -> Vec<Incoming> {
    let mut out = Vec::new();
    for take in rooms::take_numbers(call_dir) {
        let dir = match FsStorage::new(call_dir.join(format!("take{take:02}"))) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let left = match unfinished(&dir, SyncConfig::default()) {
            Ok(l) => l,
            Err(e) => {
                warn!(call = %call, take, error = %e, "take manifest not read for the home");
                continue;
            }
        };
        let expected = Expected::read(&dir).unwrap_or_else(|e| {
            warn!(call = %call, take, error = %e, "who recorded the take not read for the home");
            Expected::default()
        });
        let entries = read_entries(&dir).unwrap_or_default();
        // A connected device that has offered nothing yet is still recording,
        // or just finishing its file.
        for m in expected.missing(&entries) {
            if !live.connected.contains(&m.device) {
                out.push(Incoming {
                    call: call.to_string(),
                    take,
                    participant: m.name,
                    file: String::new(),
                    size: 0,
                    percent: 0,
                    state: Incoming::OFFLINE,
                    copy: false,
                });
            }
        }
        // Media only: a track's sidecar and timing file follow it and are
        // tiny; listing them buried the track itself.
        for u in left
            .into_iter()
            .filter(|u| crate::tracks::is_media(&u.entry))
            .filter(|u| expected.waits_for(&u.entry.participant))
        {
            let o = &u.entry.offer;
            // An original comes after its copy: one recording, one line.
            let copy = castcorder_core::sync::copy_name(o).and_then(|name| {
                entries
                    .iter()
                    .find(|e| e.offer.device == o.device && e.offer.name == name)
            });
            if copy.is_some_and(|c| !c.verified) {
                continue;
            }
            let key = (o.device.clone(), o.name.clone());
            let (percent, state) = match live.receiving.get(&key) {
                Some(p) if live.recording => (*p, Incoming::HELD),
                Some(p) => (*p, Incoming::RECEIVING),
                None => {
                    let p = (u.have * 100 / u.total.max(1)).min(99) as u8;
                    let state = match live.connected.contains(&o.device) {
                        true if live.recording => Incoming::HELD,
                        true if live.no_room.contains(&key) => Incoming::NO_ROOM,
                        true => Incoming::QUEUED,
                        false => Incoming::OFFLINE,
                    };
                    (p, state)
                }
            };
            out.push(Incoming {
                call: call.to_string(),
                take,
                participant: u.entry.participant.clone(),
                file: u.entry.file.clone(),
                size: o.size,
                percent,
                state,
                copy: copy.is_some(),
            });
        }
    }
    out
}

/// How long after its last ask a waiting guest still counts as waiting
/// (guests ask again every 2.5 s).
const WAITING_FOR_MS: u64 = 10_000;

impl<C: Clock + Clone> Call<C> {
    /// Anyone in the call (a connection or the host's own participant), or a
    /// take recording.
    pub(super) fn is_live(&self) -> bool {
        !self.rpc.is_empty()
            || self.participant.is_some()
            || matches!(self.status, TakeStatus::Recording { .. })
    }

    /// The room an offer or join means: the one named, else the live one,
    /// else the default room.
    pub(super) fn resolve_room(&self, room: Option<&str>) -> String {
        match room.filter(|r| !r.is_empty()) {
            Some(r) => r.to_string(),
            None if self.is_live() => self.room_name.clone(),
            None => self.rooms.default_room(),
        }
    }

    /// Make `room` the loaded room, if no other room's call is live.
    pub(super) fn select_room(&mut self, room: Option<&str>) -> Result<(), String> {
        let room = self.resolve_room(room);
        if !self.rooms.exists(&room) {
            return Err(format!("unknown_room: no room named {room} on this host"));
        }
        if room == self.room_name {
            return Ok(());
        }
        if self.is_live() {
            return Err(WAITING_OTHER.to_string());
        }
        self.load_room(&room)
    }

    /// Load a room's security (nothing is live), with no call open.
    fn load_room(&mut self, room: &str) -> Result<(), String> {
        self.save_room();
        let path = self.rooms.room_dir(room).join("room.json");
        let loaded = match std::fs::read_to_string(&path) {
            Ok(text) => Room::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(_) => Room::new(false),
        };
        info!(from = %self.room_name, to = %room, "room loaded");
        // While the old room is still named: its open call is kept under that
        // name for whoever still files into it. Under the new room's, its call
        // of the same day (ids are dates) was then recorded into the old
        // room's folder.
        self.close_call();
        self.room = loaded;
        self.room_name = room.to_string();
        self.safety = SafetyWriter::spawn(
            SafetyRecorder::new(room, self.timeline.id()),
            safety::DEFAULT_CAPACITY,
        );
        self.names_sent.clear();
        Ok(())
    }

    /// Forget the open call (nothing is live).
    fn close_call(&mut self) {
        self.park_open();
        self.library = None;
        self.forget_elsewhere();
        self.call_id = None;
        self.call_dir = None;
        self.transcript.clear();
        self.chat = crate::chat::Chat::default();
        self.marks = CallMarks::default();
        self.last_take = 0;
        self.reset_call_state();
    }

    fn reset_call_state(&mut self) {
        // What the align thread still renders is another call's from here.
        self.call_epoch.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut a) = self.aligned.lock() {
            a.clear();
        }
        self.aligned_seeded = false;
        self.expected.clear();
        self.tracks_sent.clear();
        self.calls_sent.clear();
        self.calls_dirty = true;
    }

    /// The first one in: open the room's current call (routing), unless a
    /// call is live already.
    pub(super) fn enter_call(&mut self) -> Result<(), String> {
        if self.is_live() && self.library.is_some() {
            return Ok(());
        }
        let room_dir = self.rooms.room_dir(&self.room_name);
        let now = self.rooms.now_ms();
        let calls = rooms::list_calls(&room_dir);
        let id = match rooms::route(&calls, now, self.rooms.gap) {
            Some(c) => c.id.clone(),
            None => {
                rooms::create_call(&room_dir, &*self.rooms.clock, now)
                    .map_err(|e| format!("cannot make a new call: {e}"))?
                    .id
            }
        };
        if self.call_id.as_deref() == Some(id.as_str()) && self.library.is_some() {
            self.touch_call();
            return Ok(());
        }
        self.open_call(&id)
    }

    /// Open call `id` of the loaded room: everyone in moves into it, and what
    /// they still deliver goes on into the call it was recorded in.
    fn open_call(&mut self, id: &str) -> Result<(), String> {
        let room_dir = self.rooms.room_dir(&self.room_name);
        let call_dir = room_dir.join(id);
        let root = FsStorage::new(&room_dir).map_err(|e| format!("room folder: {e}"))?;
        // One library per folder: a sync-only connection may be filing into
        // this call already, or into the one closing now.
        let key = format!("{}/{id}", self.room_name);
        let mut library = match self.elsewhere.remove(&key) {
            Some(l) => l,
            None => Library::open(&root, id, SyncConfig::default())
                .map_err(|e| format!("open call {id}: {e}"))?,
        };
        // Everyone's transfers go on, filed into the call they were recorded
        // in: which call is open now does not matter (docs/transfers.md T12).
        if let Some(old) = &self.call_id {
            let key = format!("{}/{old}", self.room_name);
            for p in self.pullers.values_mut() {
                p.moved(&key, id);
            }
        }
        self.park_open();
        if rooms::read_meta(&call_dir).is_none()
            && let Err(e) = rooms::touch(&call_dir, self.rooms.now_ms())
        {
            warn!(call = %id, error = %e, "call.json not written");
        }
        // A take the host never finalised (Ctrl+C, a crash) is recovered.
        let takes = rooms::take_numbers(&call_dir);
        let recovered = crate::local::recover_takes(
            &mut library,
            &takes,
            &self.rooms.host_device,
            &mut self.converting(self.keep_wav_for(&self.room_name)),
        );
        self.forget_elsewhere();
        self.marks = CallMarks::load(&mut library, &takes);
        self.library = Some(library);
        self.last_take = takes.last().copied().unwrap_or(0);
        self.call_id = Some(id.to_string());
        self.transcript = crate::transcript::load(&call_dir);
        self.chat = crate::chat::Chat::load(&call_dir);
        self.call_dir = Some(call_dir);
        self.safety = SafetyWriter::spawn(
            SafetyRecorder::new(id, self.timeline.id()),
            safety::DEFAULT_CAPACITY,
        );
        self.reset_call_state();
        self.touch_call();
        info!(room = %self.room_name, call = %id, takes = self.last_take, "call open");
        self.align_recovered(recovered.iter().map(|r| r.take).collect::<Vec<TakeId>>());
        let everyone: Vec<GuestId> = self.rpc.keys().copied().collect();
        self.send_call(&everyone);
        // Each page dropped the last call's transcript and chat: this one's.
        // (Whoever is only joining is sent them once in.)
        for g in everyone {
            if self.room.joined_person(g.0).is_some() {
                self.send_transcript(g);
                self.send_chat(g);
            }
        }
        self.broadcast();
        Ok(())
    }

    /// Move everyone in the loaded room's call into another call of it (a
    /// past one, or a new one for `None`).
    pub(super) fn switch_call(&mut self, target: Option<String>) -> Result<String, String> {
        if let TakeStatus::Recording { take, .. } = self.status {
            return Err(format!("stop take {} first", take.0));
        }
        if !self.local_busy.is_empty() {
            return Err("the host microphone is still finishing the last take".into());
        }
        let room_dir = self.rooms.room_dir(&self.room_name);
        let id = match target {
            None => {
                rooms::create_call(&room_dir, &*self.rooms.clock, self.rooms.now_ms())
                    .map_err(|e| format!("cannot make a new call: {e}"))?
                    .id
            }
            Some(id) => {
                if !rooms::is_call_id(&id) || rooms::read_meta(&room_dir.join(&id)).is_none() {
                    return Err(format!("no call {id} in this room"));
                }
                id
            }
        };
        if self.call_id.as_deref() != Some(id.as_str()) {
            self.open_call(&id)?;
        }
        info!(room = %self.room_name, call = %id, "everyone moved to this call");
        Ok(id)
    }

    /// The home's "Start new call" / "Continue this call" for `room`: the
    /// live room switches at once; a room that is not live has the call made
    /// its current one, for whoever opens it next.
    pub(super) fn choose_call(
        &mut self,
        room: &str,
        call: Option<String>,
    ) -> Result<String, String> {
        if !self.rooms.exists(room) {
            return Err(format!("no room named {room}"));
        }
        if self.is_live() {
            if room == self.room_name {
                return self.switch_call(call);
            }
            return Err("another room's call is live: everyone must leave it first".into());
        }
        let room_dir = self.rooms.room_dir(room);
        let now = self.rooms.now_ms();
        let id = match call {
            None => {
                rooms::create_call(&room_dir, &*self.rooms.clock, now)
                    .map_err(|e| format!("cannot make a new call: {e}"))?
                    .id
            }
            Some(id) => {
                let dir = room_dir.join(&id);
                if !rooms::is_call_id(&id) || rooms::read_meta(&dir).is_none() {
                    return Err(format!("no call {id} in room {room}"));
                }
                rooms::touch(&dir, now).map_err(|e| e.to_string())?;
                // Continuing a call brings it back from the archive.
                rooms::set_archived(&dir, false).map_err(|e| e.to_string())?;
                id
            }
        };
        info!(room = %room, call = %id, "call chosen: the next to join lands in it");
        self.calls_dirty = true;
        Ok(id)
    }

    /// The home's Archive / Unarchive of one call of `room` (cast-bc4): hides
    /// it from the lists, or brings it back. Nothing is deleted. A call
    /// someone is in cannot be archived.
    pub(super) fn archive_call(
        &mut self,
        room: &str,
        call: &str,
        archived: bool,
    ) -> Result<(), String> {
        if !self.rooms.exists(room) {
            return Err(format!("no room named {room}"));
        }
        let dir = self.rooms.room_dir(room).join(call);
        if !rooms::is_call_id(call) || rooms::read_meta(&dir).is_none() {
            return Err(format!("no call {call} in room {room}"));
        }
        if archived
            && self.is_live()
            && room == self.room_name
            && self.call_id.as_deref() == Some(call)
        {
            return Err("this call is live: it cannot be archived while someone is in it".into());
        }
        rooms::set_archived(&dir, archived).map_err(|e| e.to_string())?;
        info!(room = %room, call = %call, archived, "call archived or restored");
        self.calls_dirty = true;
        Ok(())
    }

    /// The home's "Stop waiting" for one person's recordings of a take.
    /// Whatever comes after all is still received.
    pub(super) fn stop_waiting(
        &mut self,
        room: &str,
        call: &str,
        take: TakeId,
        participant: &str,
    ) -> Result<(), String> {
        let path = self
            .rooms
            .room_dir(room)
            .join(call)
            .join(crate::tracks::take_dir(take));
        if !self.rooms.exists(room) || !rooms::is_call_id(call) || !path.is_dir() {
            return Err(format!("no take {} in the call {call}", take.0));
        }
        let dir = FsStorage::new(path).map_err(|e| e.to_string())?;
        let open = room == self.room_name && self.call_id.as_deref() == Some(call);
        if open {
            self.expected_of(&dir, take).stop_waiting(&dir, participant)
        } else {
            Expected::read(&dir).and_then(|mut e| e.stop_waiting(&dir, participant))
        }
        .map_err(|e| format!("not saved: {e}"))?;
        crate::stillarriving::update(take.0, &dir);
        info!(room = %room, call = %call, take = take.0, name = %participant, "no longer waiting for a recording");
        Ok(())
    }

    /// The home's Delete of one call of `room`: its whole folder (takes,
    /// aligned tracks, logs, chat, transcript), for good. Refused for the
    /// call that is open (live, or the last one until another starts): its
    /// libraries are in use. A device that still holds files of a deleted
    /// call is refused them from then on and keeps them.
    pub(super) fn delete_call(&mut self, room: &str, call: &str) -> Result<(), String> {
        if !self.rooms.exists(room) {
            return Err(format!("no room named {room}"));
        }
        let dir = self.rooms.room_dir(room).join(call);
        if !rooms::is_call_id(call) || rooms::read_meta(&dir).is_none() {
            return Err(format!("no call {call} in room {room}"));
        }
        if room == self.room_name && self.call_id.as_deref() == Some(call) {
            return Err(if self.is_live() {
                "this call is live: it cannot be deleted while someone is in it".into()
            } else {
                "this is the current call: it can be deleted once another call has started".into()
            });
        }
        // Drop any library kept open for it (a sync-only connection's).
        self.elsewhere.remove(&format!("{room}/{call}"));
        let bytes = rooms::dir_size(&dir);
        std::fs::remove_dir_all(&dir).map_err(|e| format!("not deleted: {e}"))?;
        info!(room = %room, call = %call, bytes, "call deleted by the host");
        self.calls_dirty = true;
        Ok(())
    }

    /// Mark the open call active now.
    pub(super) fn touch_call(&mut self) {
        if let Some(dir) = &self.call_dir
            && let Err(e) = rooms::touch(dir, self.rooms.now_ms())
        {
            warn!(dir = %dir.display(), error = %e, "call not marked active");
        }
    }

    /// Every loop: mark the call active every minute while live, and once
    /// more when it empties.
    pub(super) fn keep_active(&mut self) {
        let live = self.is_live();
        if live {
            let now = self.timeline.now_us();
            if now >= self.touch_due_us {
                self.touch_due_us = now + TOUCH_EVERY_US;
                self.touch_call();
            }
        } else if self.was_live {
            info!(room = %self.room_name, call = ?self.call_id, "everyone left the call");
            self.touch_call();
        }
        self.was_live = live;
    }

    /// Tell these connections which call they are in.
    pub(super) fn send_call(&mut self, ids: &[GuestId]) {
        let Some(call) = self.call_id.clone() else {
            return;
        };
        let event = Event::Call(CallRef {
            room: self.room_name.clone(),
            call: call.clone(),
        });
        let title = Event::RoomTitle(self.room.title().unwrap_or_default().to_string());
        for id in ids {
            // In this call from now on: its tracks of this call are accepted
            // whichever call it delivers them from.
            if let (Some(device), Some(library)) =
                (self.room.device_of(id.0), self.library.as_mut())
                && let Err(e) = library.admit(device)
            {
                warn!(call = %call, device = %device, error = %e, "device not recorded in the call");
            }
            if let Some(rpc) = self.rpc.get_mut(id)
                && (rpc.emit(event.clone()).is_err() || rpc.emit(title.clone()).is_err())
            {
                warn!(guest = id.0, "call not sent: channel closed");
            }
        }
    }

    /// `Request::OfferCallTrack`: a track this device recorded in `call`.
    /// The open call's go the usual way; another call's is filed into that
    /// call's folder only if the device was in it ([`call_library`]).
    pub(super) fn offer_call_track(
        &mut self,
        id: GuestId,
        call: &CallRef,
        offer: &TrackOffer,
    ) -> Response {
        if call.room == self.room_name && self.call_id.as_deref() == Some(call.call.as_str()) {
            return self.offer_track(id, offer);
        }
        let join_first = || Response::Error {
            kind: ErrorKind::InvalidState,
            message: "Join first".into(),
        };
        let Some(member) = self.room.device_of(id.0).map(str::to_string) else {
            return join_first();
        };
        let Some(mut p) = self.pullers.remove(&id) else {
            return join_first();
        };
        let device = self.room.offer_device(id.0, &offer.device);
        let offer = TrackOffer {
            device,
            ..offer.clone()
        };
        let r = self.deliver(id, &mut p, &member, call, &offer);
        self.pullers.insert(id, p);
        r
    }

    /// The loaded room's calls as producers see them.
    fn calls_summary(&self) -> Vec<CallSummary> {
        rooms::list_calls(&self.rooms.room_dir(&self.room_name))
            .into_iter()
            .map(|c| CallSummary {
                current: self.call_id.as_deref() == Some(c.id.as_str()),
                id: c.id,
                started_ms: c.meta.started_ms,
                last_active_ms: c.meta.last_active_ms,
                takes: c.takes,
            })
            .collect()
    }

    /// When the calls changed (or who produces): send producers the list.
    pub(super) fn publish_calls(&mut self) {
        if !self.calls_dirty {
            return;
        }
        self.calls_dirty = false;
        let producers = self.room.producers();
        self.calls_sent.retain(|c, _| producers.contains(c));
        if producers.is_empty() {
            return;
        }
        let list = self.calls_summary();
        for id in producers {
            if self.calls_sent.get(&id) == Some(&list) {
                continue;
            }
            if let Some(rpc) = self.rpc.get_mut(&GuestId(id)) {
                if rpc.emit(Event::Calls(list.clone())).is_err() {
                    warn!(guest = id, "calls not sent: channel closed");
                    continue;
                }
                self.calls_sent.insert(id, list.clone());
            }
        }
    }

    /// Trust (or stop trusting) the person `person` in `room` (the host
    /// machine's home). A room's `room.json` that does not read is left as
    /// it is.
    pub(super) fn trust_person(
        &mut self,
        room: &str,
        person: &str,
        trust: bool,
        producer: Option<bool>,
    ) -> Result<(), String> {
        self.edit_room(room, |r| {
            let mut changed = r.trust_person(person, trust)?;
            if let Some(p) = producer {
                changed |= r.set_person_producer(person, p && trust)?;
            }
            Ok(changed)
        })
    }

    /// Change `room`'s saved settings with `apply` (which says whether it
    /// changed anything): the loaded room if it is the call's, else its
    /// `room.json`, which is left as it is if it does not read.
    fn edit_room(
        &mut self,
        room: &str,
        apply: impl FnOnce(&mut Room) -> Result<bool, String>,
    ) -> Result<(), String> {
        if !self.rooms.exists(room) {
            return Err(format!("unknown_room: no room named {room} on this host"));
        }
        if room == self.room_name {
            apply(&mut self.room)?;
            self.save_room();
            self.calls_dirty = true;
            return Ok(());
        }
        let path = self.rooms.room_dir(room).join("room.json");
        let mut r = match std::fs::read_to_string(&path) {
            Ok(text) => Room::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(_) => Room::new(false),
        };
        if apply(&mut r)? {
            rooms::save_room(&self.rooms.room_dir(room), &r).map_err(|e| e.to_string())?;
            self.calls_dirty = true;
        }
        Ok(())
    }

    /// Whether `room` keeps a track's WAV once its FLAC copy verifies: the
    /// room's own setting, else the host's default (cast-yztg). The one
    /// place the policy is decided; whoever converts a take asks here.
    pub(crate) fn keep_wav_for(&self, room: &str) -> bool {
        let own = if room == self.room_name {
            self.room.keep_wav()
        } else {
            read_room(&self.rooms.room_dir(room)).keep_wav()
        };
        self.rooms.keep_wav.for_room(own)
    }

    /// The home's room setting for WAVs (cast-yztg): keep, delete after a
    /// verified FLAC, or (`None`) follow the host's default.
    pub(super) fn set_room_keep_wav(
        &mut self,
        room: &str,
        keep: Option<bool>,
    ) -> Result<(), String> {
        self.edit_room(room, |r| Ok(r.set_keep_wav(keep)))?;
        info!(room = %room, keep_wav = ?keep, "room WAV policy set");
        Ok(())
    }

    /// The home's Rename of a room (cast-66n): the name it shows; blank goes
    /// back to its folder name. The folder stays, so links keep working.
    pub(super) fn rename_room(&mut self, room: &str, title: &str) -> Result<(), String> {
        self.edit_room(room, |r| r.set_title(title))?;
        info!(room = %room, title = %title, "room renamed");
        // Everyone in its call sees the new name at once.
        if room == self.room_name {
            let ids: Vec<GuestId> = self.rpc.keys().copied().collect();
            self.send_call(&ids);
        }
        Ok(())
    }

    /// The home's Archive / Unarchive of a room (cast-66n): hides it from the
    /// Rooms list, or brings it back. Nothing is deleted and its link still
    /// works. A room someone is in cannot be archived.
    pub(super) fn archive_room(&mut self, room: &str, archived: bool) -> Result<(), String> {
        if archived && self.is_live() && room == self.room_name {
            return Err("this room is live: it cannot be archived while someone is in it".into());
        }
        self.edit_room(room, |r| Ok(r.set_archived(archived)))?;
        info!(room = %room, archived, "room archived or restored");
        Ok(())
    }

    /// Transfers under way and devices connected now, for the home.
    pub(super) fn live_sync(&self) -> LiveSync {
        let mut live = LiveSync {
            recording: matches!(self.status, TakeStatus::Recording { .. }),
            ..LiveSync::default()
        };
        let mut note = |device: Option<&str>, p: &Puller<FsStorage, _>| {
            if let Some(d) = device {
                live.connected.insert(d.to_string());
            }
            live.no_room
                .extend(p.without_room().map(|o| (o.device.clone(), o.name.clone())));
            if let Some((_, e, have, total)) = p.under_way() {
                let pct = (have * 100 / total.max(1)).min(99) as u8;
                live.receiving
                    .insert((e.offer.device.clone(), e.offer.name.clone()), pct);
                live.connected.insert(e.offer.device.clone());
            }
        };
        for (id, p) in &self.pullers {
            note(self.room.device_of(id.0), p);
        }
        for s in self.syncers.values() {
            note(Some(s.device()), &s.puller);
        }
        live
    }

    /// Every room, for the host machine's home.
    /// Every room as the producer page's Rooms list shows it, but for the
    /// calls, which [`RoomsPlan::finish`] reads off the call thread (cast-0af).
    pub(super) fn rooms_view(&mut self) -> RoomsPlan {
        let now = self.rooms.now_ms();
        let wall = self.rooms.now_ms();
        self.waiting
            .retain(|_, (_, at)| wall.saturating_sub(*at) <= WAITING_FOR_MS);
        let live = self.is_live();
        let default = self.rooms.default_room();
        let live_call = if live { self.call_id.clone() } else { None };
        let sync = self.live_sync();
        let recording = match self.status {
            TakeStatus::Recording {
                take, started_us, ..
            } => Some(RecordingTake {
                take: take.0,
                started_ms: (started_us / 1000).max(0) as u64,
            }),
            TakeStatus::Idle => None,
        };
        let views = rooms::list_rooms(&self.rooms.library)
            .into_iter()
            .filter(|r| self.rooms.exists(r))
            .map(|name| {
                let dir = self.rooms.room_dir(&name);
                let me = self.rooms.persons.id();
                let people = |r: &Room| {
                    let devices = r
                        .devices()
                        .into_iter()
                        .filter(|(_, d)| d.person.as_deref() != Some(me.as_str()))
                        .map(|(device, d)| JoinedDevice {
                            device,
                            name: d.name,
                            person: d.person,
                            trusted: d.trusted,
                            banned: d.banned,
                        })
                        .collect::<Vec<_>>();
                    (
                        r.state(None),
                        r.trusted_persons(),
                        r.producer_persons(),
                        devices,
                    )
                };
                let read;
                let r = if name == self.room_name {
                    &self.room
                } else {
                    read = read_room(&dir);
                    &read
                };
                let (state, persons, producers, devices) = people(r);
                let (title, archived) = (r.title().unwrap_or(&name).to_string(), r.archived());
                let keep_wav = r.keep_wav();
                let room_live = live && name == self.room_name;
                let current = if room_live {
                    self.call_id.clone()
                } else {
                    None
                };
                let view = RoomView {
                    title,
                    archived,
                    keep_wav,
                    link: self.rooms.link(&name),
                    open: state.open,
                    locked: state.locked,
                    password: state.password,
                    live: room_live,
                    recording: recording.filter(|_| room_live),
                    current,
                    calls: Vec::new(),
                    default: name == default,
                    persons,
                    producers,
                    devices,
                    here: self.in_call(&name),
                    waiting: {
                        let mut w: Vec<String> = self
                            .waiting
                            .iter()
                            .filter(|((room, _), _)| *room == name)
                            .map(|(_, (who, _))| who.clone())
                            .collect();
                        w.sort();
                        w.dedup();
                        w
                    },
                    incoming: Vec::new(),
                    name,
                };
                (view, dir)
            })
            .collect();
        RoomsPlan {
            views,
            live_call,
            now,
            gap: self.rooms.gap,
            sync,
        }
    }
}

/// The Rooms list worked out on the call thread but for each room's calls
/// (cast-0af): [`RoomsPlan::finish`] reads those, on a thread of its own.
pub struct RoomsPlan {
    /// Per room: its view so far (no calls) and its folder.
    views: Vec<(RoomView, PathBuf)>,
    /// The live call, if any (only in the live room).
    live_call: Option<String>,
    now: u64,
    gap: Duration,
    /// Transfers under way and devices connected, when it was made.
    sync: LiveSync,
}

impl RoomsPlan {
    /// Read each room's calls; a room not live routes its current call.
    pub fn finish(self) -> Vec<RoomView> {
        let RoomsPlan {
            views,
            live_call,
            now,
            gap,
            sync,
        } = self;
        views
            .into_iter()
            .map(|(mut view, dir)| {
                let calls = rooms::list_calls(&dir);
                // Newest call first: what was just recorded leads.
                let mut newest: Vec<&rooms::CallInfo> = calls.iter().collect();
                newest.sort_by_key(|c| std::cmp::Reverse(c.meta.started_ms));
                view.incoming = newest
                    .into_iter()
                    .flat_map(|c| incoming_in_call(&dir.join(&c.id), &c.id, &sync))
                    .collect();
                if !view.live {
                    view.current = rooms::route(&calls, now, gap).map(|c| c.id.clone());
                }
                view.calls = calls
                    .into_iter()
                    .map(|c| CallView {
                        live: view.live && live_call.as_deref() == Some(c.id.as_str()),
                        id: c.id,
                        started_ms: c.meta.started_ms,
                        last_active_ms: c.meta.last_active_ms,
                        takes: c.takes,
                        archived: c.meta.archived,
                    })
                    .collect();
                view
            })
            .collect()
    }
}

/// A room's security as saved (a fresh one if unreadable).
/// The library of `call` for a track `device` (the connection's verified
/// device) delivers, if that device was in the call. Depends only on the
/// call's folder, never on which call or room the device is in now. A call
/// from before the device list counts a device named in its manifests.
pub fn call_library(
    rooms: &Rooms,
    call: &CallRef,
    device: &str,
) -> Result<Library<FsStorage>, String> {
    if !rooms.exists(&call.room) {
        return Err(format!("no room named {}", call.room));
    }
    let room_dir = rooms.room_dir(&call.room);
    let call_dir = room_dir.join(&call.call);
    // Opening a library creates its folder: only for a call that exists.
    if !rooms::is_call_id(&call.call) || rooms::read_meta(&call_dir).is_none() {
        return Err(format!("no call {} in room {}", call.call, call.room));
    }
    let root = FsStorage::new(&room_dir).map_err(|e| format!("room folder: {e}"))?;
    let mut lib = Library::open(&root, &call.call, SyncConfig::default())
        .map_err(|e| format!("open call {}: {e}", call.call))?;
    if lib.was_in(device).map_err(|e| e.to_string())? {
        return Ok(lib);
    }
    let mut takes: Vec<TakeId> = rooms::take_numbers(&call_dir)
        .into_iter()
        .map(TakeId)
        .collect();
    if call_dir.join("logs").is_dir() {
        takes.push(TakeId(0));
    }
    if lib
        .in_manifests(device, &takes)
        .map_err(|e| e.to_string())?
    {
        lib.admit(device).map_err(|e| e.to_string())?;
        return Ok(lib);
    }
    Err(format!("this device was not in call {}", call.call))
}

pub(super) fn read_room(dir: &Path) -> Room {
    std::fs::read_to_string(dir.join("room.json"))
        .ok()
        .and_then(|t| Room::from_json(&t).ok())
        .unwrap_or_else(|| Room::new(false))
}

#[cfg(test)]
mod tests {
    use castcorder_core::library::partial_name;
    use castcorder_port_disk::StorageFile;
    use castcorder_protocol::{SourceId, SourceKind};
    use castcorder_transfer::fill_pseudo_random;

    use super::*;

    /// A call folder whose take 1 was offered two tracks: one cut off part
    /// way (its journal holds some units), one never started, and a log.
    fn call_dir(name: &str) -> (PathBuf, String) {
        let room =
            std::env::temp_dir().join(format!("castcorder-incoming-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&room);
        let root = FsStorage::new(&room).unwrap();
        let mut lib = Library::open(&root, "2026-12-16", SyncConfig::default()).unwrap();
        let offer = |device: &str, name: &str, kind, take, size| TrackOffer {
            device: device.into(),
            take: TakeId(take),
            source: SourceId("mic".into()),
            kind,
            name: name.into(),
            size,
            root: [7; 32],
            format: if kind == SourceKind::Log {
                "jsonl".into()
            } else {
                "wav".into()
            },
        };
        let cut = lib
            .offer(
                "David",
                &offer("dev-david", "take0001-mic", SourceKind::Audio, 1, 64 << 20),
            )
            .unwrap();
        lib.offer(
            "greg",
            &offer("dev-greg", "take0001-mic", SourceKind::Audio, 1, 64 << 20),
        )
        .unwrap();
        let mut sidecar = offer(
            "dev-greg",
            "take0001-mic-sidecar",
            SourceKind::Audio,
            1,
            1400,
        );
        sidecar.format = "json".into();
        lib.offer("greg", &sidecar).unwrap();
        lib.offer("greg", &offer("dev-greg", "log-1", SourceKind::Log, 0, 100))
            .unwrap();
        // Units 0..4 of David's track, as a receiver journals them.
        let cfg = SyncConfig::default();
        let geo = cfg.geometry(64 << 20);
        let header = castcorder_transfer::journal::JournalHeader {
            root: [7; 32],
            size: geo.size,
            block_log: geo.block_log,
            unit_log: geo.unit_log,
        };
        let take = root.subdir("2026-12-16").unwrap().subdir("take01").unwrap();
        let mut j = take.open(&format!("{}.journal", cut.file)).unwrap();
        let mut at = castcorder_transfer::journal::write_header(&mut j, &header).unwrap();
        for u in 0..4u64 {
            let rec = castcorder_transfer::journal::record(&[7; 32], u);
            j.write_at(at, &rec).unwrap();
            at += rec.len() as u64;
        }
        let mut data = take.open(&partial_name(&cut.file)).unwrap();
        let mut buf = vec![0u8; 16];
        fill_pseudo_random(1, 0, &mut buf);
        data.write_at(0, &buf).unwrap();
        (room.join("2026-12-16"), cut.file)
    }

    #[test]
    fn the_home_lists_every_track_still_expected_with_where_it_stands() {
        let (dir, cut) = call_dir("states");
        let total = SyncConfig::default().geometry(64 << 20).n_units();
        let pct = (4 * 100 / total) as u8;

        // Nobody connected (the host restarted after the call): both still
        // expected, how much of each is here, no log.
        let none = incoming_in_call(&dir, "2026-12-16", &LiveSync::default());
        assert_eq!(
            none.len(),
            2,
            "two media tracks expected, no sidecar or log: {none:?}"
        );
        let david = none.iter().find(|t| t.participant == "David").unwrap();
        assert_eq!(
            (david.file.as_str(), david.percent, david.state),
            (cut.as_str(), pct, Incoming::OFFLINE)
        );
        assert!(pct > 0, "some of it is here");
        let greg = none.iter().find(|t| t.participant == "greg").unwrap();
        assert_eq!(
            (greg.percent, greg.state, greg.take),
            (0, Incoming::OFFLINE, 1)
        );

        // Greg connected, David's track under way.
        let mut live = LiveSync::default();
        live.connected.insert("dev-greg".into());
        live.receiving
            .insert(("dev-david".into(), "take0001-mic".into()), 40);
        let now = incoming_in_call(&dir, "2026-12-16", &live);
        let state = |who: &str| {
            let t = now.iter().find(|t| t.participant == who).unwrap();
            (t.percent, t.state)
        };
        assert_eq!(state("David"), (40, Incoming::RECEIVING));
        assert_eq!(state("greg"), (0, Incoming::QUEUED));

        // This disk has no room for Greg's.
        let greg = ("dev-greg".to_string(), "take0001-mic".to_string());
        live.no_room.insert(greg);
        let now = incoming_in_call(&dir, "2026-12-16", &live);
        let t = now.iter().find(|t| t.participant == "greg").unwrap();
        assert_eq!(t.state, Incoming::NO_ROOM);
        live.no_room.clear();

        // A take records: neither moves until it stops.
        live.recording = true;
        let now = incoming_in_call(&dir, "2026-12-16", &live);
        let held: Vec<_> = now.iter().map(|t| (t.percent, t.state)).collect();
        assert!(
            held.contains(&(40, Incoming::HELD)) && held.contains(&(0, Incoming::HELD)),
            "{held:?}"
        );
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// A guest's recording comes twice, a FLAC copy and then its original: the
    /// home counted both while neither was here.
    #[test]
    fn a_copy_and_its_original_are_one_recording() {
        let (dir, _) = call_dir("copy");
        let root = FsStorage::new(dir.parent().unwrap()).unwrap();
        let mut lib = Library::open(&root, "2026-12-16", SyncConfig::default()).unwrap();
        let offer = |name: &str, format: &str| TrackOffer {
            device: "dev-tess".into(),
            take: TakeId(1),
            source: SourceId("mic".into()),
            kind: SourceKind::Audio,
            name: name.into(),
            size: 5,
            root: [7; 32],
            format: format.into(),
        };
        lib.offer("Tess", &offer("t1-original", "wav")).unwrap();
        lib.offer("Tess", &offer("t1", "flac")).unwrap();
        let tess = || {
            let mut l = incoming_in_call(&dir, "2026-12-16", &LiveSync::default());
            l.retain(|t| t.participant == "Tess");
            l
        };
        let before = tess();
        assert_eq!(before.len(), 1, "{before:?}");
        assert!(before[0].file.ends_with(".flac") && !before[0].copy);
        lib.mark_verified(TakeId(1), "dev-tess", "t1").unwrap();
        let after = tess();
        assert_eq!(after.len(), 1, "{after:?}");
        assert!(after[0].file.ends_with(".wav") && after[0].copy);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn the_home_lists_who_dropped_out_before_offering_their_track() {
        let (dir, _) = call_dir("dropped");
        let take = FsStorage::new(dir.join("take01")).unwrap();
        let mut who = Expected::read(&take).unwrap();
        who.recorded(&take, "dev-greg", "greg").unwrap();
        who.recorded(&take, "dev-rachel", "Rachel").unwrap();
        let rachel = |live: &LiveSync| {
            incoming_in_call(&dir, "2026-12-16", live)
                .into_iter()
                .filter(|t| t.participant == "Rachel")
                .collect::<Vec<_>>()
        };
        let gone = rachel(&LiveSync::default());
        assert_eq!(gone.len(), 1, "Rachel's track is known to be missing");
        assert_eq!(
            (gone[0].file.as_str(), gone[0].state),
            ("", Incoming::OFFLINE)
        );

        // Connected: she is recording, or finishing her file.
        let mut live = LiveSync::default();
        live.connected.insert("dev-rachel".into());
        assert_eq!(rachel(&live), []);

        // Given up on, whether offered (greg) or not.
        who.stop_waiting(&take, "Rachel").unwrap();
        who.stop_waiting(&take, "greg").unwrap();
        let left = incoming_in_call(&dir, "2026-12-16", &LiveSync::default());
        assert_eq!(left.len(), 1, "only David's: {left:?}");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
