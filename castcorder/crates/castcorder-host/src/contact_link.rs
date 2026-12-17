//! Contact links, opening side (ADR 0005, docs/design.md "Contact links"):
//! an on-demand sync-only connection from this app install to one of a
//! contact's installs.
//!
//! - Opened when there is something to ask, and only to an install shown
//!   online (castcorder-host `presence`). The offer is sealed to that
//!   install's key like a presence ping, marked `contact_link`, carries
//!   this install's certificate, and its proof signs the SDP. The other side
//!   answers only a current contact (anyone else hears nothing), then
//!   accepts it as a sync-only connection: data channels only.
//! - The offering side is a [`Dialer`] on its own UDP socket. It offers its
//!   host candidates and its server-reflexive address (asked of the STUN
//!   server the rendezvous named, from that socket), and gathers no relay
//!   candidate of its own (no TURN credentials are minted for it). Across
//!   two routers that is what lets the other side's relay (or, through
//!   endpoint-independent NATs, its server-reflexive address) reach it: the
//!   other side's ICE checks open a TURN permission for that address.
//! - One link per install, reused while open; closed after [`IDLE`] with
//!   nothing asked (the other side closes it after a minute too).
//! - All links live on one thread ([`spawn`]); an offer and its answer go
//!   through the rendezvous on a short-lived thread of their own, so a slow
//!   rendezvous never stalls the open links' heartbeats.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use castcorder_link::identity::{self, device_id};
use castcorder_link::wire::{AnswerPlain, OfferPlain, from_json, to_json};
use castcorder_link::{GuestSeal, HostId};
use castcorder_port_clock::SystemClock;
use castcorder_port_net::UdpDatagramSocket;
use castcorder_protocol::rpc::RpcClient;
use castcorder_protocol::{Request, RequestId, Response, SharedRoom};
use castcorder_transport::GuestChannel;
use castcorder_transport::dial::{DialTiming, Dialer};
use serde::Serialize;
use tracing::{debug, info, warn};

use crate::person::Exchange;
use crate::presence::Me;

/// A link with nothing asked for this long is closed.
pub const IDLE: Duration = Duration::from_secs(60);

/// How often invites waiting for an install online are looked at.
const INVITES_EVERY: Duration = Duration::from_millis(500);

/// How long one request waits for its answer (opening the link included).
pub const WAIT: Duration = Duration::from_secs(20);

/// How long a patient ask ([`Links::ask_patiently`]) keeps trying: two
/// [`WAIT`]s, so a link that was dialled while the network was down (and
/// spent its whole connect timeout failing) still gets a full try after.
pub const PATIENCE: Duration = Duration::from_secs(40);

/// How long a patient ask waits before trying a failed link again.
const RETRY_EVERY: Duration = Duration::from_secs(1);

/// After a failed dial of an install, the first wait before dialling it again.
/// Each dial is a new rendezvous WebSocket (a Worker request), and Home asks
/// for each online contact install every 20 s: without a wait, a contact
/// that cannot be reached cost about one WebSocket a second (cast-ws1).
const COOLDOWN_MIN: Duration = Duration::from_secs(2);

/// The longest wait before dialling an install that keeps failing.
const COOLDOWN_MAX: Duration = Duration::from_secs(60);

/// What a refused ask says (and so what [`Links::ask_patiently`] sees).
const COOLING: &str = "contact link not retried yet";

/// The installs whose last dials failed, and until when they are not dialled
/// again: the wait doubles with each failure and is forgotten on a success.
#[derive(Default)]
struct Cooldowns {
    failed: BTreeMap<[u8; 32], (Instant, Duration)>,
}

impl Cooldowns {
    /// How long until `key` may be dialled (`None`: now).
    fn left(&self, key: &[u8; 32], now: Instant) -> Option<Duration> {
        let (until, _) = self.failed.get(key)?;
        until.checked_duration_since(now).filter(|d| !d.is_zero())
    }

    fn failed(&mut self, key: [u8; 32], now: Instant) {
        let wait = self
            .failed
            .get(&key)
            .map_or(COOLDOWN_MIN, |(_, w)| (*w * 2).min(COOLDOWN_MAX));
        self.failed.insert(key, (now + wait, wait));
    }

    fn opened(&mut self, key: &[u8; 32]) {
        self.failed.remove(key);
    }
}

type Dial = Dialer<UdpDatagramSocket, SystemClock>;
type Reply = mpsc::Sender<Result<Response, String>>;

/// One request for a contact's install.
struct Ask {
    to: HostId,
    request: Request,
    reply: Reply,
}

/// The contact links of this install (cheap to clone).
#[derive(Clone)]
pub struct Links {
    tx: mpsc::Sender<Ask>,
}

/// The rooms one install of a contact shares with this install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InstallRooms {
    /// The install's device name.
    pub device: String,
    /// Its rooms this install shares, as it told them.
    pub rooms: Vec<SharedRoom>,
}

/// The rooms a contact shares with this install, from each install shown
/// online (`GET /contacts/rooms`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SharedView {
    /// Installs that answered.
    pub installs: Vec<InstallRooms>,
    /// Installs that did not, with why.
    pub failed: Vec<String>,
}

impl Links {
    /// Ask the contact install `to` over its link (opened if need be),
    /// waiting at most [`WAIT`].
    pub fn ask(&self, to: HostId, request: Request) -> Result<Response, String> {
        self.ask_by(to, request, Instant::now() + WAIT)
    }

    fn ask_by(&self, to: HostId, request: Request, end: Instant) -> Result<Response, String> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(Ask { to, request, reply })
            .map_err(|_| "contact links are not running".to_string())?;
        let left = end.saturating_duration_since(Instant::now());
        rx.recv_timeout(left + Duration::from_secs(1))
            .map_err(|_| "no answer over the contact link".to_string())?
    }

    /// Ask as [`Links::ask`], but while the link itself fails (not opened,
    /// closed, no answer) try again every [`RETRY_EVERY`] until
    /// [`PATIENCE`] has passed; each try waits at most [`WAIT`]. Only for requests that are safe to repeat: a contact's
    /// install that is unreachable for a few seconds (a lost uplink, its
    /// restart, the rendezvous redeployed) is still heard. An answer, even
    /// an error, is final.
    pub fn ask_patiently(&self, to: HostId, request: Request) -> Result<Response, String> {
        let end = Instant::now() + PATIENCE;
        loop {
            let by = end.min(Instant::now() + WAIT);
            match self.ask_by(to, request.clone(), by) {
                Err(why) if Instant::now() + RETRY_EVERY < end => {
                    debug!(device = %to.short(), why = %why, "contact link failed; asking again");
                    thread::sleep(RETRY_EVERY);
                }
                r => return r,
            }
        }
    }

    /// The rooms contact `person` shares with this install, asked of each
    /// of their installs shown online (patiently: [`Links::ask_patiently`]).
    pub fn shared_rooms(&self, contacts: &crate::contact::Contacts, person: &str) -> SharedView {
        let installs = contacts.online_installs(person, crate::wall_ms());
        let asks: Vec<_> = installs
            .into_iter()
            .map(|(to, name)| {
                let links = self.clone();
                thread::spawn(move || (name, links.ask_patiently(to, Request::SharedRooms)))
            })
            .collect();
        let mut out = SharedView::default();
        for a in asks {
            let Ok((device, r)) = a.join() else {
                continue;
            };
            match r {
                Ok(Response::SharedRooms(rooms)) => {
                    out.installs.push(InstallRooms { device, rooms })
                }
                Ok(Response::Error { message, .. }) => {
                    out.failed.push(format!("{device}: {message}"))
                }
                Ok(other) => out
                    .failed
                    .push(format!("{device}: unexpected answer {other:?}")),
                Err(e) => out.failed.push(format!("{device}: {e}")),
            }
        }
        out
    }
}

/// Seal a contact link offer (`sdp`) to `to` from `me`, send it through
/// `exchange`, and return the answer SDP.
pub fn offer(
    me: &Me,
    to: &HostId,
    sdp: &str,
    now_ms: u64,
    exchange: &mut Exchange<'_>,
) -> Result<String, String> {
    let plain = OfferPlain {
        secret: String::new(),
        name: me.name.clone(),
        sdp: sdp.to_string(),
        device: device_id(&me.key.id().0),
        password: None,
        proof: Some(identity::sign_offer(
            &me.key.secret(),
            &to.encode(),
            None,
            now_ms,
            sdp,
        )),
        sync_only: true,
        status: false,
        call: None,
        cert: Some(me.cert.clone()),
        link: None,
        contact: None,
        contact_link: true,
        presence: None,
    };
    let eph = crate::rendezvous::random().map_err(|e| e.to_string())?;
    let (sealed, guest) =
        GuestSeal::seal(to, eph, to_json(&plain).as_bytes()).map_err(|e| e.to_string())?;
    let reply = exchange(&sealed)?;
    let opened = guest
        .open_reply(&reply)
        .map_err(|e| format!("answer could not be opened: {e}"))?;
    match from_json::<AnswerPlain>(&String::from_utf8_lossy(&opened)) {
        Some(AnswerPlain::Sdp(answer)) => Ok(answer),
        Some(AnswerPlain::Rejected(why)) => Err(why),
        _ => Err("not a contact link answer".into()),
    }
}

/// One open (or opening) link.
struct Open {
    dialer: Dial,
    rpc: RpcClient<GuestChannel>,
    /// Asked before the channels opened.
    queued: Vec<(Request, Reply, Instant)>,
    /// Sent, waiting for the answer.
    pending: Vec<(RequestId, Reply, Instant)>,
    last_used: Instant,
}

impl Open {
    fn send(&mut self, request: Request, reply: Reply, at: Instant) {
        match self.rpc.send(request) {
            Ok(id) => self.pending.push((id, reply, at)),
            Err(e) => {
                let _ = reply.send(Err(format!("contact link: {e:?}")));
            }
        }
    }

    fn fail_all(&mut self, why: &str) {
        for (_, reply, _) in self.queued.drain(..) {
            let _ = reply.send(Err(why.to_string()));
        }
        for (_, reply, _) in self.pending.drain(..) {
            let _ = reply.send(Err(why.to_string()));
        }
    }
}

/// Run this install's contact links until `stop` is set: offers go through
/// the rendezvous at `base`; each link's socket binds `bind` and offers
/// `advertise` as its host candidates.
pub fn spawn(
    contacts: crate::contact::Contacts,
    base: String,
    bind: IpAddr,
    advertise: Vec<IpAddr>,
    health: crate::rendezvous::SharedHealth,
    stop: Arc<AtomicBool>,
) -> (Links, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<Ask>();
    let links = Links { tx: tx.clone() };
    let handle = thread::Builder::new()
        .name("contact-links".into())
        .spawn(move || {
            let mut invites_due = Instant::now();
            let (opened_tx, opened_rx) = mpsc::channel::<([u8; 32], Result<Dial, String>)>();
            let mut open: BTreeMap<[u8; 32], Open> = BTreeMap::new();
            let mut cooling = Cooldowns::default();
            let mut opening: BTreeMap<[u8; 32], Vec<(Request, Reply, Instant)>> = BTreeMap::new();
            while !stop.load(Ordering::SeqCst) {
                let now = Instant::now();
                // Invites waiting for an install shown online.
                if now >= invites_due {
                    invites_due = now + INVITES_EVERY;
                    for (to, due) in contacts.invites_due(crate::wall_ms()) {
                        let (links, contacts) = (links.clone(), contacts.clone());
                        let spawned = thread::Builder::new().name("contact-invite".into()).spawn(move || {
                            let r = links.ask(to, Request::Invite(due.invite.clone()));
                            let ok = matches!(r, Ok(Response::Done));
                            match &r {
                                Ok(Response::Done) => info!(device = %to.short(), room = %due.invite.room, "invite delivered"),
                                other => debug!(device = %to.short(), answer = ?other, "invite not delivered"),
                            }
                            contacts.invite_sent(&due, ok, crate::wall_ms());
                        });
                        if let Err(e) = spawned {
                            warn!(error = %e, "invite not sent");
                        }
                    }
                }
                while let Ok(ask) = rx.try_recv() {
                    let key = ask.to.0;
                    if let Some(o) = open.get_mut(&key) {
                        o.last_used = now;
                        if o.dialer.is_open() {
                            o.send(ask.request, ask.reply, now);
                        } else {
                            o.queued.push((ask.request, ask.reply, now));
                        }
                        continue;
                    }
                    if !opening.contains_key(&key)
                        && let Some(left) = cooling.left(&key, now)
                    {
                        let _ = ask.reply.send(Err(format!(
                            "{COOLING}: its last dial failed, next in {} s",
                            left.as_secs() + 1
                        )));
                        continue;
                    }
                    let waiting = opening.entry(key).or_default();
                    waiting.push((ask.request, ask.reply, now));
                    if waiting.len() > 1 {
                        continue;
                    }
                    let (contacts, base, advertise, done) =
                        (contacts.clone(), base.clone(), advertise.clone(), opened_tx.clone());
                    let to = ask.to;
                    let stun = health.lock().ok().and_then(|h| h.stun);
                    let spawned = thread::Builder::new().name("contact-link-offer".into()).spawn(move || {
                        let r = dial(&contacts.me(), &to, contacts.lan(), &base, bind, &advertise, stun);
                        let _ = done.send((to.0, r));
                    });
                    if let Err(e) = spawned {
                        for (_, reply, _) in opening.remove(&key).unwrap_or_default() {
                            let _ = reply.send(Err(format!("contact link not opened: {e}")));
                        }
                    }
                }
                while let Ok((key, r)) = opened_rx.try_recv() {
                    let waiting = opening.remove(&key).unwrap_or_default();
                    let short = HostId(key).short();
                    match r {
                        Ok(dialer) => {
                            info!(device = %short, "contact link offered and answered");
                            cooling.opened(&key);
                            let rpc = RpcClient::new(dialer.control());
                            open.insert(
                                key,
                                Open {
                                    dialer,
                                    rpc,
                                    queued: waiting,
                                    pending: Vec::new(),
                                    last_used: now,
                                },
                            );
                        }
                        Err(why) => {
                            cooling.failed(key, now);
                            debug!(device = %short, why = %why, "contact link not opened");
                            for (_, reply, _) in waiting {
                                let _ = reply.send(Err(why.clone()));
                            }
                        }
                    }
                }
                let mut closed = Vec::new();
                for (key, o) in open.iter_mut() {
                    o.dialer.poll();
                    if let Some(why) = o.dialer.gone() {
                        debug!(device = %HostId(*key).short(), why = ?why, "contact link gone");
                        o.fail_all(&format!("contact link closed: {why:?}"));
                        closed.push(*key);
                        continue;
                    }
                    if o.dialer.is_open() {
                        for (request, reply, at) in std::mem::take(&mut o.queued) {
                            o.send(request, reply, at);
                        }
                    }
                    if let Err(e) = o.rpc.poll() {
                        warn!(device = %HostId(*key).short(), error = ?e, "contact link control channel failed");
                        o.fail_all("contact link control channel failed");
                        o.dialer.close();
                        closed.push(*key);
                        continue;
                    }
                    let rpc = &mut o.rpc;
                    o.pending.retain(|(id, reply, at)| {
                        if let Some(r) = rpc.take_response(*id) {
                            let _ = reply.send(Ok(r));
                            false
                        } else if now.duration_since(*at) >= WAIT {
                            let _ = reply.send(Err("no answer over the contact link".into()));
                            false
                        } else {
                            true
                        }
                    });
                    o.queued.retain(|(_, reply, at)| {
                        let keep = now.duration_since(*at) < WAIT;
                        if !keep {
                            let _ = reply.send(Err("contact link did not open".into()));
                        }
                        keep
                    });
                    if o.pending.is_empty() && o.queued.is_empty() && now.duration_since(o.last_used) >= IDLE {
                        info!(device = %HostId(*key).short(), "contact link idle; closing it");
                        o.dialer.close();
                        closed.push(*key);
                    }
                }
                for key in closed {
                    open.remove(&key);
                }
                thread::sleep(Duration::from_millis(2));
            }
            for o in open.values_mut() {
                o.fail_all("stopping");
                o.dialer.close();
            }
        })
        .expect("spawn contact links thread");
    (Links { tx }, handle)
}

/// Open a link to `to`: a dialer on a fresh socket, its offer straight to
/// `to` when it is on the LAN (`lan`), else through the rendezvous at `base`,
/// the answer applied.
fn dial(
    me: &Me,
    to: &HostId,
    lan: &crate::lan::Peers,
    base: &str,
    bind: IpAddr,
    advertise: &[IpAddr],
    stun: Option<SocketAddr>,
) -> Result<Dial, String> {
    let socket = UdpDatagramSocket::bind(SocketAddr::new(bind, 0))
        .map_err(|e| format!("cannot bind a UDP socket: {e}"))?;
    let port = castcorder_port_net::DatagramSocket::local_addr(&socket).port();
    let advertise: Vec<SocketAddr> = advertise
        .iter()
        .map(|ip| SocketAddr::new(*ip, port))
        .collect();
    let reflexive = stun.and_then(|server| reflexive(&socket, server));
    let (mut dialer, sdp) = Dialer::with_reflexive(
        socket,
        SystemClock::new(),
        &advertise,
        reflexive,
        DialTiming::default(),
    )?;
    let answer = offer(me, to, &sdp, crate::wall_ms(), &mut |sealed| {
        crate::lan::exchange(lan, Some(base), to, sealed, Duration::from_secs(10))
    })?;
    dialer.accept_answer(&answer)?;
    Ok(dialer)
}

/// This socket's server-reflexive address, asked of `server` (a STUN Binding
/// request, three tries 400 ms apart); `None` when it does not answer.
pub(crate) fn reflexive(socket: &UdpDatagramSocket, server: SocketAddr) -> Option<SocketAddr> {
    use castcorder_link::stun::{binding_request, parse_binding_success};
    use castcorder_port_net::DatagramSocket;
    for attempt in 0u8..3 {
        let mut txid = [0u8; 12];
        txid[..8].copy_from_slice(&(crate::wall_ms() ^ u64::from(attempt)).to_be_bytes());
        txid[8..].copy_from_slice(&u32::from(socket.local_addr().port()).to_be_bytes());
        if socket.send_to(&binding_request(txid), server).is_err() {
            return None;
        }
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {
            match socket.try_recv_from() {
                Ok(Some((b, from))) if from == server => {
                    if let Some((id, mapped)) = parse_binding_success(&b)
                        && id == txid
                    {
                        debug!(reflexive = %mapped, "contact link: server-reflexive address learned");
                        return Some(mapped);
                    }
                }
                Ok(_) => thread::sleep(Duration::from_millis(5)),
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    }
    warn!(server = %server, "contact link: no STUN answer; offering host candidates only");
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_link::HostKey;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    fn contacts() -> crate::contact::Contacts {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("castcorder-cl-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = HostKey::from_secret([5; 32]);
        let persons = crate::person::Persons::load_or_create(&dir, &key, 1).unwrap();
        crate::contact::Contacts::load(&dir, &key, persons, 1).unwrap()
    }

    /// A rendezvous that takes every TCP connection and drops it (each is one
    /// WebSocket the Worker would count), and how many it took.
    fn dropping_rendezvous() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        thread::spawn(move || {
            for _conn in listener.incoming().flatten() {
                seen.fetch_add(1, Ordering::SeqCst);
            }
        });
        (base, count)
    }

    #[test]
    fn a_contact_that_cannot_be_dialled_is_not_dialled_every_ask() {
        let (base, count) = dropping_rendezvous();
        let stop = Arc::new(AtomicBool::new(false));
        let (links, handle) = spawn(
            contacts(),
            base,
            "127.0.0.1".parse().unwrap(),
            vec![],
            Default::default(),
            stop.clone(),
        );
        let to = HostId([9; 32]);
        // Home asks every 20 s, and a patient ask retries: all these asks
        // arrive while the contact stays unreachable.
        for _ in 0..8 {
            assert!(links.ask(to, Request::SharedRooms).is_err());
        }
        let dials = count.load(Ordering::SeqCst);
        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap();
        assert_eq!(dials, 1, "one dial, then the rest wait out the cooldown");
    }

    #[test]
    fn the_wait_doubles_to_a_cap_and_a_success_forgets_it() {
        let (mut c, k, t0) = (Cooldowns::default(), [1u8; 32], Instant::now());
        assert_eq!(c.left(&k, t0), None);
        c.failed(k, t0);
        assert_eq!(c.left(&k, t0), Some(COOLDOWN_MIN));
        assert_eq!(c.left(&k, t0 + COOLDOWN_MIN), None);
        c.failed(k, t0);
        assert_eq!(c.left(&k, t0), Some(COOLDOWN_MIN * 2));
        for _ in 0..20 {
            c.failed(k, t0);
        }
        assert_eq!(c.left(&k, t0), Some(COOLDOWN_MAX));
        c.opened(&k);
        assert_eq!(c.left(&k, t0), None);
    }
}
