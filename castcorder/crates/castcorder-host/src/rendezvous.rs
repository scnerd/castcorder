//! Reaching this host through a rendezvous, so guests anywhere can join with
//! only the call link while this machine serves nothing publicly.
//!
//! - The host key (Ed25519; the host id is its public key) is made on first
//!   run and kept in the library root (`host-identity.key`, base64url secret).
//! - Each call has a call secret, made on first use and kept in
//!   `<library>/<call>/call-secret`. A producer regenerates it (protocol
//!   `RoomAction::RegenerateLink`, [`regenerate_secret`]): guests in the call
//!   stay, new joins need the new link.
//! - A thread holds a WebSocket to `<rendezvous>/ws`, registers by signing
//!   the server's nonce, and answers each sealed offer: open it with the host
//!   key, check the call secret (wrong secret = rejected), then the same
//!   `accept()` path as `POST /offer`, sealing the answer back to the guest's
//!   ephemeral key. It reconnects with backoff.
//! - The rendezvous's STUN port is handed to the transport, which learns the
//!   host's server-reflexive address through its own UDP socket. A rendezvous
//!   without one (the Cloudflare Worker, ADR 0004) names STUN servers in its
//!   hello's `ice_servers` instead (`stun:stun.cloudflare.com:3478`); the
//!   first `stun:` URL there is used.
//! - A rendezvous with a TURN server puts relay credentials for this host in
//!   its `registered` frame (once the key is proven; older versions put them
//!   in the hello, for the host id the WebSocket URL names); the first UDP
//!   `turn:` server is handed to the transport, which allocates a relayed
//!   address on it for guests that cannot reach this machine directly.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use castcorder_link::wire::{
    AnswerPlain, ClientMsg, IceServer, OfferPlain, ServerMsg, b64, from_json, to_json, unb64,
};
use castcorder_link::{CallLink, CallSecret, HostKey};
use castcorder_transport::TurnServer;
use tracing::{debug, info, warn};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

use crate::call::Command;
use crate::registration::{
    Act, ConnRef, PING_AFTER, READ_TIMEOUT, Registration, Resolve, expiry_of,
};
use crate::turn_stream;
use castcorder_port_clock::{Clock, SystemClock};

/// How often a blocked read wakes to check the deadlines.
const POLL: Duration = Duration::from_secs(1);
/// Each read of a rendezvous connection waits at most this long, so two open
/// at once (a renewal) are both read promptly.
const READ_SLICE: Duration = Duration::from_millis(100);

pub(crate) fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(io::Error::other)?;
    Ok(b)
}

/// Load the host key from `dir`, making one first if there is none.
pub fn host_key(dir: &Path) -> io::Result<HostKey> {
    let path = dir.join("host-identity.key");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let bytes = unb64(text.trim())
            .and_then(|b| <[u8; 32]>::try_from(b).ok())
            .ok_or_else(|| io::Error::other(format!("{} is not a host key", path.display())))?;
        return Ok(HostKey::from_secret(bytes));
    }
    let key = HostKey::from_secret(random()?);
    crate::person::write_atomic(&path, &format!("{}\n", b64(&key.secret())))?;
    info!(path = %path.display(), host = %key.id().short(), "made a host key");
    Ok(key)
}

/// Every room's call secret, by room, shared by the rendezvous thread (which
/// picks an offer's room by the secret it carries) and the host thread
/// (which adds rooms and rotates secrets on "regenerate link").
#[derive(Clone, Debug, Default)]
pub struct Secrets {
    /// The secret of each room.
    pub rooms: std::collections::BTreeMap<String, CallSecret>,
    /// The room whose link is printed at start (`--room`).
    pub default: String,
}

impl Secrets {
    /// The room whose secret `offered` is, if any.
    pub fn room_of(&self, offered: &str) -> Option<String> {
        self.rooms
            .iter()
            .find(|(_, s)| s.admits(offered))
            .map(|(r, _)| r.clone())
    }
}

/// [`Secrets`], shared.
pub type SharedSecrets = Arc<Mutex<Secrets>>;

/// The relay gates of every room's current call secret, sorted.
fn current_gates(cfg: &Config) -> Vec<String> {
    let mut g: Vec<String> = cfg
        .secrets()
        .rooms
        .values()
        .map(CallSecret::relay_gate)
        .collect();
    g.sort();
    g.dedup();
    g
}

/// Rotate a room's secret: write a fresh one to `room_dir` and make it the
/// one offers for `room` are checked against. Guests already in the call
/// stay; new joins need the new link.
pub fn regenerate_secret(
    room_dir: &Path,
    room: &str,
    shared: &SharedSecrets,
) -> io::Result<CallSecret> {
    let secret = CallSecret(random()?);
    std::fs::create_dir_all(room_dir)?;
    crate::person::write_atomic(
        &room_dir.join("call-secret"),
        &format!("{}\n", secret.encode()),
    )?;
    shared
        .lock()
        .map_err(|_| io::Error::other("call secret lock poisoned"))?
        .rooms
        .insert(room.to_string(), secret.clone());
    info!(room = %room, "call secret regenerated: the old call link no longer admits anyone");
    Ok(secret)
}

/// How the rendezvous connection stands now (Settings > Connection,
/// cast-n56.2).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Health {
    /// Registered now (links and presence work), not only once.
    pub connected: bool,
    /// The relay (TURN) for strict networks: `"ready"` (credentials held),
    /// `"none"` (the rendezvous offers none), `"unavailable"` (it gave none;
    /// see `relay_detail`), or empty before the first registration.
    pub relay: String,
    /// Why the relay is unavailable (the rendezvous's reason).
    pub relay_detail: String,
    /// Whether others can reach this install through the rendezvous, as the
    /// self-check found (castcorder-host `reach`): `"yes"`, `"no"` (see
    /// `reachable_detail`), or empty while unknown or not registered.
    pub reachable: String,
    /// Why the last self-checks failed.
    pub reachable_detail: String,
    /// The STUN server the rendezvous named: contact links learn their
    /// server-reflexive address from it, so a contact behind another router
    /// can reach them (or their relay can).
    #[serde(skip)]
    pub stun: Option<SocketAddr>,
}

/// [`Health`], shared by the rendezvous thread and the HTTP side.
pub type SharedHealth = Arc<Mutex<Health>>;

fn set_health(h: &SharedHealth, f: impl FnOnce(&mut Health)) {
    match h.lock() {
        Ok(mut g) => f(&mut g),
        Err(p) => f(&mut p.into_inner()),
    }
}

/// Every room's call link once the host is registered with a rendezvous
/// (shared by the HTTP side, the app and the host thread).
#[derive(Clone)]
pub struct Links {
    /// Every room's secret.
    pub secrets: SharedSecrets,
    /// The rest of the links (`None`: no rendezvous).
    pub base: Option<LinkBase>,
    /// Registered at least once (links work).
    pub registered: Arc<AtomicBool>,
    /// How the connection stands now.
    pub health: SharedHealth,
}

impl Links {
    /// A room's call link, once registered.
    pub fn link(&self, room: &str) -> Option<String> {
        if !self.registered.load(Ordering::SeqCst) {
            return None;
        }
        let secret = self.secrets.lock().ok()?.rooms.get(room)?.clone();
        Some(self.base.as_ref()?.link(&secret))
    }

    /// The room `--room` names.
    pub fn default_room(&self) -> String {
        self.secrets
            .lock()
            .map(|s| s.default.clone())
            .unwrap_or_default()
    }
}

/// What a call link is made of besides the secret.
#[derive(Clone)]
pub struct LinkBase {
    /// The rendezvous base URL.
    pub base: String,
    /// The host id.
    pub host: castcorder_link::HostId,
    /// The client version links pin.
    pub version: String,
}

impl LinkBase {
    /// The call link for `secret`.
    pub fn link(&self, secret: &CallSecret) -> String {
        CallLink {
            host: self.host,
            secret: secret.clone(),
        }
        .url(&self.base, &self.version)
    }
}

/// Load a room's secret from `room_dir`, making one first if there is none.
pub fn call_secret(call_dir: &Path) -> io::Result<CallSecret> {
    let path = call_dir.join("call-secret");
    if let Ok(text) = std::fs::read_to_string(&path) {
        return CallSecret::parse(text.trim())
            .map_err(|e| io::Error::other(format!("{}: {e}", path.display())));
    }
    std::fs::create_dir_all(call_dir)?;
    let secret = CallSecret(random()?);
    crate::person::write_atomic(&path, &format!("{}\n", secret.encode()))?;
    Ok(secret)
}

/// Where and how to register.
pub struct Config {
    /// The rendezvous base URL, `http(s)://host[:port]`.
    pub base: String,
    /// The host key.
    pub key: HostKey,
    /// Every room's secret (rotated by the host thread).
    pub secret: SharedSecrets,
    /// The client version links pin.
    pub version: String,
    /// This install's person (link requests are answered here).
    pub persons: crate::person::Persons,
    /// This install's contacts (contact requests are answered here).
    pub contacts: crate::contact::Contacts,
    /// How the connection stands, updated by its thread.
    pub health: SharedHealth,
}

impl Config {
    /// The default room's call link (printed at start), if it has a secret.
    pub fn link(&self) -> Option<String> {
        let s = self.secrets();
        Some(self.link_base().link(s.rooms.get(&s.default)?))
    }

    /// Every room's secret as it stands.
    pub fn secrets(&self) -> Secrets {
        match self.secret.lock() {
            Ok(s) => s.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    /// The parts of the link that never change.
    pub fn link_base(&self) -> LinkBase {
        LinkBase {
            base: self.base.clone(),
            host: self.key.id(),
            version: self.version.clone(),
        }
    }
}

struct Target {
    tls: bool,
    host: String,
    port: u16,
    ws_url: String,
}

fn target(base: &str) -> Result<Target, String> {
    let (tls, rest) = if let Some(r) = base.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = base.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("the rendezvous URL must start with http:// or https://".into());
    };
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() {
        return Err("the rendezvous URL has no host".into());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => match p.parse() {
            Ok(p) => (h.to_string(), p),
            Err(_) => (authority.to_string(), if tls { 443 } else { 80 }),
        },
        _ => (authority.to_string(), if tls { 443 } else { 80 }),
    };
    let ws_url = format!("{}://{authority}/ws", if tls { "wss" } else { "ws" });
    Ok(Target {
        tls,
        host: host.trim_matches(['[', ']']).to_string(),
        port,
        ws_url,
    })
}

/// Check the URL before any thread starts.
pub fn validate(base: &str) -> Result<(), String> {
    target(base).map(|_| ())
}

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// How long one of the rendezvous's addresses gets to accept a connection
/// before the next is tried. The system's own wait (about 21 s on Windows)
/// let one unreachable Cloudflare address fail a reach check or a ping
/// outright while the others worked (cast-4cce).
const CONNECT_EACH: Duration = Duration::from_secs(4);

/// Connect to the first of `addrs` that accepts within `each`, IPv4 first
/// (as for the TURN stream): the last error if none does.
fn connect_any(addrs: &[SocketAddr], each: Duration) -> io::Result<TcpStream> {
    let mut ordered = addrs.to_vec();
    ordered.sort_by_key(|a| !a.is_ipv4());
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
    for a in ordered {
        match TcpStream::connect_timeout(&a, each) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => {
                debug!(addr = %a, error = %e, "rendezvous address not reachable; trying the next");
                last = e;
            }
        }
    }
    Err(last)
}

/// How long the TLS and WebSocket handshakes may wait on one read. They run
/// before the short [`READ_SLICE`] applies: with it, a rendezvous that takes
/// over 100 ms to answer failed the handshake (Windows reports the expired
/// read as `TimedOut`, os error 10060, which tungstenite treats as fatal;
/// elsewhere it gives up as "interrupted").
const HANDSHAKE_READ: Duration = Duration::from_secs(20);

/// A connection to the rendezvous: the stream to speak over, and a handle on
/// its socket to set its read timeout with.
struct Link {
    stream: Box<dyn Stream>,
    sock: TcpStream,
}

/// How the host names itself in the handshake. Cloudflare's Browser Integrity
/// Check may turn away a request that names no client, on a `workers.dev`
/// hostname and by default on any other.
const USER_AGENT: &str = concat!("Castcorder/", env!("CARGO_PKG_VERSION"));

/// The WebSocket handshake for `url` over `link`, then reads in
/// [`READ_SLICE`]s.
fn upgrade(url: &str, link: Link) -> Result<WebSocket<Box<dyn Stream>>, String> {
    link.sock
        .set_read_timeout(Some(HANDSHAKE_READ))
        .map_err(|e| e.to_string())?;
    let mut req = url.into_client_request().map_err(|e| e.to_string())?;
    req.headers_mut().insert(
        tungstenite::http::header::USER_AGENT,
        tungstenite::http::HeaderValue::from_static(USER_AGENT),
    );
    let (ws, _) = tungstenite::client(req, link.stream).map_err(|e| e.to_string())?;
    link.sock
        .set_read_timeout(Some(READ_SLICE))
        .map_err(|e| e.to_string())?;
    Ok(ws)
}

fn connect(t: &Target) -> io::Result<Link> {
    let addrs: Vec<SocketAddr> = (t.host.as_str(), t.port).to_socket_addrs()?.collect();
    let tcp = connect_any(&addrs, CONNECT_EACH)?;
    tcp.set_read_timeout(Some(HANDSHAKE_READ))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
    tcp.set_nodelay(true)?;
    let sock = tcp.try_clone()?;
    if !t.tls {
        return Ok(Link {
            stream: Box::new(tcp),
            sock,
        });
    }
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(t.host.clone()).map_err(io::Error::other)?;
    let conn = rustls::ClientConnection::new(Arc::new(cfg), name).map_err(io::Error::other)?;
    Ok(Link {
        stream: Box::new(rustls::StreamOwned::new(conn, tcp)),
        sock,
    })
}

fn read_msg(ws: &mut WebSocket<Box<dyn Stream>>) -> Result<ServerMsg, String> {
    read_msg_until(ws, None, None, &mut Liveness::new())?.ok_or_else(|| "no message".into())
}
/// The next text frame, or `None` once `until` has passed with nothing to
/// read. Silence for [`READ_TIMEOUT`] is a dead connection (the server pings);
/// `stop` being set ends the wait with an error.
/// How long a connection has been silent, across reads: the host's
/// registration reads in short slices (to look at its relay gates every
/// [`crate::registration::GATE_CHECK`]), so the silence must outlive each one, or the host never
/// pings a Worker rendezvous that sends none and never notices a connection
/// that died quietly (cast-eb15: contacts and guests then got `host_offline`
/// from a host that thought it was registered).
struct Liveness {
    quiet: Instant,
    pinged: bool,
    ping_after: Duration,
    timeout: Duration,
}

impl Liveness {
    fn new() -> Self {
        Self::with(PING_AFTER, READ_TIMEOUT)
    }

    fn with(ping_after: Duration, timeout: Duration) -> Self {
        Self {
            quiet: Instant::now(),
            pinged: false,
            ping_after,
            timeout,
        }
    }

    fn heard(&mut self) {
        self.quiet = Instant::now();
        self.pinged = false;
    }
}

fn read_msg_until(
    ws: &mut WebSocket<Box<dyn Stream>>,
    until: Option<Instant>,
    stop: Option<&AtomicBool>,
    live: &mut Liveness,
) -> Result<Option<ServerMsg>, String> {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                live.heard();
                return from_json(t.as_str())
                    .map(Some)
                    .ok_or_else(|| format!("unrecognised frame {t}"));
            }
            Ok(Message::Close(_)) => return Err("closed by the rendezvous".into()),
            Ok(_) => live.heard(),
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
                    return Err("stopping".into());
                }
                if until.is_some_and(|u| Instant::now() >= u) {
                    return Ok(None);
                }
                if live.quiet.elapsed() >= live.timeout {
                    return Err("no traffic from the rendezvous".into());
                }
                if !live.pinged && live.quiet.elapsed() >= live.ping_after {
                    // A failed ping shows up as silence, then the timeout.
                    let _ = ws.send(Message::Ping(Vec::new().into()));
                    live.pinged = true;
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// One sealed exchange as a guest of the rendezvous at `base`: send `sealed`
/// to host `to` and return its sealed answer (linking a device,
/// castcorder-host `person`, from an app install).
pub fn exchange(
    base: &str,
    to: &castcorder_link::HostId,
    sealed: &[u8],
) -> Result<Vec<u8>, String> {
    exchange_within(base, to, sealed, Duration::from_secs(20))
}

/// The start of an [`exchange_within`] error that tells nothing about the
/// other device: the rendezvous could not be reached, or the connection to
/// it failed before an answer (a redeploy, a lost uplink).
pub const UNREACHABLE: &str = "rendezvous unreachable";

/// [`exchange`], waiting at most `wait` for the answer (a presence ping,
/// castcorder-host `presence`). An install that is not registered fails at
/// once with the rendezvous's `host_offline`; one that does not answer in
/// time fails with silence. Failing to reach the rendezvous, or losing the
/// connection to it, fails with [`UNREACHABLE`].
pub fn exchange_within(
    base: &str,
    to: &castcorder_link::HostId,
    sealed: &[u8],
    wait: Duration,
) -> Result<Vec<u8>, String> {
    let unreachable = |e: String| format!("{UNREACHABLE}: {e}");
    let t = target(base).map_err(unreachable)?;
    let link =
        connect(&t).map_err(|e| unreachable(format!("connect {}:{}: {e}", t.host, t.port)))?;
    let url = castcorder_link::wire::mailbox_url(&t.ws_url, to);
    let mut ws = upgrade(url.as_str(), link).map_err(unreachable)?;
    match read_msg(&mut ws).map_err(unreachable)? {
        ServerMsg::Hello { .. } => {}
        ServerMsg::Error { code, message } => return Err(format!("{code}: {message}")),
        _ => return Err("expected hello".into()),
    }
    send(
        &mut ws,
        &ClientMsg::Offer {
            to: to.encode(),
            sealed: b64(sealed),
        },
    )
    .map_err(unreachable)?;
    let until = Instant::now() + wait;
    loop {
        match read_msg_until(&mut ws, Some(until), None, &mut Liveness::new())
            .map_err(unreachable)?
        {
            Some(ServerMsg::Answer { sealed }) => {
                let _ = ws.close(None);
                return unb64(&sealed).ok_or_else(|| "the answer is not base64url".into());
            }
            Some(ServerMsg::Error { code, message }) => return Err(format!("{code}: {message}")),
            Some(_) => {}
            None => return Err("the other device did not answer".into()),
        }
    }
}
fn send(ws: &mut WebSocket<Box<dyn Stream>>, m: &ClientMsg) -> Result<(), String> {
    ws.send(Message::Text(to_json(m).into()))
        .map_err(|e| e.to_string())
}

/// Hold the rendezvous connection on a new thread until `stop` is set.
/// `on_link` runs once, after the first successful registration.
pub fn spawn(
    cfg: Config,
    tx: mpsc::Sender<Command>,
    on_link: impl FnOnce(&str) + Send + 'static,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("rendezvous".into())
        .spawn(move || drive(&cfg, &tx, on_link, &stop))
        .expect("spawn rendezvous thread")
}

/// Resolves names with the system resolver; the rendezvous's own STUN port
/// is on `host`, the rendezvous's name.
struct Dns {
    host: String,
}

impl Resolve for Dns {
    fn turn(&self, servers: &[IceServer]) -> Option<(TurnServer, Option<u64>)> {
        turn_server(servers)
    }

    fn stun_port(&self, port: u16) -> Option<SocketAddr> {
        let all: Vec<SocketAddr> = (self.host.as_str(), port).to_socket_addrs().ok()?.collect();
        all.iter().find(|a| a.is_ipv4()).or(all.first()).copied()
    }

    fn stun_url(&self, url: &str) -> Option<SocketAddr> {
        stun_addr(url)
    }
}

/// The host's connections to the rendezvous, as [`act`] uses them: real
/// WebSockets ([`Ws`]), or a simulation's. Two are open during a renewal.
pub(crate) trait Conn {
    /// Open connection `c`, keeping any other open.
    fn open(&mut self, c: ConnRef) -> Result<(), String>;
    /// Send a frame on `c`; an error means `c` is lost.
    fn send(&mut self, c: ConnRef, m: &ClientMsg) -> Result<(), String>;
    /// Send a WebSocket ping on `c`; a failed ping shows up as silence.
    fn ping(&mut self, c: ConnRef);
    /// Drop `c`.
    fn close(&mut self, c: ConnRef);
}

/// The real connections: WebSockets to the rendezvous at `t`.
struct Ws<'a> {
    t: &'a Target,
    cfg: &'a Config,
    open: Vec<(ConnRef, WebSocket<Box<dyn Stream>>)>,
}

impl Ws<'_> {
    fn get(&mut self, c: ConnRef) -> Option<&mut WebSocket<Box<dyn Stream>>> {
        self.open.iter_mut().find(|(r, _)| *r == c).map(|(_, s)| s)
    }

    fn close_all(&mut self) {
        for (_, mut s) in self.open.drain(..) {
            let _ = s.close(None);
            let _ = s.flush();
        }
    }
}

impl Conn for Ws<'_> {
    fn open(&mut self, c: ConnRef) -> Result<(), String> {
        let s = open(self.t, self.cfg)?;
        self.open.push((c, s));
        Ok(())
    }

    fn send(&mut self, c: ConnRef, m: &ClientMsg) -> Result<(), String> {
        match self.get(c) {
            Some(s) => send(s, m),
            None => Ok(()),
        }
    }

    fn ping(&mut self, c: ConnRef) {
        if let Some(s) = self.get(c) {
            let _ = s.send(Message::Ping(Vec::new().into()));
        }
    }

    fn close(&mut self, c: ConnRef) {
        if let Some(i) = self.open.iter().position(|(r, _)| *r == c) {
            let (_, mut s) = self.open.remove(i);
            let _ = s.close(None);
            let _ = s.flush();
        }
    }
}

/// Carry out one of the registration's acts on `conn`; the acts it leads
/// to. Commands for the call thread go to `ask` (false: it is gone); its
/// replies are awaited on their channels, so a caller that handles a
/// command at once (a simulation) never waits. `on_link` runs at every
/// registration with the default room's call link.
pub(crate) fn act<C: Clock, R: Resolve>(
    cfg: &Config,
    reg: &mut Registration<C, R>,
    conn: &mut impl Conn,
    ask: &mut dyn FnMut(Command) -> bool,
    on_link: &mut dyn FnMut(&str),
    act: Act,
) -> Vec<Act> {
    match act {
        Act::Connect(c) => match conn.open(c) {
            Ok(()) => reg.opened(c),
            Err(e) => reg.closed(c, &e),
        },
        Act::Send(c, m) => match conn.send(c, &m) {
            Ok(()) => vec![],
            Err(e) => reg.closed(c, &e),
        },
        Act::Ping(c) => {
            conn.ping(c);
            vec![]
        }
        Act::Close(c) => {
            conn.close(c);
            vec![]
        }
        Act::Registered(relay) => {
            set_health(&cfg.health, |h| {
                h.connected = true;
                h.relay = relay.state.into();
                h.relay_detail = relay.detail;
            });
            if let Some(link) = cfg.link() {
                on_link(&link);
            }
            // Every registration (start, reconnect) pings every contact
            // install: they may have missed us while we were away.
            cfg.contacts.presence_registered();
            reg.gates(current_gates(cfg))
        }
        Act::Unregistered => {
            set_health(&cfg.health, |h| h.connected = false);
            vec![]
        }
        Act::Stun(server) => {
            set_health(&cfg.health, |h| h.stun = Some(server));
            ask(Command::Stun { server });
            vec![]
        }
        Act::Turn(server) => {
            ask(Command::Turn { server });
            vec![]
        }
        // A call link was regenerated, or a room added: tell the rendezvous.
        Act::CheckGates => reg.gates(current_gates(cfg)),
        Act::Offer { from, sealed } => match answer(cfg, ask, from, &sealed) {
            Some(a) => reg.answer(from, a),
            None => vec![],
        },
    }
}

/// Drive the [`Registration`] over a real WebSocket until `stop` is set.
fn drive(
    cfg: &Config,
    tx: &mpsc::Sender<Command>,
    on_link: impl FnOnce(&str) + Send,
    stop: &AtomicBool,
) {
    let mut on_link = Some(on_link);
    let mut on_link = |link: &str| {
        if let Some(f) = on_link.take() {
            f(link);
        }
    };
    let mut ask = |c: Command| tx.send(c).is_ok();
    let t = match target(&cfg.base) {
        Ok(t) => t,
        Err(e) => {
            warn!(rendezvous = %cfg.base, error = %e, "bad rendezvous address");
            return;
        }
    };
    let mut reg = Registration::new(
        &cfg.key,
        SystemClock::new(),
        Dns {
            host: t.host.clone(),
        },
    );
    let clock = SystemClock::new();
    let mut conn = Ws {
        t: &t,
        cfg,
        open: Vec::new(),
    };
    let mut acts = reg.poll();
    while !stop.load(Ordering::SeqCst) {
        let mut next = vec![];
        for a in acts.drain(..) {
            next.extend(act(cfg, &mut reg, &mut conn, &mut ask, &mut on_link, a));
        }
        if !next.is_empty() {
            acts = next;
            continue;
        }
        // Wait for a frame (each read times out after READ_SLICE) or the
        // next deadline. During a renewal two connections are read in turn.
        if conn.open.is_empty() {
            let until = reg.wake_at().unwrap_or(clock.monotonic() + POLL);
            while clock.monotonic() < until && !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(50));
            }
        }
        let refs: Vec<ConnRef> = conn.open.iter().map(|(r, _)| *r).collect();
        for c in refs {
            let Some(s) = conn.get(c) else { continue };
            match s.read() {
                Ok(Message::Text(t)) => acts.extend(reg.text(c, t.as_str())),
                Ok(Message::Close(_)) => {
                    conn.close(c);
                    acts.extend(reg.closed(c, "closed by the rendezvous"));
                }
                Ok(_) => reg.heard(c),
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => {
                    conn.close(c);
                    acts.extend(reg.closed(c, &e.to_string()));
                }
            }
        }
        acts.extend(reg.poll());
    }
    conn.close_all();
    set_health(&cfg.health, |h| h.connected = false);
    info!("rendezvous connection closed: the host is stopping");
}

fn open(t: &Target, cfg: &Config) -> Result<WebSocket<Box<dyn Stream>>, String> {
    let link = connect(t).map_err(|e| format!("connect {}:{}: {e}", t.host, t.port))?;
    // The rendezvous gives this host relay (TURN) credentials in `registered`,
    // once it has proved its key (a `?host=` here would ask for them in the
    // hello, which is refused while this host is not yet online). It names
    // its own mailbox, which a Worker rendezvous routes on (ADR 0004).
    let url = castcorder_link::wire::mailbox_url(&t.ws_url, &cfg.key.id());
    upgrade(url.as_str(), link)
}

/// The first server with credentials and a `turn:` or `turns:` URL among
/// `servers`, resolved, and when its credentials expire (if known). Its UDP
/// URLs come first (and their other addresses, like Cloudflare's UDP 443
/// beside 3478, are the alternates the transport moves on to when an address
/// goes unanswered); its TCP and TLS URLs follow, each reached through a
/// loopback [`turn_stream::Bridge`], so a network that blocks outbound UDP
/// still gets a relay once the UDP addresses have gone unanswered.
fn turn_server(servers: &[IceServer]) -> Option<(TurnServer, Option<u64>)> {
    servers.iter().find_map(|s| {
        let (username, password) = (s.username.clone()?, s.credential.clone()?);
        let mut addrs: Vec<SocketAddr> = vec![];
        let mut streams: Vec<SocketAddr> = vec![];
        for u in &s.urls {
            if let Some((host, port, kind)) = stream_turn(u) {
                match turn_stream::bridge(&host, port, kind) {
                    Ok(b) if !streams.contains(&b.addr()) => streams.push(b.addr()),
                    Ok(_) => {}
                    Err(e) => warn!(url = %u, error = %e, "cannot start the TURN stream bridge"),
                }
            } else if let Some(a) = turn_addr(u)
                && !addrs.contains(&a)
            {
                addrs.push(a);
            }
        }
        addrs.extend(streams);
        let (&addr, alternates) = addrs.split_first()?;
        Some((
            TurnServer {
                addr,
                username,
                password,
                alternates: alternates.to_vec(),
            },
            expiry_of(s),
        ))
    })
}

/// A TURN URL over TCP or TLS (`turn:H:P?transport=tcp`, `turns:H:P`) as
/// host, port and kind. The default port is 3478, and 5349 for `turns:`.
fn stream_turn(url: &str) -> Option<(String, u16, turn_stream::Kind)> {
    let (rest, kind, default) = if let Some(r) = url.strip_prefix("turns:") {
        (r, turn_stream::Kind::Tls, 5349)
    } else {
        let r = url.strip_prefix("turn:")?;
        let tcp = r
            .split_once('?')
            .is_some_and(|(_, q)| q.split('&').any(|kv| kv == "transport=tcp"));
        if !tcp {
            return None;
        }
        (r, turn_stream::Kind::Tcp, 3478)
    };
    let hostport = rest.split_once('?').map_or(rest, |(h, _)| h);
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => match p.parse() {
            Ok(p) => (h, p),
            Err(_) => (hostport, default),
        },
        _ => (hostport, default),
    };
    Some((host.trim_matches(['[', ']']).to_string(), port, kind))
}

/// `turn:HOST[:PORT][?transport=udp]` to a socket address (UDP only).
fn turn_addr(url: &str) -> Option<SocketAddr> {
    let rest = url.strip_prefix("turn:")?;
    let (hostport, query) = rest.split_once('?').unwrap_or((rest, ""));
    if query
        .split('&')
        .any(|kv| kv.starts_with("transport=") && kv != "transport=udp")
    {
        return None;
    }
    resolve_udp(hostport)
}

/// `stun:HOST[:PORT]` to a socket address (`stuns:` is not spoken).
fn stun_addr(url: &str) -> Option<SocketAddr> {
    let rest = url.strip_prefix("stun:")?;
    resolve_udp(rest.split_once('?').map_or(rest, |(h, _)| h))
}

/// `HOST[:PORT]` (port 3478 when absent; IPv6 in brackets) resolved,
/// preferring IPv4.
fn resolve_udp(hostport: &str) -> Option<SocketAddr> {
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => match p.parse() {
            Ok(p) => (h, p),
            Err(_) => (hostport, 3478),
        },
        _ => (hostport, 3478),
    };
    let all: Vec<SocketAddr> = (host.trim_matches(['[', ']']), port)
        .to_socket_addrs()
        .ok()?
        .collect();
    all.iter().find(|a| a.is_ipv4()).or(all.first()).copied()
}

/// What answers a sealed offer. The rendezvous mailbox and the LAN
/// listener's `POST /mailbox` (castcorder-host `lan`) share it, so an offer
/// is decided the same way whichever way it came: the LAN changes the route,
/// never what a device may do.
pub(crate) struct Answerer<'a> {
    /// The host key the offer is sealed to.
    pub key: &'a castcorder_link::HostKey,
    /// Every room's call secret.
    pub secret: &'a SharedSecrets,
    /// Link requests.
    pub persons: &'a crate::person::Persons,
    /// Contact requests, presence pings and contact links.
    pub contacts: &'a crate::contact::Contacts,
}

impl Config {
    /// What answers this host's sealed offers.
    pub(crate) fn answerer(&self) -> Answerer<'_> {
        Answerer {
            key: &self.key,
            secret: &self.secret,
            persons: &self.persons,
            contacts: &self.contacts,
        }
    }
}

/// How a sealed offer was answered.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answered {
    /// The sealed answer (base64url).
    Sealed(String),
    /// Opened, but nothing is told back: only a contact's install is
    /// answered (a presence ping, a contact link).
    Silent,
    /// Not sealed to this host's key (or not an offer): nothing can be
    /// sealed back.
    NotMine,
}

/// Open one guest's sealed offer and answer it, sealed; `None`:
/// unanswerable (see [`Answered`]). Commands for the call thread go to `ask`.
pub(crate) fn answer(
    cfg: &Config,
    ask: &mut dyn FnMut(Command) -> bool,
    from: u64,
    sealed: &str,
) -> Option<String> {
    match answer_offer(&cfg.answerer(), ask, from, sealed) {
        Answered::Sealed(s) => Some(s),
        Answered::Silent | Answered::NotMine => None,
    }
}

/// [`answer`], for any route: what `a` makes of the sealed offer `sealed`
/// from connection `from` (a rendezvous guest connection, or a LAN one).
pub(crate) fn answer_offer(
    a: &Answerer<'_>,
    ask: &mut dyn FnMut(Command) -> bool,
    from: u64,
    sealed: &str,
) -> Answered {
    let Some((plain, reply)) = unb64(sealed.trim()).and_then(|s| a.key.open_offer(&s).ok()) else {
        warn!(
            guest_conn = from,
            "offer could not be opened with the host key; ignored"
        );
        return Answered::NotMine;
    };
    // This host's own reachability self-check (castcorder-host `reach`).
    if let Some(r) = crate::reach::answer(&plain) {
        return Answered::Sealed(b64(&reply.seal(to_json(&r).as_bytes())));
    }
    let secrets = match a.secret.lock() {
        Ok(s) => s.clone(),
        Err(p) => p.into_inner().clone(),
    };
    let parsed =
        serde_json::from_slice::<OfferPlain>(&plain).map(|o| (secrets.room_of(&o.secret), o));
    let result = match parsed {
        Err(e) => AnswerPlain::Rejected(format!("bad offer: {e}")),
        // A link request needs no call secret: the link code is its own.
        Ok((_, o)) if o.link.is_some() => AnswerPlain::Link(a.persons.answer(&o, crate::wall_ms())),
        // A presence ping: only a contact's install is answered, and anyone
        // else hears nothing at all (castcorder-host `presence`).
        Ok((_, o)) if o.presence.is_some() => {
            let Some(p) = a.contacts.answer_presence(&o, crate::wall_ms()) else {
                return Answered::Silent;
            };
            AnswerPlain::Presence(p)
        }
        // A contact link: like a presence ping, only a contact's install is
        // answered (castcorder-host `contact_link`), then the host thread
        // accepts it as a sync-only connection.
        Ok((_, o)) if o.contact_link => {
            let Some(peer) = a.contacts.answer_link(&o, crate::wall_ms()) else {
                return Answered::Silent;
            };
            info!(guest_conn = from, device = %peer.device, person = %peer.person, "contact link offer");
            let (reply_tx, rx) = mpsc::channel();
            let sent = ask(Command::ContactLink {
                peer,
                offer_sdp: o.sdp,
                reply: reply_tx,
            });
            match sent
                .then(|| rx.recv_timeout(Duration::from_secs(10)).ok())
                .flatten()
            {
                Some(Ok(sdp)) => AnswerPlain::Sdp(sdp),
                Some(Err(e)) => AnswerPlain::Rejected(e),
                None => AnswerPlain::Rejected("host thread not answering".into()),
            }
        }
        // A contact request needs no call secret either: the contact code
        // is its own.
        Ok((_, o)) if o.contact.is_some() => {
            AnswerPlain::Contact(a.contacts.answer(&o, crate::wall_ms()))
        }
        // A status query needs no call secret: the host answers for the
        // rooms the device's key was in, so a regenerated link still works.
        Ok((current, o)) if o.status => {
            // Only whether the link it came through still opens a room (cast-lot).
            // and the name of that room, for the lobby.
            let link_changed = current.is_none();
            let (reply_tx, rx) = mpsc::channel();
            let sent = ask(Command::HostStatus {
                device: o.device,
                proof: o.proof,
                cert: o.cert,
                nonce: o.sdp,
                audience: a.key.id().encode(),
                via: current,
                reply: reply_tx,
            });
            match sent
                .then(|| rx.recv_timeout(Duration::from_secs(10)).ok())
                .flatten()
            {
                Some(Ok(mut st)) => {
                    st.link_changed = link_changed;
                    AnswerPlain::Status(st)
                }
                Some(Err(e)) => AnswerPlain::Rejected(e),
                None => AnswerPlain::Rejected("host thread not answering".into()),
            }
        }
        Ok((None, o)) => {
            warn!(guest_conn = from, "offer rejected: wrong call secret");
            crate::room::decision(&o.device, "guest", "enter", false, "wrong call secret");
            AnswerPlain::Rejected("wrong call secret (ask the host for a fresh link)".into())
        }
        // The device key proof is checked by the host thread (room), before
        // any room decision, with this host's id as its audience.
        Ok((Some(room), o)) => {
            let name = crate::http::clean_name(&o.name);
            info!(guest_conn = from, name = %name, room = %room, "offer through the mailbox");
            let (reply_tx, rx) = mpsc::channel();
            let sent = ask(Command::Offer {
                room: Some(room),
                name,
                offer_sdp: o.sdp,
                device: o.device,
                password: o.password,
                proof: o.proof,
                cert: o.cert,
                audience: a.key.id().encode(),
                at_host: false,
                sync_only: o.sync_only,
                call: o.call,
                reply: reply_tx,
            });
            match sent
                .then(|| rx.recv_timeout(Duration::from_secs(10)).ok())
                .flatten()
            {
                Some(Ok(sdp)) => AnswerPlain::Sdp(sdp),
                Some(Err(e)) => AnswerPlain::Rejected(e),
                None => AnswerPlain::Rejected("host thread not answering".into()),
            }
        }
    };
    Answered::Sealed(b64(&reply.seal(to_json(&result).as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An address that never answers costs [`connect_any`]'s per-address
    /// wait, not the system's, before the next address is tried (cast-4cce).
    #[test]
    fn an_address_that_never_answers_falls_through_to_the_next_quickly() {
        // A listener that never accepts, its queue filled: a further
        // connection gets no answer at all (or, where the system refuses
        // instead, fails at once).
        let blackhole = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let hole = blackhole.local_addr().unwrap();
        let mut held = Vec::new();
        while held.len() < 4096 {
            match TcpStream::connect_timeout(&hole, Duration::from_millis(200)) {
                Ok(s) => held.push(s),
                Err(_) => break,
            }
        }
        let working = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let good = working.local_addr().unwrap();
        let started = Instant::now();
        let tcp = connect_any(&[hole, good], Duration::from_millis(500)).unwrap();
        assert_eq!(tcp.peer_addr().unwrap(), good);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "took {:?}",
            started.elapsed()
        );
        // None answers: the last error, within the waits.
        drop(working);
        let started = Instant::now();
        assert!(connect_any(&[hole, good], Duration::from_millis(500)).is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(connect_any(&[], Duration::from_millis(500)).is_err());
        drop(blackhole);
    }
    use crate::registration::renew_in;

    /// A WebSocket client of a server on a thread: the server accepts, then
    /// runs `serve` on its side. The client reads in short slices, as the
    /// registration does.
    fn ws_pair(
        serve: impl FnOnce(&mut WebSocket<TcpStream>) + Send + 'static,
    ) -> WebSocket<Box<dyn Stream>> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            serve(&mut ws);
        });
        let tcp = TcpStream::connect(addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let stream: Box<dyn Stream> = Box::new(tcp);
        tungstenite::client(format!("ws://{addr}/"), stream)
            .unwrap()
            .0
    }

    /// Read as the registration loop does: slices of `slice`, the silence
    /// kept in `live`, until an error or `give_up`.
    fn hold(
        ws: &mut WebSocket<Box<dyn Stream>>,
        live: &mut Liveness,
        slice: Duration,
        give_up: Duration,
    ) -> Option<String> {
        let end = Instant::now() + give_up;
        while Instant::now() < end {
            match read_msg_until(ws, Some(Instant::now() + slice), None, live) {
                Ok(_) => {}
                Err(e) => return Some(e),
            }
        }
        None
    }

    #[test]
    fn a_slow_rendezvous_still_gets_its_handshake() {
        // The handshake reply comes 400 ms late, past READ_SLICE (100 ms):
        // the upgrade must wait for it (it failed with os error 10060 on
        // Windows, "interrupted" elsewhere).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(400));
            // The host names itself: Cloudflare may turn away a request
            // that does not (cast-lxt.5).
            #[allow(clippy::result_large_err)] // tungstenite's callback type
            let _ws = tungstenite::accept_hdr(
                tcp,
                |req: &tungstenite::handshake::server::Request, resp| {
                    assert_eq!(req.headers()["user-agent"], USER_AGENT);
                    Ok(resp)
                },
            )
            .unwrap();
            thread::sleep(Duration::from_millis(500));
        });
        let tcp = TcpStream::connect(addr).unwrap();
        let sock = tcp.try_clone().unwrap();
        let link = Link {
            stream: Box::new(tcp),
            sock,
        };
        let r = upgrade(&format!("ws://{addr}/"), link);
        assert!(r.is_ok(), "{:?}", r.err());
    }

    #[test]
    fn a_quiet_rendezvous_is_pinged_across_short_reads_and_a_dead_one_noticed() {
        // A Worker rendezvous sends nothing while the host is idle; the
        // runtime only answers pings. Reads slice every 50 ms (shorter than
        // the ping delay, as GATE_CHECK is): the host must still ping.
        let pings = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = pings.clone();
        let mut ws = ws_pair(move |ws| {
            ws.get_mut()
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let end = Instant::now() + Duration::from_secs(3);
            while Instant::now() < end {
                match ws.read() {
                    Ok(Message::Ping(_)) => {
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e))
                        if e.kind() == io::ErrorKind::WouldBlock
                            || e.kind() == io::ErrorKind::TimedOut => {}
                    Err(_) => return,
                }
                let _ = ws.flush();
            }
        });
        let mut live = Liveness::with(Duration::from_millis(200), Duration::from_millis(600));
        let ended = hold(
            &mut ws,
            &mut live,
            Duration::from_millis(50),
            Duration::from_millis(1500),
        );
        assert_eq!(
            ended, None,
            "a rendezvous that answers pings stays connected"
        );
        assert!(
            pings.load(Ordering::SeqCst) >= 2,
            "the host pinged a quiet rendezvous"
        );

        // A connection that died quietly: nothing comes back, not even a
        // pong. The host gives up after the timeout and reconnects.
        let mut dead = ws_pair(|_| thread::sleep(Duration::from_secs(5)));
        let mut live = Liveness::with(Duration::from_millis(200), Duration::from_millis(600));
        let t0 = Instant::now();
        let ended = hold(
            &mut dead,
            &mut live,
            Duration::from_millis(50),
            Duration::from_secs(3),
        );
        assert_eq!(ended.as_deref(), Some("no traffic from the rendezvous"));
        assert!(
            t0.elapsed() < Duration::from_millis(1500),
            "noticed in {:?}",
            t0.elapsed()
        );
    }

    fn test_persons() -> crate::person::Persons {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("castcorder-rv-person-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::person::Persons::load_or_create(&dir, &HostKey::from_secret([3; 32]), 1).unwrap()
    }

    fn test_contacts() -> crate::contact::Contacts {
        let persons = test_persons();
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("castcorder-rv-contacts-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::contact::Contacts::load(&dir, &HostKey::from_secret([3; 32]), persons, 1).unwrap()
    }

    #[test]
    fn rendezvous_urls_parse() {
        let t = target("https://rv.example.org").unwrap();
        assert_eq!(
            (t.tls, t.host.as_str(), t.port),
            (true, "rv.example.org", 443)
        );
        assert_eq!(t.ws_url, "wss://rv.example.org/ws");
        let t = target("http://127.0.0.1:48080/").unwrap();
        assert_eq!(
            (t.tls, t.host.as_str(), t.port),
            (false, "127.0.0.1", 48080)
        );
        assert_eq!(t.ws_url, "ws://127.0.0.1:48080/ws");
        assert!(target("ftp://x").is_err());
        assert!(target("http://").is_err());
    }

    #[test]
    fn renewal_is_due_at_80_percent_of_the_remaining_life() {
        let now = 1_000_000;
        let due = |e: u64| renew_in(e, now).as_secs();
        assert_eq!(due(1000100), 80);
        assert_eq!(due(1086400), 69_120);
        // Nearly out of time, or already past: soon, never a busy loop.
        assert_eq!(due(1000002), 5);
        assert_eq!(due(999000), 5);
        // The expiry: the field when there is one (Cloudflare's usernames
        // are opaque), else the coturn REST username's prefix.
        let s = |u: &str, expires| IceServer {
            username: Some(u.into()),
            expires,
            ..Default::default()
        };
        assert_eq!(expiry_of(&s("1086400:host", None)), Some(1086400));
        assert_eq!(expiry_of(&s("0a1b2c", Some(7))), Some(7));
        assert_eq!(expiry_of(&s("nonsense", None)), None);
    }

    #[test]
    fn stream_turn_urls_are_recognised() {
        use turn_stream::Kind::{Tcp, Tls};
        let s = stream_turn;
        assert_eq!(s("turns:h:5349"), Some(("h".into(), 5349, Tls)));
        assert_eq!(s("turns:h"), Some(("h".into(), 5349, Tls)));
        assert_eq!(s("turns:h:443?transport=tcp"), Some(("h".into(), 443, Tls)));
        assert_eq!(s("turn:h:80?transport=tcp"), Some(("h".into(), 80, Tcp)));
        assert_eq!(s("turn:h?transport=tcp"), Some(("h".into(), 3478, Tcp)));
        assert_eq!(
            s("turn:[::1]:3478?transport=tcp"),
            Some(("::1".into(), 3478, Tcp))
        );
        assert_eq!(s("turn:h:3478?transport=udp"), None);
        assert_eq!(s("turn:h:3478"), None);
        assert_eq!(s("stun:h"), None);
    }

    #[test]
    fn turn_urls_parse() {
        let a = |s: &str| turn_addr(s).map(|a| a.to_string());
        assert_eq!(a("turn:127.0.0.1:3478").as_deref(), Some("127.0.0.1:3478"));
        assert_eq!(
            a("turn:127.0.0.1?transport=udp").as_deref(),
            Some("127.0.0.1:3478")
        );
        assert_eq!(a("turn:[::1]:5349").as_deref(), Some("[::1]:5349"));
        assert_eq!(a("turn:127.0.0.1:3478?transport=tcp"), None);
        assert_eq!(a("turns:127.0.0.1:5349"), None);
        assert_eq!(a("stun:127.0.0.1:3478"), None);
        let st = |s: &str| stun_addr(s).map(|a| a.to_string());
        assert_eq!(st("stun:127.0.0.1:3479").as_deref(), Some("127.0.0.1:3479"));
        assert_eq!(st("stun:127.0.0.1").as_deref(), Some("127.0.0.1:3478"));
        assert_eq!(st("stun:[::1]:19302").as_deref(), Some("[::1]:19302"));
        assert_eq!(st("stuns:127.0.0.1:5349"), None);
        assert_eq!(st("turn:127.0.0.1:3478"), None);
        let servers = vec![
            IceServer {
                urls: vec!["stun:127.0.0.1:3479".into()],
                ..Default::default()
            },
            IceServer {
                urls: vec![
                    "turn:127.0.0.1:3478?transport=tcp".into(),
                    "turn:127.0.0.1:3478?transport=udp".into(),
                    "turns:127.0.0.1:5349?transport=tcp".into(),
                    "turn:127.0.0.1:443?transport=udp".into(),
                    "turn:127.0.0.1:3478".into(),
                ],
                username: Some("1:h".into()),
                credential: Some("pw".into()),
                expires: None,
            },
        ];
        // Every UDP URL, in order and once, then the stream URLs (each its own
        // loopback bridge, the same bridge for a repeated URL).
        let (server, expires) = turn_server(&servers).unwrap();
        assert_eq!(expires, Some(1));
        assert_eq!(server.addr, "127.0.0.1:3478".parse().unwrap());
        assert_eq!(server.alternates.len(), 3, "udp 443, then two bridges");
        assert_eq!(server.alternates[0], "127.0.0.1:443".parse().unwrap());
        for a in &server.alternates[1..] {
            assert!(a.ip().is_loopback() && a.port() != 3478 && a.port() != 5349);
        }
        assert_ne!(server.alternates[1], server.alternates[2]);
        assert_eq!(turn_server(&servers).unwrap().0, server);
    }

    #[test]
    fn keys_and_secrets_persist() {
        let dir = std::env::temp_dir().join(format!("castcorder-rv-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let k1 = host_key(&dir).unwrap();
        let k2 = host_key(&dir).unwrap();
        assert_eq!(k1.id(), k2.id());
        let s1 = call_secret(&dir.join("call")).unwrap();
        assert_eq!(s1, call_secret(&dir.join("call")).unwrap());
        assert_ne!(s1, call_secret(&dir.join("other")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The admission check end to end through the real sealing: a wrong
    /// secret is rejected without reaching the host thread; the right one is
    /// handed to `accept()`'s command.
    #[test]
    fn wrong_call_secret_is_rejected() {
        let key = HostKey::from_secret([3; 32]);
        let cfg = Config {
            health: Default::default(),
            base: "http://127.0.0.1:1".into(),
            key: HostKey::from_secret([3; 32]),
            secret: Arc::new(Mutex::new(Secrets {
                rooms: [
                    ("other".to_string(), CallSecret([6; 16])),
                    ("show".to_string(), CallSecret([7; 16])),
                ]
                .into(),
                default: "show".into(),
            })),
            version: "0.0.0".into(),
            persons: test_persons(),
            contacts: test_contacts(),
        };
        let (tx, rx) = mpsc::channel();
        let seal = |secret: &CallSecret, eph: u8| {
            let plain = OfferPlain {
                secret: secret.encode(),
                name: "B!".into(),
                sdp: "v=0".into(),
                device: "dev-b".into(),
                password: Some("pw".into()),
                proof: Some(castcorder_link::identity::sign_offer(
                    &[9; 32],
                    &key.id().encode(),
                    None,
                    1,
                    "v=0",
                )),
                sync_only: false,
                status: false,
                call: None,
                cert: None,
                link: None,
                contact: None,
                contact_link: false,
                presence: None,
            };
            castcorder_link::GuestSeal::seal(&key.id(), [eph; 32], to_json(&plain).as_bytes())
                .unwrap()
        };
        let open = |g: &castcorder_link::GuestSeal, s: &str| -> AnswerPlain {
            serde_json::from_slice(&g.open_reply(&unb64(s).unwrap()).unwrap()).unwrap()
        };

        let (sealed, guest) = seal(&CallSecret([8; 16]), 1);
        let a = answer(&cfg, &mut |c| tx.send(c).is_ok(), 5, &b64(&sealed)).unwrap();
        assert!(
            matches!(open(&guest, &a), AnswerPlain::Rejected(r) if r.contains("wrong call secret"))
        );
        assert!(
            rx.try_recv().is_err(),
            "a rejected offer must not reach the host"
        );

        let (sealed, guest) = seal(&CallSecret([7; 16]), 2);
        let key_id = key.id();
        let host = thread::spawn(move || match rx.recv().unwrap() {
            Command::Offer {
                room,
                name,
                offer_sdp,
                device,
                password,
                proof,
                cert: _,
                audience,
                at_host,
                sync_only,
                call,
                reply,
            } => {
                assert!(!sync_only && call.is_none());
                assert_eq!((name.as_str(), offer_sdp.as_str()), ("B!", "v=0"));
                // The secret picked the room.
                assert_eq!(room.as_deref(), Some("show"));
                // The proof reaches the host thread, for this host id.
                assert_eq!(audience, key_id.encode());
                assert!(proof.is_some_and(|p| {
                    castcorder_link::identity::verify_offer(&p, &audience, "v=0", 1).is_ok()
                }));
                assert_eq!(
                    (device.as_str(), password.as_deref()),
                    ("dev-b", Some("pw"))
                );
                assert!(
                    !at_host,
                    "an offer through the rendezvous is never at the host"
                );
                reply.send(Ok("answer-sdp".into())).unwrap();
            }
            _ => panic!("expected an offer"),
        });
        let a = answer(&cfg, &mut |c| tx.send(c).is_ok(), 6, &b64(&sealed)).unwrap();
        host.join().unwrap();
        assert_eq!(open(&guest, &a), AnswerPlain::Sdp("answer-sdp".into()));
    }

    /// A link request (an empty call secret) is answered by the person, not
    /// the host thread, through the real sealing: pending until approved.
    #[test]
    fn a_link_request_needs_no_call_secret_and_skips_the_host_thread() {
        let cfg = Config {
            health: Default::default(),
            base: "http://127.0.0.1:1".into(),
            key: HostKey::from_secret([3; 32]),
            secret: Arc::new(Mutex::new(Secrets {
                rooms: [("show".to_string(), CallSecret([7; 16]))].into(),
                default: "show".into(),
            })),
            version: "0.0.0".into(),
            persons: test_persons(),
            contacts: test_contacts(),
        };
        let code = cfg.persons.new_code(crate::wall_ms()).unwrap();
        let me = HostKey::from_secret([8; 32]);
        let (tx, rx) = mpsc::channel();
        let mut exchange = |sealed: &[u8]| {
            answer(&cfg, &mut |c| tx.send(c).is_ok(), 1, &b64(sealed))
                .and_then(|a| unb64(&a))
                .ok_or_else(|| "no answer".to_string())
        };
        // Refused with an unknown code; never reaches the host thread.
        let mut bogus = code.clone();
        bogus.secret = [0; 16];
        let r = crate::person::request_link(
            &bogus,
            &me,
            "Laptop",
            castcorder_link::DeviceKind::App,
            &mut exchange,
            Instant::now(),
        );
        assert!(matches!(r, Err(w) if w.contains("unknown")));
        assert!(rx.try_recv().is_err());
        // The real code claims it and waits (the deadline stops the asking).
        let r = crate::person::request_link(
            &code,
            &me,
            "Laptop",
            castcorder_link::DeviceKind::App,
            &mut exchange,
            Instant::now(),
        );
        assert!(matches!(r, Err(w) if w.contains("in time")));
        assert!(rx.try_recv().is_err());
        assert_eq!(cfg.persons.view(crate::wall_ms()).requests.len(), 1);
    }

    /// A contact request (an empty call secret) is answered by the contacts,
    /// not the host thread, through the real sealing: accepted at once.
    #[test]
    fn a_contact_request_needs_no_call_secret_and_skips_the_host_thread() {
        let cfg = Config {
            health: Default::default(),
            base: "http://127.0.0.1:1".into(),
            key: HostKey::from_secret([3; 32]),
            secret: Arc::new(Mutex::new(Secrets {
                rooms: [("show".to_string(), CallSecret([7; 16]))].into(),
                default: "show".into(),
            })),
            version: "0.0.0".into(),
            persons: test_persons(),
            contacts: test_contacts(),
        };
        let code = cfg.contacts.new_code(crate::wall_ms()).unwrap();
        // Another person's app install.
        let me = HostKey::from_secret([8; 32]);
        let dir = std::env::temp_dir().join(format!("castcorder-rv-other-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let other = crate::person::Persons::load_or_create(&dir, &me, 1).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut exchange = |sealed: &[u8]| {
            answer(&cfg, &mut |c| tx.send(c).is_ok(), 1, &b64(sealed))
                .and_then(|a| unb64(&a))
                .ok_or_else(|| "no answer".to_string())
        };
        let mut bogus = code.clone();
        bogus.secret = [0; 16];
        let r = crate::contact::request_contact(
            &bogus,
            &me,
            &other.cert(),
            "Bob",
            &mut exchange,
            Instant::now(),
        );
        assert!(matches!(r, Err(w) if w.contains("unknown")));
        let r = crate::contact::request_contact(
            &code,
            &me,
            &other.cert(),
            "Bob",
            &mut exchange,
            Instant::now(),
        );
        assert!(r.is_ok(), "{r:?}");
        assert!(rx.try_recv().is_err());
        let v = cfg.contacts.view(crate::wall_ms());
        assert_eq!(v.contacts.len(), 1);
        assert_eq!(v.contacts[0].name, "Bob");
    }

    /// Regenerating the link: the old secret no longer admits, the new one
    /// does, and the file holds the new one (so it survives a restart).
    #[test]
    fn regenerated_link_rotates_the_secret() {
        let dir = std::env::temp_dir().join(format!("castcorder-rv-rot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = call_secret(&dir).unwrap();
        let cfg = Config {
            health: Default::default(),
            base: "http://127.0.0.1:1".into(),
            key: HostKey::from_secret([3; 32]),
            secret: Arc::new(Mutex::new(Secrets {
                rooms: [("show".to_string(), old.clone())].into(),
                default: "show".into(),
            })),
            version: "0.0.0".into(),
            persons: test_persons(),
            contacts: test_contacts(),
        };
        let old_link = cfg.link();
        let new = regenerate_secret(&dir, "show", &cfg.secret).unwrap();
        assert_ne!(new, old);
        assert_eq!(cfg.secrets().room_of(&old.encode()), None);
        assert_eq!(
            cfg.secrets().room_of(&new.encode()).as_deref(),
            Some("show")
        );
        assert_eq!(call_secret(&dir).unwrap(), new);
        assert_ne!(cfg.link(), old_link);
        assert_eq!(cfg.link(), Some(cfg.link_base().link(&new)));
        // A guest with the old link is rejected through the real sealing.
        let (tx, rx) = mpsc::channel();
        let plain = OfferPlain {
            secret: old.encode(),
            name: "B".into(),
            sdp: "v=0".into(),
            device: "dev-b".into(),
            password: None,
            proof: None,
            sync_only: false,
            status: false,
            call: None,
            cert: None,
            link: None,
            contact: None,
            contact_link: false,
            presence: None,
        };
        let (sealed, guest) =
            castcorder_link::GuestSeal::seal(&cfg.key.id(), [4; 32], to_json(&plain).as_bytes())
                .unwrap();
        let a = answer(&cfg, &mut |c| tx.send(c).is_ok(), 7, &b64(&sealed)).unwrap();
        let r: AnswerPlain =
            serde_json::from_slice(&guest.open_reply(&unb64(&a).unwrap()).unwrap()).unwrap();
        assert!(matches!(r, AnswerPlain::Rejected(w) if w.contains("wrong call secret")));
        assert!(rx.try_recv().is_err());
        // A status query with that old link still reaches the host: it
        // needs no call secret, only the device key (cast-zr8).
        let plain = OfferPlain {
            status: true,
            sdp: "nonce-1".into(),
            ..plain
        };
        let (sealed, guest) =
            castcorder_link::GuestSeal::seal(&cfg.key.id(), [5; 32], to_json(&plain).as_bytes())
                .unwrap();
        let host = thread::spawn(move || match rx.recv().unwrap() {
            Command::HostStatus {
                device,
                nonce,
                reply,
                ..
            } => {
                assert_eq!((device.as_str(), nonce.as_str()), ("dev-b", "nonce-1"));
                let st = castcorder_link::wire::HostStatus {
                    rooms: vec![castcorder_link::wire::RoomStatus {
                        room: "show".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                reply.send(Ok(st)).unwrap();
            }
            _ => panic!("expected a status query"),
        });
        let a = answer(&cfg, &mut |c| tx.send(c).is_ok(), 8, &b64(&sealed)).unwrap();
        host.join().unwrap();
        let r: AnswerPlain =
            serde_json::from_slice(&guest.open_reply(&unb64(&a).unwrap()).unwrap()).unwrap();
        // The old link is named as old (cast-lot), nothing more.
        assert!(
            matches!(r, AnswerPlain::Status(st) if st.rooms[0].room == "show" && st.link_changed)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
