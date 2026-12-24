//! The host's call loop in a deterministic simulation (cast-qscw.7): the
//! same [`Call`] the host thread runs, stepped on `SimNetwork` and simulated
//! time with a str0m guest. No sockets, no sleeps, no real time; faults
//! (latency, jitter, loss) are on by default and seeded.

use std::cell::RefCell;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use castcorder_core::clocksync::HostTimeline;
use castcorder_link::identity;
use castcorder_port_clock::{Clock, SimClock, SimClockConfig, SimTime};
use castcorder_port_net::{DatagramSocket, LinkConfig, SimNetwork, SimSocket};
use castcorder_protocol::rpc::{MessageChannel, RpcClient};
use castcorder_protocol::{Event, PROTOCOL_VERSION, Request, Response};
use castcorder_transport::{Host, HostConfig};

use super::test_guest::TestGuest;
use super::{Call, Command, LiveStatus, Rooms};
use crate::room::Room;

type Guest = TestGuest<SimSocket, SimClock>;
type Shared = Rc<RefCell<Guest>>;

/// One turn of the world.
const STEP: Duration = Duration::from_millis(2);
const ROOM: &str = "show";

fn ip(n: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))
}

/// The default faults: every link is slow, jittery and lossy.
fn faulty() -> LinkConfig {
    LinkConfig {
        latency: Duration::from_millis(30),
        jitter: Duration::from_millis(10),
        loss_per_million: 20_000,
    }
}

/// A library folder of its own, removed when dropped.
struct Library(PathBuf);

impl Library {
    fn new(seed: u64) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "castcorder-call-sim-{}-{seed:x}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(ROOM)).unwrap();
        Self(dir)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The host (call loop and transport) and its guests on one simulated network.
struct World {
    time: SimTime,
    net: SimNetwork,
    clock: SimClock,
    host: Host<SimSocket, SimClock>,
    call: Call<SimClock>,
    /// What device proofs are signed for: this host's id.
    audience: String,
    seed: u64,
    guests: u8,
    /// Every guest device, stepped each turn.
    all: Vec<Shared>,
    /// Nothing is lost while a joining guest's SCTP association is set up.
    lossless_sctp_setup: bool,
    _library: Library,
}

impl World {
    fn new(seed: u64) -> Self {
        let library = Library::new(seed);
        let time = SimTime::new();
        let net = SimNetwork::new(time.clone(), seed);
        net.set_default_link(faulty());
        let clock = time.clock(SimClockConfig::default());
        let now_ms = clock.wall().as_millis() as u64;
        let lib = library.0.clone();
        let key = crate::rendezvous::host_key(&lib).unwrap();
        let mut secrets = crate::rendezvous::Secrets {
            default: ROOM.into(),
            ..Default::default()
        };
        secrets.rooms.insert(
            ROOM.into(),
            crate::rendezvous::call_secret(&lib.join(ROOM)).unwrap(),
        );
        let persons = crate::person::Persons::load_or_create(&lib, &key, now_ms).unwrap();
        let contacts = crate::contact::Contacts::load(&lib, &key, persons.clone(), now_ms).unwrap();
        let socket = net.bind(ip(1));
        let addr = socket.local_addr();
        let mut host = Host::new(
            socket,
            clock.clone(),
            HostConfig {
                call: ROOM.into(),
                advertise: vec![addr],
                ..HostConfig::default()
            },
        );
        let mut room = Room::new(false);
        room.set_open(true);
        let call = Call::new(
            HostTimeline::new(clock.clone()),
            Rooms {
                library: lib,
                secrets: Arc::new(Mutex::new(secrets)),
                link: None,
                clock: Arc::new(clock.clone()),
                gap: Duration::from_secs(3600),
                host_device: format!("host-{}", key.id()),
                keep_wav: crate::wavpolicy::KeepWav::fixed(false),
                persons,
                contacts,
            },
            room,
            ROOM.into(),
        );
        // DTLS retransmits follow the seed (each peer draws its own).
        host.set_crypto(castcorder_transport::sim::seeded_crypto(seed));
        call.attach(&mut host);
        Self {
            time,
            net,
            clock,
            host,
            call,
            audience: key.id().encode(),
            seed,
            guests: 0,
            all: vec![],
            lossless_sctp_setup: false,
            _library: library,
        }
    }

    /// One turn: the host's call loop, then every guest, then time moves on.
    fn step(&mut self) {
        self.call.step(&mut self.host);
        for g in &self.all {
            g.borrow_mut().step();
        }
        self.time.advance(STEP);
    }

    /// Step until `done` or `limit` of simulated time has passed.
    fn run_until(&mut self, limit: Duration, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let end = self.time.now() + limit;
        while !done(self) {
            assert!(self.time.now() < end, "{what} within {limit:?}");
            self.step();
        }
    }

    fn command<T>(&mut self, make: impl FnOnce(mpsc::Sender<T>) -> Command) -> T {
        let (tx, rx) = mpsc::channel();
        self.call.command(&mut self.host, make(tx));
        rx.try_recv()
            .expect("the call loop answers a command at once")
    }

    fn live(&mut self) -> LiveStatus {
        self.command(|reply| Command::Live { reply })
    }

    /// A new guest device (key byte `key`) offers to `room`, as the
    /// rendezvous or LAN page passes it on: the guest and the host's
    /// answer. A `sync_only` one only delivers recordings.
    fn offer(&mut self, key: u8, room: &str, sync_only: bool) -> (Shared, Result<String, String>) {
        self.guests += 1;
        let socket = self.net.bind(ip(self.guests + 1));
        let clock = self.time.clock(SimClockConfig::default());
        let (guest, offer) = if sync_only {
            Guest::sync_only(socket, clock)
        } else {
            let seed = self.seed ^ (u64::from(self.guests) << 56);
            Guest::with_crypto(
                socket,
                clock,
                castcorder_transport::sim::seeded_crypto(seed),
            )
        };
        let now_ms = self.clock.wall().as_millis() as u64;
        let proof = identity::sign_offer(&[key; 32], &self.audience, None, now_ms, &offer);
        let audience = self.audience.clone();
        let answer = self.command(|reply| Command::Offer {
            room: Some(room.into()),
            name: format!("g{key}"),
            offer_sdp: offer,
            device: String::new(),
            password: None,
            proof: Some(proof),
            cert: None,
            audience,
            at_host: false,
            sync_only,
            call: None,
            reply,
        });
        let guest = Rc::new(RefCell::new(guest));
        self.all.push(guest.clone());
        (guest, answer)
    }

    /// Offer, connect and Join: the guest, its RPC client, and when (in
    /// simulated time) it was told it joined.
    fn join(&mut self, key: u8) -> (Shared, RpcClient<End>, Duration) {
        self.join_room(key, ROOM)
    }

    /// [`Self::join`] any `room`.
    fn join_room(&mut self, key: u8, room: &str) -> (Shared, RpcClient<End>, Duration) {
        let (g, answer) = self.offer(key, room, false);
        g.borrow_mut().accept_answer(&answer.expect("admitted"));
        self.run_until(Duration::from_secs(15), "connected", |_| {
            g.borrow().connected
        });
        // The data channels' SCTP association starts now (see
        // [`the_same_seed_gives_the_same_run`]).
        if self.lossless_sctp_setup {
            self.net.set_default_link(LinkConfig {
                loss_per_million: 0,
                ..faulty()
            });
        }
        self.run_until(Duration::from_secs(15), "channels open", |_| {
            g.borrow().channels_open()
        });
        self.net.set_default_link(faulty());
        let mut rpc = RpcClient::new(End { guest: g.clone() });
        let id = rpc
            .send(Request::Join {
                display_name: format!("g{key}"),
                protocol_version: PROTOCOL_VERSION,
            })
            .unwrap();
        let mut joined = false;
        let mut told = false;
        self.run_until(Duration::from_secs(15), "Joined and Event::Call", |_| {
            rpc.poll().unwrap();
            if let Some(r) = rpc.take_response(id) {
                assert!(matches!(r, Response::Joined { .. }), "{r:?}");
                joined = true;
            }
            while let Some(e) = rpc.next_event() {
                told |= matches!(e, Event::Call(_));
            }
            joined && told
        });
        let at = self.time.now();
        (g, rpc, at)
    }
}

/// A guest's "control" channel, for its RPC client.
struct End {
    guest: Shared,
}

impl MessageChannel for End {
    type Error = String;
    fn send(&mut self, m: Vec<u8>) -> Result<(), String> {
        let ok = self.guest.borrow_mut().send_control(&m);
        ok.then_some(()).ok_or_else(|| "channel closed".into())
    }
    fn try_recv(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut g = self.guest.borrow_mut();
        Ok((!g.control_in.is_empty()).then(|| g.control_in.remove(0)))
    }
}

/// Two guests join the call over a slow, jittery, lossy network; the call
/// counts both, and when one goes silent (its network partitioned away for
/// good) the host drops it while the other stays. `lossless_sctp_setup`: see
/// [`the_same_seed_gives_the_same_run`]. When each joined and when the
/// silent one was dropped, in simulated time.
fn two_guests_join_and_one_vanishes(seed: u64, lossless_sctp_setup: bool) -> Vec<Duration> {
    let mut w = World::new(seed);
    w.lossless_sctp_setup = lossless_sctp_setup;
    assert_eq!(w.live().guests, 0);
    let (_a, _a_rpc, a_at) = w.join(1);
    let (b, _b_rpc, b_at) = w.join(2);
    assert_eq!(w.live().guests, 2);

    // b's device loses the network for good: the host drops it, a stays.
    let b_ip = b.borrow().local_addr().ip();
    w.net.partition(ip(1), b_ip);
    w.run_until(Duration::from_secs(30), "b dropped", |w| {
        w.live().guests == 1
    });
    let gone_at = w.time.now();
    let later = gone_at + Duration::from_secs(5);
    w.run_until(Duration::from_secs(6), "time passes", |w| {
        w.time.now() >= later
    });
    assert_eq!(w.live().guests, 1, "a is still in the call");
    vec![a_at, b_at, gone_at]
}

#[test]
fn guests_join_a_call_and_a_silent_one_is_dropped() {
    for seed in [0x5eed_ca11, 1, 2, 3, 4] {
        two_guests_join_and_one_vanishes(seed, false);
    }
}

/// Nothing in the call loop or the transport reads real time or the OS's
/// randomness where it changes timing: the same seed gives the same run,
/// faults included (DTLS retransmit jitter is seeded:
/// [`castcorder_transport::sim::seeded_crypto`]).
///
/// One real-clock read is left, upstream, so nothing is lost while a
/// guest's SCTP association is set up: sctp-proto's `Endpoint::connect`
/// starts the INIT retransmit timer at `Instant::now()`, not the time str0m
/// passes in, so a lost INIT is resent at a moment that depends on real
/// elapsed time.
#[test]
fn the_same_seed_gives_the_same_run() {
    for seed in 1..=12 {
        assert_eq!(
            two_guests_join_and_one_vanishes(seed, true),
            two_guests_join_and_one_vanishes(seed, true),
            "seed {seed:#x}"
        );
    }
}

/// A step reads the simulated clock: the host's next deadline is on it.
#[test]
fn a_step_is_driven_by_the_simulated_clock() {
    let mut w = World::new(7);
    let before = w.clock.monotonic();
    let deadline = w.call.step(&mut w.host);
    assert!(
        deadline >= before && deadline < before + Duration::from_secs(3600),
        "the host's deadline is on the simulated clock ({deadline:?}, now {before:?})"
    );
}

/// cast-yztg: a room's own WAV policy wins, else the host's default; the
/// open room's and any other room's alike, and saved with the room.
#[test]
fn a_room_says_whether_wavs_stay_else_the_host_default() {
    let mut w = World::new(1);
    // This world's host default deletes WAVs.
    assert!(
        !w.call.keep_wav_for(ROOM),
        "the default where a room says nothing"
    );
    w.call.set_room_keep_wav(ROOM, Some(true)).unwrap();
    assert!(w.call.keep_wav_for(ROOM), "the open room's own setting");
    let other = w.call.rooms.create_room("Other show").unwrap();
    assert!(!w.call.keep_wav_for(&other));
    w.call.set_room_keep_wav(&other, Some(true)).unwrap();
    assert!(
        w.call.keep_wav_for(&other),
        "another room's, read from its room.json"
    );
    w.call.set_room_keep_wav(&other, None).unwrap();
    assert!(!w.call.keep_wav_for(&other), "back to the default");
    assert!(
        w.call
            .set_room_keep_wav("no-such-room", Some(true))
            .is_err()
    );
}

/// Two guests are in the call for a take and only the first one's microphone
/// records: the take says that the other was not recorded, and still does once
/// its folder is read again (it lists nobody from memory).
#[test]
fn a_take_says_who_was_there_and_not_recorded() {
    use castcorder_protocol::{SourceAck, SourceId, SourceKind, SourceState, TrackState};
    let mut w = World::new(5);
    let (_a, mut a_rpc, _) = w.join(1);
    let (_b, _b_rpc, _) = w.join(2);
    let (take, _) = w
        .command(|reply| Command::StartTake { reply })
        .expect("started");
    let ack = a_rpc
        .send(Request::SourceAck(SourceAck {
            take,
            source: SourceId("mic".into()),
            kind: SourceKind::Audio,
            state: SourceState::Recording,
        }))
        .unwrap();
    w.run_until(Duration::from_secs(15), "the ack is answered", |_| {
        a_rpc.poll().unwrap();
        a_rpc.take_response(ack).is_some()
    });
    w.command(|reply| Command::StopTake { reply })
        .expect("stopped");
    let states = |w: &mut World| -> Vec<(String, TrackState)> {
        let t = w.call.tracks_state().takes.remove(0).tracks;
        t.into_iter().map(|t| (t.participant, t.state)).collect()
    };
    let want = [
        ("g1".to_string(), TrackState::Pending),
        ("g2".to_string(), TrackState::NotRecorded),
    ];
    assert_eq!(states(&mut w), want);
    w.call.expected.clear();
    assert_eq!(states(&mut w), want, "from the take's folder");
}

// transfers: T12
/// Two shows on one day (their calls are both named by the date), and somebody
/// still delivers a recording in the background as the host goes from one to
/// the other: each room's take is in that room's folder.
#[test]
fn a_take_is_filed_in_its_own_room_while_somebody_still_delivers() {
    let mut w = World::new(6);
    let second = w.call.rooms.create_room("Second show").unwrap();
    let mut open = Room::new(false);
    open.set_open(true);
    let room_json = w.call.rooms.room_dir(&second).join("room.json");
    std::fs::write(room_json, open.to_json()).unwrap();
    let (first_guest, _rpc, _) = w.join(1);
    let first_call = w.call.call_id.clone().expect("a call is open");
    let (delivers, answer) = w.offer(1, ROOM, true);
    let answer = answer.expect("a device that was in the call may deliver");
    delivers.borrow_mut().accept_answer(&answer);
    w.all.retain(|g| !Rc::ptr_eq(g, &first_guest));
    w.run_until(Duration::from_secs(15), "the first call is over", |w| {
        !w.call.is_live()
    });
    let (_g, _rpc, _) = w.join_room(2, &second);
    assert_eq!(w.call.call_id.as_deref(), Some(first_call.as_str()));
    let (take, _) = w
        .command(|reply| Command::StartTake { reply })
        .expect("started");
    w.command(|reply| Command::StopTake { reply })
        .expect("stopped");
    let folder = |room: &str| {
        let call = w.call.rooms.room_dir(room).join(&first_call);
        call.join(format!("take{:02}", take.0))
    };
    assert!(folder(&second).is_dir(), "in the second room's folder");
    assert!(!folder(ROOM).exists(), "nothing of it in the first room's");
}

/// A producer who resumes the transcript on a host with no speech model is
/// told why nothing happens (the page said "Transcript paused" and "Resume"
/// did nothing).
#[test]
fn resuming_the_transcript_without_a_speech_model_says_why() {
    let mut w = World::new(7);
    let host_page = castcorder_transport::GuestId(99);
    w.call.room.accepted(host_page.0, "host-page", true);
    w.call.room.join(host_page.0, "host-page").unwrap();
    let mut ask = |on| {
        let action = castcorder_protocol::RoomAction::SetTranscribe(on);
        w.call.room_action(host_page, &action)
    };
    assert_eq!(ask(false), Response::Done);
    let r = ask(true);
    assert!(
        matches!(&r, Response::Error { message, .. } if message.contains("no speech model")),
        "{r:?}"
    );
}
