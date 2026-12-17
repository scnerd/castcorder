//! The call window hands its finished items to the app (docs/transfers.md,
//! slice SVC-DISK, cast-5udb.1): what the bridge commands `outbox_status`,
//! `outbox_write`, `outbox_finish` and `outbox_delivered` do, kept here so it
//! is tested without a webview.
//!
//! The page sends each item of its outbox (the offer it computed, as hex of
//! its postcard encoding, and the host scope it owes it to) in pieces; the
//! install's [`DiskOutbox`] holds it once every byte matches the offer. The
//! page keeps its own copy and goes on delivering it; when its delivery
//! confirms an item, `outbox_delivered` drops the copy here. From slice 3
//! (cast-5vyz) the app's own service delivers what is held here.

use std::io;
use std::path::Path;

use castcorder_core::disk_outbox::DiskOutbox;
use castcorder_core::sync::SyncConfig;
use castcorder_port_disk::{FsStorage, Storage};
use castcorder_protocol::TrackOffer;

/// The folder in the app's data folder.
pub const DIR: &str = "outbox";

/// The longest host scope accepted (`link-<8 chars>`, a LAN host's scope).
const MAX_SCOPE: usize = 200;

/// The install's outbox, as the bridge reaches it.
pub struct Handoff<S: Storage = FsStorage> {
    outbox: DiskOutbox<S>,
}

/// What `outbox_status` answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// The item is held, verified: nothing to send.
    pub held: bool,
    /// Bytes of an unfinished copy already here: send from there.
    pub have: u64,
}

impl Handoff<FsStorage> {
    /// The outbox in `data_dir`/[`DIR`].
    pub fn open(data_dir: &Path) -> io::Result<Self> {
        Ok(Self::new(FsStorage::new(data_dir.join(DIR))?))
    }
}

impl<S: Storage> Handoff<S> {
    /// The outbox kept in `root`, with the roots the pages compute (their
    /// `block_log` is the default).
    pub fn new(root: S) -> Self {
        Self {
            outbox: DiskOutbox::new(
                root,
                SyncConfig::default(),
                std::sync::Arc::new(castcorder_port_clock::SystemClock::new()),
            ),
        }
    }

    /// The outbox itself (for the delivery service, slice 3).
    pub fn outbox(&self) -> &DiskOutbox<S> {
        &self.outbox
    }

    /// Whether the item is held, or how much of it is.
    pub fn status(&self, scope: &str, offer: &str) -> Result<Status, String> {
        let (scope, offer) = parse(scope, offer)?;
        let held = self.outbox.holds(scope, &offer).map_err(text)?;
        let have = self.outbox.partial_len(scope, &offer).map_err(text)?;
        Ok(Status { held, have })
    }

    /// A piece of the item at `offset`.
    pub fn write(&self, scope: &str, offer: &str, offset: u64, bytes: &[u8]) -> Result<(), String> {
        let (scope, offer) = parse(scope, offer)?;
        self.outbox
            .write(scope, &offer, offset, bytes)
            .map_err(text)
    }

    /// Every piece was sent: hold it if it matches its offer.
    pub fn finish(&self, scope: &str, room: &str, call: &str, offer: &str) -> Result<(), String> {
        let (scope, offer) = parse(scope, offer)?;
        self.outbox.finish(scope, room, call, &offer).map_err(text)
    }

    /// The page's delivery confirmed the item: no longer owed (its copy here
    /// is kept 7 days).
    pub fn delivered(&self, scope: &str, offer: &str) -> Result<(), String> {
        let (scope, offer) = parse(scope, offer)?;
        self.outbox.delivered(scope, &offer).map_err(text)
    }
}

fn text(e: io::Error) -> String {
    e.to_string()
}

/// The scope, checked, and the offer from hex of its postcard encoding.
fn parse<'a>(scope: &'a str, offer: &str) -> Result<(&'a str, TrackOffer), String> {
    if scope.is_empty() || scope.len() > MAX_SCOPE || scope.chars().any(char::is_control) {
        return Err("not a host scope".into());
    }
    let bytes = unhex(offer).ok_or("the offer is not hex")?;
    let offer = castcorder_protocol::decode::<TrackOffer>(&bytes)
        .map_err(|e| format!("not an offer: {e}"))?;
    Ok((scope, offer))
}

/// Hex of `bytes`, as the page sends an offer.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use castcorder_port_disk::{SimDisk, StorageFile};
    use castcorder_protocol::{SourceId, SourceKind, TakeId};
    use castcorder_transfer::incremental::outboard_of_file;

    use super::*;

    fn offer_for(name: &str, data: &[u8]) -> String {
        let disk = SimDisk::new(1);
        let mut f = disk.open("x").unwrap();
        f.write_at(0, data).unwrap();
        let ob = outboard_of_file(&mut f, SyncConfig::default().block_log).unwrap();
        hex(&castcorder_protocol::encode(&TrackOffer {
            device: "kdev".into(),
            take: TakeId(2),
            source: SourceId("mic".into()),
            kind: SourceKind::Audio,
            name: name.into(),
            size: data.len() as u64,
            root: *ob.root.as_bytes(),
            format: "flac".into(),
        }))
    }

    /// The bridge path end to end, as the call window drives it: status,
    /// pieces from where a cut copy got to, finish, delivered.
    // transfers: T3
    #[test]
    fn the_call_window_hands_an_item_over_in_pieces() {
        let h = Handoff::new(SimDisk::new(2));
        let data: Vec<u8> = (0..70_000u32).map(|i| (i % 253) as u8).collect();
        let offer = offer_for("take02-mic", &data);
        let scope = "link-abcdefgh";
        assert_eq!(
            h.status(scope, &offer).unwrap(),
            Status {
                held: false,
                have: 0
            }
        );
        h.write(scope, &offer, 0, &data[..30_000]).unwrap();
        // The page reloaded: it asks again and goes on from there.
        let at = h.status(scope, &offer).unwrap().have;
        assert_eq!(at, 30_000);
        h.write(scope, &offer, at, &data[at as usize..]).unwrap();
        h.finish(scope, "show", "c2", &offer).unwrap();
        assert_eq!(
            h.status(scope, &offer).unwrap(),
            Status {
                held: true,
                have: 0
            }
        );
        assert_eq!(h.outbox().list().unwrap().len(), 1);
        h.delivered(scope, &offer).unwrap();
        assert!(h.outbox().list().unwrap().is_empty());
    }

    #[test]
    fn a_damaged_request_is_refused() {
        let h = Handoff::new(SimDisk::new(3));
        let offer = offer_for("t", b"abc");
        assert!(h.status("", &offer).is_err());
        assert!(h.status("link-x", "zz").is_err());
        assert!(h.status("link-x", "abc").is_err());
        assert!(h.status("link-x", "00").is_err(), "not an offer");
        assert!(h.write("link-x", &offer, 2, b"cd").is_err(), "past its end");
        h.write("link-x", &offer, 0, b"abd").unwrap();
        assert!(h.finish("link-x", "", "", &offer).is_err(), "not its bytes");
        assert!(!h.status("link-x", &offer).unwrap().held);
    }
}
