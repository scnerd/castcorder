//! A guest's WAV original goes while its FLAC copy is still being made; when
//! the copy is offered, the host sets the original aside (keeping what it has)
//! and takes the copy first, then the original resumes where it stopped.

use castcorder_core::library::{Library, Puller};
use castcorder_core::outbox::GuestOutbox;
use castcorder_core::sync::SyncConfig;
use castcorder_port_disk::{SimDisk, Storage, StorageFile};
use castcorder_protocol::{SourceId, SourceKind, TakeId, TrackOffer};
use castcorder_transfer::channel::mem_link;
use castcorder_transfer::fill_pseudo_random;

const CALL: &str = "call-1";

fn cfg() -> SyncConfig {
    SyncConfig {
        block_log: 4,
        unit_log: 14,
        frame_payload: 4096,
    }
}

fn offer(name: &str, format: &str) -> TrackOffer {
    TrackOffer {
        device: "dev-alice".into(),
        take: TakeId(1),
        source: SourceId("s".into()),
        kind: SourceKind::Audio,
        name: name.into(),
        size: 0,
        root: [0; 32],
        format: format.into(),
    }
}

fn data(seed: u64, len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    fill_pseudo_random(seed, 0, &mut v);
    v
}

#[test]
fn the_copy_supersedes_an_original_in_flight_and_the_original_resumes() {
    let guest = SimDisk::new(1);
    let root = SimDisk::new(2).subdir("library").unwrap();
    let mut lib = Library::open(&root, CALL, cfg()).unwrap();
    let (mut g, h) = mem_link(None, None);
    let mut puller = Puller::new(CALL, "Alice", h);
    let mut outbox = GuestOutbox::new(CALL, cfg());

    let add = |outbox: &mut GuestOutbox<_>,
               puller: &mut Puller<_, _>,
               lib: &mut _,
               name: &str,
               format: &str,
               bytes: &[u8]| {
        let mut f = guest.open(&format!("{name}.{format}")).unwrap();
        f.write_at(0, bytes).unwrap();
        f.sync().unwrap();
        outbox.add(offer(name, format), f).unwrap();
        for o in outbox.pending().iter().filter(|p| p.name == name) {
            puller.offer(lib, o).unwrap();
        }
    };
    let mut run =
        |outbox: &mut GuestOutbox<_>, puller: &mut Puller<_, _>, lib: &mut _, n: usize| {
            let mut done = vec![];
            for _ in 0..n {
                for c in outbox.pump(&mut g, 64 * 1024).unwrap() {
                    done.push(c.name);
                }
                puller.poll(lib, false).unwrap();
            }
            done
        };

    // The WAV goes first, as the original: nothing else is ready yet.
    let wav = data(7, 900 * 1024);
    add(
        &mut outbox,
        &mut puller,
        &mut lib,
        "take0001-mic-original",
        "wav",
        &wav,
    );
    let mut ticks = 0;
    while puller.receiving().is_none_or(|(_, have, _)| have < 8) {
        run(&mut outbox, &mut puller, &mut lib, 1);
        ticks += 1;
        assert!(ticks < 5_000, "the original never started");
    }
    let (_, before, total) = puller.receiving().expect("original under way");
    assert!(before < total);

    // The copy is done: it is offered, takes over, and finishes first.
    let flac = data(8, 120 * 1024);
    add(
        &mut outbox,
        &mut puller,
        &mut lib,
        "take0001-mic",
        "flac",
        &flac,
    );
    let done = run(&mut outbox, &mut puller, &mut lib, 40_000);
    assert_eq!(
        done,
        ["take0001-mic", "take0001-mic-original"],
        "the copy first, then the original"
    );
    assert!(outbox.pending().is_empty());
    assert!(
        lib.entries(TakeId(1)).unwrap().iter().all(|e| e.verified),
        "both verified on the host"
    );
}
