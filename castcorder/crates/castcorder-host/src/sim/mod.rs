//! The whole host in a deterministic simulation (cast-qscw.7): the call loop
//! ([`Call`]) and its transport on `SimNetwork`, and the rendezvous
//! registration driven by the production act handler
//! ([`crate::rendezvous::act`]) against the mailbox core both rendezvous
//! wrappers run (held to the Worker by the conformance suite,
//! cast-qscw.2). Guests are str0m peers that offer on the LAN path (a
//! command, as the host's listener passes it on) or through the rendezvous
//! (sealed to the host key, answered through the mailbox).
//!
//! Simulated time, one thread, no sockets; faults (latency, jitter, loss)
//! are on by default, and everything random is seeded: the same seed gives
//! the same run.
//!
//! The rendezvous behaves as the Worker does: it never pings, a ping to a
//! live connection is answered, and a redeploy forgets every connection
//! without closing it.

mod call;
mod rendezvous;

#[path = "../../../castcorder-transport/tests/support/mod.rs"]
#[allow(clippy::all, missing_docs)]
mod test_guest;
#[path = "../../../castcorder-transport/tests/support/turn.rs"]
#[allow(clippy::all, missing_docs)]
mod turn;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use castcorder_core::clocksync::HostTimeline;
use castcorder_link::identity;
use castcorder_link::seal::GuestSeal;
use castcorder_link::wire::{
    AnswerPlain, ClientMsg, IceServer, OfferPlain, ServerMsg, b64, from_json, to_json, unb64,
};
use castcorder_mailbox::{ConnId, Limits, Mailbox, Out, fill_registered};
use castcorder_port_clock::{Clock, SimClock, SimClockConfig, SimTime};
use castcorder_port_net::{DatagramSocket, LinkConfig, SimNetwork, SimSocket};
use castcorder_protocol::rpc::{MessageChannel, RpcClient};
use castcorder_protocol::{Event, PROTOCOL_VERSION, Request, Response};
use castcorder_transport::{Host, HostConfig, TurnServer};

use crate::call::{Call, Command, LiveStatus, Rooms};
use crate::registration::{Act, ConnRef, Registration, Resolve, expiry_of};
use crate::room::Room;
use test_guest::TestGuest;
use turn::SimTurn;

type Guest = TestGuest<SimSocket, SimClock>;
type Shared = Rc<RefCell<Guest>>;

/// One turn of the world.
const STEP: Duration = Duration::from_millis(2);
const ROOM: &str = "show";
/// One way, to or from the rendezvous (a WebSocket: slow, never lossy).
const RDV_LATENCY: Duration = Duration::from_millis(40);
/// Relay credentials last this long (the Worker's are about 10 minutes).
const TURN_TTL: Duration = Duration::from_secs(600);
/// Where the rendezvous's STUN and TURN server is.
const RDV_IP: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));

fn ip(n: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("millis fit")
}

/// The default faults: every link is slow, jittery and lossy.
fn faulty() -> LinkConfig {
    LinkConfig {
        latency: Duration::from_millis(30),
        jitter: Duration::from_millis(10),
        loss_per_million: 20_000,
    }
}

/// splitmix64: the seed's stream for anything the world draws.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Resolves only IP literals: DNS is outside the simulation.
struct Literal;

impl Resolve for Literal {
    fn turn(&self, servers: &[IceServer]) -> Option<(TurnServer, Option<u64>)> {
        let s = servers
            .iter()
            .find(|s| s.urls.iter().any(|u| u.starts_with("turn:")))?;
        let url = s.urls.iter().find(|u| u.starts_with("turn:"))?;
        let addr = url
            .trim_start_matches("turn:")
            .split('?')
            .next()?
            .parse()
            .ok()?;
        Some((
            TurnServer {
                addr,
                username: s.username.clone()?,
                password: s.credential.clone()?,
                alternates: vec![],
            },
            expiry_of(s),
        ))
    }

    fn stun_port(&self, _: u16) -> Option<SocketAddr> {
        None
    }

    fn stun_url(&self, url: &str) -> Option<SocketAddr> {
        url.trim_start_matches("stun:").parse().ok()
    }
}

/// A library folder of its own, removed when dropped.
struct Library(PathBuf);

impl Library {
    fn new(seed: u64) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "castcorder-sim-{}-{seed:x}-{:?}",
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

/// A frame on its way to the host's rendezvous connection.
#[derive(Debug)]
enum ToHost {
    Text(String),
    Pong,
    Close,
}

/// The rendezvous as the Worker runs it: the mailbox core, plus the frames
/// in flight to and from it.
struct Worker {
    mailbox: Mailbox,
    /// Bumped by every redeploy: frames for an older one go nowhere.
    epoch: u64,
    /// Connecting fails while set.
    down: bool,
    /// The host's open connections: its ref for each, the rendezvous's id,
    /// and the epoch it was opened in.
    host: Vec<(ConnRef, ConnId, u64)>,
    to_host: VecDeque<(Duration, ConnRef, ToHost)>,
    to_worker: VecDeque<(Duration, ConnId, u64, String)>,
    /// Frames for guests' connections, by connection and epoch.
    to_guest: VecDeque<(Duration, ConnId, u64, ServerMsg)>,
    /// When the host's connections opened, and the frames it sent.
    connects: Vec<Duration>,
    /// The STUN server its hello names.
    stun: SocketAddr,
}

impl Worker {
    fn new(stun: SocketAddr) -> Self {
        Self {
            stun,
            mailbox: Mailbox::new(Limits::default()),
            epoch: 0,
            down: false,
            host: vec![],
            to_host: VecDeque::new(),
            to_worker: VecDeque::new(),
            to_guest: VecDeque::new(),
            connects: vec![],
        }
    }

    /// Hand the mailbox's output to the connections it names.
    fn deliver(&mut self, now: Duration, outs: Vec<Out>) {
        let at = now + RDV_LATENCY;
        for o in outs {
            let epoch = self.epoch;
            let host = |c| {
                self.host
                    .iter()
                    .find(|(_, h, e)| *h == c && *e == epoch)
                    .map(|(r, ..)| *r)
            };
            match o {
                Out::Send(c, msg) => match host(c) {
                    Some(r) => self.to_host.push_back((at, r, ToHost::Text(to_json(&msg)))),
                    None => self.to_guest.push_back((at, c, epoch, msg)),
                },
                Out::Close(c, _) => {
                    if let Some(r) = host(c) {
                        self.to_host.push_back((at, r, ToHost::Close));
                    }
                }
            }
        }
    }

    /// The Worker's hello: no STUN port of its own, a STUN URL instead.
    fn hello(&self, nonce: [u8; 32]) -> ServerMsg {
        ServerMsg::Hello {
            nonce: b64(&nonce),
            stun_port: None,
            ice_servers: vec![IceServer {
                urls: vec![format!("stun:{}", self.stun)],
                username: None,
                credential: None,
                expires: None,
            }],
            relay_error: None,
        }
    }
}

/// The host's end of its rendezvous connection, as the production act
/// handler uses it.
struct HostConn<'a> {
    worker: &'a mut Worker,
    now: Duration,
    host_id: String,
}

impl HostConn<'_> {
    fn conn(&self, c: ConnRef) -> Option<(ConnId, u64)> {
        self.worker
            .host
            .iter()
            .find(|(r, ..)| *r == c)
            .map(|(_, h, e)| (*h, *e))
    }
}

impl crate::rendezvous::Conn for HostConn<'_> {
    fn open(&mut self, c: ConnRef) -> Result<(), String> {
        let w = &mut *self.worker;
        w.connects.push(self.now);
        if w.down {
            return Err("connection refused".into());
        }
        let mut nonce = [7u8; 32];
        nonce[..8].copy_from_slice(&self.now.as_nanos().to_le_bytes()[..8]);
        let query = format!("mailbox={}", self.host_id);
        let peer = SocketAddr::new(ip(1), 50_000);
        let at = self.now + RDV_LATENCY;
        match w.mailbox.open_url(ip(1), peer, nonce, &query, ms(self.now)) {
            Ok(id) => {
                w.host.push((c, id, w.epoch));
                let hello = to_json(&w.hello(nonce));
                w.to_host.push_back((at, c, ToHost::Text(hello)));
            }
            Err(r) => {
                w.to_host
                    .push_back((at, c, ToHost::Text(to_json(&r.frame))));
                w.to_host.push_back((at, c, ToHost::Close));
            }
        }
        Ok(())
    }

    fn send(&mut self, c: ConnRef, m: &ClientMsg) -> Result<(), String> {
        if let Some((id, e)) = self.conn(c) {
            let at = self.now + RDV_LATENCY;
            self.worker.to_worker.push_back((at, id, e, to_json(m)));
        }
        Ok(())
    }

    fn ping(&mut self, c: ConnRef) {
        // The runtime answers a ping on a live connection.
        if self.conn(c).is_some_and(|(_, e)| e == self.worker.epoch) {
            let at = self.now + 2 * RDV_LATENCY;
            self.worker.to_host.push_back((at, c, ToHost::Pong));
        }
    }

    fn close(&mut self, c: ConnRef) {
        let w = &mut *self.worker;
        if let Some(i) = w.host.iter().position(|(r, ..)| *r == c) {
            let (_, id, e) = w.host.remove(i);
            if e == w.epoch {
                let outs = w.mailbox.close(id);
                w.deliver(self.now, outs);
            }
        }
        // Frames still on their way to the dropped connection are not read.
        w.to_host.retain(|(_, r, _)| *r != c);
    }
}

/// How a guest's offer through the rendezvous went.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Offered {
    /// Still waiting for the rendezvous's answer.
    Waiting,
    /// The host answered with an SDP (accepted by the guest).
    Answered,
    /// The host refused, or the rendezvous did (`host_offline`, ...).
    Refused(String),
}

/// A guest that offered through the rendezvous.
struct RdvGuest {
    guest: Shared,
    /// Its rendezvous connection, and the rendezvous epoch it is in.
    conn: ConnId,
    epoch: u64,
    seal: GuestSeal,
    state: Offered,
}

/// The host and its guests on one simulated network and rendezvous.
pub(crate) struct World {
    pub(crate) time: SimTime,
    pub(crate) net: SimNetwork,
    pub(crate) clock: SimClock,
    pub(crate) host: Host<SimSocket, SimClock>,
    pub(crate) call: Call<SimClock>,
    cfg: crate::rendezvous::Config,
    reg: Registration<SimClock, Literal>,
    worker: Worker,
    /// What device proofs are signed for: this host's id.
    audience: String,
    seed: u64,
    guests: u8,
    /// Every guest device, stepped each turn.
    all: Vec<Shared>,
    /// The rendezvous's TURN (and STUN) server.
    pub(crate) turn: SimTurn,
    /// How long the relay credentials it grants last.
    pub(crate) turn_ttl: Duration,
    /// New guests cannot reach the host directly, only through its relay.
    pub(crate) behind_nat: bool,
    /// How far time moves each turn.
    pub(crate) step: Duration,
    rdv_guests: Vec<RdvGuest>,
    _library: Library,
}

impl World {
    /// A host with one open room, registered with nothing yet (call
    /// [`World::run`]; registration starts at once).
    pub(crate) fn new(seed: u64) -> Self {
        let library = Library::new(seed);
        let time = SimTime::new();
        let net = SimNetwork::new(time.clone(), seed);
        net.set_default_link(faulty());
        let clock = time.clock(SimClockConfig::default());
        let turn = SimTurn::new(&net, &time, RDV_IP, clock.wall().as_secs());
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
        let secrets = Arc::new(Mutex::new(secrets));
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
        // DTLS retransmits follow the seed (each peer draws its own).
        host.set_crypto(castcorder_transport::sim::seeded_crypto(seed));
        // As the app does, so renewed relay credentials allocate beside the
        // live allocation.
        host.set_spare_socket(net.bind(ip(1)));
        let mut room = Room::new(false);
        room.set_open(true);
        let cfg = crate::rendezvous::Config {
            base: format!("ws://{RDV_IP}"),
            key: crate::rendezvous::host_key(&lib).unwrap(),
            secret: secrets.clone(),
            version: "sim".into(),
            persons: persons.clone(),
            contacts: contacts.clone(),
            health: Default::default(),
        };
        let call = Call::new(
            HostTimeline::new(clock.clone()),
            Rooms {
                library: lib,
                secrets,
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
        call.attach(&mut host);
        let reg = Registration::new(&key, clock.clone(), Literal);
        Self {
            time,
            net,
            clock,
            host,
            call,
            cfg,
            reg,
            worker: Worker::new(turn.addr()),
            audience: key.id().encode(),
            seed,
            guests: 0,
            all: vec![],
            turn,
            turn_ttl: TURN_TTL,
            behind_nat: false,
            step: STEP,
            rdv_guests: vec![],
            _library: library,
        }
    }

    pub(crate) fn now(&self) -> Duration {
        self.time.now()
    }

    /// The rendezvous has the host online.
    pub(crate) fn online(&self) -> bool {
        self.worker.mailbox.is_online(self.cfg.key.id())
    }

    /// When the host opened rendezvous connections.
    pub(crate) fn connects(&self) -> &[Duration] {
        &self.worker.connects
    }

    /// Carry out the registration's acts with the production handler, and
    /// the acts they lead to. The call thread's commands are handled at once.
    fn act(&mut self, acts: Vec<Act>) {
        let now = self.now();
        let Self {
            cfg,
            reg,
            worker,
            call,
            host,
            ..
        } = self;
        let mut conn = HostConn {
            worker,
            now,
            host_id: cfg.key.id().encode(),
        };
        let mut ask = |c: Command| {
            call.command(host, c);
            true
        };
        let mut queue: VecDeque<Act> = acts.into();
        while let Some(a) = queue.pop_front() {
            let more = crate::rendezvous::act(cfg, reg, &mut conn, &mut ask, &mut |_| {}, a);
            queue.extend(more);
        }
    }

    /// One turn: the rendezvous and the host's registration, the call loop,
    /// every guest; then time moves on.
    fn step(&mut self) {
        let now = self.now();
        // Frames that reached the rendezvous.
        while let Some(i) = self.worker.to_worker.iter().position(|f| f.0 <= now) {
            let (_, c, e, text) = self.worker.to_worker.remove(i).expect("due");
            if e != self.worker.epoch {
                continue;
            }
            let mut outs = self.worker.mailbox.receive(c, &text, ms(now));
            if self.worker.mailbox.just_registered(c, &outs).is_some() {
                let username = self.turn.mint(&self.audience, "pw", self.turn_ttl);
                let expires = username.split(':').next().and_then(|e| e.parse().ok());
                let grant = IceServer {
                    urls: vec![format!("turn:{}", self.turn.addr())],
                    username: Some(username),
                    credential: Some("pw".into()),
                    expires,
                };
                fill_registered(&mut outs, c, Ok(grant));
            }
            self.worker.deliver(now, outs);
        }
        // Frames that reached the host.
        while self.worker.to_host.front().is_some_and(|f| f.0 <= now) {
            let (_, c, f) = self.worker.to_host.pop_front().expect("due");
            let acts = match f {
                ToHost::Text(t) => self.reg.text(c, &t),
                ToHost::Pong => {
                    self.reg.heard(c);
                    vec![]
                }
                ToHost::Close => {
                    self.worker.host.retain(|(r, ..)| *r != c);
                    self.reg.closed(c, "closed by the rendezvous")
                }
            };
            self.act(acts);
        }
        let acts = self.reg.poll();
        self.act(acts);
        // Frames that reached guests.
        while let Some(i) = self.worker.to_guest.iter().position(|f| f.0 <= now) {
            let (_, c, e, msg) = self.worker.to_guest.remove(i).expect("due");
            self.guest_heard(c, e, msg);
        }
        self.call.step(&mut self.host);
        for g in &self.all {
            g.borrow_mut().step();
        }
        self.turn.step();
        self.time.advance(self.step);
    }

    /// A guest's connection heard from the rendezvous.
    fn guest_heard(&mut self, c: ConnId, epoch: u64, msg: ServerMsg) {
        let Some(g) = self
            .rdv_guests
            .iter_mut()
            .find(|g| g.conn == c && g.epoch == epoch)
        else {
            return;
        };
        g.state = match msg {
            ServerMsg::Answer { sealed } => {
                let plain = unb64(&sealed)
                    .and_then(|s| g.seal.open_reply(&s).ok())
                    .and_then(|p| from_json::<AnswerPlain>(std::str::from_utf8(&p).ok()?));
                match plain {
                    Some(AnswerPlain::Sdp(sdp)) => {
                        g.guest.borrow_mut().accept_answer(&sdp);
                        Offered::Answered
                    }
                    Some(AnswerPlain::Rejected(why)) => Offered::Refused(why),
                    other => Offered::Refused(format!("unexpected answer {other:?}")),
                }
            }
            ServerMsg::Error { code, message } => Offered::Refused(format!("{code}: {message}")),
            _ => return,
        };
    }

    /// Step until `done` or `limit` of simulated time has passed.
    pub(crate) fn run_until(
        &mut self,
        limit: Duration,
        what: &str,
        mut done: impl FnMut(&mut Self) -> bool,
    ) {
        let end = self.now() + limit;
        while !done(self) {
            assert!(self.now() < end, "{what} within {limit:?}");
            self.step();
        }
    }

    /// Step for `d` of simulated time.
    pub(crate) fn run_for(&mut self, d: Duration) {
        let until = self.now() + d;
        self.run_until(d + self.step, "time passes", |w| w.now() >= until);
    }

    fn command<T>(&mut self, make: impl FnOnce(mpsc::Sender<T>) -> Command) -> T {
        let (tx, rx) = mpsc::channel();
        self.call.command(&mut self.host, make(tx));
        rx.try_recv()
            .expect("the call loop answers a command at once")
    }

    pub(crate) fn live(&mut self) -> LiveStatus {
        self.command(|reply| Command::Live { reply })
    }

    /// A new guest device on its own address, and its first offer. It is
    /// stepped with the world from now on.
    fn new_guest(&mut self) -> (Shared, String) {
        self.guests += 1;
        let gip = ip(self.guests + 1);
        if self.behind_nat {
            self.net.partition(ip(1), gip);
        }
        let (g, offer) = Guest::with_crypto(
            self.net.bind(gip),
            self.time.clock(SimClockConfig::default()),
            castcorder_transport::sim::seeded_crypto(self.seed ^ (u64::from(self.guests) << 56)),
        );
        let g = Rc::new(RefCell::new(g));
        self.all.push(g.clone());
        (g, offer)
    }

    /// A device proof by key byte `key` over `sdp`, for this host.
    fn proof(&self, key: u8, sdp: &str) -> identity::DeviceProof {
        let now_ms = self.clock.wall().as_millis() as u64;
        identity::sign_offer(&[key; 32], &self.audience, None, now_ms, sdp)
    }

    /// A new guest device (key byte `key`) offers on the LAN path, as the
    /// host's listener passes it on: the guest and the host's answer.
    pub(crate) fn offer(&mut self, key: u8) -> (Shared, Result<String, String>) {
        let (guest, offer) = self.new_guest();
        let proof = self.proof(key, &offer);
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
        (guest, answer)
    }

    /// A new guest device (key byte `key`) opens the call link: it connects
    /// to the host's mailbox and sends its offer, sealed to the host key.
    /// Step the world to see how it went ([`World::offered`]).
    pub(crate) fn offer_via_rendezvous(&mut self, key: u8) -> Shared {
        let (guest, sdp) = self.new_guest();
        let secret = self.cfg.secrets().rooms[ROOM].encode();
        let plain: OfferPlain = serde_json::from_value(serde_json::json!({
            "secret": secret,
            "name": format!("g{key}"),
            "sdp": sdp,
            "proof": serde_json::from_str::<serde_json::Value>(
                &to_json(&self.proof(key, &sdp))
            ).unwrap(),
        }))
        .unwrap();
        let eph = mix(self.seed ^ u64::from(key)).to_le_bytes().repeat(4);
        let (sealed, seal) = GuestSeal::seal(
            &self.cfg.key.id(),
            eph.try_into().unwrap(),
            to_json(&plain).as_bytes(),
        )
        .unwrap();
        let now = self.now();
        let gip = ip(self.guests + 1);
        let query = format!("mailbox={}", self.audience);
        let conn = self
            .worker
            .mailbox
            .open_url(gip, SocketAddr::new(gip, 50_001), [9; 32], &query, ms(now))
            .expect("the guest connects to the rendezvous");
        let frame = to_json(&ClientMsg::Offer {
            to: self.audience.clone(),
            sealed: b64(&sealed),
        });
        let epoch = self.worker.epoch;
        self.worker
            .to_worker
            .push_back((now + RDV_LATENCY, conn, epoch, frame));
        self.rdv_guests.push(RdvGuest {
            guest: guest.clone(),
            conn,
            epoch,
            seal,
            state: Offered::Waiting,
        });
        guest
    }

    /// How the offer of the guest made by [`World::offer_via_rendezvous`] went.
    pub(crate) fn offered(&self, guest: &Shared) -> Offered {
        self.rdv_guests
            .iter()
            .find(|g| Rc::ptr_eq(&g.guest, guest))
            .map_or(Offered::Waiting, |g| g.state.clone())
    }

    /// Connect an answered guest and Join: its RPC client, and when (in
    /// simulated time) it was told it joined.
    pub(crate) fn connect_and_join(&mut self, g: &Shared, key: u8) -> (RpcClient<End>, Duration) {
        self.run_until(Duration::from_secs(15), "connected", |_| {
            g.borrow().connected
        });
        self.run_until(Duration::from_secs(15), "channels open", |_| {
            g.borrow().channels_open()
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
        let at = self.now();
        (rpc, at)
    }

    /// Offer on the LAN path, connect and Join.
    pub(crate) fn join(&mut self, key: u8) -> (Shared, RpcClient<End>, Duration) {
        let (g, answer) = self.offer(key);
        g.borrow_mut().accept_answer(&answer.expect("admitted"));
        let (rpc, at) = self.connect_and_join(&g, key);
        (g, rpc, at)
    }

    /// The rendezvous is redeployed: it forgets every connection and closes
    /// none of them.
    pub(crate) fn redeploy(&mut self) {
        self.worker.mailbox = Mailbox::new(Limits::default());
        self.worker.epoch += 1;
    }
}

/// A guest's "control" channel, for its RPC client.
pub(crate) struct End {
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
