//! A track still arriving is never under its final name (2026-12-16: a
//! host WAV pre-sized to the whole take, mostly zeros, opened in an editor
//! as a finished recording with most of the audio missing). Its bytes are in
//! `<file>.partial` until every byte is verified; then it gets its name.
//! A track an older version received in place moves to `.partial` when the
//! library loads, and resumes there.

use castcorder_core::library::{Library, Puller, partial_name, unfinished};
use castcorder_core::outbox::GuestOutbox;
use castcorder_core::sync::SyncConfig;
use castcorder_port_disk::{SimDisk, Storage, StorageFile};
use castcorder_protocol::{SourceId, SourceKind, TakeId, TrackOffer};
use castcorder_transfer::channel::{MemEnd, mem_link};
use castcorder_transfer::fill_pseudo_random;

const CALL: &str = "call-1";

fn cfg() -> SyncConfig {
    SyncConfig {
        block_log: 4,
        unit_log: 14,
        frame_payload: 4096,
    }
}

fn offer(name: &str) -> TrackOffer {
    TrackOffer {
        device: "dev-alice".into(),
        take: TakeId(1),
        source: SourceId("mic".into()),
        kind: SourceKind::Audio,
        name: name.into(),
        size: 0,
        root: [0; 32],
        format: "wav".into(),
    }
}

fn data(seed: u64, len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    fill_pseudo_random(seed, 0, &mut v);
    v
}

fn read_all<S: Storage>(dir: &S, name: &str) -> Vec<u8> {
    let mut f = dir.open(name).unwrap();
    let mut v = vec![0u8; f.len().unwrap() as usize];
    castcorder_transfer::io::read_exact_at(&mut f, 0, &mut v).unwrap();
    v
}

/// Run a guest's outbox against a puller until `stop` says so (or `limit`
/// ticks), returning the names the guest saw delivered.
fn pump<S: Storage, F: StorageFile>(
    outbox: &mut GuestOutbox<F>,
    link: &mut MemEnd,
    puller: &mut Puller<S, MemEnd>,
    lib: &mut Library<S>,
    limit: usize,
    mut stop: impl FnMut(&Puller<S, MemEnd>) -> bool,
) -> Vec<String> {
    let mut done = vec![];
    for _ in 0..limit {
        if stop(puller) {
            break;
        }
        for c in outbox.pump(link, 64 * 1024).unwrap() {
            done.push(c.name);
        }
        puller.poll(lib, false).unwrap();
    }
    done
}

#[test]
fn a_track_cut_off_midway_has_no_final_name_until_it_is_whole() {
    let guest = SimDisk::new(1);
    let root = SimDisk::new(2).subdir("library").unwrap();
    let wav = data(7, 900 * 1024);
    let mut gf = guest.open("t.wav").unwrap();
    gf.write_at(0, &wav).unwrap();
    gf.sync().unwrap();

    // First connection: the guest leaves part of the way through.
    let file = {
        let mut lib = Library::open(&root, CALL, cfg()).unwrap();
        let (mut g, h) = mem_link(None, None);
        let mut puller = Puller::new(CALL, "Alice", h);
        let mut outbox = GuestOutbox::new(CALL, cfg());
        outbox
            .add(offer("take0001-mic"), guest.open("t.wav").unwrap())
            .unwrap();
        let e = puller.offer(&mut lib, &outbox.pending()[0]).unwrap();
        let done = pump(&mut outbox, &mut g, &mut puller, &mut lib, 5_000, |p| {
            p.receiving()
                .is_some_and(|(_, have, total)| have >= 8 && have < total)
        });
        assert!(done.is_empty(), "cut off before the end");
        let (_, have, total) = puller.receiving().expect("under way");
        assert!(have < total);
        puller.disconnect().unwrap();
        e.file
    };
    let dir = root.subdir(CALL).unwrap().subdir("take01").unwrap();
    // What the host's home shows as still to arrive: this track, part held.
    let left = unfinished(&dir, cfg()).unwrap();
    assert_eq!(left.len(), 1, "one track still expected: {left:?}");
    assert!(
        left[0].entry.file == file && left[0].have >= 8 && left[0].have < left[0].total,
        "with how much of it is here: {left:?}"
    );
    assert!(
        !dir.exists(&file).unwrap(),
        "a track still arriving must not be under its final name {file}"
    );
    assert!(
        dir.exists(&partial_name(&file)).unwrap(),
        "its bytes are in the partial file"
    );

    // Reconnect: it resumes, finishes, and only then gets its name.
    let mut lib = Library::open(&root, CALL, cfg()).unwrap();
    let (mut g, h) = mem_link(None, None);
    let mut puller = Puller::new(CALL, "Alice", h);
    let mut outbox = GuestOutbox::new(CALL, cfg());
    outbox
        .add(offer("take0001-mic"), guest.open("t.wav").unwrap())
        .unwrap();
    puller.offer(&mut lib, &outbox.pending()[0]).unwrap();
    let done = pump(&mut outbox, &mut g, &mut puller, &mut lib, 40_000, |_| {
        false
    });
    assert_eq!(done, ["take0001-mic"]);
    assert_eq!(
        read_all(&dir, &file),
        wav,
        "the whole track under its final name"
    );
    assert!(
        !dir.exists(&partial_name(&file)).unwrap(),
        "no partial file left"
    );
    assert!(!dir.exists(&format!("{file}.journal")).unwrap());
    assert!(!dir.exists(&format!("{file}.obao")).unwrap());
    assert!(
        unfinished(&dir, cfg()).unwrap().is_empty(),
        "nothing still expected"
    );
}

#[test]
fn a_track_received_in_place_by_an_older_version_moves_to_partial_and_resumes() {
    let guest = SimDisk::new(3);
    let root = SimDisk::new(4).subdir("library").unwrap();
    let wav = data(9, 700 * 1024);
    let mut gf = guest.open("t.wav").unwrap();
    gf.write_at(0, &wav).unwrap();
    gf.sync().unwrap();

    // Part of a transfer, then the bytes put where older versions kept
    // them: the final name, pre-sized, beside its journal and outboard.
    let file = {
        let mut lib = Library::open(&root, CALL, cfg()).unwrap();
        let (mut g, h) = mem_link(None, None);
        let mut puller = Puller::new(CALL, "Alice", h);
        let mut outbox = GuestOutbox::new(CALL, cfg());
        outbox
            .add(offer("take0001-mic"), guest.open("t.wav").unwrap())
            .unwrap();
        let e = puller.offer(&mut lib, &outbox.pending()[0]).unwrap();
        pump(&mut outbox, &mut g, &mut puller, &mut lib, 5_000, |p| {
            p.receiving().is_some_and(|(_, have, _)| have >= 8)
        });
        puller.disconnect().unwrap();
        e.file
    };
    let dir = root.subdir(CALL).unwrap().subdir("take01").unwrap();
    dir.rename(&partial_name(&file), &file).unwrap();
    assert!(dir.exists(&format!("{file}.journal")).unwrap());

    let mut lib = Library::open(&root, CALL, cfg()).unwrap();
    assert_eq!(lib.entries(TakeId(1)).unwrap().len(), 1, "loads the take");
    assert!(
        !dir.exists(&file).unwrap(),
        "moved off its final name on load"
    );
    assert!(dir.exists(&partial_name(&file)).unwrap());

    let (mut g, h) = mem_link(None, None);
    let mut puller = Puller::new(CALL, "Alice", h);
    let mut outbox = GuestOutbox::new(CALL, cfg());
    outbox
        .add(offer("take0001-mic"), guest.open("t.wav").unwrap())
        .unwrap();
    puller.offer(&mut lib, &outbox.pending()[0]).unwrap();
    let mut resumed_from = None;
    let done = pump(&mut outbox, &mut g, &mut puller, &mut lib, 40_000, |p| {
        if resumed_from.is_none() {
            resumed_from = p.receiving().map(|(_, have, _)| have);
        }
        false
    });
    assert_eq!(done, ["take0001-mic"]);
    assert!(
        resumed_from.is_some_and(|h| h >= 8),
        "resumed, not restarted: {resumed_from:?}"
    );
    assert_eq!(read_all(&dir, &file), wav);
    assert!(!dir.exists(&partial_name(&file)).unwrap());
}

#[test]
fn a_crash_after_verified_but_before_the_rename_is_finished_on_load() {
    let guest = SimDisk::new(5);
    let root = SimDisk::new(6).subdir("library").unwrap();
    let wav = data(11, 300 * 1024);
    let mut gf = guest.open("t.wav").unwrap();
    gf.write_at(0, &wav).unwrap();
    gf.sync().unwrap();
    let file = {
        let mut lib = Library::open(&root, CALL, cfg()).unwrap();
        let (mut g, h) = mem_link(None, None);
        let mut puller = Puller::new(CALL, "Alice", h);
        let mut outbox = GuestOutbox::new(CALL, cfg());
        outbox
            .add(offer("take0001-mic"), guest.open("t.wav").unwrap())
            .unwrap();
        let e = puller.offer(&mut lib, &outbox.pending()[0]).unwrap();
        let done = pump(&mut outbox, &mut g, &mut puller, &mut lib, 40_000, |_| {
            false
        });
        assert_eq!(done, ["take0001-mic"]);
        e.file
    };
    let dir = root.subdir(CALL).unwrap().subdir("take01").unwrap();
    // As if the process died between Verified and the rename.
    dir.rename(&file, &partial_name(&file)).unwrap();
    dir.open(&format!("{file}.journal")).unwrap();

    let mut lib = Library::open(&root, CALL, cfg()).unwrap();
    assert!(lib.entries(TakeId(1)).unwrap()[0].verified);
    assert_eq!(read_all(&dir, &file), wav);
    assert!(!dir.exists(&partial_name(&file)).unwrap());
    assert!(!dir.exists(&format!("{file}.journal")).unwrap());
}
