//! The host side of outbox sync: the library on disk and the pull loop.
//!
//! # Layout
//!
//! ```text
//! <library>/<call>/devices.jsonl                  the devices that were in the call
//! <library>/<call>/logs/<device>-<file>.jsonl      a guest log file (SourceKind::Log,
//!                                                  take 0; manifest.jsonl beside it)
//! <library>/<call>/takeNN/manifest.jsonl          the take's manifest
//! <library>/<call>/takeNN/times.jsonl             when the take started and stopped
//! <library>/<call>/takeNN/takeNN_<who>_<src>.wav  a track, once every byte is verified
//!                         ... .wav.partial, .wav.obao, .wav.journal
//!                                                 while it is still arriving
//! <library>/<call>/takeNN/aligned/                aligned tracks and marker exports
//!                                                 (castcorder-align; never in the manifest)
//! ```
//!
//! A track still arriving is never under its final name (2026-12-16:
//! a host WAV pre-sized to the whole take and mostly zeros opened in an
//! editor as a finished recording with the audio missing). Its bytes go to
//! `<file>.partial`, which is renamed to `<file>` only after `Verified`.
//!
//! The manifest is an append-only log of JSON lines (nothing in it is ever
//! replaced): `Offered` when a guest first offers a
//! track (its final file name is chosen once, here), `Verified` when every
//! byte is on disk and matches the offered root. An item is identified by
//! (device, name) within its take (logs: within `logs`); the root is its
//! content check, so identical bytes from two devices or names are two items.
//! Old `Verified` lines carry only a root and verify every entry with it (old
//! manifests never held two). Loading stops at the first
//! incomplete or unparsable line (a torn append) and truncates there.
//!
//! # Durability order
//!
//! 1. `Offered` is appended and synced before any transfer state exists.
//! 2. The data, outboard and journal files are created, then the directory is
//!    synced, before the first request: the final name survives a crash before
//!    the guest can be told anything.
//! 3. When the receiver verified the whole file, `Verified` is appended and
//!    synced, and only then is the DONE sent that lets the guest delete.
//! 4. The receiver is dropped, `<file>.partial` renamed to `<file>`, the
//!    outboard and journal removed, the directory synced. A crash between 3
//!    and 4 leaves them behind; loading renames and removes them.
//!
//! Loading also moves a track that an older version received in place (an
//! unverified entry whose bytes are under its final name) to its
//! `.partial` name, so the transfer resumes there and nothing unfinished
//! keeps the final name.
//!
//! A track is never reopened for receiving once `Verified`: a re-offer is
//! answered with DONE straight away (opening a receiver over a file without
//! its journal would reset it).
//!
//! # Which calls a device may deliver into
//!
//! A device's outbox holds tracks of every call it was in, and offers them
//! all whenever the host is connected. Each call keeps `devices.jsonl`, an
//! append-only list of the devices admitted to it ([`Library::admit`]); a
//! track for a call is accepted only from a device on that list, or one
//! already in that call's manifests (calls from before the list existed)
//! ([`Library::was_in`], [`Puller::offer_into`]). The check reads only that
//! call's folder, never which call the device is in now.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::sync::{Arc, Weak};

use castcorder_port_disk::{Storage, StorageFile};
use castcorder_protocol::rpc::MessageChannel;
use castcorder_protocol::{SourceKind, TakeId, TrackOffer};
use castcorder_transfer::receiver::{Receiver, ReceiverConfig, ReceiverStores, RecvError, State};
use castcorder_transfer::wire::Msg;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::sync::{SyncConfig, hex, sync_order};

/// The manifest file in each take directory.
pub const MANIFEST: &str = "manifest.jsonl";

/// When a take started and stopped on the host timeline, appended as JSON
/// lines like the manifest (a torn last line is ignored).
pub const TIMES: &str = "times.jsonl";

/// A line of [`TIMES`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TimeMark {
    Started { host_us: i64 },
    Stopped { host_us: i64 },
}

/// When a take started and stopped (microseconds on the host timeline), as
/// far as its [`TIMES`] file says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TakeTimes {
    /// The last start recorded.
    pub started_us: Option<i64>,
    /// The last stop recorded after that start.
    pub stopped_us: Option<i64>,
}

impl TakeTimes {
    /// The take's length, once it has both a start and a later stop.
    pub fn length_us(&self) -> Option<i64> {
        match (self.started_us, self.stopped_us) {
            (Some(a), Some(b)) if b >= a => Some(b - a),
            _ => None,
        }
    }

    fn apply(&mut self, mark: &TimeMark) {
        match *mark {
            TimeMark::Started { host_us } => {
                self.started_us = Some(host_us);
                self.stopped_us = None;
            }
            TimeMark::Stopped { host_us } => self.stopped_us = Some(host_us),
        }
    }
}

/// Append `line` (without its newline) to the JSON-lines file `name` in
/// `dir`, synced to disk if `durable`. A torn tail is dropped first, so the
/// new line parses.
pub(crate) fn append_line<S: Storage>(
    dir: &S,
    name: &str,
    mut line: Vec<u8>,
    durable: bool,
) -> io::Result<()> {
    line.push(b'\n');
    let existed = dir.exists(name)?;
    let mut f = dir.open(name)?;
    let len = f.len()?;
    let mut buf = vec![0u8; len as usize];
    castcorder_transfer::io::read_exact_at(&mut f, 0, &mut buf)?;
    let whole = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1) as u64;
    if whole != len {
        f.set_len(whole)?;
    }
    f.write_at(whole, &line)?;
    if durable {
        f.sync()?;
        if !existed {
            dir.sync_dir()?;
        }
    }
    Ok(())
}

/// Parse a take's [`TIMES`] file; parsing stops at a torn or unparsable line.
pub fn parse_times(buf: &[u8]) -> TakeTimes {
    let mut t = TakeTimes::default();
    for line in buf.split_inclusive(|b| *b == b'\n') {
        if !line.ends_with(b"\n") {
            break;
        }
        let Ok(m) = serde_json::from_slice::<TimeMark>(&line[..line.len() - 1]) else {
            break;
        };
        t.apply(&m);
    }
    t
}

/// One track in a take's manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// What the guest offered.
    pub offer: TrackOffer,
    /// The participant's display name, as the host knew it at the offer.
    pub participant: String,
    /// The track's file name in the take directory.
    pub file: String,
    /// Whether every byte is on disk and matches the offered root.
    pub verified: bool,
}

#[derive(Serialize, Deserialize)]
enum Record {
    Offered {
        offer: TrackOffer,
        participant: String,
        file: String,
    },
    Verified {
        root: String,
        #[serde(default)]
        device: Option<String>,
        #[serde(default)]
        name: Option<String>,
    },
}

struct Take<S: Storage> {
    dir: S,
    log: S::File,
    log_len: u64,
    /// Keyed by (device, name).
    entries: BTreeMap<(String, String), ManifestEntry>,
    times: TakeTimes,
}

impl<S: Storage> Take<S> {
    fn append(&mut self, rec: &Record) -> io::Result<()> {
        let mut line = serde_json::to_vec(rec).map_err(io::Error::other)?;
        line.push(b'\n');
        self.log.write_at(self.log_len, &line)?;
        self.log.sync()?;
        self.log_len += line.len() as u64;
        Ok(())
    }
}

/// Parse a take's manifest (the bytes of [`MANIFEST`]) without touching the
/// disk: the entries keyed by (device, name), and how many leading bytes were
/// whole, parsable lines (parsing stops at a torn or unparsable line). For
/// readers such as the aligned-track renderer, which must not repair or hold
/// open a manifest the host is appending to.
pub fn parse_manifest(buf: &[u8]) -> (BTreeMap<(String, String), ManifestEntry>, usize) {
    let mut entries = BTreeMap::new();
    let mut valid = 0usize;
    while let Some(nl) = buf[valid..].iter().position(|b| *b == b'\n') {
        let Ok(rec) = serde_json::from_slice::<Record>(&buf[valid..valid + nl]) else {
            break;
        };
        match rec {
            Record::Offered {
                offer,
                participant,
                file,
            } => {
                entries.insert(
                    (offer.device.clone(), offer.name.clone()),
                    ManifestEntry {
                        offer,
                        participant,
                        file,
                        verified: false,
                    },
                );
            }
            Record::Verified { root, device, name } => {
                for e in entries.values_mut().filter(|e| {
                    hex(&e.offer.root) == root
                        && device.as_ref().is_none_or(|d| *d == e.offer.device)
                        && name.as_ref().is_none_or(|n| *n == e.offer.name)
                }) {
                    e.verified = true;
                }
            }
        }
        valid += nl + 1;
    }
    (entries, valid)
}

/// A finished file the host wrote itself, ready for [`Library::record_local`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalItem {
    /// The item's name on the device (unique per device and take).
    pub name: String,
    /// The file's name in the take directory.
    pub file: String,
    /// The file format as an extension (`wav`, `timing.jsonl`).
    pub format: String,
    /// Exact size in bytes.
    pub size: u64,
    /// BLAKE3 root of the whole file.
    pub root: [u8; 32],
}

/// Read the whole file `file` in `dir` and describe it as an item `name`:
/// the verification of a host-written track at finalize.
pub fn hash_local_item<S: Storage>(
    dir: &S,
    name: &str,
    file: &str,
    format: &str,
) -> io::Result<LocalItem> {
    let mut f = dir.open(file)?;
    let size = f.len()?;
    let mut hasher = castcorder_transfer::blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut at = 0u64;
    while at < size {
        let n = ((size - at) as usize).min(buf.len());
        castcorder_transfer::io::read_exact_at(&mut f, at, &mut buf[..n])?;
        hasher.update(&buf[..n]);
        at += n as u64;
    }
    Ok(LocalItem {
        name: name.into(),
        file: file.into(),
        format: format.into(),
        size,
        root: *hasher.finalize().as_bytes(),
    })
}

/// The directory of a take; take 0 (logs) is `logs`.
/// A track of a take that is offered but not yet whole on the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfinished {
    /// Its manifest entry.
    pub entry: ManifestEntry,
    /// Transfer units the host holds, verified (from its journal).
    pub have: u64,
    /// Transfer units in the whole track.
    pub total: u64,
}

/// Every entry of the manifest in the take folder `dir` (none without one).
/// Reads only; a torn manifest tail is ignored, not truncated.
pub fn read_entries<S: Storage>(dir: &S) -> io::Result<Vec<ManifestEntry>> {
    if !dir.exists(MANIFEST)? {
        return Ok(Vec::new());
    }
    let mut f = dir.open(MANIFEST)?;
    let mut buf = vec![0u8; f.len()? as usize];
    castcorder_transfer::io::read_exact_at(&mut f, 0, &mut buf)?;
    Ok(parse_manifest(&buf).0.into_values().collect())
}

/// Every media track of the take folder `dir` that its manifest offers and
/// does not hold verified, with how much of it is on disk: what the host
/// still expects (2026-12-16: the host's home showed nothing of three
/// half-received tracks once the call had closed). Reads only; a torn
/// manifest tail is ignored, not truncated. Logs are left out.
pub fn unfinished<S: Storage>(dir: &S, cfg: SyncConfig) -> io::Result<Vec<Unfinished>> {
    let mut out = Vec::new();
    for e in read_entries(dir)? {
        if e.verified || e.offer.kind == SourceKind::Log {
            continue;
        }
        let geo = cfg.geometry(e.offer.size);
        let total = geo.n_units();
        let [_, journal] = sidecars(&e.file);
        let have = if dir.exists(&journal)? {
            let header = castcorder_transfer::journal::JournalHeader {
                root: e.offer.root,
                size: geo.size,
                block_log: geo.block_log,
                unit_log: geo.unit_log,
            };
            let mut j = dir.open(&journal)?;
            castcorder_transfer::journal::load(&mut j, &header, total)?
                .map_or(0, |l| l.have.iter().filter(|h| **h).count() as u64)
        } else {
            0
        };
        out.push(Unfinished {
            entry: e,
            have,
            total,
        });
    }
    out.sort_by(|a, b| a.entry.file.cmp(&b.entry.file));
    Ok(out)
}

fn take_dir_name(take: TakeId) -> String {
    if take.0 == 0 {
        "logs".into()
    } else {
        format!("take{:02}", take.0)
    }
}

/// Keep `[A-Za-z0-9-]`, at most `max` characters; `fallback` if nothing is left.
fn clean(s: &str, max: usize, fallback: &str) -> String {
    let c: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(max)
        .collect();
    if c.is_empty() { fallback.into() } else { c }
}

/// A file extension from an offer's format: `[A-Za-z0-9-]` parts joined by
/// single dots (`timing.jsonl`), at most 16 characters, lower case; `bin` if
/// nothing is left.
fn clean_ext(format: &str) -> String {
    let parts: Vec<String> = format
        .split('.')
        .map(|p| clean(p, 16, ""))
        .filter(|p| !p.is_empty())
        .collect();
    let mut ext = parts.join(".");
    ext.truncate(16);
    let ext = ext.trim_end_matches('.').to_ascii_lowercase();
    if ext.is_empty() { "bin".into() } else { ext }
}

fn sidecars(file: &str) -> [String; 2] {
    [format!("{file}.obao"), format!("{file}.journal")]
}

/// Where a track's bytes are while it is still arriving: never its final
/// name, so no player, editor or folder view takes it for a finished file.
pub fn partial_name(file: &str) -> String {
    format!("{file}.{PARTIAL_EXT}")
}

/// The extension of a track still arriving ([`partial_name`]).
pub const PARTIAL_EXT: &str = "partial";

/// The largest track a device may offer (bytes). Four hours of 4K video is
/// well under it; it keeps a made-up size from sizing allocations.
pub const MAX_TRACK_BYTES: u64 = 256 << 30;

/// The highest take number a track may name.
pub const MAX_TAKE: u32 = 999;

/// The most tracks one device may have in one take's manifest.
pub const MAX_ENTRIES_PER_DEVICE: usize = 256;

/// The list of devices admitted to a call, in its directory.
pub const MEMBERS: &str = "devices.jsonl";

#[derive(Serialize, Deserialize)]
struct Member {
    device: String,
}

/// The devices a call's [`MEMBERS`] file lists (a torn tail ignored): for
/// a reader that must not open the call's [`Library`] (one writer per
/// folder), such as the host answering a status query.
pub fn members_in(text: &[u8]) -> BTreeSet<String> {
    let mut devices = BTreeSet::new();
    for line in text.split_inclusive(|b| *b == b'\n') {
        if !line.ends_with(b"\n") {
            break;
        }
        let Ok(m) = serde_json::from_slice::<Member>(&line[..line.len() - 1]) else {
            break;
        };
        devices.insert(m.device);
    }
    devices
}

/// A call's [`MEMBERS`] file, loaded.
struct Members<F: StorageFile> {
    file: F,
    len: u64,
    devices: BTreeSet<String>,
}

/// One call's tracks on the host's disk, with a manifest per take.
pub struct Library<S: Storage> {
    call: String,
    dir: S,
    cfg: SyncConfig,
    takes: BTreeMap<u32, Take<S>>,
    members: Option<Members<S::File>>,
    /// The tracks being received now, by (take, device, name), each while the
    /// [`Pull`] that receives it lives: one device may offer a track over two
    /// connections, and two receivers of one file would undo each other.
    receiving: BTreeMap<(u32, String, String), Weak<()>>,
}

impl<S: Storage> Library<S> {
    /// Open (creating) the directory of `call` under the library root.
    /// Manifests are loaded per take, when that take is first needed.
    pub fn open(root: &S, call: &str, cfg: SyncConfig) -> io::Result<Self> {
        let call = clean(call, 64, "call");
        let dir = root.subdir(&call)?;
        Ok(Self {
            call,
            dir,
            cfg,
            takes: BTreeMap::new(),
            members: None,
            receiving: BTreeMap::new(),
        })
    }

    /// Whether some connection receives this track now.
    fn is_receiving(&self, offer: &TrackOffer) -> bool {
        // Mostly nothing is being received: then nothing is allocated either.
        !self.receiving.is_empty()
            && self
                .receiving
                .get(&(offer.take.0, offer.device.clone(), offer.name.clone()))
                .is_some_and(|w| w.strong_count() > 0)
    }

    /// This track is being received for as long as the answer is kept.
    fn claim(&mut self, offer: &TrackOffer) -> Arc<()> {
        self.receiving.retain(|_, w| w.strong_count() > 0);
        let claim = Arc::new(());
        self.receiving.insert(
            (offer.take.0, offer.device.clone(), offer.name.clone()),
            Arc::downgrade(&claim),
        );
        claim
    }

    fn members(&mut self) -> io::Result<&mut Members<S::File>> {
        if self.members.is_none() {
            let existed = self.dir.exists(MEMBERS)?;
            let mut file = self.dir.open(MEMBERS)?;
            if !existed {
                self.dir.sync_dir()?;
            }
            let len = file.len()?;
            let mut buf = vec![0u8; len as usize];
            castcorder_transfer::io::read_exact_at(&mut file, 0, &mut buf)?;
            let mut devices = BTreeSet::new();
            let mut valid = 0;
            for line in buf.split_inclusive(|b| *b == b'\n') {
                if !line.ends_with(b"\n") {
                    break;
                }
                let Ok(m) = serde_json::from_slice::<Member>(&line[..line.len() - 1]) else {
                    break;
                };
                devices.insert(m.device);
                valid += line.len();
            }
            if valid as u64 != len {
                warn!(call = %self.call, kept = valid, len, "device list had a torn tail; truncated");
                file.set_len(valid as u64)?;
                file.sync()?;
            }
            self.members = Some(Members {
                file,
                len: valid as u64,
                devices,
            });
        }
        Ok(self.members.as_mut().expect("loaded above"))
    }

    /// Record (durably) that `device` was admitted to this call: from now
    /// on it may deliver this call's tracks from any connection.
    pub fn admit(&mut self, device: &str) -> io::Result<()> {
        if device.is_empty() {
            return Ok(());
        }
        let call = self.call.clone();
        let m = self.members()?;
        if m.devices.contains(device) {
            return Ok(());
        }
        let mut line = serde_json::to_vec(&Member {
            device: device.into(),
        })
        .map_err(io::Error::other)?;
        line.push(b'\n');
        m.file.write_at(m.len, &line)?;
        m.file.sync()?;
        m.len += line.len() as u64;
        m.devices.insert(device.into());
        info!(call = %call, device = %device, "device admitted to the call");
        Ok(())
    }

    /// Whether `device` was admitted to this call. Reads only this call's
    /// folder.
    pub fn was_in(&mut self, device: &str) -> io::Result<bool> {
        Ok(!device.is_empty() && self.members()?.devices.contains(device))
    }

    /// Whether `device` has an item in the manifests of these takes of this
    /// call (take 0: its logs). For calls from before the device list: the
    /// caller, which knows the take folders, may then [`admit`](Self::admit)
    /// it. Only call it with takes whose folders exist (opening a take
    /// creates its folder).
    pub fn in_manifests(&mut self, device: &str, takes: &[TakeId]) -> io::Result<bool> {
        for take in takes {
            if self.take(*take)?.entries.keys().any(|(d, _)| d == device) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Free bytes on the volume holding the library.
    pub fn free_space(&self) -> io::Result<u64> {
        self.dir.free_space()
    }

    /// The call's directory name.
    pub fn call(&self) -> &str {
        &self.call
    }

    /// The directory of a take, created if needed.
    pub fn take_dir(&mut self, take: TakeId) -> io::Result<&S> {
        Ok(&self.take(take)?.dir)
    }

    fn take(&mut self, take: TakeId) -> io::Result<&mut Take<S>> {
        if !self.takes.contains_key(&take.0) {
            let t = self.load_take(take)?;
            self.takes.insert(take.0, t);
        }
        Ok(self.takes.get_mut(&take.0).expect("inserted above"))
    }

    fn load_take(&self, take: TakeId) -> io::Result<Take<S>> {
        let dir = self.dir.subdir(&take_dir_name(take))?;
        let existed = dir.exists(MANIFEST)?;
        let mut log = dir.open(MANIFEST)?;
        if !existed {
            dir.sync_dir()?;
        }
        let len = log.len()?;
        let mut buf = vec![0u8; len as usize];
        castcorder_transfer::io::read_exact_at(&mut log, 0, &mut buf)?;
        let (entries, valid) = parse_manifest(&buf);
        if valid as u64 != len {
            warn!(call = %self.call, take = take.0, kept = valid, len, "manifest had a torn tail; truncated");
            log.set_len(valid as u64)?;
            log.sync()?;
        }
        let mut changed = false;
        for e in entries.values() {
            let partial = partial_name(&e.file);
            if e.verified {
                // A crash after Verified but before the cleanup leaves the
                // partial name and the sidecars behind.
                if dir.exists(&partial)? {
                    if dir.exists(&e.file)? {
                        warn!(call = %self.call, take = take.0, track = %e.file,
                            "verified track has both its final and its partial file; the partial one is left alone");
                    } else {
                        dir.rename(&partial, &e.file)?;
                        changed = true;
                    }
                }
                for s in sidecars(&e.file) {
                    if dir.exists(&s)? {
                        dir.remove(&s)?;
                        changed = true;
                    }
                }
            } else if dir.exists(&e.file)? && !dir.exists(&partial)? {
                // Received in place by an older version: unfinished bytes
                // under the final name. Resume under the partial name.
                dir.rename(&e.file, &partial)?;
                changed = true;
                info!(call = %self.call, take = take.0, track = %e.file,
                    "track still arriving moved to its .partial name");
            }
        }
        if changed {
            dir.sync_dir()?;
        }
        let times = if dir.exists(TIMES)? {
            let mut f = dir.open(TIMES)?;
            let mut buf = vec![0u8; f.len()? as usize];
            castcorder_transfer::io::read_exact_at(&mut f, 0, &mut buf)?;
            parse_times(&buf)
        } else {
            TakeTimes::default()
        };
        Ok(Take {
            dir,
            log,
            log_len: valid as u64,
            entries,
            times,
        })
    }

    /// Record an offered track in its take's manifest (durably), choosing its
    /// file name the first time. Offering the same track again returns the
    /// existing entry. `participant` names the file.
    pub fn offer(&mut self, participant: &str, offer: &TrackOffer) -> io::Result<ManifestEntry> {
        let call = self.call.clone();
        let log = offer.kind == SourceKind::Log;
        if (offer.take.0 == 0) != log || offer.device.is_empty() || offer.name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "offer needs a take (logs: take 0), a device and a name",
            ));
        }
        // The offer is a guest's word: bound it before it sizes anything.
        let invalid = |why: String| io::Error::new(io::ErrorKind::InvalidInput, why);
        if offer.size > MAX_TRACK_BYTES {
            return Err(invalid(format!(
                "track is larger than the {MAX_TRACK_BYTES} bytes a track may have"
            )));
        }
        if offer.take.0 > MAX_TAKE {
            return Err(invalid(format!("take {} is out of range", offer.take.0)));
        }
        let t = self.take(offer.take)?;
        let key = (offer.device.clone(), offer.name.clone());
        if let Some(e) = t.entries.get(&key) {
            if e.offer.root == offer.root {
                return Ok(e.clone());
            }
            warn!(call = %call, device = %offer.device, take = offer.take.0, track = %offer.name,
                have = %hex(&e.offer.root), offered = %hex(&offer.root), verified = e.verified,
                "track offered again with different contents; rejected");
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "track offered again with different contents",
            ));
        }
        if t.entries.keys().filter(|(d, _)| *d == offer.device).count() >= MAX_ENTRIES_PER_DEVICE {
            return Err(invalid(format!(
                "a device may have {MAX_ENTRIES_PER_DEVICE} tracks in a take"
            )));
        }
        let who = crate::names::file_slug(participant, 32, "guest");
        let src = clean(&offer.source.0, 32, "src");
        let ext = clean_ext(&offer.format);
        let mut n = 1;
        let file = loop {
            let who = if n == 1 {
                who.clone()
            } else {
                format!("{who}-{n}")
            };
            let f = if log {
                // Logs: <device>-<log name>.jsonl, beside the takes, in <call>/logs/.
                let name = clean(&offer.name, 64, "log");
                format!("{}-{name}.{ext}", clean(&offer.device, 32, "device"))
            } else {
                format!("take{:02}_{who}_{src}.{ext}", offer.take.0)
            };
            let f = if n == 1 || !log {
                f
            } else {
                format!("{n}-{f}")
            };
            let taken = t.entries.values().any(|e| e.file == f)
                || t.dir.exists(&f)?
                || t.dir.exists(&partial_name(&f)).unwrap_or(true)
                || sidecars(&f).iter().any(|s| t.dir.exists(s).unwrap_or(true));
            if !taken {
                break f;
            }
            n += 1;
        };
        t.append(&Record::Offered {
            offer: offer.clone(),
            participant: participant.into(),
            file: file.clone(),
        })?;
        let e = ManifestEntry {
            offer: offer.clone(),
            participant: participant.into(),
            file,
            verified: false,
        };
        info!(call = %call, device = %offer.device, take = offer.take.0, track = %e.file,
            size = offer.size, root = %hex(&offer.root), "track offered; recorded in manifest");
        t.entries.insert(key, e.clone());
        Ok(e)
    }

    /// Record a finished track the host itself wrote (its own microphone, and
    /// that track's timing file) as an item of `device` (the host's own id),
    /// exactly as a guest's item: `Offered`, then `Verified`. `item` comes
    /// from [`hash_local_item`], which is the verifying: a read of the whole
    /// file. Recording the same unchanged item again returns the entry; a
    /// changed file under the same name is an error (a verified item never
    /// changes).
    pub fn record_local(
        &mut self,
        device: &str,
        participant: &str,
        take: TakeId,
        source: &str,
        item: &LocalItem,
    ) -> io::Result<ManifestEntry> {
        let call = self.call.clone();
        let t = self.take(take)?;
        let offer = TrackOffer {
            device: device.into(),
            take,
            source: castcorder_protocol::SourceId(source.into()),
            kind: SourceKind::Audio,
            name: item.name.clone(),
            size: item.size,
            root: item.root,
            format: item.format.clone(),
        };
        let key = (device.to_string(), item.name.clone());
        if let Some(e) = t.entries.get(&key) {
            if e.offer.root != item.root {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "local track changed after it was recorded in the manifest",
                ));
            }
        } else {
            if t.entries.values().any(|e| e.file == item.file) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "file already belongs to another manifest item",
                ));
            }
            t.append(&Record::Offered {
                offer: offer.clone(),
                participant: participant.into(),
                file: item.file.clone(),
            })?;
            t.entries.insert(
                key.clone(),
                ManifestEntry {
                    offer,
                    participant: participant.into(),
                    file: item.file.clone(),
                    verified: false,
                },
            );
        }
        let e = t.entries.get_mut(&key).expect("inserted above");
        if !e.verified {
            e.verified = true;
            let rec = Record::Verified {
                root: hex(&item.root),
                device: Some(device.into()),
                name: Some(item.name.clone()),
            };
            t.append(&rec)?;
        }
        info!(call = %call, device, take = take.0, track = %item.file, size = item.size,
            root = %hex(&item.root), "host track recorded in manifest (verified at finalize)");
        Ok(t.entries[&key].clone())
    }

    /// The manifest entry of a track, if it was offered.
    pub fn entry(
        &mut self,
        take: TakeId,
        device: &str,
        name: &str,
    ) -> io::Result<Option<ManifestEntry>> {
        Ok(self
            .take(take)?
            .entries
            .get(&(device.to_string(), name.to_string()))
            .cloned())
    }

    /// Record (durably) that `take` started (`stopped` false) or stopped at
    /// `host_us` on the host timeline.
    pub fn mark_take(&mut self, take: TakeId, stopped: bool, host_us: i64) -> io::Result<()> {
        let mark = if stopped {
            TimeMark::Stopped { host_us }
        } else {
            TimeMark::Started { host_us }
        };
        let line = serde_json::to_vec(&mark).map_err(io::Error::other)?;
        let t = self.take(take)?;
        append_line(&t.dir, TIMES, line, true)?;
        t.times.apply(&mark);
        Ok(())
    }

    /// When `take` started and stopped, as recorded by [`Library::mark_take`].
    pub fn take_times(&mut self, take: TakeId) -> io::Result<TakeTimes> {
        Ok(self.take(take)?.times)
    }

    /// Every entry of a take's manifest, sorted by file name.
    pub fn entries(&mut self, take: TakeId) -> io::Result<Vec<ManifestEntry>> {
        let mut v: Vec<ManifestEntry> = self.take(take)?.entries.values().cloned().collect();
        v.sort_by(|a, b| a.file.cmp(&b.file));
        Ok(v)
    }

    /// How many bytes of an offered track are still to be written here, as far
    /// as its partial file's length says (it is written front to back).
    fn bytes_missing(&mut self, entry: &ManifestEntry) -> io::Result<u64> {
        let dir = self.take_dir(entry.offer.take)?;
        let partial = partial_name(&entry.file);
        let here = if dir.exists(&partial)? {
            dir.open(&partial)?.len()?
        } else {
            0
        };
        Ok(entry.offer.size.saturating_sub(here))
    }

    /// Open (or resume) receiving an offered, unverified track into its
    /// partial name ([`partial_name`]); [`Library::finish`] gives it its
    /// final name once verified.
    pub fn open_receiver(
        &mut self,
        take: TakeId,
        device: &str,
        name: &str,
    ) -> io::Result<Receiver<S::File>> {
        let cfg = self.cfg;
        let t = self.take(take)?;
        let e = t
            .entries
            .get(&(device.to_string(), name.to_string()))
            .ok_or(io::ErrorKind::NotFound)?;
        if e.verified {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "track is already verified",
            ));
        }
        let [ob, journal] = sidecars(&e.file);
        let stores = ReceiverStores {
            data: t.dir.open(&partial_name(&e.file))?,
            outboard: t.dir.open(&ob)?,
            journal: t.dir.open(&journal)?,
        };
        t.dir.sync_dir()?;
        let mut receiver = Receiver::open(
            stores,
            blake3_hash(&e.offer.root),
            cfg.geometry(e.offer.size),
            ReceiverConfig::default(),
        )?;
        // The DONE names this item: identical items are confirmed one by one.
        receiver.set_item(e.offer.name.clone().into_bytes());
        Ok(receiver)
    }

    /// Durably record that a track is verified. Call before the DONE goes out.
    pub fn mark_verified(&mut self, take: TakeId, device: &str, name: &str) -> io::Result<()> {
        let t = self.take(take)?;
        let Some(e) = t.entries.get_mut(&(device.to_string(), name.to_string())) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        if e.verified {
            return Ok(());
        }
        e.verified = true;
        let rec = Record::Verified {
            root: hex(&e.offer.root),
            device: Some(device.into()),
            name: Some(name.into()),
        };
        t.append(&rec)
    }

    /// Give a verified track its final name and remove its transfer state
    /// (drop its receiver first).
    pub fn finish(&mut self, take: TakeId, device: &str, name: &str) -> io::Result<()> {
        let t = self.take(take)?;
        let Some(e) = t.entries.get(&(device.to_string(), name.to_string())) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        if !e.verified {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "track is not verified; it keeps its partial name",
            ));
        }
        let partial = partial_name(&e.file);
        if t.dir.exists(&partial)? {
            t.dir.rename(&partial, &e.file)?;
        }
        for s in sidecars(&e.file) {
            if t.dir.exists(&s)? {
                t.dir.remove(&s)?;
            }
        }
        t.dir.sync_dir()
    }
}

fn blake3_hash(root: &[u8; 32]) -> castcorder_transfer::blake3::Hash {
    castcorder_transfer::blake3::Hash::from_bytes(*root)
}

/// The calls a puller files into: the open call (the one the guest is in)
/// and, by key, other calls it delivers tracks of ([`Puller::offer_into`]).
pub trait Libraries<S: Storage> {
    /// The open call's library (`None`: no call is open, as for a host
    /// serving only sync-only connections).
    fn open_call(&mut self) -> Option<&mut Library<S>>;
    /// Another call's library, if the caller has it open.
    fn other_call(&mut self, key: &str) -> Option<&mut Library<S>>;
}

/// One library alone: no other calls.
impl<S: Storage> Libraries<S> for Library<S> {
    fn open_call(&mut self) -> Option<&mut Library<S>> {
        Some(self)
    }
    fn other_call(&mut self, _key: &str) -> Option<&mut Library<S>> {
        None
    }
}

/// The open call's library and other calls' libraries by key. One folder
/// has one [`Library`] at a time (two would append to one manifest at stale
/// offsets): items a connection not in the open call delivers for it (a
/// sync-only connection) are offered under `open_key` and file into `open`.
pub struct CallSet<'a, S: Storage> {
    /// The open call, if any.
    pub open: Option<&'a mut Library<S>>,
    /// The key the open call goes by in `others`' key space, if any.
    pub open_key: Option<&'a str>,
    /// Other calls, by the key their items were offered under.
    pub others: &'a mut BTreeMap<String, Library<S>>,
}

impl<S: Storage> Libraries<S> for CallSet<'_, S> {
    fn open_call(&mut self) -> Option<&mut Library<S>> {
        self.open.as_deref_mut()
    }
    fn other_call(&mut self, key: &str) -> Option<&mut Library<S>> {
        if self.open_key == Some(key) {
            return self.open.as_deref_mut();
        }
        self.others.get_mut(key)
    }
}

/// The library an item files into: `None` is the open call.
fn library_of<'a, S: Storage, L: Libraries<S>>(
    libs: &'a mut L,
    call: Option<&str>,
) -> io::Result<&'a mut Library<S>> {
    match call {
        None => libs
            .open_call()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no call open")),
        Some(k) => libs
            .other_call(k)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("call {k} not open"))),
    }
}

/// Calls sort newest first, so the call people just recorded is usable before
/// leftovers of older ones: `2026-11-15-10` < `2026-11-15-2` < `2026-11-15`
/// (cast-fnl, David 2026-12-16: tonight's files waited behind a 12-09 take).
fn call_order(call: &str) -> (Reverse<String>, Reverse<u32>) {
    let (d, n) = call_date_n(call);
    (Reverse(d), Reverse(n))
}

fn call_date_n(call: &str) -> (String, u32) {
    if let Some((date, n)) = call.rsplit_once('-')
        && date.len() == 10
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        return (date.into(), n.parse().unwrap_or(u32::MAX));
    }
    (call.into(), 1)
}

/// The queue order: audio, video, logs; within each, originals whose FLAC
/// copy is offered too last, then newest call, then oldest take, then the main
/// microphone before backups, then name
/// (see [`sync_order`]).
type QueueKey = (
    u8,
    bool,
    (Reverse<String>, Reverse<u32>),
    u32,
    bool,
    String,
    Option<String>,
);

fn queue_key(call_id: &str, key: Option<&str>, offer: &TrackOffer) -> QueueKey {
    let (kind, original, take, backup, name) = sync_order(offer);
    (
        kind,
        original,
        call_order(call_id),
        take,
        backup,
        name,
        key.map(String::from),
    )
}

struct Pull<F: StorageFile> {
    /// Where it stood in the queue: a better-ranked offer pauses it.
    key: QueueKey,
    /// The call it files into (`None`: the open call).
    call: Option<String>,
    entry: ManifestEntry,
    receiver: Receiver<F>,
    /// Keeps every other connection from receiving it too.
    _claim: Arc<()>,
    verified_recorded: bool,
    rejected: u64,
    logged_quarter: u64,
}

/// Pulls one connected guest's offered tracks over its "data" channel, one at
/// a time, in [`sync_order`], and only while no take is recording.
pub struct Puller<S: Storage, C: MessageChannel> {
    call: String,
    participant: String,
    channel: C,
    queue: BTreeMap<QueueKey, TrackOffer>,
    /// Items to confirm: (root, name). The DONE names the item, so identical
    /// items of this guest are confirmed one by one.
    done: VecDeque<([u8; 32], String)>,
    current: Option<Pull<S::File>>,
    completed: Vec<ManifestEntry>,
    /// Other calls' completed tracks, by the key they were offered under.
    completed_elsewhere: Vec<(String, ManifestEntry)>,
    closed: bool,
    broken: bool,
    /// Whether video may be requested (see [`Puller::set_video_allowed`]).
    video_allowed: bool,
    /// Queued items the host's disk has no room for, and how much was free
    /// when that was seen: tried again once there is more.
    no_room: BTreeMap<QueueKey, u64>,
    /// Queued items another connection of the device is delivering now: looked
    /// at afresh on every poll.
    elsewhere: BTreeSet<QueueKey>,
}

/// Room a transfer leaves on the host's disk, for everything else that is
/// written there (the take being recorded, manifests, logs).
const KEEP_FREE: u64 = 16 << 20;
/// How much more must be free before an item without room is tried again.
const MORE_ROOM: u64 = 1 << 20;

fn is_full(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::StorageFull
}

impl<S: Storage, C: MessageChannel> Puller<S, C> {
    /// A puller for one guest connection. `participant` is the guest's display
    /// name (it names the files); `call` is used in logs.
    pub fn new(call: impl Into<String>, participant: impl Into<String>, channel: C) -> Self {
        Self {
            call: call.into(),
            participant: participant.into(),
            channel,
            queue: BTreeMap::new(),
            done: VecDeque::new(),
            current: None,
            completed: Vec::new(),
            completed_elsewhere: Vec::new(),
            closed: false,
            broken: false,
            video_allowed: true,
            no_room: BTreeMap::new(),
            elsewhere: BTreeSet::new(),
        }
    }

    /// Whether this guest's video tracks may be requested now. Video is large
    /// (about 8 GB an hour), so the host holds it back while the connection is
    /// relayed (a relay's bytes are billed): queued video stays queued, a video
    /// transfer under way asks for nothing more (units already requested still
    /// land), and everything else (audio, logs) carries on. Allowed by default.
    pub fn set_video_allowed(&mut self, allowed: bool) {
        self.video_allowed = allowed;
    }

    fn held(&self, offer: &TrackOffer) -> bool {
        !self.video_allowed && offer.kind == SourceKind::Video
    }

    /// Whether a queued item may not be asked for now: held video, or no room
    /// on the host's disk.
    fn waits(&self, key: &QueueKey, offer: &TrackOffer) -> bool {
        self.held(offer) || self.no_room.contains_key(key)
    }

    /// The items the host's disk has no room for. They stay with the guest,
    /// and are asked for by themselves once there is room.
    pub fn without_room(&self) -> impl Iterator<Item = &TrackOffer> {
        self.no_room.keys().filter_map(|k| self.queue.get(k))
    }

    /// Queue `offer` as one there is no room for.
    fn no_room_for<L: Libraries<S>>(&mut self, libs: &mut L, key: QueueKey, offer: TrackOffer) {
        let free = library_of(libs, key.6.as_deref())
            .and_then(|l| l.free_space())
            .unwrap_or(0);
        warn!(call = %self.call, device = %offer.device, take = offer.take.0, track = %offer.name,
            size = offer.size, free, "no room on this disk for the track; it waits on its device until there is");
        self.no_room.insert(key.clone(), free);
        self.queue.insert(key, offer);
    }

    /// Items without room may be tried again once more is free.
    fn look_for_room<L: Libraries<S>>(&mut self, libs: &mut L) {
        self.no_room.retain(|k, before| {
            library_of(libs, k.6.as_deref())
                .and_then(|l| l.free_space())
                .is_ok_and(|free| free < before.saturating_add(MORE_ROOM))
        });
    }

    /// Leave to another connection what it is delivering already. Once that is
    /// in, it is confirmed here too; if that connection goes, it goes on here.
    fn look_elsewhere<L: Libraries<S>>(&mut self, libs: &mut L) -> io::Result<()> {
        let before = std::mem::take(&mut self.elsewhere);
        for (k, o) in &self.queue {
            if library_of(libs, k.6.as_deref()).is_ok_and(|l| l.is_receiving(o)) {
                self.elsewhere.insert(k.clone());
            }
        }
        // What came in over the other one only needs its confirmation: it must
        // not set aside what is under way here.
        for k in before.difference(&self.elsewhere) {
            let Some(o) = self.queue.get(k) else { continue };
            let Ok(lib) = library_of(libs, k.6.as_deref()) else {
                continue;
            };
            if let Some(e) = lib.entry(o.take, &o.device, &o.name)?
                && e.verified
            {
                self.done.push_back((e.offer.root, e.offer.name.clone()));
                self.queue.remove(k);
            }
        }
        Ok(())
    }

    /// The queued item to ask for next, if any may be.
    fn next(&self) -> Option<&QueueKey> {
        self.queue
            .iter()
            .find(|(k, o)| !self.waits(k, o) && !self.elsewhere.contains(*k))
            .map(|(k, _)| k)
    }

    /// Video tracks waiting only for [`set_video_allowed`](Self::set_video_allowed):
    /// the ones queued, and the one under way.
    pub fn video_held(&self) -> usize {
        self.queue.values().filter(|o| self.held(o)).count()
            + self
                .current
                .as_ref()
                .filter(|c| self.held(&c.entry.offer))
                .map_or(0, |_| 1)
    }

    /// Record the guest's offer and queue the track (or, if already verified,
    /// queue the confirmation the guest needs to delete its copy).
    pub fn offer(&mut self, lib: &mut Library<S>, offer: &TrackOffer) -> io::Result<ManifestEntry> {
        self.offer_in(None, lib, offer)
    }

    /// Record an offer of a track recorded in another call (`lib`, which the
    /// caller then serves as [`Libraries::other_call`] under `key`) and queue
    /// it, as [`offer`](Self::offer). Refused (`PermissionDenied`, nothing
    /// recorded) unless `member`, the connection's verified device, was
    /// admitted to that call ([`Library::was_in`]): which call the guest is in
    /// now does not matter.
    pub fn offer_into(
        &mut self,
        key: &str,
        lib: &mut Library<S>,
        member: &str,
        offer: &TrackOffer,
    ) -> io::Result<ManifestEntry> {
        if !lib.was_in(member)? {
            warn!(call = %lib.call(), device = %member, take = offer.take.0, track = %offer.name,
                "track offered for a call this device was not in; refused");
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("this device was not in call {}", lib.call()),
            ));
        }
        self.offer_in(Some(key), lib, offer)
    }

    fn offer_in(
        &mut self,
        key: Option<&str>,
        lib: &mut Library<S>,
        offer: &TrackOffer,
    ) -> io::Result<ManifestEntry> {
        let e = lib.offer(&self.participant, offer)?;
        if e.verified {
            info!(call = %lib.call(), device = %offer.device, take = offer.take.0, track = %e.file,
                "track offered again but already received; confirming");
            self.done.push_back((offer.root, offer.name.clone()));
        } else if !self.current.as_ref().is_some_and(|c| {
            c.call.as_deref() == key
                && c.entry.offer.device == offer.device
                && c.entry.offer.name == offer.name
        }) {
            self.queue
                .insert(queue_key(lib.call(), key, offer), offer.clone());
        }
        Ok(e)
    }

    /// The open call's tracks completed (verified and confirmed) since the
    /// last call (other calls' are [`take_completed_elsewhere`](Self::take_completed_elsewhere)).
    pub fn take_completed(&mut self) -> Vec<ManifestEntry> {
        std::mem::take(&mut self.completed)
    }

    /// Tracks of calls offered under a key (`CallSet::others`, or the open
    /// call's key) completed since the last call, with that key.
    pub fn take_completed_elsewhere(&mut self) -> Vec<(String, ManifestEntry)> {
        std::mem::take(&mut self.completed_elsewhere)
    }

    /// The open call's track being received now, if any: its manifest entry,
    /// the transfer units already on disk and the units in the whole track.
    pub fn receiving(&self) -> Option<(&ManifestEntry, u64, u64)> {
        self.under_way()
            .filter(|(call, ..)| call.is_none())
            .map(|(_, e, have, total)| (e, have, total))
    }

    /// The track being received now whichever call it is of: as
    /// [`receiving`](Self::receiving), and first the key its call was offered
    /// under (`None`: the open call's).
    pub fn under_way(&self) -> Option<(Option<&str>, &ManifestEntry, u64, u64)> {
        self.current.as_ref().map(|c| {
            (
                c.call.as_deref(),
                &c.entry,
                c.receiver.units_have(),
                c.receiver.geometry().n_units(),
            )
        })
    }

    /// The guest moved from the open call (`key` in [`CallSet::others`]) into
    /// `call`: what it still delivers of the old one goes on, filed by key
    /// from here, whatever of it is queued, under way or just done.
    pub fn moved(&mut self, key: &str, call: impl Into<String>) {
        self.call = call.into();
        // Looked at afresh under their new keys.
        self.no_room.clear();
        let keyed = |mut k: QueueKey| {
            k.6.get_or_insert_with(|| key.to_string());
            k
        };
        self.queue = std::mem::take(&mut self.queue)
            .into_iter()
            .map(|(k, o)| (keyed(k), o))
            .collect();
        if let Some(c) = &mut self.current {
            c.key = keyed(c.key.clone());
            c.call.get_or_insert_with(|| key.to_string());
        }
        let done = std::mem::take(&mut self.completed);
        self.completed_elsewhere
            .extend(done.into_iter().map(|e| (key.to_string(), e)));
    }

    /// Whether anything is queued or under way for a call filed by key: its
    /// library must stay open.
    pub fn files_by_key(&self) -> bool {
        !self.completed_elsewhere.is_empty()
            || self.queue.keys().any(|k| k.6.is_some())
            || self.current.as_ref().is_some_and(|c| c.call.is_some())
    }

    /// Whether the channel is closed (drop the puller with [`disconnect`](Self::disconnect)).
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Whether nothing is queued or in progress.
    /// Video held back by [`set_video_allowed`](Self::set_video_allowed), and
    /// what the disk has no room for, is not something to do: a puller with
    /// only that left is idle.
    pub fn is_idle(&self) -> bool {
        self.queue.iter().all(|(k, o)| self.waits(k, o))
            && self
                .current
                .as_ref()
                .is_none_or(|c| self.held(&c.entry.offer))
            && self.done.is_empty()
    }

    /// The channel went away: commit what was received. (A host crash skips
    /// this; the journal then loses at most the last uncommitted units.)
    pub fn disconnect(mut self) -> io::Result<()> {
        match self.current.take() {
            Some(mut c) => c.receiver.on_disconnect(),
            None => Ok(()),
        }
    }

    fn send(&mut self, m: Vec<u8>) -> bool {
        if self.channel.send(m).is_err() {
            self.closed = true;
        }
        !self.closed
    }

    /// Set the transfer under way aside, keeping what it received: it goes back
    /// in the queue and resumes from there when it may run again.
    fn park_current<L: Libraries<S>>(&mut self, libs: &mut L) -> io::Result<()> {
        let Some(mut c) = self.current.take() else {
            return Ok(());
        };
        let offer = c.entry.offer.clone();
        let call = library_of(libs, c.call.as_deref())
            .map(|l| l.call().to_string())
            .unwrap_or_default();
        info!(call = %call, device = %offer.device, take = offer.take.0, track = %c.entry.file,
            "sync paused; it resumes from here");
        c.receiver.on_disconnect()?;
        // Its call closed meanwhile: the guest offers the track again.
        if !call.is_empty() {
            self.queue
                .insert(queue_key(&call, c.call.as_deref(), &offer), offer);
        }
        Ok(())
    }

    fn start_next<L: Libraries<S>>(&mut self, libs: &mut L) -> io::Result<()> {
        while let Some(next) = self.next().cloned() {
            let Some(offer) = self.queue.remove(&next) else {
                break;
            };
            let key = next.clone();
            let call = next.6;
            let take = offer.take;
            let Ok(lib) = library_of(libs, call.as_deref()) else {
                warn!(call = ?call, device = %offer.device, track = %offer.name,
                    "call no longer open; track dropped until offered again");
                continue;
            };
            let Some(entry) = lib.entry(take, &offer.device, &offer.name)? else {
                continue;
            };
            if entry.verified {
                self.done
                    .push_back((entry.offer.root, entry.offer.name.clone()));
                continue;
            }
            // Its size is a guest's word: checked against the disk before
            // anything is opened or sized by it.
            let need = lib.bytes_missing(&entry)?.saturating_add(KEEP_FREE);
            if lib.free_space().is_ok_and(|free| need > free) {
                self.no_room_for(libs, key, offer);
                continue;
            }
            let receiver = match lib.open_receiver(take, &offer.device, &offer.name) {
                Ok(r) => r,
                Err(e) if is_full(&e) => {
                    self.no_room_for(libs, key, offer);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let have = receiver.units_have();
            let total = receiver.geometry().n_units();
            if have > 0 {
                info!(call = %lib.call(), device = %entry.offer.device, take = take.0, track = %entry.file,
                    units_have = have, units = total, "sync resume");
            } else {
                info!(call = %lib.call(), device = %entry.offer.device, take = take.0, track = %entry.file,
                    units = total, size = entry.offer.size, "sync start");
            }
            let claim = lib.claim(&entry.offer);
            self.current = Some(Pull {
                _claim: claim,
                key,
                call,
                entry,
                receiver,
                verified_recorded: false,
                rejected: 0,
                logged_quarter: have * 4 / total.max(1),
            });
            return Ok(());
        }
        Ok(())
    }

    /// Move everything that can move now. While `recording`, no new requests go
    /// out (data already requested is still taken). Returns whether anything
    /// happened. Disk errors are returned, but for a full disk, which only
    /// makes the track wait for room; channel errors close the puller.
    pub fn poll<L: Libraries<S>>(&mut self, libs: &mut L, recording: bool) -> io::Result<bool> {
        if self.closed || self.broken {
            return Ok(false);
        }
        self.look_for_room(libs);
        self.look_elsewhere(libs)?;
        match self.advance(libs, recording) {
            Err(e) if is_full(&e) => {
                // Something else filled the disk meanwhile. What the journal
                // has of the track stays, and it resumes from there.
                if let Some(mut c) = self.current.take() {
                    let _ = c.receiver.on_disconnect();
                    self.no_room_for(libs, c.key.clone(), c.entry.offer.clone());
                }
                Ok(true)
            }
            r => r,
        }
    }

    fn advance<L: Libraries<S>>(&mut self, libs: &mut L, recording: bool) -> io::Result<bool> {
        let mut progress = false;
        while let Some((root, item)) = self.done.front().cloned() {
            let msg = Msg::Done {
                root,
                item: item.into_bytes(),
            };
            if !self.send(msg.encode()) {
                return Ok(progress);
            }
            self.done.pop_front();
            progress = true;
        }
        if self
            .current
            .as_ref()
            .is_some_and(|c| self.held(&c.entry.offer))
        {
            self.park_current(libs)?;
        }
        // A transfer gives way to any offer that ranks before it: an original
        // (the guest's WAV) to the FLAC copy that just arrived, an older
        // call's leftovers to the call just recorded. It keeps what it
        // received and resumes from there once it is back on top.
        if let Some(c) = &self.current
            && self.next().is_some_and(|k| *k < c.key)
        {
            self.park_current(libs)?;
        }
        if self.current.is_none() && !recording {
            self.start_next(libs)?;
        }
        loop {
            let m = match self.channel.try_recv() {
                Ok(Some(m)) => m,
                Ok(None) => break,
                Err(_) => {
                    self.closed = true;
                    break;
                }
            };
            progress = true;
            let Some(cur) = self.current.as_mut() else {
                debug!(call = %self.call, "data message with no transfer in progress; dropped");
                continue;
            };
            if m.get(1..33) != Some(&cur.entry.offer.root[..]) {
                debug!(call = %self.call, "data message for another track; dropped");
                continue;
            }
            match cur.receiver.handle(&m) {
                Ok(()) => {}
                Err(RecvError::Io(e)) => return Err(e),
                Err(e) => {
                    let o = &cur.entry.offer;
                    warn!(call = %self.call, device = %o.device, take = o.take.0, track = %cur.entry.file,
                        error = %e, "sync protocol error; waiting for the guest to reconnect");
                    self.broken = true;
                    return Ok(progress);
                }
            }
        }
        let Some(cur) = self.current.as_mut() else {
            return Ok(progress);
        };
        let o = cur.entry.offer.clone();
        let rejected = cur.receiver.stats.units_rejected;
        if rejected > cur.rejected {
            warn!(call = %self.call, device = %o.device, take = o.take.0, track = %cur.entry.file,
                rejected = rejected - cur.rejected, "units failed verification; requesting them again");
            cur.rejected = rejected;
        }
        let total = cur.receiver.geometry().n_units().max(1);
        let quarter = cur.receiver.units_have() * 4 / total;
        if quarter > cur.logged_quarter && quarter < 4 {
            cur.logged_quarter = quarter;
            info!(call = %self.call, device = %o.device, take = o.take.0, track = %cur.entry.file,
                units_have = cur.receiver.units_have(), units = total, "sync progress");
        }
        if let State::PeerError(code) = cur.receiver.state() {
            warn!(call = %self.call, device = %o.device, take = o.take.0, track = %cur.entry.file,
                code, "guest cannot serve this track; skipped until it offers it again");
            let mut c = self.current.take().expect("current is set");
            c.receiver.on_disconnect()?;
            return Ok(true);
        }
        if !recording {
            loop {
                let m = match cur.receiver.poll_transmit() {
                    Ok(Some(m)) => m,
                    Ok(None) => break,
                    Err(RecvError::Io(e)) => return Err(e),
                    Err(e) => {
                        warn!(call = %self.call, device = %o.device, take = o.take.0, track = %cur.entry.file,
                            error = %e, "receiver failed");
                        self.broken = true;
                        return Ok(progress);
                    }
                };
                if cur.receiver.state() == State::Verified && !cur.verified_recorded {
                    // The DONE about to go out lets the guest delete: record first.
                    library_of(libs, cur.call.as_deref())?
                        .mark_verified(o.take, &o.device, &o.name)?;
                    cur.verified_recorded = true;
                }
                progress = true;
                if self.channel.send(m).is_err() {
                    self.closed = true;
                    return Ok(progress);
                }
            }
        }
        if cur.receiver.is_finished() && cur.receiver.state() == State::Verified {
            let c = self.current.take().expect("current is set");
            let entry = c.entry;
            drop(c.receiver);
            let lib = library_of(libs, c.call.as_deref())?;
            lib.finish(o.take, &o.device, &o.name)?;
            info!(call = %lib.call(), device = %o.device, take = o.take.0, track = %entry.file,
                size = o.size, "sync done: track verified and confirmed");
            let mut entry = entry;
            entry.verified = true;
            match c.call {
                None => self.completed.push(entry),
                Some(key) => self.completed_elsewhere.push((key, entry)),
            }
            progress = true;
        }
        Ok(progress)
    }
}

#[cfg(test)]
mod tests {
    use super::{TakeTimes, clean_ext, parse_times};

    #[test]
    fn take_times_parse_and_length() {
        let t =
            parse_times(b"{\"started\":{\"host_us\":1000}}\n{\"stopped\":{\"host_us\":61000}}\n");
        assert_eq!(t.length_us(), Some(60_000));
        // A restart clears the earlier stop; a torn line is ignored.
        let t = parse_times(b"{\"started\":{\"host_us\":1}}\n{\"stopped\":{\"host_us\":5}}\n{\"started\":{\"host_us\":9}}\n{\"stopp");
        assert_eq!(
            t,
            TakeTimes {
                started_us: Some(9),
                stopped_us: None
            }
        );
        assert_eq!(t.length_us(), None);
        assert_eq!(parse_times(b"").length_us(), None);
    }

    #[test]
    fn extensions_keep_single_dots_only() {
        assert_eq!(clean_ext("wav"), "wav");
        assert_eq!(clean_ext("timing.jsonl"), "timing.jsonl");
        assert_eq!(clean_ext("../x..JSON"), "x.json");
        assert_eq!(clean_ext("."), "bin");
        assert_eq!(clean_ext("abcdefgh.ijklmnop"), "abcdefgh.ijklmno");
    }
}
