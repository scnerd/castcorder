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
    guests: u8,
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
                keep_wav: false,
                persons,
                contacts,
            },
            room,
            ROOM.into(),
        );
        call.attach(&mut host);
        Self {
            time,
            net,
            clock,
            host,
            call,
            audience: key.id().encode(),
            guests: 0,
            _library: library,
        }
    }

    /// One turn: the host's call loop, then each guest, then time moves on.
    fn step(&mut self, guests: &[&Shared]) {
        self.call.step(&mut self.host);
        for g in guests {
            g.borrow_mut().step();
        }
        self.time.advance(STEP);
    }

    /// Step until `done` or `limit` of simulated time has passed.
    fn run_until(
        &mut self,
        guests: &[&Shared],
        limit: Duration,
        what: &str,
        mut done: impl FnMut(&mut Self) -> bool,
    ) {
        let end = self.time.now() + limit;
        while !done(self) {
            assert!(self.time.now() < end, "{what} within {limit:?}");
            self.step(guests);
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

    /// A new guest device (key byte `key`) offers to the room, as the
    /// rendezvous or LAN page passes it on: the guest and the host's answer.
    fn offer(&mut self, key: u8) -> (Shared, Result<String, String>) {
        self.guests += 1;
        let (guest, offer) = Guest::new(
            self.net.bind(ip(self.guests + 1)),
            self.time.clock(SimClockConfig::default()),
        );
        let now_ms = self.clock.wall().as_millis() as u64;
        let proof = identity::sign_offer(&[key; 32], &self.audience, None, now_ms, &offer);
        let audience = self.audience.clone();
        let answer = self.command(|reply| Command::Offer {
            room: Some(ROOM.into()),
            name: format!("g{key}"),
            offer_sdp: offer,
            device: String::new(),
            password: None,
            proof: Some(proof),
            cert: None,
            audience,
            at_host: false,
            sync_only: false,
            call: None,
            reply,
        });
        (Rc::new(RefCell::new(guest)), answer)
    }

    /// Offer, connect and Join: the guest, its RPC client, and when (in
    /// simulated time) it was told it joined.
    fn join(&mut self, key: u8) -> (Shared, RpcClient<End>, Duration) {
        let (g, answer) = self.offer(key);
        g.borrow_mut().accept_answer(&answer.expect("admitted"));
        self.run_until(&[&g], Duration::from_secs(15), "connected", |_| {
            let g = g.borrow();
            g.connected && g.channels_open()
        });
        let mut rpc = RpcClient::new(End { guest: g.clone() });
        let id = rpc
            .send(Request::Join {
                display_name: format!("g{key}"),
                protocol_version: PROTOCOL_VERSION,
            })
            .unwrap();
        let mut joined = false;
        let mut told = false;
        self.run_until(
            &[&g],
            Duration::from_secs(15),
            "Joined and Event::Call",
            |_| {
                rpc.poll().unwrap();
                if let Some(r) = rpc.take_response(id) {
                    assert!(matches!(r, Response::Joined { .. }), "{r:?}");
                    joined = true;
                }
                while let Some(e) = rpc.next_event() {
                    told |= matches!(e, Event::Call(_));
                }
                joined && told
            },
        );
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

/// Two guests join the call; the call counts both, and when one goes
/// silent (its network partitioned away for good) the host drops it while
/// the other stays. `clean_handshake`: the network is faultless until both
/// have joined (see [`the_same_seed_gives_the_same_run`]). When each joined
/// and when the silent one was dropped, in simulated time.
fn two_guests_join_and_one_vanishes(seed: u64, clean_handshake: bool) -> Vec<Duration> {
    let mut w = World::new(seed);
    if clean_handshake {
        w.net.set_default_link(LinkConfig {
            latency: faulty().latency,
            jitter: Duration::ZERO,
            loss_per_million: 0,
        });
    }
    assert_eq!(w.live().guests, 0);
    let (a, _a_rpc, a_at) = w.join(1);
    let (b, _b_rpc, b_at) = w.join(2);
    assert_eq!(w.live().guests, 2);
    w.net.set_default_link(faulty());

    // b's device loses the network for good: the host drops it, a stays.
    let b_ip = b.borrow().local_addr().ip();
    w.net.partition(ip(1), b_ip);
    w.run_until(&[&a, &b], Duration::from_secs(30), "b dropped", |w| {
        w.live().guests == 1
    });
    let gone_at = w.time.now();
    let later = gone_at + Duration::from_secs(5);
    w.run_until(&[&a], Duration::from_secs(6), "time passes", |w| {
        w.time.now() >= later
    });
    assert_eq!(w.live().guests, 1, "a is still in the call");
    vec![a_at, b_at, gone_at]
}

#[test]
fn guests_join_a_call_and_a_silent_one_is_dropped() {
    for seed in [0x5eed_ca11, 1, 2] {
        two_guests_join_and_one_vanishes(seed, false);
    }
}

/// Nothing in the call loop reads real time or the OS's randomness: the
/// same seed gives the same run. The handshake is faultless here because a
/// lost DTLS flight is resent after a randomly jittered timeout (dimpl seeds
/// its generator from the OS unless told otherwise); once seeded DTLS is
/// wired through the transport, this runs with faults from the start.
#[test]
fn the_same_seed_gives_the_same_run() {
    for seed in [0xd5_7e9d, 3, 4] {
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
