//! A TURN server on `SimNetwork` for tests: turn-server-proto (the server
//! half of the client the host uses) with a real relayed socket per
//! allocation on the simulated network, plus the faults real servers and
//! paths show (expired usernames refused, idle flows forgotten, refreshes
//! unanswered). Shared by castcorder-transport's relay tests and
//! castcorder-host's simulation (`#[path]`).

#![allow(dead_code)]

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use castcorder_port_clock::SimTime;
use castcorder_port_net::{DatagramSocket, SimNetwork, SimSocket};
use sha2::{Digest, Sha256};
use turn_client_proto::api::Transmit;
use turn_client_proto::types::{Instant, TransportType};
use turn_server_proto::api::{TurnServerApi, TurnServerPollRet};

/// The realm every user is in.
pub const REALM: &str = "castcorder.test";

/// A TURN server on the simulated network: one listening socket and one real
/// socket per allocation, driven by turn-server-proto.
pub struct SimTurn {
    /// Unix time at simulated time zero, for usernames' expiry.
    pub unix0: u64,
    /// The server's address on the simulated network.
    pub ip: IpAddr,
    pub net: SimNetwork,
    pub time: SimTime,
    pub server: turn_server_proto::server::TurnServer,
    pub listen: SimSocket,
    pub relays: Vec<SimSocket>,
    /// Requests seen, by STUN method: Allocate, Refresh, CreatePermission.
    pub allocates: usize,
    pub refreshes: usize,
    pub permission_requests: usize,
    pub relayed_datagrams: usize,
    /// Requests refused because the username in them had expired (as coturn
    /// with `use-auth-secret` refuses them).
    pub expired_refusals: usize,
    /// (userhash, expiry unix seconds) of every minted user.
    pub expiries: Vec<(Vec<u8>, u64)>,
    /// cast-9tr: a path that forgets a client flow left idle this long (a
    /// home router's UDP mapping, an anycast edge's flow table): every later
    /// datagram of that flow is dropped unanswered, as Cloudflare's Refresh
    /// went unanswered after 29 idle minutes.
    pub forget_idle: Option<Duration>,
    /// (client address, last datagram time) per flow, and the flows forgotten.
    pub last_seen: Vec<(SocketAddr, Duration)>,
    pub forgotten: Vec<SocketAddr>,
    /// Datagrams dropped because their flow was forgotten.
    pub dropped_idle: usize,
    /// cast-9h00: Refresh requests are dropped unanswered (Cloudflare never
    /// answered a Refresh, so its allocations closed 30 minutes after they
    /// were made).
    pub drop_refresh: bool,
    /// Refresh requests dropped.
    pub refreshes_dropped: usize,
    /// cast-turn403: CreatePermission is answered 403 Forbidden, as
    /// Cloudflare does for a private address (a WSL or Hyper-V adapter);
    /// the user and password the 403 is signed for.
    pub refuse_permissions: Option<(String, String)>,
}

impl SimTurn {
    /// A server on `ip`, with no users yet ([`Self::add_user`],
    /// [`Self::mint`]); a username's expiry is unix seconds, simulated time
    /// zero being `unix0`.
    pub fn new(net: &SimNetwork, time: &SimTime, ip: IpAddr, unix0: u64) -> Self {
        let listen = net.bind(ip);
        let server = turn_server_proto::server::TurnServer::new(
            TransportType::Udp,
            listen.local_addr(),
            REALM.into(),
        );
        Self {
            unix0,
            ip,
            net: net.clone(),
            time: time.clone(),
            server,
            listen,
            relays: vec![],
            allocates: 0,
            refreshes: 0,
            permission_requests: 0,
            relayed_datagrams: 0,
            expired_refusals: 0,
            expiries: vec![],
            forget_idle: None,
            last_seen: vec![],
            forgotten: vec![],
            dropped_idle: 0,
            drop_refresh: false,
            refreshes_dropped: 0,
            refuse_permissions: None,
        }
    }

    /// Where clients reach it.
    pub fn addr(&self) -> SocketAddr {
        self.listen.local_addr()
    }

    fn now(&self) -> Instant {
        Instant::from_nanos(self.time.now().as_nanos() as i64)
    }

    /// Add a user with no expiry.
    pub fn add_user(&mut self, username: &str, password: &str) {
        self.server.add_user(username.into(), password.into());
    }

    /// Add a user in the rendezvous's shape (`<expiry unix seconds>:<who>`),
    /// valid for `ttl` from now and refused after (as coturn with
    /// `use-auth-secret` refuses it): its username.
    pub fn mint(&mut self, who: &str, password: &str, ttl: Duration) -> String {
        let expiry = self.unix0 + self.time.now().as_secs() + ttl.as_secs();
        let username = format!("{expiry}:{who}");
        self.server.add_user(username.clone(), password.into());
        let hash = Sha256::digest(format!("{username}:{REALM}").as_bytes());
        self.expiries.push((hash.to_vec(), expiry));
        username
    }

    fn send(&self, t: Transmit<Vec<u8>>) {
        let s = std::iter::once(&self.listen)
            .chain(self.relays.iter())
            .find(|s| s.local_addr() == t.from)
            .expect("a transmit from one of the server's sockets");
        let _ = s.send_to(&t.data, t.to);
    }

    /// Whether `p` is a STUN request naming a user whose expiry has passed.
    fn expired(&self, p: &[u8]) -> bool {
        if p.len() < 20 || p[0] & 0xC0 != 0 {
            return false;
        }
        let now_unix = self.unix0 + self.time.now().as_secs();
        let mut i = 20;
        if std::env::var("DBG").is_ok() && u16::from_be_bytes([p[0], p[1]]) == 8 {
            let mut j = 20;
            while j + 4 <= p.len() {
                let l = usize::from(u16::from_be_bytes([p[j + 2], p[j + 3]]));
                eprintln!(
                    "attr {:04x} len {l} at {}",
                    u16::from_be_bytes([p[j], p[j + 1]]),
                    self.time.now().as_secs()
                );
                j += 4 + l.div_ceil(4) * 4;
            }
        }
        while i + 4 <= p.len() {
            let (t, l) = (
                u16::from_be_bytes([p[i], p[i + 1]]),
                usize::from(u16::from_be_bytes([p[i + 2], p[i + 3]])),
            );
            if i + 4 + l > p.len() {
                break;
            }
            // USERHASH (RFC 8489): the client names the user by SHA-256 of
            // "username:realm".
            if t == 0x001E {
                let hash = &p[i + 4..i + 4 + l];
                return self
                    .expiries
                    .iter()
                    .any(|(h, e)| h.as_slice() == hash && *e < now_unix);
            }
            i += 4 + l.div_ceil(4) * 4;
        }
        false
    }

    /// Handle everything that arrived; send what is due.
    pub fn step(&mut self) {
        let now = self.now();
        let listen = self.listen.local_addr();
        while let Ok(Some((p, from))) = self.listen.try_recv_from() {
            if let Some(idle) = self.forget_idle {
                let t = self.time.now();
                match self.last_seen.iter_mut().find(|(a, _)| *a == from) {
                    Some((_, last)) => {
                        if t - *last > idle && !self.forgotten.contains(&from) {
                            self.forgotten.push(from);
                        }
                        *last = t;
                    }
                    None => self.last_seen.push((from, t)),
                }
                if self.forgotten.contains(&from) {
                    self.dropped_idle += 1;
                    continue;
                }
            }
            // Binding requests are answered, as coturn and Cloudflare's TURN
            // answer them (RFC 8656 keeps STUN's Binding on a TURN server).
            if let Some(txid) = castcorder_link::stun::parse_binding_request(&p) {
                let _ = self
                    .listen
                    .send_to(&castcorder_link::stun::binding_success(txid, from), from);
                continue;
            }
            if self.expired(&p) {
                self.expired_refusals += 1;
                continue;
            }
            // A STUN request's type: method bits with class 00.
            if p.len() >= 20 && p[0] & 0xC0 == 0 {
                if self.drop_refresh && u16::from_be_bytes([p[0], p[1]]) == 0x0004 {
                    self.refreshes_dropped += 1;
                    continue;
                }
                if let Some((user, pass)) = self.refuse_permissions.clone()
                    && u16::from_be_bytes([p[0], p[1]]) == 0x0008
                {
                    self.permission_requests += 1;
                    // 403 Forbidden to CreatePermission, as the TURN
                    // client sees Cloudflare's.
                    use stun_types::attribute::{ErrorCode, Realm};
                    use stun_types::message::{
                        IntegrityAlgorithm, LongTermKeyCredentials, Message,
                        MessageIntegrityCredentials, MessageWrite, MessageWriteExt,
                        MessageWriteVec,
                    };
                    if let Ok(req) = Message::from_bytes(&p) {
                        let mut out = Message::builder_error(&req, MessageWriteVec::new());
                        out.add_attribute(&ErrorCode::new(403, "Forbidden").unwrap())
                            .unwrap();
                        out.add_attribute(&Realm::new(REALM).unwrap()).unwrap();
                        let creds = MessageIntegrityCredentials::LongTerm(
                            LongTermKeyCredentials::new(user, pass, REALM.into()),
                        );
                        out.add_message_integrity(&creds, IntegrityAlgorithm::Sha1)
                            .unwrap();
                        let _ = self.listen.send_to(&out.finish(), from);
                    }
                    continue;
                }
                match u16::from_be_bytes([p[0], p[1]]) {
                    0x0003 => self.allocates += 1,
                    0x0004 => self.refreshes += 1,
                    0x0008 => self.permission_requests += 1,
                    _ => {}
                }
            }
            if let Some(t) = self
                .server
                .recv(Transmit::new(&p[..], TransportType::Udp, from, listen), now)
            {
                self.send(t.build());
            }
        }
        for i in 0..self.relays.len() {
            let local = self.relays[i].local_addr();
            while let Ok(Some((p, from))) = self.relays[i].try_recv_from() {
                if let Some(t) = self
                    .server
                    .recv(Transmit::new(&p[..], TransportType::Udp, from, local), now)
                {
                    self.relayed_datagrams += 1;
                    self.send(t.build());
                }
            }
        }
        loop {
            match self.server.poll(now) {
                TurnServerPollRet::AllocateSocket {
                    transport,
                    listen_addr,
                    client_addr,
                    allocation_transport,
                    family,
                } => {
                    let s = self.net.bind(self.ip);
                    let addr = s.local_addr();
                    self.relays.push(s);
                    self.server.allocated_socket(
                        transport,
                        listen_addr,
                        client_addr,
                        allocation_transport,
                        family,
                        Ok(addr),
                        now,
                    );
                }
                TurnServerPollRet::SocketClose { listen_addr, .. } => {
                    self.relays.retain(|s| s.local_addr() != listen_addr);
                }
                _ => break,
            }
        }
        while let Some(t) = self.server.poll_transmit(now) {
            self.send(t);
        }
    }
}
