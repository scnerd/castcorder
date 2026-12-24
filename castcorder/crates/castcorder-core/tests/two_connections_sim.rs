//! One device offers the same recording over two connections at once: in the
//! app, the call window's page over its call and the install's delivery
//! service over a sync-only connection (docs/transfers.md, slice 3). The host
//! takes it over one of them, at the cost of one, and confirms it on both.

use castcorder_core::library::{Library, Puller};
use castcorder_core::outbox::GuestOutbox;
use castcorder_core::sync::SyncConfig;
use castcorder_port_disk::{SimDisk, SimFile, Storage, StorageFile};
use castcorder_protocol::rpc::MessageChannel;
use castcorder_protocol::{SourceId, SourceKind, TakeId, TrackOffer};
use castcorder_transfer::channel::{MemEnd, mem_link};
use castcorder_transfer::fill_pseudo_random;

const CALL: &str = "call-1";
const LEN: usize = 900 * 1024;

fn cfg() -> SyncConfig {
    SyncConfig {
        block_log: 4,
        unit_log: 14,
        frame_payload: 4096,
    }
}

/// One connection of the device: its outbox, the host's puller of it, how
/// much it sent, and what the host confirmed over it.
struct Link {
    outbox: GuestOutbox<SimFile>,
    end: MemEnd,
    puller: Puller<SimDisk, MemEnd>,
    sent: usize,
    confirmed: Vec<String>,
}

impl Link {
    fn new(disk: &SimDisk, lib: &mut Library<SimDisk>, names: &[&str]) -> Self {
        let (end, host) = mem_link(None, None);
        let mut puller = Puller::new(CALL, "Alice", host);
        let mut outbox = GuestOutbox::new(CALL, cfg());
        for name in names {
            let offer = TrackOffer {
                device: "dev-alice".into(),
                take: TakeId(1),
                source: SourceId("mic".into()),
                kind: SourceKind::Audio,
                name: (*name).into(),
                size: 0,
                root: [0; 32],
                format: "wav".into(),
            };
            let offer = outbox.add(offer, disk.open(name).unwrap()).unwrap();
            puller.offer(lib, &offer).unwrap();
        }
        Self {
            outbox,
            end,
            puller,
            sent: 0,
            confirmed: Vec::new(),
        }
    }

    /// A few messages each way.
    fn step(&mut self, lib: &mut Library<SimDisk>) {
        while let Some(m) = self.end.try_recv().unwrap() {
            for c in self.outbox.handle(&m) {
                self.confirmed.push(c.name);
            }
        }
        for _ in 0..4 {
            let Some(m) = self.outbox.poll_transmit() else {
                break;
            };
            self.sent += m.len();
            self.end.send(m).unwrap();
        }
        self.puller.poll(lib, false).unwrap();
    }
}

fn disk_with(names: &[&str]) -> SimDisk {
    let disk = SimDisk::new(1);
    for (i, name) in names.iter().enumerate() {
        let mut bytes = vec![0u8; LEN];
        fill_pseudo_random(7 + i as u64, 0, &mut bytes);
        let mut f = disk.open(name).unwrap();
        f.write_at(0, &bytes).unwrap();
        f.sync().unwrap();
    }
    disk
}

// transfers: T7
#[test]
fn a_recording_offered_over_two_connections_is_sent_over_one_and_confirmed_on_both() {
    let disk = disk_with(&["t1", "t2"]);
    let root = SimDisk::new(2).subdir("library").unwrap();
    let mut lib = Library::open(&root, CALL, cfg()).unwrap();
    let mut a = Link::new(&disk, &mut lib, &["t1", "t2"]);
    let mut b = Link::new(&disk, &mut lib, &["t1", "t2"]);
    for _ in 0..5_000 {
        a.step(&mut lib);
        b.step(&mut lib);
    }
    for l in [&mut a, &mut b] {
        l.confirmed.sort();
        assert_eq!(l.confirmed, ["t1", "t2"], "each may let go of its copy");
        assert!(l.puller.is_idle());
    }
    assert!(lib.entries(TakeId(1)).unwrap().iter().all(|e| e.verified));
    let sent = a.sent + b.sent;
    assert!(
        sent < 2 * LEN * 11 / 10,
        "each recording crossed once, not twice: {sent} bytes for {}",
        2 * LEN
    );
}

/// The connection it was arriving over goes away: the other one takes over
/// from where it stopped.
// transfers: T4
#[test]
fn the_other_connection_takes_over_where_the_first_stopped() {
    let disk = disk_with(&["t1"]);
    let root = SimDisk::new(2).subdir("library").unwrap();
    let mut lib = Library::open(&root, CALL, cfg()).unwrap();
    let mut a = Link::new(&disk, &mut lib, &["t1"]);
    let mut b = Link::new(&disk, &mut lib, &["t1"]);
    while a
        .puller
        .receiving()
        .is_none_or(|(_, have, all)| have < all / 2)
    {
        a.step(&mut lib);
        b.step(&mut lib);
    }
    assert_eq!(b.sent, 0, "nothing over the second meanwhile");
    a.puller.disconnect().unwrap();
    for _ in 0..5_000 {
        b.step(&mut lib);
    }
    assert_eq!(b.confirmed, ["t1"]);
    assert!(
        b.sent < LEN * 6 / 10,
        "resumed, not started over: {}",
        b.sent
    );
}
