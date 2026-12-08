//! The host's TURN relay on `SimNetwork`: a small but real TURN server
//! (turn-server-proto, the server half of the client the host uses, with real
//! relayed sockets on the simulated network) between the host and guests that
//! cannot reach the host directly. Proves allocation, permissions, relayed
//! media both ways, and that the allocation and permissions are refreshed so a
//! call outlives their lifetimes.

mod support;
#[path = "support/turn.rs"]
mod turn;

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use castcorder_port_clock::{SimClock, SimClockConfig, SimTime};
use castcorder_port_net::{DatagramSocket, LinkConfig, SimNetwork, SimSocket};
use castcorder_transport::{GuestId, Host, HostConfig, HostEvent, TurnServer};
use str0m::media::MediaKind;
use support::TestGuest;
use turn::SimTurn;

const SEED: u64 = 0x7e1a_7e1a;
const USER: &str = "1900000000:host";
const PASS: &str = "relay-pass";

fn ip(n: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))
}

const TURN_IP: u8 = 100;

/// Unix time at simulated time zero, for the expiry in minted usernames.
const SIM_UNIX0: u64 = 1_800_000_000;

type Guest = TestGuest<SimSocket, SimClock>;

struct World {
    time: SimTime,
    net: SimNetwork,
    turn: SimTurn,
    host: Host<SimSocket, SimClock>,
    guests: Vec<(GuestId, Guest)>,
    events: Vec<HostEvent>,
    step: Duration,
    /// Credential lifetime and when to ask for fresh ones.
    renew: Option<(Duration, Duration)>,
}

/// The relay tests' server: on `ip(TURN_IP)`, with the never-expiring user.
fn sim_turn(net: &SimNetwork, time: &SimTime) -> SimTurn {
    let mut t = SimTurn::new(net, time, ip(TURN_IP), SIM_UNIX0);
    t.add_user(USER, PASS);
    t
}

/// Credentials in the rendezvous's shape (`expiry:host`), valid for `ttl` from now.
fn mint(turn: &mut SimTurn, ttl: Duration) -> TurnServer {
    TurnServer {
        addr: turn.addr(),
        username: turn.mint("host", PASS, ttl),
        password: PASS.into(),
        alternates: vec![],
    }
}

impl World {
    fn new() -> Self {
        Self::build(None, false)
    }

    /// A host whose TURN credentials last `ttl` (and which renews them at 80%
    /// of their life when `renew`), against a TURN server that refuses expired
    /// usernames, with a spare socket for the renewed allocation.
    fn expiring(ttl: Duration, renew: bool) -> Self {
        Self::build(Some(ttl), renew)
    }

    fn build(ttl: Option<Duration>, renew: bool) -> Self {
        let time = SimTime::new();
        let net = SimNetwork::new(time.clone(), SEED);
        net.set_default_link(LinkConfig {
            latency: Duration::from_millis(5),
            jitter: Duration::ZERO,
            loss_per_million: 0,
        });
        let turn = sim_turn(&net, &time);
        let mut host = Host::new(
            net.bind(ip(1)),
            time.clock(SimClockConfig::default()),
            HostConfig {
                relay_only: true,
                ..HostConfig::default()
            },
        );
        let mut turn = turn;
        let creds = match ttl {
            Some(ttl) => mint(&mut turn, ttl),
            None => TurnServer {
                addr: turn.addr(),
                username: USER.into(),
                password: PASS.into(),
                alternates: vec![],
            },
        };
        host.set_turn_server(Some(creds));
        if ttl.is_some() {
            host.set_spare_socket(net.bind(ip(1)));
        }
        Self {
            renew: ttl.filter(|_| renew).map(|ttl| (ttl, ttl * 4 / 5)),
            time,
            net,
            turn,
            host,
            guests: vec![],
            events: vec![],
            step: Duration::from_millis(2),
        }
    }

    fn step(&mut self) {
        if let Some((ttl, next)) = self.renew
            && self.time.now() >= next
        {
            let creds = mint(&mut self.turn, ttl);
            self.host.set_turn_server(Some(creds));
            self.renew = Some((ttl, self.time.now() + ttl * 4 / 5));
        }
        self.host.poll();
        while let Some(e) = self.host.next_event() {
            self.events.push(e);
        }
        self.turn.step();
        for (_, g) in &mut self.guests {
            g.step();
        }
        self.time.advance(self.step);
    }

    fn run_until(&mut self, max: Duration, mut done: impl FnMut(&mut World) -> bool) {
        let end = self.time.now() + max;
        while !done(self) {
            assert!(self.time.now() < end, "condition not met within {max:?}");
            self.step();
        }
    }

    fn run_for(&mut self, d: Duration) {
        let end = self.time.now() + d;
        while self.time.now() < end {
            self.step();
        }
    }

    /// A guest that can reach the TURN server but never the host directly.
    fn join(&mut self, device: &str) {
        let n = self.guests.len() as u8 + 2;
        self.net.partition(ip(1), ip(n));
        let (mut g, offer) = Guest::new(
            self.net.bind(ip(n)),
            self.time.clock(SimClockConfig::default()),
        );
        let (id, answer) = self.host.accept(device, &offer).unwrap();
        let relayed = self.host.relayed().unwrap().to_string();
        assert!(
            answer.contains(&relayed.replace(':', " ")) && answer.contains("typ relay"),
            "the answer offers the relayed candidate {relayed}"
        );
        assert!(
            !answer.contains("typ host"),
            "relay only: no host candidate is offered"
        );
        g.accept_answer(&answer);
        self.guests.push((id, g));
    }

    fn g(&mut self, i: usize) -> &mut Guest {
        &mut self.guests[i].1
    }

    /// One 20 ms frame from each guest, tagged with `round`.
    fn exchange_audio(&mut self, round: u32) {
        for i in 0..self.guests.len() {
            let frame = format!("opus-{i}-{round}").into_bytes();
            self.g(i).send_audio(&frame);
        }
    }
}

#[test]
fn guests_reach_a_relay_only_host_through_turn_and_the_allocation_is_refreshed() {
    init_log();
    let mut w = World::new();
    // Accepting before the allocation exists is refused in relay-only mode.
    let (_, offer) = Guest::new(w.net.bind(ip(50)), w.time.clock(SimClockConfig::default()));
    assert!(w.host.accept("early", &offer).is_err());

    w.run_until(Duration::from_secs(5), |w| w.host.relayed().is_some());
    let relayed = w.host.relayed().unwrap();
    assert_eq!(
        relayed.ip(),
        ip(TURN_IP),
        "the relayed address is on the TURN server"
    );
    assert!(w.turn.allocates >= 1);
    assert_eq!(w.host.relay_stats().allocations, 1);

    w.join("A");
    w.join("B");
    w.run_until(Duration::from_secs(15), |w| {
        let (a, b) = (w.guests[0].0, w.guests[1].0);
        w.host.stats(a).unwrap().tracks_out_open == 2
            && w.host.stats(b).unwrap().tracks_out_open == 2
            && w.g(0).channels_open()
            && w.g(1).channels_open()
    });
    let stats = w.host.relay_stats();
    assert_eq!(stats.permissions, 2, "one permission per guest address");
    assert!(stats.sent > 0 && stats.received > 0, "{stats:?}");
    assert!(w.turn.relayed_datagrams > 0);
    // Both connections are told to go through the relay (cast-9ok).
    w.run_until(Duration::from_secs(3), |w| {
        let (a, b) = (w.guests[0].0, w.guests[1].0);
        w.host.stats(a).unwrap().relayed.is_some() && w.host.stats(b).unwrap().relayed.is_some()
    });
    for (id, _) in &w.guests {
        assert_eq!(w.host.stats(*id).unwrap().relayed, Some(true));
    }

    for round in 0..25 {
        w.exchange_audio(round);
        w.run_for(Duration::from_millis(20));
    }
    w.run_for(Duration::from_millis(200));
    let at_b = w.g(1).received_from("A-", MediaKind::Audio).len();
    assert_eq!(at_b, 25, "B hears A through the relay");

    // Outlive the allocation (30 min here) and permission (5 min) lifetimes with
    // the call running; coarser steps keep this fast.
    w.step = Duration::from_millis(20);
    let refreshes = w.turn.refreshes;
    let permission_requests = w.turn.permission_requests;
    w.run_for(Duration::from_secs(31 * 60));
    assert!(
        w.turn.refreshes > refreshes,
        "the host refreshed its allocation"
    );
    assert!(
        w.turn.permission_requests >= permission_requests + 2,
        "the host refreshed its permissions"
    );
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, HostEvent::GuestGone { .. })),
        "no guest dropped: {:?}",
        w.events
    );
    assert_eq!(w.host.relay_stats().failures, 0);
    assert_eq!(w.host.relayed(), Some(relayed));

    w.step = Duration::from_millis(2);
    let before = w.g(0).received_from("B-", MediaKind::Audio).len();
    for round in 100..110 {
        w.exchange_audio(round);
        w.run_for(Duration::from_millis(20));
    }
    w.run_for(Duration::from_millis(200));
    assert_eq!(
        w.g(0).received_from("B-", MediaKind::Audio).len(),
        before + 10,
        "A still hears B after the refreshes"
    );
}

#[test]
fn wrong_credentials_fail_and_are_retried() {
    init_log();
    let time = SimTime::new();
    let net = SimNetwork::new(time.clone(), SEED);
    let mut turn = sim_turn(&net, &time);
    let mut host = Host::new(
        net.bind(ip(1)),
        time.clock(SimClockConfig::default()),
        HostConfig::default(),
    );
    host.set_turn_server(Some(TurnServer {
        addr: turn.addr(),
        username: USER.into(),
        password: "wrong".into(),
        alternates: vec![],
    }));
    let end = time.now() + Duration::from_secs(100);
    while time.now() < end {
        host.poll();
        turn.step();
        time.advance(Duration::from_millis(10));
    }
    assert!(host.relayed().is_none());
    let stats = host.relay_stats();
    assert!(stats.failures >= 2, "failed and retried: {stats:?}");
    assert_eq!(stats.allocations, 0);
    // The server's refusal is kept with its code (the allocation times out
    // on it: an unauthenticated 401 cannot end it), so it is never silent.
    let why = stats.last_error.unwrap_or_default();
    assert!(
        why.contains("allocate 401 Unauthorized"),
        "last error: {why}"
    );
}

#[test]
fn a_server_that_never_answers_times_out_and_is_retried() {
    init_log();
    let time = SimTime::new();
    let net = SimNetwork::new(time.clone(), SEED);
    // Bound and never read: requests to it vanish.
    let silent = net.bind(ip(TURN_IP));
    let mut host = Host::new(
        net.bind(ip(1)),
        time.clock(SimClockConfig::default()),
        HostConfig::default(),
    );
    host.set_turn_server(Some(TurnServer {
        addr: silent.local_addr(),
        username: USER.into(),
        password: PASS.into(),
        alternates: vec![],
    }));
    // Two attempts time out; the third has not started.
    let end = time.now() + castcorder_transport::ALLOCATE_TIMEOUT * 2 + Duration::from_secs(7);
    while time.now() < end {
        host.poll();
        time.advance(Duration::from_millis(10));
    }
    let stats = host.relay_stats();
    assert!(host.relayed().is_none());
    assert!(stats.timeouts >= 2, "timed out and retried: {stats:?}");
    assert_eq!(stats.failures, stats.timeouts, "{stats:?}");
    let why = stats.last_error.unwrap_or_default();
    assert!(why.contains("no answer"), "last error: {why}");
}

/// cast-wtf: from some GitHub runners, Cloudflare TURN's UDP 3478 drops every
/// datagram of a flow while another port of the same server answers it. Here the
/// server's first port is bound and never read; its alternate is a real TURN
/// server on another port of the same address.
#[test]
fn an_unanswered_address_moves_on_to_the_servers_next_address() {
    init_log();
    let time = SimTime::new();
    let net = SimNetwork::new(time.clone(), SEED);
    let silent = net.bind(ip(TURN_IP));
    let mut turn = sim_turn(&net, &time);
    let mut host = Host::new(
        net.bind(ip(1)),
        time.clock(SimClockConfig::default()),
        HostConfig::default(),
    );
    host.set_turn_server(Some(TurnServer {
        addr: silent.local_addr(),
        username: USER.into(),
        password: PASS.into(),
        alternates: vec![turn.addr()],
    }));
    let start = time.now();
    let end = start + castcorder_transport::ALLOCATE_TIMEOUT + Duration::from_secs(2);
    while host.relayed().is_none() {
        assert!(time.now() < end, "no allocation on the alternate address");
        host.poll();
        turn.step();
        time.advance(Duration::from_millis(10));
    }
    // At once after the timeout, not a retry interval later.
    assert!(time.now() - start >= castcorder_transport::ALLOCATE_TIMEOUT);
    let stats = host.relay_stats();
    assert_eq!((stats.timeouts, stats.allocations), (1, 1), "{stats:?}");
    assert_eq!(turn.allocates, 2, "the 401, then the authenticated request");
}

/// cast-sfn: a credential renewal starts on the address that worked, so a path
/// that black-holes the first address does not pay the timeout on every renewal.
#[test]
fn a_renewal_starts_on_the_address_that_worked() {
    init_log();
    let time = SimTime::new();
    let net = SimNetwork::new(time.clone(), SEED);
    let silent = net.bind(ip(TURN_IP));
    let mut turn = sim_turn(&net, &time);
    let mut host = Host::new(
        net.bind(ip(1)),
        time.clock(SimClockConfig::default()),
        HostConfig::default(),
    );
    host.set_spare_socket(net.bind(ip(1)));
    let creds = |turn: &mut SimTurn| TurnServer {
        addr: silent.local_addr(),
        alternates: vec![turn.addr()],
        ..mint(turn, Duration::from_secs(600))
    };
    host.set_turn_server(Some(creds(&mut turn)));
    let end = time.now() + castcorder_transport::ALLOCATE_TIMEOUT + Duration::from_secs(5);
    while host.relayed().is_none() {
        assert!(time.now() < end, "no allocation on the alternate address");
        host.poll();
        turn.step();
        time.advance(Duration::from_millis(10));
    }
    assert_eq!(host.relay_stats().timeouts, 1);
    // Renew: the new allocation is up well before another timeout could pass.
    let renewed_at = time.now();
    host.set_turn_server(Some(creds(&mut turn)));
    while host.relay_stats().allocations < 2 {
        assert!(
            time.now() - renewed_at < Duration::from_secs(3),
            "the renewal did not start on the working address: {:?}",
            host.relay_stats()
        );
        host.poll();
        turn.step();
        time.advance(Duration::from_millis(10));
    }
    assert_eq!(host.relay_stats().timeouts, 1, "no second timeout");
}

/// cast-7bu: a path that drops one socket's flow to the server for good (the
/// only address, here) is retried from the host's other socket, another source
/// port, once the address goes unanswered.
#[test]
fn an_unanswered_server_is_retried_from_a_fresh_source_port() {
    init_log();
    let time = SimTime::new();
    let net = SimNetwork::new(time.clone(), SEED);
    let mut turn = sim_turn(&net, &time);
    let mut host = Host::new(
        net.bind(ip(1)),
        time.clock(SimClockConfig::default()),
        HostConfig::default(),
    );
    // The first socket's flow is dropped; the spare is another flow (the sim
    // partitions by address, so the spare sits on another one).
    net.partition(ip(1), ip(TURN_IP));
    host.set_spare_socket(net.bind(ip(9)));
    host.set_turn_server(Some(TurnServer {
        addr: turn.addr(),
        username: USER.into(),
        password: PASS.into(),
        alternates: vec![],
    }));
    let start = time.now();
    let end = start + castcorder_transport::ALLOCATE_TIMEOUT + Duration::from_secs(3);
    while host.relayed().is_none() {
        assert!(time.now() < end, "no allocation from the fresh port");
        host.poll();
        turn.step();
        time.advance(Duration::from_millis(10));
    }
    // At once after the timeout, not a retry interval later.
    assert!(time.now() - start >= castcorder_transport::ALLOCATE_TIMEOUT);
    let stats = host.relay_stats();
    assert_eq!((stats.timeouts, stats.allocations), (1, 1), "{stats:?}");
}

/// cast-7bu: with a socket factory every retry is a new source port, so a path
/// that drops several flows for good is escaped once one is not dropped.
/// Without a factory the retry only alternates between the two dead sockets
/// (the first and the spare) and never allocates.
#[test]
fn every_turn_retry_can_use_a_fresh_source_port() {
    for with_factory in [false, true] {
        init_log();
        let time = SimTime::new();
        let net = SimNetwork::new(time.clone(), SEED);
        let mut turn = sim_turn(&net, &time);
        let mut host = Host::new(
            net.bind(ip(1)),
            time.clock(SimClockConfig::default()),
            HostConfig::default(),
        );
        // The first socket (10.0.0.1) and the spare (10.0.0.9) are dropped
        // for good; the sim partitions by address, so each fresh socket sits
        // on another one: 10.0.0.10 is dropped too, 10.0.0.11 is not.
        for dead in [1, 9, 10] {
            net.partition(ip(dead), ip(TURN_IP));
        }
        host.set_spare_socket(net.bind(ip(9)));
        if with_factory {
            let net2 = net.clone();
            let mut next = 10;
            host.set_socket_factory(Box::new(move || {
                let s = net2.bind(ip(next));
                next += 1;
                Ok(s)
            }));
        }
        host.set_turn_server(Some(TurnServer {
            addr: turn.addr(),
            username: USER.into(),
            password: PASS.into(),
            alternates: vec![],
        }));
        let start = time.now();
        let end = start + castcorder_transport::ALLOCATE_TIMEOUT * 4;
        while host.relayed().is_none() && time.now() < end {
            host.poll();
            turn.step();
            time.advance(Duration::from_millis(10));
        }
        if with_factory {
            assert!(host.relayed().is_some(), "{:?}", host.relay_stats());
            // The factory replaces the spare: 10.0.0.1 times out, then the first
            // fresh socket (10.0.0.10, dropped too), then 10.0.0.11 allocates.
            assert_eq!(host.relay_stats().timeouts, 2, "{:?}", host.relay_stats());
        } else {
            assert!(host.relayed().is_none(), "two dead sockets cannot allocate");
        }
    }
}

/// RFC 8489 retransmission: an Allocate whose first datagrams are lost is
/// sent again, so a lossy path allocates late rather than timing out.
#[test]
fn lost_allocate_requests_are_retransmitted() {
    init_log();
    let time = SimTime::new();
    let net = SimNetwork::new(time.clone(), SEED);
    let mut turn = sim_turn(&net, &time);
    let mut host = Host::new(
        net.bind(ip(1)),
        time.clock(SimClockConfig::default()),
        HostConfig::default(),
    );
    net.partition(ip(1), ip(TURN_IP));
    host.set_turn_server(Some(TurnServer {
        addr: turn.addr(),
        username: USER.into(),
        password: PASS.into(),
        alternates: vec![],
    }));
    let start = time.now();
    while host.relayed().is_none() {
        if time.now() - start >= Duration::from_secs(2) {
            net.heal(ip(1), ip(TURN_IP));
        }
        assert!(
            time.now() - start < castcorder_transport::ALLOCATE_TIMEOUT,
            "not allocated before the allocation timeout"
        );
        host.poll();
        turn.step();
        time.advance(Duration::from_millis(10));
    }
    let stats = host.relay_stats();
    assert_eq!((stats.timeouts, stats.allocations), (0, 1), "{stats:?}");
    assert_eq!(
        turn.allocates, 2,
        "only the retransmit after the heal arrived"
    );
}

#[allow(dead_code)]
fn init_log() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
}

/// Run a two-guest relayed call for `minutes`, A sending 50 audio frames a
/// second to B, on a TURN server that refuses usernames past their expiry.
/// Returns the world and (frames sent, frames B heard).
fn expiring_call(ttl: Duration, renew: bool, minutes: u64) -> (World, usize, usize) {
    init_log();
    call_for(World::expiring(ttl, renew), minutes, |_| {})
}

/// Join two guests to `w`, then run the call for `minutes` (`setup` runs once
/// the call is up), A sending 50 audio frames a second to B.
fn call_for(mut w: World, minutes: u64, setup: impl FnOnce(&mut World)) -> (World, usize, usize) {
    w.run_until(Duration::from_secs(5), |w| w.host.relayed().is_some());
    w.join("A");
    w.join("B");
    w.run_until(Duration::from_secs(15), |w| {
        let (a, b) = (w.guests[0].0, w.guests[1].0);
        w.host.stats(a).unwrap().tracks_out_open == 2
            && w.host.stats(b).unwrap().tracks_out_open == 2
            && w.g(0).channels_open()
            && w.g(1).channels_open()
    });
    setup(&mut w);
    w.step = Duration::from_millis(20);
    let end = w.time.now() + Duration::from_secs(minutes * 60);
    let mut sent = 0;
    while w.time.now() < end {
        let frame = format!("opus-0-{sent}").into_bytes();
        w.g(0).send_audio(&frame);
        sent += 1;
        w.step();
    }
    w.run_for(Duration::from_millis(500));
    let heard = w.g(1).received_from("A-", MediaKind::Audio).len();
    (w, sent, heard)
}

#[test]
fn the_relay_survives_credential_expiry_by_renewing() {
    // 60 s credentials, renewed at 80% of their life: the call crosses many
    // expiries (and the 5 and 10 minute permission and allocation lifetimes)
    // and keeps relaying, on a new allocation each time.
    let (w, sent, heard) = expiring_call(Duration::from_secs(60), true, 14);
    let stats = w.host.relay_stats();
    assert!(
        stats.allocations >= 14,
        "one allocation per renewal: {stats:?}"
    );
    assert_eq!(stats.failures, 0, "{stats:?}");
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, HostEvent::GuestGone { .. })),
        "no guest dropped: {:?}",
        w.events
    );
    assert!(
        w.host.stats(w.guests[0].0).unwrap().renegotiations >= 14,
        "each switch restarted ICE"
    );
    // Each ICE restart costs a short gap; the rest of the call is heard.
    assert!(
        heard * 100 >= sent * 99,
        "B heard {heard} of {sent} frames across the renewals"
    );
    assert_eq!(
        w.turn.expired_refusals, 0,
        "no request was sent with expired credentials"
    );
    // Media still flows at the end, over the newest allocation.
    assert!(w.turn.relayed_datagrams > 0);
}

#[test]
fn without_renewal_the_relay_is_lost_at_expiry() {
    // The control: the same call and TURN server, but the host never gets new
    // credentials. Refreshes are refused once the username expires, the
    // allocation lapses, and the call stops being heard.
    let (w, sent, heard) = expiring_call(Duration::from_secs(60), false, 14);
    assert!(
        w.turn.expired_refusals > 0,
        "the server refused expired requests"
    );
    assert!(
        heard * 100 < sent * 60,
        "the call is lost after the allocation lapses: heard {heard} of {sent}"
    );
}

#[test]
fn an_idle_allocation_keeps_its_flow_alive_and_is_refreshed() {
    // cast-9tr: a host with an allocation and no call sends nothing on the
    // flow but the Refresh, 29 minutes in. On a path that forgets a flow idle
    // for 2 minutes, that Refresh went unanswered and the allocation closed
    // (Cloudflare, every 30 minutes). The relay's keepalives keep the flow
    // busy: 70 idle minutes cross two Refreshes and the allocation holds.
    let mut w = World::new();
    w.turn.forget_idle = Some(Duration::from_secs(120));
    w.step = Duration::from_millis(50);
    w.run_until(Duration::from_secs(5), |w| w.host.relayed().is_some());
    let relayed = w.host.relayed();
    w.run_for(Duration::from_secs(70 * 60));
    let stats = w.host.relay_stats();
    assert_eq!(w.turn.dropped_idle, 0, "no flow went idle: {stats:?}");
    assert!(w.turn.refreshes >= 2, "refreshed: {}", w.turn.refreshes);
    assert_eq!(stats.failures, 0, "{stats:?}");
    assert_eq!(stats.allocations, 1, "{stats:?}");
    assert_eq!(w.host.relayed(), relayed, "the same allocation throughout");
    assert!(
        stats.keepalives >= 70 * 60 / 15 - 2 && stats.keepalives_answered >= stats.keepalives - 1,
        "keepalives sent and answered: {stats:?}"
    );
}

#[test]
fn a_relay_whose_refresh_is_never_answered_moves_to_a_new_allocation_before_it_lapses() {
    // cast-9h00: Cloudflare never answered the allocation's Refresh, so every
    // allocation closed exactly 30 minutes after it was made and a relayed call
    // lost its path. With a spare socket the host sees the Refresh go
    // unanswered and makes the next allocation beside the live one, switching
    // the guests over while the old one still carries them.
    init_log();
    let (w, sent, heard) = call_for(
        World::expiring(Duration::from_secs(3 * 3600), false),
        45,
        |w| {
            w.turn.drop_refresh = true;
        },
    );
    let stats = w.host.relay_stats();
    assert!(w.turn.refreshes_dropped > 0, "refreshes went unanswered");
    assert!(stats.allocations >= 2, "a second allocation: {stats:?}");
    assert_eq!(stats.failures, 0, "no allocation lapsed: {stats:?}");
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, HostEvent::GuestGone { .. })),
        "no guest dropped: {:?}",
        w.events
    );
    assert!(
        heard * 100 >= sent * 99,
        "B heard {heard} of {sent} frames across the 30 minute mark"
    );
}

#[test]
fn a_relay_that_lapses_offers_guests_its_new_allocation() {
    // cast-9h00: with no spare socket to allocate beside, the allocation lapses
    // 30 minutes in and a new one is made 5 seconds later. The guests are
    // offered the new relayed address and ICE restarts, so the call comes
    // back instead of staying on the dead address for good.
    init_log();
    let (w, sent, heard) = call_for(World::new(), 45, |w| {
        w.turn.drop_refresh = true;
    });
    let stats = w.host.relay_stats();
    assert!(stats.failures >= 1 && stats.allocations >= 2, "{stats:?}");
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, HostEvent::GuestGone { .. })),
        "no guest dropped: {:?}",
        w.events
    );
    assert!(
        heard * 100 >= sent * 97,
        "B heard {heard} of {sent} frames across the lapse"
    );
}

#[test]
fn a_guest_still_sending_on_its_old_pair_through_an_ice_restart_is_not_lost() {
    // cast-ej4: a browser renews its relay allocation with the host's ICE
    // restart, answers with a new relayed address, and keeps sending on the
    // pair it had until the new one is ready (here 6 s, longer than the 4 s
    // the host waits for a heartbeat). The host used to drop everything from
    // the old address the moment it took the answer, including the control
    // heartbeats, and declared the guest gone.
    init_log();
    let mut w = World::expiring(Duration::from_secs(60), true);
    w.run_until(Duration::from_secs(5), |w| w.host.relayed().is_some());
    w.join("A");
    w.join("B");
    w.run_until(Duration::from_secs(15), |w| {
        w.g(0).channels_open() && w.g(1).channels_open()
    });
    let moved_to = w.net.bind(ip(9));
    w.net.partition(ip(1), ip(9));
    let old_relay = w.host.relayed().expect("allocated");
    w.g(0)
        .migrate_at_next_offer(moved_to, Duration::from_secs(6), old_relay);
    // The host renews at 48 s and restarts ICE; run past the 6 s the guest
    // is stuck on its old pair, and past the old allocation's removal.
    w.step = Duration::from_millis(20);
    w.run_for(Duration::from_secs(48 + 20));
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, HostEvent::GuestGone { .. })),
        "no guest dropped: {:?}",
        w.events
    );
    assert!(w.g(0).offers_received >= 1, "the host restarted ICE");
}

#[test]
fn a_permission_the_server_refuses_is_not_asked_for_again_and_again() {
    init_log();
    let mut w = World::new();
    w.turn.refuse_permissions = Some((USER.into(), PASS.into()));
    w.run_until(Duration::from_secs(5), |w| w.host.relayed().is_some());
    w.join("A");
    w.run_for(Duration::from_secs(12));
    // A refused peer (a private address the server will not relay to) was
    // asked for about once per candidate: it used to be asked for every
    // second or so for as long as the guest kept sending (cast-turn403).
    assert!(
        w.turn.permission_requests >= 1,
        "the permission was asked for at all"
    );
    assert!(
        w.turn.permission_requests <= 2,
        "refused permissions asked for {} times in 12 s",
        w.turn.permission_requests
    );
}
