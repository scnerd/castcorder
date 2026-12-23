//! The host's disk is full (walkthrough, 2026-12-23): a guest's original did
//! not fit, its offer was turned away, the take read "saved", and nothing asked
//! for it again once there was room. An item without room waits on its device,
//! what does fit goes on, and it is asked for by itself once there is room.

use castcorder_core::library::{Library, Puller};
use castcorder_core::outbox::GuestOutbox;
use castcorder_core::sync::SyncConfig;
use castcorder_port_disk::{SimDisk, SimFile, Storage, StorageFile};
use castcorder_protocol::{SourceId, SourceKind, TakeId, TrackOffer};
use castcorder_transfer::channel::{MemEnd, mem_link};
use castcorder_transfer::fill_pseudo_random;

const CALL: &str = "call-1";
/// Room the host always keeps, and a track larger than what is left beside it.
const KEPT: u64 = 16 << 20;
const BIG: usize = 3 << 20;

struct Rig {
    guest: SimDisk,
    outbox: GuestOutbox<SimFile>,
    root: SimDisk,
    lib: Library<SimDisk>,
    puller: Puller<SimDisk, MemEnd>,
    g: MemEnd,
}

impl Rig {
    fn new(capacity: u64) -> Self {
        let cfg = SyncConfig {
            block_log: 4,
            unit_log: 14,
            frame_payload: 4096,
        };
        let root = SimDisk::new(2);
        root.set_capacity(capacity);
        let lib = Library::open(&root, CALL, cfg).unwrap();
        let (g, h) = mem_link(None, None);
        Self {
            guest: SimDisk::new(1),
            outbox: GuestOutbox::new(CALL, cfg),
            root,
            lib,
            puller: Puller::new(CALL, "Rachel", h),
            g,
        }
    }

    fn add(&mut self, name: &str, len: usize) {
        let mut bytes = vec![0u8; len];
        fill_pseudo_random(len as u64, 0, &mut bytes);
        let mut f = self.guest.open(name).unwrap();
        f.write_at(0, &bytes).unwrap();
        let offer = TrackOffer {
            device: "dev-rachel".into(),
            take: TakeId(1),
            source: SourceId("mic".into()),
            kind: SourceKind::Audio,
            name: name.into(),
            size: 0,
            root: [0; 32],
            format: "wav".into(),
        };
        self.outbox.add(offer, f).unwrap();
        for o in self.outbox.pending().iter().filter(|p| p.name == name) {
            self.puller.offer(&mut self.lib, o).unwrap();
        }
    }

    /// Run `n` ticks; the names the guest saw confirmed.
    fn run(&mut self, n: usize) -> Vec<String> {
        let mut done = vec![];
        for _ in 0..n {
            for c in self.outbox.pump(&mut self.g, 64 * 1024).unwrap() {
                done.push(c.name);
            }
            self.puller.poll(&mut self.lib, false).unwrap();
        }
        done
    }

    fn waiting(&self) -> Vec<String> {
        self.puller.without_room().map(|o| o.name.clone()).collect()
    }
}

/// Something else fills the disk while a track is under way: it waits, and
/// resumes from what is here (a full disk used to end the transfer until the
/// guest reconnected).
// transfers: T4
#[test]
fn a_disk_that_fills_up_mid_transfer_pauses_it() {
    let mut r = Rig::new(KEPT + (20 << 20));
    r.add("a-big", BIG);
    r.run(20);
    let (_, have, total) = r.puller.receiving().expect("under way");
    assert!(0 < have && have < total, "{have} of {total}");
    r.root.set_full(true);
    r.root.set_capacity(0);
    assert_eq!(r.run(2_000), Vec::<String>::new());
    assert_eq!(r.waiting(), ["a-big"]);

    r.root.set_full(false);
    r.root.set_capacity(KEPT + (20 << 20));
    r.run(1);
    let (_, again, _) = r.puller.receiving().expect("under way again");
    assert!(again > 0, "from what is here, not from the start");
    assert_eq!(r.run(20_000), ["a-big"]);
}

// transfers: T5
#[test]
fn a_track_without_room_waits_while_a_smaller_one_goes_on_and_comes_once_there_is_room() {
    let mut r = Rig::new(KEPT + (2 << 20));
    r.add("a-big", BIG);
    r.add("b-small", 200 * 1024);
    assert_eq!(r.run(2_000), ["b-small"], "what fits goes on");
    assert_eq!(r.waiting(), ["a-big"]);
    assert_eq!(
        r.outbox.pending().len(),
        1,
        "the big one is still the guest's"
    );
    assert!(r.puller.is_idle(), "nothing to do until there is room");

    // The host made room. Nobody reconnects, and nothing is offered again.
    r.root.set_capacity(KEPT + (20 << 20));
    assert_eq!(r.run(20_000), ["a-big"]);
    assert_eq!(r.waiting(), Vec::<String>::new());
    let all = r.lib.entries(TakeId(1)).unwrap();
    assert!(all.iter().all(|e| e.verified));
}
