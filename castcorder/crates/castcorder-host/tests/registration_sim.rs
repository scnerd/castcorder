//! The host's rendezvous registration (castcorder-host `registration`) in a
//! deterministic simulation against the mailbox core that both rendezvous
//! wrappers run, and that the conformance suite holds to the Worker's
//! behaviour (cast-qscw.2). Simulated time, a seeded nemesis, no sockets.
//!
//! The rendezvous here behaves as the Worker does: it never pings, a ping to
//! a live connection is answered, and a redeploy forgets every connection
//! without closing it (the cast-eb15 failure: the host thought it was still
//! registered and guests got `host_offline` for good).

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use castcorder_host::registration::{
    Act, BACKOFF_MAX, ConnRef, PING_AFTER, READ_TIMEOUT, Registration, Resolve, expiry_of,
};
use castcorder_link::HostKey;
use castcorder_link::wire::{ClientMsg, IceServer, ServerMsg, b64, code, to_json};
use castcorder_mailbox::{ConnId, Limits, Mailbox, Out, fill_registered};
use castcorder_port_clock::{Clock, SimClock, SimClockConfig, SimTime};
use castcorder_transport::TurnServer;

/// One way, host to rendezvous.
const LATENCY: Duration = Duration::from_millis(40);
/// Relay credentials last this long (the Worker's are about 10 minutes).
const TURN_TTL: Duration = Duration::from_secs(600);
const HOST_IP: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
const GUEST_IP: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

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

/// A frame on its way to the host.
#[derive(Debug)]
enum ToHost {
    Text(String),
    Pong,
    Close,
}

/// A splitmix64 generator: the nemesis's only source of chance.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

struct World {
    time: SimTime,
    clock: SimClock,
    key: HostKey,
    host: Registration<SimClock, Literal>,
    /// The rendezvous's memory; a redeploy replaces it.
    mailbox: Mailbox,
    /// Bumped by every redeploy: frames for an older one go nowhere.
    epoch: u64,
    /// The host's connections as the driver holds them (two during a
    /// renewal): its ref, the rendezvous's id and the epoch it was opened in.
    conns: Vec<(ConnRef, ConnId, u64)>,
    to_host: VecDeque<(Duration, ConnRef, ToHost)>,
    to_rendezvous: VecDeque<(Duration, ConnId, u64, String)>,
    /// Connecting fails while set (the rendezvous is down).
    down: bool,
    /// Every frame either way is lost while set; connections stay open.
    partitioned: bool,
    /// Relay servers the host was given, with their expiry (unix seconds).
    turns: Vec<(Duration, Option<u64>)>,
    connects: Vec<Duration>,
    /// Answers guests received to offers, by guest connection.
    guest: Option<(ConnId, u64)>,
    guest_got: Vec<ServerMsg>,
    /// Gates the host last sent.
    gates_sent: Vec<Vec<String>>,
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("millis fit")
}

impl World {
    fn new(seed: u64) -> Self {
        let time = SimTime::new();
        let clock = time.clock(SimClockConfig::default());
        let mut s = [0u8; 32];
        s[..8].copy_from_slice(&seed.to_le_bytes());
        s[8] = 1;
        let key = HostKey::from_secret(s);
        let host = Registration::new(&key, clock.clone(), Literal);
        Self {
            time,
            clock,
            key,
            host,
            mailbox: Mailbox::new(Limits::default()),
            epoch: 0,
            conns: vec![],
            to_host: VecDeque::new(),
            to_rendezvous: VecDeque::new(),
            down: false,
            partitioned: false,
            turns: vec![],
            connects: vec![],
            guest: None,
            guest_got: vec![],
            gates_sent: vec![],
        }
    }

    fn now(&self) -> Duration {
        self.time.now()
    }

    /// The rendezvous has the host online.
    fn online(&self) -> bool {
        self.mailbox.is_online(self.key.id())
    }

    /// The Worker's hello: no STUN port of its own, a STUN URL instead.
    fn hello(&self, nonce: [u8; 32]) -> ServerMsg {
        ServerMsg::Hello {
            nonce: b64(&nonce),
            stun_port: None,
            ice_servers: vec![IceServer {
                urls: vec!["stun:192.0.2.10:3478".into()],
                username: None,
                credential: None,
                expires: None,
            }],
            relay_error: None,
        }
    }

    fn turn_grant(&self) -> IceServer {
        let expires = self.clock.wall().as_secs() + TURN_TTL.as_secs();
        IceServer {
            urls: vec!["turn:192.0.2.10:3478".into()],
            username: Some(format!("{expires}:{}", self.key.id().encode())),
            credential: Some("pw".into()),
            expires: Some(expires),
        }
    }

    fn nonce(&self) -> [u8; 32] {
        let mut n = [7u8; 32];
        n[..8].copy_from_slice(&self.now().as_nanos().to_le_bytes()[..8]);
        n
    }

    /// The connection `c` as the rendezvous knows it, if open.
    fn conn(&self, c: ConnRef) -> Option<(ConnId, u64)> {
        self.conns
            .iter()
            .find(|(r, ..)| *r == c)
            .map(|(_, id, e)| (*id, *e))
    }

    /// The host's ref for the rendezvous's connection `id`, in this epoch.
    fn host_ref(&self, id: ConnId) -> Option<ConnRef> {
        self.conns
            .iter()
            .find(|(_, h, e)| *h == id && *e == self.epoch)
            .map(|(r, ..)| *r)
    }

    /// Carry out the host's acts, and the acts they lead to.
    fn act(&mut self, acts: Vec<Act>) {
        let mut queue: VecDeque<Act> = acts.into();
        while let Some(act) = queue.pop_front() {
            let more = match act {
                Act::Connect(c) => {
                    self.connects.push(self.now());
                    if self.down || self.partitioned {
                        self.host.closed(c, "connection refused")
                    } else {
                        let nonce = self.nonce();
                        let query = format!("mailbox={}", self.key.id().encode());
                        let peer = SocketAddr::new(HOST_IP, 50_000);
                        match self
                            .mailbox
                            .open_url(HOST_IP, peer, nonce, &query, ms(self.now()))
                        {
                            Ok(id) => {
                                self.conns.push((c, id, self.epoch));
                                let hello = to_json(&self.hello(nonce));
                                self.send_host(c, ToHost::Text(hello));
                                self.host.opened(c)
                            }
                            Err(r) => {
                                self.send_host(c, ToHost::Text(to_json(&r.frame)));
                                self.send_host(c, ToHost::Close);
                                self.host.opened(c)
                            }
                        }
                    }
                }
                Act::Send(c, m) => {
                    if let ClientMsg::RelayGates { gates } = &m {
                        self.gates_sent.push(gates.clone());
                    }
                    if let Some((id, e)) = self.conn(c)
                        && !self.partitioned
                    {
                        let at = self.now() + LATENCY;
                        self.to_rendezvous.push_back((at, id, e, to_json(&m)));
                    }
                    vec![]
                }
                Act::Ping(c) => {
                    // The runtime answers a ping on a live connection.
                    if self.conn(c).is_some_and(|(_, e)| e == self.epoch) && !self.partitioned {
                        let at = self.now() + 2 * LATENCY;
                        self.to_host.push_back((at, c, ToHost::Pong));
                    }
                    vec![]
                }
                Act::Close(c) => {
                    if let Some(i) = self.conns.iter().position(|(r, ..)| *r == c) {
                        let (_, id, e) = self.conns.remove(i);
                        // A close sent into a partition never arrives.
                        if e == self.epoch && !self.partitioned {
                            let outs = self.mailbox.close(id);
                            self.deliver(outs);
                        }
                    }
                    // Frames still on their way to the dropped connection
                    // are not read.
                    self.to_host.retain(|(_, r, _)| *r != c);
                    vec![]
                }
                Act::Registered(_) => self.host.gates(vec!["gate-a".into()]),
                Act::Unregistered | Act::Stun(_) => vec![],
                Act::Turn(server) => {
                    let expiry = server
                        .username
                        .split(':')
                        .next()
                        .and_then(|e| e.parse().ok());
                    self.turns.push((self.now(), expiry));
                    vec![]
                }
                Act::CheckGates => self.host.gates(vec!["gate-a".into()]),
                Act::Offer { from, sealed } => {
                    self.host.answer(from, format!("answer to {sealed}"))
                }
            };
            queue.extend(more);
        }
    }

    fn send_host(&mut self, c: ConnRef, f: ToHost) {
        if !self.partitioned {
            self.to_host.push_back((self.now() + LATENCY, c, f));
        }
    }

    /// Hand the mailbox's output to the connections it names.
    fn deliver(&mut self, outs: Vec<Out>) {
        for o in outs {
            match o {
                Out::Send(c, msg) if self.host_ref(c).is_some() => {
                    let r = self.host_ref(c).expect("checked");
                    self.send_host(r, ToHost::Text(to_json(&msg)));
                }
                Out::Close(c, _) if self.host_ref(c).is_some() => {
                    let r = self.host_ref(c).expect("checked");
                    self.send_host(r, ToHost::Close);
                }
                Out::Send(c, msg) if self.guest.is_some_and(|(g, e)| g == c && e == self.epoch) => {
                    self.guest_got.push(msg);
                }
                _ => {}
            }
        }
    }

    /// A guest offers to the host, through the rendezvous, now.
    fn guest_offers(&mut self) {
        let query = format!("mailbox={}", self.key.id().encode());
        let peer = SocketAddr::new(GUEST_IP, 50_001);
        let c = self
            .mailbox
            .open_url(GUEST_IP, peer, [9; 32], &query, ms(self.now()))
            .expect("guest connects");
        self.guest = Some((c, self.epoch));
        let offer = to_json(&ClientMsg::Offer {
            to: self.key.id().encode(),
            sealed: "offer".into(),
        });
        let outs = self.mailbox.receive(c, &offer, ms(self.now()));
        self.deliver(outs);
    }

    /// The rendezvous is redeployed: it forgets every connection and closes
    /// none of them.
    fn redeploy(&mut self) {
        self.mailbox = Mailbox::new(Limits::default());
        self.epoch += 1;
        self.guest = None;
    }

    /// The next moment anything happens.
    fn next_event(&self) -> Option<Duration> {
        let a = self.host.wake_at();
        let b = self.to_host.front().map(|f| f.0);
        let c = self.to_rendezvous.iter().map(|f| f.0).min();
        [a, b, c].into_iter().flatten().min()
    }

    /// Run until `until`, event by event.
    fn run_until(&mut self, until: Duration) {
        loop {
            let now = self.now();
            // Whatever was due now has been handled: the next event is later.
            let next = self
                .next_event()
                .map_or(until, |n| n.max(now + Duration::from_millis(1)));
            if next > until {
                self.time.advance(until - now);
                return;
            }
            self.time.advance(next - now);
            self.step();
            if next == until {
                return;
            }
        }
    }

    /// Everything due now.
    fn step(&mut self) {
        let now = self.now();
        while self.to_rendezvous.iter().any(|f| f.0 <= now) {
            let i = self
                .to_rendezvous
                .iter()
                .position(|f| f.0 <= now)
                .expect("due");
            let (_, c, e, text) = self.to_rendezvous.remove(i).expect("due");
            if e != self.epoch {
                continue;
            }
            let mut outs = self.mailbox.receive(c, &text, ms(now));
            if self.mailbox.just_registered(c, &outs).is_some() {
                let grant = self.turn_grant();
                fill_registered(&mut outs, c, Ok(grant));
            }
            self.deliver(outs);
        }
        while self.to_host.front().is_some_and(|f| f.0 <= now) {
            let (_, c, f) = self.to_host.pop_front().expect("due");
            let acts = match f {
                ToHost::Text(t) => self.host.text(c, &t),
                ToHost::Pong => {
                    self.host.heard(c);
                    vec![]
                }
                ToHost::Close => {
                    self.conns.retain(|(r, ..)| *r != c);
                    self.host.closed(c, "closed by the rendezvous")
                }
            };
            self.act(acts);
        }
        let acts = self.host.poll();
        self.act(acts);
    }
}

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

#[test]
fn the_host_registers_sends_its_gates_and_answers_an_offer() {
    let mut w = World::new(1);
    w.run_until(secs(1));
    assert!(w.online(), "registered within a second");
    assert!(w.host.is_registered());
    assert_eq!(w.gates_sent, vec![vec!["gate-a".to_string()]]);
    assert_eq!(w.turns.len(), 1, "relay credentials from registered");
    w.guest_offers();
    w.run_until(secs(2));
    assert!(
        w.guest_got
            .iter()
            .any(|m| matches!(m, ServerMsg::Answer { sealed } if sealed == "answer to offer")),
        "the guest got the host's answer: {:?}",
        w.guest_got
    );
}

#[test]
fn a_quiet_rendezvous_is_pinged_and_the_host_stays_registered() {
    let mut w = World::new(2);
    // The Worker never speaks unprompted; renewal is ten minutes away.
    w.run_until(secs(300));
    assert!(w.online());
    assert_eq!(w.connects.len(), 1, "one connection held for five minutes");
}

/// cast-eb15: a redeployed rendezvous forgets the host without closing its
/// connection. The host must notice within the ping and the read timeout,
/// and register again.
#[test]
fn a_redeploy_that_closes_nothing_is_noticed_and_the_host_registers_again() {
    let mut w = World::new(3);
    w.run_until(secs(30));
    assert!(w.online());
    w.redeploy();
    let at = w.now();
    assert!(!w.online());
    w.guest_offers();
    assert!(
        w.guest_got
            .iter()
            .any(|m| matches!(m, ServerMsg::Error { code: c, .. } if c == code::HOST_OFFLINE)),
        "a guest meanwhile is told the host is offline"
    );
    let bound = at + READ_TIMEOUT + secs(2);
    while w.now() < bound && !w.online() {
        let t = w.now() + Duration::from_millis(100);
        w.run_until(t);
    }
    assert!(
        w.online(),
        "registered again within {READ_TIMEOUT:?} and a backoff of the redeploy"
    );
    assert!(
        w.now() >= at + PING_AFTER,
        "it waited for the ping to go unanswered"
    );
    w.guest_offers();
    w.run_until(w.now() + secs(1));
    assert!(
        w.guest_got
            .iter()
            .any(|m| matches!(m, ServerMsg::Answer { .. })),
        "a guest after it gets an answer"
    );
}

/// Renewal is make-before-break (cast-ttbj): the host is online at the
/// rendezvous at every moment of an hour of renewals, and the old
/// connection is closed once replaced.
#[test]
fn relay_credentials_are_renewed_before_they_expire() {
    let mut w = World::new(4);
    w.run_until(secs(1));
    while w.now() < secs(3600) {
        let t = w.now() + Duration::from_millis(20);
        w.run_until(t);
        assert!(w.online(), "online at {:?}", w.now());
        assert!(w.conns.len() <= 2, "at most the old and the new connection");
    }
    assert_eq!(w.conns.len(), 1, "replaced connections are closed");
    assert!(
        w.turns.len() >= 6,
        "renewed about every 8 minutes: {:?}",
        w.turns
    );
    let start = SimClockConfig::DEFAULT_WALL_START.as_secs();
    for pair in w.turns.windows(2) {
        let (got_next, _) = pair[1];
        let expiry = pair[0].1.expect("coturn usernames carry the expiry");
        assert!(
            start + got_next.as_secs() < expiry,
            "fresh credentials at {got_next:?} came before the old ones expired at {expiry}"
        );
    }
}

/// A renewal whose new connection cannot be opened keeps the registered
/// one: the host stays online, and renews once the rendezvous takes
/// connections again.
#[test]
fn a_failed_renewal_keeps_the_registered_connection() {
    let mut w = World::new(6);
    w.run_until(secs(1));
    let renewed = w.turns.len();
    // New connections are refused from just before the first renewal (480 s)
    // for a minute; the open one is untouched.
    w.run_until(secs(470));
    w.down = true;
    while w.now() < secs(540) {
        let t = w.now() + Duration::from_millis(100);
        w.run_until(t);
        assert!(w.online(), "online at {:?}", w.now());
        assert!(w.host.is_registered());
    }
    assert!(
        w.connects.len() > 2,
        "renewal was tried while the rendezvous refused: {:?}",
        w.connects
    );
    w.down = false;
    w.run_until(secs(600));
    assert!(w.online());
    assert!(w.turns.len() > renewed, "renewed once it could connect");
    assert_eq!(w.conns.len(), 1);
}

#[test]
fn a_rendezvous_that_is_down_is_retried_with_backoff_and_rejoined() {
    let mut w = World::new(5);
    w.run_until(secs(10));
    w.down = true;
    w.redeploy();
    w.run_until(secs(600));
    let tries = w.connects.iter().filter(|t| **t > secs(10)).count();
    assert!(
        tries <= 30,
        "backed off rather than spun: {tries} connects in ten minutes"
    );
    w.down = false;
    let back = w.now();
    w.run_until(back + READ_TIMEOUT + BACKOFF_MAX + secs(2));
    assert!(w.online(), "registered again once the rendezvous was back");
}

/// Seeded faults over two simulated hours: redeploys, outages and
/// partitions. Whatever happens, the host never believes it is registered
/// for long while the rendezvous does not have it, and it is back soon after
/// every fault ends.
#[test]
fn under_seeded_faults_the_host_is_never_registered_only_in_its_own_mind() {
    for seed in 0..8u64 {
        let mut w = World::new(100 + seed);
        let mut rng = Rng(seed);
        let end = secs(7200);
        let mut stale_since: Option<Duration> = None;
        let mut offline_since: Option<Duration> = None;
        let mut fault_ends = secs(0);
        while w.now() < end {
            let step = Duration::from_millis(250);
            let t = w.now() + step;
            w.run_until(t);
            // The nemesis: about one fault every five minutes.
            if w.now() >= fault_ends && rng.below(1200) == 0 {
                let len = secs(1 + rng.below(90));
                match rng.below(3) {
                    0 => w.redeploy(),
                    1 => {
                        w.redeploy();
                        w.down = true;
                    }
                    _ => w.partitioned = true,
                }
                fault_ends = w.now() + len;
            }
            if (w.down || w.partitioned) && w.now() >= fault_ends {
                w.down = false;
                w.partitioned = false;
            }
            // In its own mind only: registered, but not online at the
            // rendezvous (a partition hides the host's own frames, so the
            // rendezvous may still have it; that is not this).
            if w.host.is_registered() && !w.online() {
                let since = *stale_since.get_or_insert(w.now());
                assert!(
                    w.now() - since <= READ_TIMEOUT + secs(1),
                    "seed {seed}: registered only in its own mind since {since:?}, now {:?}",
                    w.now()
                );
            } else {
                stale_since = None;
            }
            // Back soon after every fault, and never offline otherwise:
            // renewing relay credentials registers a new connection before
            // the old one closes (cast-ttbj).
            if w.online() {
                offline_since = None;
            } else {
                offline_since.get_or_insert(w.now());
            }
            if !w.down
                && !w.partitioned
                && w.now() > fault_ends + READ_TIMEOUT + BACKOFF_MAX + secs(5)
                && let Some(since) = offline_since
            {
                assert!(
                    w.now() - since <= Duration::ZERO,
                    "seed {seed}: offline since {since:?} at {:?}, the last fault ended at {fault_ends:?}",
                    w.now()
                );
            }
        }
    }
}
