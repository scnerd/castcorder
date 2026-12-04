//! The host's registration with its rendezvous, as a state machine that does
//! no I/O (cast-qscw.7). It is told what happened on the connection and what
//! time it is, and answers with [`Act`]s: frames to send, a connection to open
//! or drop, servers to hand the call. `rendezvous::spawn` drives it over a real
//! WebSocket; a simulation drives it on simulated time against the mailbox
//! core that both rendezvous wrappers run (tests/registration_sim.rs), so a
//! rendezvous that restarts, goes quiet or loses frames is tested
//! deterministically.
//!
//! One connection at a time: hello, `register` (signed nonce), `registered`
//! (relay credentials), relay gates, then offers until the connection dies
//! or the relay credentials are due for renewal. A dead connection is retried
//! after a backoff (1 s, doubling to 30 s, back to 1 s once registered).
//!
//! Renewal is make-before-break (cast-ttbj): a second connection registers
//! while the first stays open, so the rendezvous always has the host online.
//! The rendezvous replaces the old connection (`replaced`) once the new one
//! registers; offers that reached the old one are still answered on it, and
//! it is closed after [`RETIRE_AFTER`] at the latest. If the new connection
//! fails, the old one stays and renewal is tried again after the backoff.
//! Every act and event names its connection ([`ConnRef`]).

use std::net::SocketAddr;
use std::time::Duration;

use castcorder_link::HostKey;
use castcorder_link::wire::{ClientMsg, IceServer, ServerMsg, b64, code, unb64};
use castcorder_port_clock::Clock;
use castcorder_transport::TurnServer;
use tracing::{info, warn};

/// Silence longer than this means the connection is dead (the host pings
/// after [`PING_AFTER`] of silence, and a live rendezvous answers).
pub const READ_TIMEOUT: Duration = Duration::from_secs(45);

/// Silence after which the host pings the rendezvous itself. A Worker
/// rendezvous (ADR 0004) holds the host's connection in a hibernating Durable
/// Object, which sends no pings of its own; the runtime answers ours without
/// waking it, and the pong is the traffic that keeps [`READ_TIMEOUT`] away.
pub const PING_AFTER: Duration = Duration::from_secs(20);

/// How often a registered host looks at its relay gates (cast-d74).
pub const GATE_CHECK: Duration = Duration::from_secs(2);

/// Ask for new relay credentials when this fraction (of 100) of the time left
/// on the current ones has passed, but never sooner than [`RENEW_MIN`] from now.
const RENEW_AT_PERCENT: u64 = 80;
const RENEW_MIN: Duration = Duration::from_secs(5);
/// How long a host over its relay budget (`relay_quota`) waits before asking
/// the rendezvous again.
pub const QUOTA_RETRY: Duration = Duration::from_secs(15 * 60);

/// The longest a replaced connection is kept open after a renewal (for
/// answers to offers it carried) before it is closed.
pub const RETIRE_AFTER: Duration = Duration::from_secs(10);

/// The first wait before reconnecting.
pub const BACKOFF_MIN: Duration = Duration::from_secs(1);
/// The longest wait before reconnecting.
pub const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// When relay credentials expire (unix seconds): their `expires` field, else
/// the coturn REST username's prefix (`<expiry unix seconds>:<host id>`, from
/// rendezvous versions without the field). `None` if neither says.
pub fn expiry_of(s: &IceServer) -> Option<u64> {
    s.expires
        .or_else(|| s.username.as_deref()?.split(':').next()?.parse().ok())
}

/// How long until fresh relay credentials expiring at `expiry` are due, at
/// `now_unix`.
pub fn renew_in(expiry: u64, now_unix: u64) -> Duration {
    let left = expiry.saturating_sub(now_unix);
    Duration::from_secs(left * RENEW_AT_PERCENT / 100).max(RENEW_MIN)
}

/// What the machine needs looked up on the network (names to addresses).
pub trait Resolve {
    /// The first relay (TURN) server among `servers`, resolved, and when its
    /// credentials expire (unix seconds, if known).
    fn turn(&self, servers: &[IceServer]) -> Option<(TurnServer, Option<u64>)>;
    /// The rendezvous's own STUN server on `port`.
    fn stun_port(&self, port: u16) -> Option<SocketAddr>;
    /// The STUN server `url` (`stun:host:port`).
    fn stun_url(&self, url: &str) -> Option<SocketAddr>;
}

/// What the relay looks like to Settings > Connection (see
/// `rendezvous::Health`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relay {
    /// `"ready"`, `"none"` or `"unavailable"`.
    pub state: &'static str,
    /// The rendezvous's reason, if it gave none.
    pub detail: String,
}

/// One of the driver's connections to the rendezvous: a new one for each
/// [`Act::Connect`]. During a renewal two are open.
pub type ConnRef = u64;

/// Something the driver must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Open a new connection to the rendezvous (the host's mailbox), keeping
    /// any other open, and report [`Registration::opened`] or
    /// [`Registration::closed`] for it.
    Connect(ConnRef),
    /// Send this frame on that connection.
    Send(ConnRef, ClientMsg),
    /// Send a WebSocket ping on that connection.
    Ping(ConnRef),
    /// Drop that connection; nothing more is read from it.
    Close(ConnRef),
    /// Registered: the call links work and contacts can be told (call
    /// [`Registration::gates`] with the current relay gates).
    Registered(Relay),
    /// No longer registered.
    Unregistered,
    /// The STUN server to learn this host's reflexive address from.
    Stun(SocketAddr),
    /// The relay (TURN) server for the call.
    Turn(TurnServer),
    /// Time to look at the relay gates: call [`Registration::gates`].
    CheckGates,
    /// A guest's sealed offer: answer with [`Registration::answer`].
    Offer {
        /// The guest connection to answer.
        from: u64,
        /// The sealed offer.
        sealed: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No connection; open one at `at`.
    Waiting { at: Duration },
    /// Asked the driver to connect.
    Connecting,
    /// Connected, waiting for the hello.
    Hello,
    /// Sent `register`, waiting for `registered`.
    Registering,
    /// Registered; reconnect at `renew` for fresh relay credentials.
    Registered { renew: Option<Duration> },
}

/// The host's registration (see the module docs).
pub struct Registration<C, R> {
    key: HostKey,
    clock: C,
    resolve: R,
    state: State,
    backoff: Duration,
    /// When the connection last carried anything, and whether it was pinged
    /// since.
    quiet: Duration,
    pinged: bool,
    /// The relay credentials held, and when they expire (unix seconds).
    turn_held: Option<Option<u64>>,
    gates: Option<Vec<String>>,
    next_gate_check: Duration,
    /// The STUN server the hello named, handed on once registered.
    stun: Option<SocketAddr>,
    /// The current connection (the last one asked for).
    conn: ConnRef,
    /// The registered connection a renewal is replacing, and when it is
    /// closed at the latest.
    retiring: Option<(ConnRef, Duration)>,
    /// Offers that arrived on the retiring connection, unanswered.
    via_retiring: std::collections::BTreeSet<u64>,
    /// Their answers, held while the new connection's `register` is on its
    /// way (the rendezvous may already have replaced the old one).
    held_answers: Vec<(u64, String)>,
}

impl<C: Clock, R: Resolve> Registration<C, R> {
    /// Registers as `key` with the first [`Self::poll`].
    pub fn new(key: &HostKey, clock: C, resolve: R) -> Self {
        let now = clock.monotonic();
        Self {
            key: HostKey::from_secret(key.secret()),
            clock,
            resolve,
            state: State::Waiting { at: now },
            backoff: BACKOFF_MIN,
            quiet: now,
            pinged: false,
            turn_held: None,
            gates: None,
            next_gate_check: now,
            stun: None,
            conn: 0,
            retiring: None,
            via_retiring: Default::default(),
            held_answers: vec![],
        }
    }

    /// Registered now.
    pub fn is_registered(&self) -> bool {
        matches!(self.state, State::Registered { .. })
    }

    /// The driver's connection, if the machine holds one open.
    pub fn is_connected(&self) -> bool {
        !matches!(self.state, State::Waiting { .. } | State::Connecting)
    }

    /// When [`Self::poll`] next has something to do (monotonic), if ever
    /// without new input.
    pub fn wake_at(&self) -> Option<Duration> {
        let state = self.state_wake_at();
        let retire = self.retiring.map(|(_, at)| at);
        [state, retire].into_iter().flatten().min()
    }

    fn state_wake_at(&self) -> Option<Duration> {
        match self.state {
            State::Waiting { at } => Some(at),
            State::Connecting => None,
            State::Hello | State::Registering | State::Registered { .. } => {
                let dead = self.quiet + READ_TIMEOUT;
                let ping = (!self.pinged).then_some(self.quiet + PING_AFTER);
                let mut at = ping.map_or(dead, |p| p.min(dead));
                if let State::Registered { renew } = self.state {
                    at = at.min(self.next_gate_check);
                    if let Some(r) = renew {
                        at = at.min(r);
                    }
                }
                Some(at)
            }
        }
    }

    /// Time passed: connect when due, ping a quiet connection, give up on a
    /// silent one, renew relay credentials, look at the gates.
    pub fn poll(&mut self) -> Vec<Act> {
        let now = self.clock.monotonic();
        let mut acts = vec![];
        if let Some((old, at)) = self.retiring
            && now >= at
        {
            self.retire();
            acts.push(Act::Close(old));
        }
        acts.extend(self.poll_state(now));
        acts
    }

    fn poll_state(&mut self, now: Duration) -> Vec<Act> {
        match self.state {
            State::Waiting { at } if now >= at => {
                self.state = State::Connecting;
                self.conn += 1;
                vec![Act::Connect(self.conn)]
            }
            State::Waiting { .. } | State::Connecting => vec![],
            State::Hello | State::Registering | State::Registered { .. } => {
                if now >= self.quiet + READ_TIMEOUT {
                    return self.lost("no traffic from the rendezvous");
                }
                let mut acts = vec![];
                if !self.pinged && now >= self.quiet + PING_AFTER {
                    // A failed ping shows up as silence, then the timeout.
                    self.pinged = true;
                    acts.push(Act::Ping(self.conn));
                }
                if let State::Registered { renew } = self.state {
                    if renew.is_some_and(|r| now >= r) && self.retiring.is_none() {
                        // Make before break: the current connection stays
                        // registered until the new one is (cast-ttbj).
                        info!(
                            "renewing relay credentials: registering a new connection before closing this one"
                        );
                        self.retiring = Some((self.conn, now + READ_TIMEOUT + RETIRE_AFTER));
                        self.state = State::Connecting;
                        self.conn += 1;
                        acts.push(Act::Connect(self.conn));
                        return acts;
                    }
                    if now >= self.next_gate_check {
                        self.next_gate_check = now + GATE_CHECK;
                        acts.push(Act::CheckGates);
                    }
                }
                acts
            }
        }
    }

    /// The connection asked for by [`Act::Connect`] is open.
    pub fn opened(&mut self, conn: ConnRef) -> Vec<Act> {
        if conn == self.conn && self.state == State::Connecting {
            self.state = State::Hello;
            self.alive();
        }
        vec![]
    }

    /// The connection could not be opened, or closed or failed: `why`.
    pub fn closed(&mut self, conn: ConnRef, why: &str) -> Vec<Act> {
        if self.retiring.is_some_and(|(old, _)| old == conn) {
            info!(error = %why, "the replaced rendezvous connection closed");
            self.retire();
            return vec![];
        }
        if conn != self.conn {
            return vec![];
        }
        match self.state {
            State::Waiting { .. } => vec![],
            _ => self.lost(why),
        }
    }

    /// A frame other than text (a pong, a ping) arrived on `conn`.
    pub fn heard(&mut self, conn: ConnRef) {
        if conn == self.conn {
            self.alive();
        }
    }

    /// The current connection carried something: a fresh liveness window.
    fn alive(&mut self) {
        self.quiet = self.clock.monotonic();
        self.pinged = false;
    }

    /// A text frame arrived on `conn`.
    pub fn text(&mut self, conn: ConnRef, text: &str) -> Vec<Act> {
        if self.retiring.is_some_and(|(old, _)| old == conn) {
            return self.retiring_frame(conn, text);
        }
        if conn != self.conn || !self.is_connected() {
            return vec![];
        }
        self.alive();
        match castcorder_link::wire::from_json::<ServerMsg>(text) {
            Some(msg) => self.frame(msg),
            None => self.lost(&format!("unrecognised frame {text}")),
        }
    }

    fn frame(&mut self, msg: ServerMsg) -> Vec<Act> {
        match (self.state, msg) {
            (
                State::Hello,
                ServerMsg::Hello {
                    nonce,
                    stun_port,
                    ice_servers,
                    ..
                },
            ) => {
                let Some(nonce) = unb64(&nonce) else {
                    return self.lost("bad nonce");
                };
                self.state = State::Registering;
                self.stun = self.stun(stun_port, &ice_servers);
                vec![Act::Send(
                    self.conn,
                    ClientMsg::Register {
                        host: self.key.id().encode(),
                        sig: b64(&self.key.sign_register(&nonce)),
                    },
                )]
            }
            (State::Hello, other) => self.lost(&format!("expected hello, got {other:?}")),
            (
                State::Registering,
                ServerMsg::Registered {
                    observed,
                    ice_servers,
                    relay_error,
                },
            ) => {
                info!(host = %self.key.id().short(), observed = %observed, "registered with the rendezvous");
                self.registered(&ice_servers, relay_error)
            }
            (State::Registering, ServerMsg::Error { code, message }) => {
                self.lost(&format!("{code}: {message}"))
            }
            (State::Registering, other) => {
                self.lost(&format!("expected registered, got {other:?}"))
            }
            (State::Registered { .. }, ServerMsg::Offer { from, sealed }) => {
                vec![Act::Offer { from, sealed }]
            }
            (_, ServerMsg::Error { code, message }) => {
                warn!(code = %code, message = %message, "rendezvous error");
                if code == code::REPLACED {
                    return self.lost("another connection registered this host key");
                }
                vec![]
            }
            (_, other) => {
                warn!(frame = ?other, "unexpected frame from the rendezvous");
                vec![]
            }
        }
    }

    /// A frame on the connection a renewal is replacing: offers are still
    /// answered on it; `replaced` closes it.
    fn retiring_frame(&mut self, conn: ConnRef, text: &str) -> Vec<Act> {
        match castcorder_link::wire::from_json::<ServerMsg>(text) {
            Some(ServerMsg::Offer { from, sealed }) => {
                self.via_retiring.insert(from);
                vec![Act::Offer { from, sealed }]
            }
            Some(ServerMsg::Error { code, .. }) if code == code::REPLACED => {
                info!("the renewed connection replaced the old one at the rendezvous");
                self.retire();
                vec![Act::Close(conn)]
            }
            _ => vec![],
        }
    }

    /// Forget the retiring connection (closed, or about to be). Answers to
    /// offers it carried go on the current connection from now on: the
    /// rendezvous routes an answer by the host, not by its connection.
    fn retire(&mut self) {
        self.retiring = None;
    }

    fn stun(&self, stun_port: Option<u16>, hello_servers: &[IceServer]) -> Option<SocketAddr> {
        if let Some(port) = stun_port {
            let server = self.resolve.stun_port(port);
            if server.is_none() {
                warn!(port, "cannot resolve the rendezvous STUN address");
            }
            return server;
        }
        // No STUN port (the Worker): the hello names STUN servers instead.
        let url = hello_servers
            .iter()
            .flat_map(|s| &s.urls)
            .find(|u| u.starts_with("stun:"))?;
        match self.resolve.stun_url(url) {
            Some(server) => {
                info!(url = %url, server = %server, "STUN server from the rendezvous's ice_servers");
                Some(server)
            }
            None => {
                warn!(url = %url, "cannot resolve the STUN server the rendezvous named");
                None
            }
        }
    }

    fn registered(&mut self, ice_servers: &[IceServer], relay_error: Option<String>) -> Vec<Act> {
        let now = self.clock.monotonic();
        let turn = self.resolve.turn(ice_servers);
        let held = self.turn_held.is_some();
        let relay = match (turn.is_some(), &relay_error) {
            (true, _) => ("ready", String::new()),
            (false, Some(e)) if held => ("ready", e.clone()),
            (false, Some(e)) => ("unavailable", e.clone()),
            (false, None) if held => ("ready", String::new()),
            (false, None) => ("none", String::new()),
        };
        let mut acts: Vec<Act> = self.stun.take().map(Act::Stun).into_iter().collect();
        acts.push(Act::Registered(Relay {
            state: relay.0,
            detail: relay.1,
        }));
        match turn {
            Some((server, expires)) => {
                let alternates: Vec<String> =
                    server.alternates.iter().map(|a| a.to_string()).collect();
                info!(server = %server.addr, alternates = ?alternates, expires = ?expires, renewed = held, "relay (TURN) server from the rendezvous");
                self.turn_held = Some(expires);
                acts.push(Act::Turn(server));
            }
            None if relay_error.is_some() => {
                warn!(reason = %relay_error.as_deref().unwrap_or(""), keeping_old = held, "the rendezvous gave no relay (TURN) credentials");
            }
            None if held => warn!(
                "the rendezvous gave no fresh relay (TURN) credentials; keeping the old ones and asking again soon"
            ),
            None => info!("the rendezvous offers no relay (TURN) server"),
        }
        // Credentials expire (the username holds the expiry) and a TURN
        // allocation cannot outlive them: reconnect for fresh ones before then.
        let quota = relay_error
            .as_deref()
            .is_some_and(|e| e.starts_with(code::RELAY_QUOTA));
        let renew = if quota {
            // Over the relay budget: direct connections keep working; ask
            // again later rather than reconnecting at the renewal pace.
            Some(now + QUOTA_RETRY)
        } else {
            let unix = self.clock.wall().as_secs();
            self.turn_held.flatten().map(|e| now + renew_in(e, unix))
        };
        if let Some(at) = renew {
            info!(
                renew_in_s = at.saturating_sub(now).as_secs(),
                "relay credentials will be renewed"
            );
        }
        self.state = State::Registered { renew };
        self.backoff = BACKOFF_MIN;
        // The gates go out with the first gate check, which is now: the
        // driver answers [`Act::Registered`] with the current gates.
        self.gates = None;
        self.next_gate_check = now + GATE_CHECK;
        // A fresh liveness window once registered.
        self.alive();
        acts.extend(self.release_answers(self.conn));
        acts
    }

    /// The relay gates of every call link the host admits now (cast-d74):
    /// sent when registered and they changed (always, first after
    /// registering), since a guest without one gets no relay credentials.
    pub fn gates(&mut self, gates: Vec<String>) -> Vec<Act> {
        if !self.is_registered() || self.gates.as_ref() == Some(&gates) {
            return vec![];
        }
        if self.gates.is_some() {
            info!(
                gates = gates.len(),
                "call links changed: updating the relay gates"
            );
        }
        self.gates = Some(gates.clone());
        vec![Act::Send(self.conn, ClientMsg::RelayGates { gates })]
    }

    /// The sealed answer to the guest offer from `to`.
    ///
    /// The rendezvous takes an answer from whichever connection has the host
    /// registered now. During a renewal that is the old connection until the
    /// new one's `register` arrives, so an answer to an offer the old one
    /// carried goes on the old one before `register` is sent, is held while
    /// it is on its way, and goes on the new one once registered.
    pub fn answer(&mut self, to: u64, sealed: String) -> Vec<Act> {
        if self.via_retiring.remove(&to) {
            match (self.state, self.retiring) {
                (State::Registering, Some(_)) => {
                    self.held_answers.push((to, sealed));
                    return vec![];
                }
                (State::Connecting | State::Hello, Some((old, _))) => {
                    return vec![Act::Send(old, ClientMsg::Answer { to, sealed })];
                }
                _ => {}
            }
        }
        if !self.is_registered() {
            return vec![];
        }
        vec![Act::Send(self.conn, ClientMsg::Answer { to, sealed })]
    }

    /// Send the held answers on `conn`, now that it has the host registered.
    fn release_answers(&mut self, conn: ConnRef) -> Vec<Act> {
        self.held_answers
            .drain(..)
            .map(|(to, sealed)| Act::Send(conn, ClientMsg::Answer { to, sealed }))
            .collect()
    }

    /// Lost the connection: drop it and try again after the backoff.
    fn lost(&mut self, why: &str) -> Vec<Act> {
        let now = self.clock.monotonic();
        let wait = self.backoff;
        if let Some((old, _)) = self.retiring {
            // The renewal's connection failed: the old one is still
            // registered. Keep it, and try renewing again after the backoff.
            warn!(error = %why, retry_s = wait.as_secs(), "renewing relay credentials failed; keeping the registered connection");
            self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
            let failed = self.conn;
            let was = self.state;
            self.retire();
            self.conn = old;
            self.state = State::Registered {
                renew: Some(now + wait),
            };
            self.alive();
            let mut acts = if matches!(was, State::Connecting) {
                vec![]
            } else {
                vec![Act::Close(failed)]
            };
            acts.extend(self.release_answers(old));
            return acts;
        }
        warn!(error = %why, retry_s = wait.as_secs(), "rendezvous connection lost; retrying");
        self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
        self.drop_conn(now + wait)
    }

    fn drop_conn(&mut self, at: Duration) -> Vec<Act> {
        let was = self.state;
        self.state = State::Waiting { at };
        let mut acts = vec![];
        if !matches!(was, State::Connecting) {
            acts.push(Act::Close(self.conn));
        }
        acts.push(Act::Unregistered);
        acts
    }
}
