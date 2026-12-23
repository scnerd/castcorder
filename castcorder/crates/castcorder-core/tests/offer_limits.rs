//! A guest's track offer is untrusted input: its size, take number and count
//! are bounded before anything is recorded or preallocated (security review,
//! finding 2).

use castcorder_core::library::{
    Library, MAX_ENTRIES_PER_DEVICE, MAX_TAKE, MAX_TRACK_BYTES, Puller,
};
use castcorder_core::sync::SyncConfig;
use castcorder_port_disk::{SimDisk, Storage};
use castcorder_protocol::{SourceId, SourceKind, TakeId, TrackOffer};
use castcorder_transfer::channel::mem_link;

fn cfg() -> SyncConfig {
    SyncConfig {
        block_log: 4,
        unit_log: 14,
        frame_payload: 4096,
    }
}

fn offer(name: &str, take: u32, size: u64) -> TrackOffer {
    TrackOffer {
        device: "dev-eve".into(),
        take: TakeId(take),
        source: SourceId("mic".into()),
        kind: SourceKind::Audio,
        name: name.into(),
        size,
        root: [7; 32],
        format: "wav".into(),
    }
}

fn library() -> (SimDisk, Library<SimDisk>) {
    let disk = SimDisk::new(1);
    let lib = Library::open(&disk, "call-1", cfg()).unwrap();
    (disk, lib)
}

#[test]
fn an_absurd_size_is_refused_before_anything_is_recorded() {
    let (_disk, mut lib) = library();
    for size in [MAX_TRACK_BYTES + 1, u64::MAX, 1 << 60] {
        let e = lib.offer("eve", &offer("a", 1, size)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{size}");
    }
    // Nothing was recorded: the same name can still be offered sanely.
    lib.offer("eve", &offer("a", 1, 1000)).unwrap();
}

#[test]
fn a_track_that_cannot_fit_the_disk_is_noted_and_nothing_is_allocated_for_it() {
    let (disk, mut lib) = library();
    disk.set_capacity(100 << 20);
    let (_guest, h) = mem_link(None, None);
    let mut puller = Puller::new("call-1", "eve", h);
    let big = offer("big", 1, 10 << 30);
    puller.offer(&mut lib, &big).unwrap();
    puller.poll(&mut lib, false).unwrap();
    assert_eq!(puller.without_room().collect::<Vec<_>>(), [&big]);
    let files = lib.take_dir(TakeId(1)).unwrap().list().unwrap();
    assert_eq!(files, ["manifest.jsonl"]);
}

#[test]
fn a_take_number_beyond_any_real_take_is_refused() {
    let (_disk, mut lib) = library();
    for take in [MAX_TAKE + 1, 100_000, u32::MAX] {
        let e = lib.offer("eve", &offer("a", take, 1000)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{take}");
    }
    lib.offer("eve", &offer("a", MAX_TAKE, 1000)).unwrap();
}

#[test]
fn one_device_cannot_offer_without_bound() {
    let (_disk, mut lib) = library();
    for i in 0..MAX_ENTRIES_PER_DEVICE {
        lib.offer("eve", &offer(&format!("t{i}"), 1, 1000)).unwrap();
    }
    let e = lib
        .offer("eve", &offer("one-too-many", 1, 1000))
        .unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
    // Offering one already recorded is still answered.
    lib.offer("eve", &offer("t0", 1, 1000)).unwrap();
}
