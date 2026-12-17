//! An install's own outbox on disk (docs/transfers.md, slice SVC-DISK): the
//! items an app guest owes its hosts, held by the app process instead of the
//! call window's browser storage, so the install's delivery service can send
//! them with no page open (slice 3).
//!
//! For now the call window copies each finished item here over the bridge
//! (its OPFS copy stays and its page still delivers it; once the page's
//! delivery confirms an item, the copy here is dropped).
//!
//! Layout: one flat folder (a [`Storage`]), per item `<id>.*` with `<id>`
//! from the item's root, its host scope and its name ([`item_id`]):
//!
//! - `<id>.partial` while the copy arrives, at any offsets;
//! - `<id>.data` once [`DiskOutbox::finish`] verified it: exactly the offer's
//!   size and its bao root (T3: nothing unverified carries the item's name);
//! - `<id>.json` (written after the data, atomically through
//!   `<id>.json.partial`): the host scope it is owed to (`link-<host>`, a LAN
//!   host's scope), the offer, the room and the call it was recorded in. An
//!   item is held once `<id>.json` exists; an unfinished copy is resumed by
//!   [`DiskOutbox::write`] and skipped by [`DiskOutbox::list`];
//! - `<id>.kept` instead of `<id>.json` once the host confirmed the item
//!   ([`DiskOutbox::delivered`]): the same record and when it was confirmed.
//!   The data stays [`KEEP`] more (T2: app guests keep their copy 7 days),
//!   no longer owed, until [`DiskOutbox::sweep`] removes it.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use castcorder_port_clock::Clock;
use castcorder_port_disk::{Storage, StorageFile};
use castcorder_protocol::TrackOffer;
use castcorder_transfer::incremental::outboard_of_file;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::sync::SyncConfig;

const DATA: &str = ".data";
const PARTIAL: &str = ".partial";
const META: &str = ".json";
const META_PARTIAL: &str = ".json.partial";
const KEPT: &str = ".kept";
const KEPT_PARTIAL: &str = ".kept.partial";

/// How long an install keeps an item after its host confirmed it
/// (design.md "Never losing data" 6).
pub const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// An item the outbox holds, verified.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// The host scope it is owed to.
    pub scope: String,
    /// The room it was recorded in (empty: from before rooms).
    pub room: String,
    /// The call it was recorded in (empty: from before rooms).
    pub call: String,
    /// What it is, with its exact size and root.
    pub offer: TrackOffer,
}

/// A delivered item's record while its copy is kept.
#[derive(Serialize, Deserialize)]
struct Kept {
    held: Held,
    /// When the host confirmed it, wall-clock milliseconds since the epoch.
    delivered_ms: u64,
}

/// The id of the item `offer` names for `scope`: 32 hex digits of its root
/// and 16 of a hash of the scope and its name, so the same bytes under two
/// names (two empty sidecars) or owed to two hosts are two items, and a name
/// reused with other bytes is another item too.
pub fn item_id(scope: &str, offer: &TrackOffer) -> String {
    // FNV-1a, 64 bits: stable across builds and platforms.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in scope.bytes().chain([0]).chain(offer.name.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let root: String = offer.root[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{root}-{h:016x}")
}

/// The install's outbox on disk.
pub struct DiskOutbox<S: Storage> {
    root: S,
    cfg: SyncConfig,
    clock: Arc<dyn Clock>,
}

impl<S: Storage> DiskOutbox<S> {
    /// The outbox kept in `root`. `cfg` must be the one the offers' roots were
    /// computed with (its `block_log`). `clock`'s wall time dates delivered
    /// items, to keep them [`KEEP`].
    pub fn new(root: S, cfg: SyncConfig, clock: Arc<dyn Clock>) -> Self {
        Self { root, cfg, clock }
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.clock.wall().as_millis()).unwrap_or(u64::MAX)
    }

    fn name(scope: &str, offer: &TrackOffer, suffix: &str) -> String {
        format!("{}{suffix}", item_id(scope, offer))
    }

    /// Whether the outbox holds `offer` for `scope`, verified: owed, or
    /// delivered and still kept (so a page does not copy it again).
    pub fn holds(&self, scope: &str, offer: &TrackOffer) -> io::Result<bool> {
        Ok(self.root.exists(&Self::name(scope, offer, META))?
            || self.root.exists(&Self::name(scope, offer, KEPT))?)
    }

    /// How many bytes of an unfinished copy are here (0 if none, or if the
    /// item is held already): where a cut copy resumes, since a copy writes
    /// in order.
    pub fn partial_len(&self, scope: &str, offer: &TrackOffer) -> io::Result<u64> {
        let partial = Self::name(scope, offer, PARTIAL);
        if self.holds(scope, offer)? || !self.root.exists(&partial)? {
            return Ok(0);
        }
        self.root.open(&partial)?.len()
    }

    /// Write `bytes` of `offer`'s data at `offset`. Nothing past the offer's
    /// size is accepted; an item already held takes nothing.
    pub fn write(
        &self,
        scope: &str,
        offer: &TrackOffer,
        offset: u64,
        bytes: &[u8],
    ) -> io::Result<()> {
        let fits = offset
            .checked_add(bytes.len() as u64)
            .is_some_and(|end| end <= offer.size);
        if !fits {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} bytes at {offset} pass the item's {} bytes",
                    bytes.len(),
                    offer.size
                ),
            ));
        }
        if self.holds(scope, offer)? {
            return Ok(());
        }
        let mut f = self.root.open(&Self::name(scope, offer, PARTIAL))?;
        f.write_at(offset, bytes)
    }

    /// The copy of `offer` is complete: check it is exactly the offer's size
    /// and bao root, then give it its name and record it. A copy that does
    /// not match is deleted (it starts over) and refused with `InvalidData`.
    pub fn finish(
        &self,
        scope: &str,
        room: &str,
        call: &str,
        offer: &TrackOffer,
    ) -> io::Result<()> {
        if self.holds(scope, offer)? {
            return Ok(());
        }
        let (partial, data) = (
            Self::name(scope, offer, PARTIAL),
            Self::name(scope, offer, DATA),
        );
        let mut f = self.root.open(&partial)?;
        let len = f.len()?;
        let ob = outboard_of_file(&mut f, self.cfg.block_log)?;
        if len != offer.size || *ob.root.as_bytes() != offer.root {
            drop(f);
            self.root.remove(&partial)?;
            self.root.sync_dir()?;
            warn!(scope, item = %offer.name, len, size = offer.size,
                "disk outbox: copy does not match its offer; dropped, it starts over");
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: the copy does not match its offer", offer.name),
            ));
        }
        f.sync()?;
        drop(f);
        self.root.rename(&partial, &data)?;
        let held = Held {
            scope: scope.to_string(),
            room: room.to_string(),
            call: call.to_string(),
            offer: offer.clone(),
        };
        let json = serde_json::to_vec(&held).map_err(io::Error::other)?;
        let meta_partial = Self::name(scope, offer, META_PARTIAL);
        let mut m = self.root.open(&meta_partial)?;
        m.set_len(0)?;
        m.write_at(0, &json)?;
        m.sync()?;
        drop(m);
        self.root
            .rename(&meta_partial, &Self::name(scope, offer, META))?;
        self.root.sync_dir()?;
        info!(scope, item = %offer.name, size = offer.size, "disk outbox: item held");
        Ok(())
    }

    /// The host holds `offer` (a delivery confirmed it): it is no longer
    /// owed. A verified copy is kept [`KEEP`] from now (T2); an unfinished
    /// one is dropped.
    // transfers: T2
    pub fn delivered(&self, scope: &str, offer: &TrackOffer) -> io::Result<()> {
        let meta = Self::name(scope, offer, META);
        if self.root.exists(&meta)? && self.root.exists(&Self::name(scope, offer, DATA))? {
            let held = self.record(&meta)?.unwrap_or_else(|| Held {
                scope: scope.to_string(),
                room: String::new(),
                call: String::new(),
                offer: offer.clone(),
            });
            let kept = Kept {
                held,
                delivered_ms: self.now_ms(),
            };
            let json = serde_json::to_vec(&kept).map_err(io::Error::other)?;
            let partial = Self::name(scope, offer, KEPT_PARTIAL);
            let mut m = self.root.open(&partial)?;
            m.set_len(0)?;
            m.write_at(0, &json)?;
            m.sync()?;
            drop(m);
            self.root
                .rename(&partial, &Self::name(scope, offer, KEPT))?;
            self.root.sync_dir()?;
        }
        // The owed record first: without it nothing counts as owed.
        let keep_data = self.root.exists(&Self::name(scope, offer, KEPT))?;
        for suffix in [META, META_PARTIAL, DATA, PARTIAL] {
            if suffix == DATA && keep_data {
                continue;
            }
            let name = Self::name(scope, offer, suffix);
            if self.root.exists(&name)? {
                self.root.remove(&name)?;
            }
        }
        self.root.sync_dir()
    }

    /// Remove every delivered item kept [`KEEP`] or longer. Returns how many.
    // transfers: T2
    pub fn sweep(&self) -> io::Result<usize> {
        let now = self.now_ms();
        let keep = u64::try_from(KEEP.as_millis()).unwrap_or(u64::MAX);
        let mut removed = 0;
        for name in self.root.list()? {
            let Some(id) = name.strip_suffix(KEPT) else {
                continue;
            };
            let mut m = self.root.open(&name)?;
            let mut buf = vec![0; m.len()? as usize];
            m.read_at(0, &mut buf)?;
            drop(m);
            // A damaged record dates nothing: leave it rather than guess.
            let Ok(k) = serde_json::from_slice::<Kept>(&buf) else {
                warn!(item = id, "disk outbox: damaged kept record left in place");
                continue;
            };
            if now.saturating_sub(k.delivered_ms) < keep {
                continue;
            }
            // The data first: a record without data is swept next time.
            for suffix in [DATA, KEPT_PARTIAL, KEPT] {
                let n = format!("{id}{suffix}");
                if self.root.exists(&n)? {
                    self.root.remove(&n)?;
                }
            }
            info!(item = %k.held.offer.name, scope = %k.held.scope, "disk outbox: kept copy removed after 7 days");
            removed += 1;
        }
        if removed > 0 {
            self.root.sync_dir()?;
        }
        Ok(removed)
    }

    fn record(&self, name: &str) -> io::Result<Option<Held>> {
        let mut m = self.root.open(name)?;
        let mut buf = vec![0; m.len()? as usize];
        m.read_at(0, &mut buf)?;
        Ok(serde_json::from_slice::<Held>(&buf).ok())
    }

    /// Every held item, oldest id first. Unfinished copies and damaged
    /// records are skipped.
    pub fn list(&self) -> io::Result<Vec<Held>> {
        let mut out = Vec::new();
        for name in self.root.list()? {
            let Some(id) = name.strip_suffix(META) else {
                continue;
            };
            if !self.root.exists(&format!("{id}{DATA}"))? {
                continue;
            }
            let mut m = self.root.open(&name)?;
            let mut buf = vec![0; m.len()? as usize];
            m.read_at(0, &mut buf)?;
            match serde_json::from_slice::<Held>(&buf) {
                Ok(h) if item_id(&h.scope, &h.offer) == id => out.push(h),
                _ => warn!(item = id, "disk outbox: damaged record skipped"),
            }
        }
        Ok(out)
    }

    /// A held item's data, to read (for the delivery service).
    pub fn data(&self, held: &Held) -> io::Result<S::File> {
        let name = Self::name(&held.scope, &held.offer, DATA);
        if !self.root.exists(&name)? {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.root.open(&name)
    }
}

#[cfg(test)]
mod tests {
    use castcorder_port_disk::SimDisk;
    use castcorder_protocol::{SourceId, SourceKind, TakeId};

    use super::*;

    const SCOPE: &str = "link-abcdefgh";

    /// An offer for `bytes` with its real size and root, as the page's
    /// outbox computes them.
    fn offer(name: &str, bytes: &[u8]) -> TrackOffer {
        let disk = SimDisk::new(9);
        let mut f = disk.open("x").unwrap();
        f.write_at(0, bytes).unwrap();
        let ob = outboard_of_file(&mut f, SyncConfig::default().block_log).unwrap();
        TrackOffer {
            device: "kdev".into(),
            take: TakeId(1),
            source: SourceId("mic".into()),
            kind: SourceKind::Audio,
            name: name.into(),
            size: bytes.len() as u64,
            root: *ob.root.as_bytes(),
            format: "wav".into(),
        }
    }

    fn bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 % 251) as u8).collect()
    }

    fn outbox(disk: &SimDisk) -> DiskOutbox<SimDisk> {
        DiskOutbox::new(
            disk.clone(),
            SyncConfig::default(),
            Arc::new(castcorder_port_clock::SystemClock::new()),
        )
    }

    /// A copy written in pieces, in any order, is held once verified and
    /// read back exactly; until then nothing carries the item's name.
    // transfers: T3
    #[test]
    fn a_verified_copy_is_held_and_nothing_unverified_has_its_name() {
        let disk = SimDisk::new(1);
        let o = outbox(&disk);
        let data = bytes(300_000);
        let item = offer("take01-mic-original", &data);
        o.write(SCOPE, &item, 100_000, &data[100_000..]).unwrap();
        o.write(SCOPE, &item, 0, &data[..100_000]).unwrap();
        assert!(!o.holds(SCOPE, &item).unwrap());
        assert!(
            o.list().unwrap().is_empty(),
            "an unfinished copy is not held"
        );
        let id = item_id(SCOPE, &item);
        assert!(!disk.exists(&format!("{id}.data")).unwrap());
        o.finish(SCOPE, "show", "c1", &item).unwrap();
        assert!(o.holds(SCOPE, &item).unwrap());
        let held = o.list().unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!(
            (held[0].room.as_str(), held[0].call.as_str()),
            ("show", "c1")
        );
        assert_eq!(held[0].offer, item);
        let mut f = o.data(&held[0]).unwrap();
        let mut back = vec![0; data.len()];
        assert_eq!(f.read_at(0, &mut back).unwrap(), data.len());
        assert_eq!(back, data);
        assert!(!disk.exists(&format!("{id}.partial")).unwrap());
    }

    /// A copy that is not the offer's bytes is never held: it is dropped
    /// and starts over.
    // transfers: T3
    #[test]
    fn a_copy_that_does_not_match_its_offer_is_refused_and_starts_over() {
        let disk = SimDisk::new(2);
        let o = outbox(&disk);
        let data = bytes(50_000);
        let item = offer("take01-mic", &data);
        let mut bad = data.clone();
        bad[40_000] ^= 1;
        o.write(SCOPE, &item, 0, &bad).unwrap();
        let e = o.finish(SCOPE, "show", "c1", &item).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(!o.holds(SCOPE, &item).unwrap());
        assert_eq!(o.partial_len(SCOPE, &item).unwrap(), 0, "starts over");
        // Short: refused too.
        o.write(SCOPE, &item, 0, &data[..10]).unwrap();
        assert!(o.finish(SCOPE, "show", "c1", &item).is_err());
        // Past the end: refused before anything is written.
        assert!(o.write(SCOPE, &item, 49_999, &data[..2]).is_err());
        // The right bytes: held.
        o.write(SCOPE, &item, 0, &data).unwrap();
        o.finish(SCOPE, "show", "c1", &item).unwrap();
        assert!(o.holds(SCOPE, &item).unwrap());
    }

    /// A copy cut by a crash resumes where it got to (a lost or torn
    /// partial only means more to copy: `finish` checks every byte); a held
    /// item survives.
    // transfers: T4
    #[test]
    fn a_cut_copy_resumes_and_a_held_item_survives_a_crash() {
        let disk = SimDisk::new(3);
        let data = bytes(200_000);
        let (a, b) = (offer("a", &data), offer("b", &data[..1000]));
        {
            let o = outbox(&disk);
            o.write(SCOPE, &b, 0, &data[..1000]).unwrap();
            o.finish(SCOPE, "", "", &b).unwrap();
            o.write(SCOPE, &a, 0, &data[..64 * 1024]).unwrap();
            let mut f = disk
                .open(&format!("{}.partial", item_id(SCOPE, &a)))
                .unwrap();
            f.sync().unwrap();
            disk.sync_dir().unwrap();
        }
        disk.crash();
        let o = outbox(&disk);
        assert!(o.holds(SCOPE, &b).unwrap(), "a finished item is durable");
        let at = o.partial_len(SCOPE, &a).unwrap();
        assert_eq!(at, 64 * 1024);
        o.write(SCOPE, &a, at, &data[at as usize..]).unwrap();
        o.finish(SCOPE, "", "", &a).unwrap();
        assert_eq!(o.list().unwrap().len(), 2);
    }

    /// What the call window does (SVC-DISK): read each item of its outbox in
    /// pieces and hand them over; the copy is held under the very offer the
    /// page's outbox computed, and the page's outbox keeps the item.
    // transfers: T3
    #[test]
    fn an_item_of_a_page_s_outbox_is_copied_verified_and_kept_there_too() {
        let page = SimDisk::new(5);
        let mut f = page.open("take01.wav").unwrap();
        let data = bytes(1_000_000);
        f.write_at(0, &data).unwrap();
        let mut guest = crate::outbox::GuestOutbox::new("call", SyncConfig::default());
        let mut item = offer("take01-mic", b"");
        item.size = 0;
        let item = guest.add(item, f).unwrap();
        let disk = SimDisk::new(6);
        let o = outbox(&disk);
        let mut at = 0u64;
        let mut buf = vec![0; 256 * 1024];
        loop {
            let n = guest.read_item(&item.name, at, &mut buf).unwrap();
            if n == 0 {
                break;
            }
            o.write(SCOPE, &item, at, &buf[..n]).unwrap();
            at += n as u64;
        }
        o.finish(SCOPE, "show", "c1", &item).unwrap();
        assert_eq!(o.list().unwrap()[0].offer, item);
        assert!(guest.contains(&item.name), "the page's outbox keeps it");
        assert_eq!(
            guest.read_item("nothing", 0, &mut buf).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    /// The same item owed to two hosts is two items; delivering one leaves
    /// the other.
    #[test]
    fn items_are_per_host_and_delivered_ones_are_no_longer_owed() {
        let disk = SimDisk::new(4);
        let o = outbox(&disk);
        let data = bytes(5000);
        let item = offer("t", &data);
        for scope in ["link-host-a", "link-host-b"] {
            o.write(scope, &item, 0, &data).unwrap();
            o.finish(scope, "r", "c", &item).unwrap();
        }
        assert_ne!(item_id("link-host-a", &item), item_id("link-host-b", &item));
        assert_eq!(o.list().unwrap().len(), 2);
        o.delivered("link-host-a", &item).unwrap();
        let left = o.list().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].scope, "link-host-b");
        // Same bytes, another name: another item.
        assert_ne!(
            item_id("s", &offer("x", b"")),
            item_id("s", &offer("y", b""))
        );
    }

    /// A delivered item is no longer owed but its copy stays 7 days, through
    /// restarts, and is removed once they pass; a copy that never finished
    /// is dropped at once.
    // transfers: T2
    #[test]
    fn a_delivered_copy_is_kept_seven_days_then_swept() {
        use castcorder_port_clock::{SimClockConfig, SimTime};
        let disk = SimDisk::new(5);
        let time = SimTime::new();
        let open = || {
            DiskOutbox::new(
                disk.clone(),
                SyncConfig::default(),
                Arc::new(time.clock(SimClockConfig::default())),
            )
        };
        let o = open();
        let data = bytes(9000);
        let (item, cut) = (offer("t", &data), offer("cut", &bytes(4000)));
        o.write(SCOPE, &item, 0, &data).unwrap();
        o.finish(SCOPE, "r", "c", &item).unwrap();
        o.write(SCOPE, &cut, 0, &bytes(100)).unwrap();
        o.delivered(SCOPE, &item).unwrap();
        o.delivered(SCOPE, &cut).unwrap();
        assert!(o.list().unwrap().is_empty(), "nothing owed");
        assert!(o.holds(SCOPE, &item).unwrap(), "kept, so not copied again");
        assert_eq!(
            o.partial_len(SCOPE, &cut).unwrap(),
            0,
            "unfinished copy dropped"
        );

        time.advance(KEEP - Duration::from_secs(1));
        let o = open();
        assert_eq!(o.sweep().unwrap(), 0);
        let held = Held {
            scope: SCOPE.into(),
            room: "r".into(),
            call: "c".into(),
            offer: item.clone(),
        };
        let mut f = o.data(&held).unwrap();
        let mut back = vec![0; data.len()];
        f.read_at(0, &mut back).unwrap();
        assert_eq!(back, data, "the copy is intact a second short of 7 days");

        time.advance(Duration::from_secs(1));
        assert_eq!(o.sweep().unwrap(), 1);
        assert!(!o.holds(SCOPE, &item).unwrap());
        assert!(disk.list().unwrap().is_empty(), "left: {:?}", disk.list());
    }
}
