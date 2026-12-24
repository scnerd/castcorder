//! The install's delivery service (docs/transfers.md, slice cast-5vyz): what
//! the app's call window recorded for other hosts, held in the install's own
//! outbox on disk ([`castcorder_core::disk_outbox`], slice cast-5udb.1), goes
//! to each of those hosts from the app's background process, with no window
//! or page open (David, 2026-12-17: transfers depend only on both apps
//! running).
//!
//! - Every round it lists the disk outbox and groups the items by the host
//!   they are owed to (`link-<host>` scopes, as the call window names them)
//!   and the device that recorded them. A host is reached through a call link
//!   of it the app opened ([`Owed::links`]): its secret admits the offer.
//! - One sync-only connection per host at a time, dialled as contact links
//!   are ([`castcorder_transport::dial`]): the offer is sealed to the host and
//!   carried straight to it on the LAN, else through the rendezvous. It is
//!   signed by the install's key, with the call window's delegation
//!   (slice cast-5udb.2), so the host files the items under the window's
//!   device.
//! - Each item goes as `OfferCallTrack` for the call it was recorded in, in
//!   sync order, over [`castcorder_core::outbox::GuestOutbox`]. A confirmed
//!   item leaves the disk outbox; a refused one stays (T5.3).
//! - A host that cannot be reached, or a connection that fails, is tried
//!   again with backoff (5 s doubling to 5 min), and at once when presence
//!   shows it come online (a host that is one of this install's contacts;
//!   cast-5udb.4).
//! - What the call window hands over while a connection is up is offered on
//!   it at once, so the copy of a take goes before the original under way
//!   (T7).
//! - Each item is read through once to hash it, not again on every attempt
//!   to reach its host. One its host refused is offered again with the same
//!   backoff, not every round.
//! - Holds ([`Owed::hold`]): while a take records on this device (in the
//!   call window, any host's call) nothing is sent to any host (T5.1); the
//!   host the call window is on is left to a page that still delivers
//!   itself. Either ends a connection under way; it resumes where it
//!   stopped (T4).
//! - Pacing (T6, cast-5udb.3): while this device is in a live call its
//!   uploads share the uplink with the call's media, so the service sends
//!   at the pace the call window's page measures for that link (its share
//!   of it); out of a call, at full speed.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use castcorder_core::disk_outbox::{DiskOutbox, Held, item_id};
use castcorder_core::outbox::{GuestOutbox, Outboard, outboard_of_file};
use castcorder_core::sync::SyncConfig;
use castcorder_link::identity::{self, Delegation, device_id};
use castcorder_link::link::CallLink;
use castcorder_link::wire::{AnswerPlain, OfferPlain, from_json, to_json};
use castcorder_link::{GuestSeal, HostId};
use castcorder_port_clock::SystemClock;
use castcorder_port_disk::{FsStorage, Storage, StorageFile};
use castcorder_port_net::UdpDatagramSocket;
use castcorder_protocol::rpc::{MessageChannel, RpcClient};
use castcorder_protocol::{CallRef, Request, RequestId, Response, TrackOffer};
use castcorder_transport::dial::{DialTiming, Dialer};
use tracing::{debug, info, warn};

use crate::person::Exchange;

/// How often the disk outbox is looked at.
const ROUND: Duration = Duration::from_secs(5);

/// The first wait after a failure; it doubles up to [`MAX_BACKOFF`].
const FIRST_BACKOFF: Duration = Duration::from_secs(5);
const MAX_BACKOFF: Duration = Duration::from_secs(300);

/// How long the channels may take to open once answered.
const OPEN_WAIT: Duration = Duration::from_secs(20);

/// A connection on which nothing moved for this long is given up.
const STALL: Duration = Duration::from_secs(60);

/// How much may wait in the data channel's send queue.
const MAX_BUFFERED: usize = 256 * 1024;

/// The smallest burst a paced connection may send at once (a frame fits).
const MIN_BURST: f64 = 20.0 * 1024.0;

/// What a hold asks of the service now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hold {
    /// Send nothing (a take records on this device).
    pub all: bool,
    /// Send at most this many bytes per second (this device is in a live
    /// call); `None`: as fast as the connection takes it.
    pub pace: Option<u64>,
    /// The host (short id) the call window's page delivers to itself.
    pub host: Option<String>,
}

impl Hold {
    fn holds(&self, host: &str) -> bool {
        self.all || self.host.as_deref() == Some(host)
    }
}

/// What the app tells the service, asked afresh every round.
pub trait Owed: Send + Sync {
    /// The call links (`https://.../#host.secret`) the app has opened.
    fn links(&self) -> Vec<String>;
    /// The call window's delegations of the install's key.
    fn delegations(&self) -> Vec<Delegation>;
    /// What is held now.
    fn hold(&self) -> Hold;
    /// A connection is under way (`true`) or ended (`false`): what an
    /// automatic update waits for (T14).
    fn delivering(&self, _on: bool) {}
}

/// The service's setup, from the app that embeds the host.
#[derive(Clone)]
pub struct Delivery {
    /// The disk outbox's folder (`<app data>/outbox`).
    pub outbox: PathBuf,
    /// The install's device key (its secret).
    pub key: [u8; 32],
    /// Where the links, delegations and holds come from.
    pub owed: Arc<dyn Owed>,
}

impl std::fmt::Debug for Delivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Delivery")
            .field("outbox", &self.outbox)
            .finish_non_exhaustive()
    }
}

/// How a delivery to one host went.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Confirmed by the host and dropped from the disk outbox.
    pub delivered: usize,
    /// Refused by the host; kept.
    pub refused: usize,
    /// Items (by [`item_id`]) not worth offering again at once: refused, or
    /// unreadable here.
    pub set_aside: Vec<String>,
    /// Ended by a hold before everything was done.
    pub held: bool,
}

/// The host short id an outbox scope is owed to (`link-<short>`).
pub fn scope_host(scope: &str) -> Option<&str> {
    scope.strip_prefix("link-").filter(|s| !s.is_empty())
}

/// The items `outbox` holds, by (host short id, recording device).
pub fn owed<S: Storage>(
    outbox: &DiskOutbox<S>,
) -> io::Result<BTreeMap<(String, String), Vec<Held>>> {
    let mut by: BTreeMap<(String, String), Vec<Held>> = BTreeMap::new();
    for h in outbox.list()? {
        if let Some(host) = scope_host(&h.scope) {
            by.entry((host.to_string(), h.offer.device.clone()))
                .or_default()
                .push(h);
        }
    }
    Ok(by)
}

/// Carries a sealed offer to a host and returns its sealed answer.
pub type Route<'a> = dyn FnMut(&HostId, &[u8]) -> Result<Vec<u8>, String> + 'a;

/// Whether a host's install is online, as presence shows it.
pub type Presence = dyn Fn(&HostId) -> bool + Send;

/// The service's state between rounds: which hosts are cooling off after a
/// failure, and which presence showed online.
#[derive(Default)]
pub struct Service {
    cooling: BTreeMap<String, (Instant, Duration)>,
    presence: Option<Box<Presence>>,
    online: BTreeMap<String, bool>,
    /// Items set aside ([`Report::set_aside`]): until when, and the wait.
    aside: BTreeMap<String, (Instant, Duration)>,
    hashes: Hashes,
}

/// The hashes of the items held, by [`item_id`]: 4 MB for each GB, against
/// reading that GB again whenever its host is tried.
#[derive(Default)]
pub struct Hashes(BTreeMap<String, Outboard>);

impl Hashes {
    fn of<F: StorageFile>(&mut self, h: &Held, file: &mut F) -> io::Result<Outboard> {
        let id = item_id(&h.scope, &h.offer);
        if let Some(o) = self.0.get(&id) {
            return Ok(o.clone());
        }
        let o = outboard_of_file(file, SyncConfig::default().block_log)?;
        self.0.insert(id, o.clone());
        Ok(o)
    }
}

/// The wait after `last`: it doubles up to [`MAX_BACKOFF`].
fn next_wait(last: Option<&(Instant, Duration)>) -> Duration {
    last.map_or(FIRST_BACKOFF, |(_, w)| (*w * 2).min(MAX_BACKOFF))
}

impl Service {
    /// A service that dials a host at once when presence shows it come
    /// online (cast-5udb.4), whatever its backoff: a host that is a contact
    /// pings this install when it starts, and answers this install's pings.
    pub fn with_presence(presence: Box<Presence>) -> Self {
        Self {
            presence: Some(presence),
            ..Self::default()
        }
    }

    /// One round: every host `outbox` owes that is not held or cooling off,
    /// one connection each, its offer carried by `route` (to the host, the
    /// sealed offer). Stops early once `stop`. The reports by host short id.
    pub fn round<S: Storage>(
        &mut self,
        d: &Delivery,
        outbox: &DiskOutbox<S>,
        route: &mut Route<'_>,
        dialing: &Dialing<'_>,
        stop: &AtomicBool,
    ) -> Vec<(String, Result<Report, String>)> {
        // transfers: T2
        if let Err(e) = outbox.sweep() {
            warn!(error = %e, "delivery: kept copies could not be swept");
        }
        let groups = match owed(outbox) {
            Ok(g) => g,
            Err(e) => {
                warn!(error = %e, "delivery: the disk outbox could not be listed");
                return Vec::new();
            }
        };
        let ids: BTreeSet<String> = groups
            .values()
            .flatten()
            .map(|h| item_id(&h.scope, &h.offer))
            .collect();
        self.hashes.0.retain(|id, _| ids.contains(id));
        self.aside.retain(|id, _| ids.contains(id));
        let links: Vec<CallLink> = d
            .owed
            .links()
            .iter()
            .filter_map(|l| CallLink::parse(l).ok())
            .collect();
        let mut out = Vec::new();
        for ((host, device), mut items) in groups {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Some(link) = links.iter().find(|l| l.host.short() == host) else {
                debug!(host = %host, "delivery: no call link of this host; its items wait");
                continue;
            };
            if let Some(presence) = &self.presence {
                let now = presence(&link.host);
                let before = self.online.insert(host.clone(), now).unwrap_or(false);
                if now && !before && self.cooling.remove(&host).is_some() {
                    info!(host = %host, "delivery: the host came online; dialling it now");
                }
            }
            if d.owed.hold().holds(&host)
                || self
                    .cooling
                    .get(&host)
                    .is_some_and(|(at, _)| Instant::now() < *at)
            {
                continue;
            }
            let now = Instant::now();
            items.retain(|h| {
                self.aside
                    .get(&item_id(&h.scope, &h.offer))
                    .is_none_or(|(at, _)| now >= *at)
            });
            if items.is_empty() {
                continue;
            }
            let signer = Signer {
                key: d.key,
                delegation: delegation_for(&d.key, &device, &d.owed.delegations()),
            };
            let to = link.host;
            let mut exchange = |sealed: &[u8]| route(&to, sealed);
            let keep_going = || {
                let h = d.owed.hold();
                (!stop.load(Ordering::Relaxed) && !h.holds(&host)).then_some(h.pace)
            };
            d.owed.delivering(true);
            let r = deliver(
                &signer,
                link,
                &items,
                outbox,
                &mut self.hashes,
                &mut exchange,
                dialing,
                &keep_going,
            );
            d.owed.delivering(false);
            match &r {
                Ok(r) => {
                    info!(host = %host, delivered = r.delivered, refused = r.refused, held = r.held, "delivery: round with this host done");
                    self.cooling.remove(&host);
                    for id in &r.set_aside {
                        let wait = next_wait(self.aside.get(id));
                        self.aside.insert(id.clone(), (Instant::now() + wait, wait));
                    }
                }
                Err(e) => {
                    let wait = next_wait(self.cooling.get(&host));
                    warn!(host = %host, error = %e, wait_s = wait.as_secs(), "delivery: not delivered; trying again later");
                    self.cooling
                        .insert(host.clone(), (Instant::now() + wait, wait));
                }
            }
            out.push((host, r));
        }
        out
    }
}

/// Run the service until `stop`: offers go straight to a host heard on the
/// LAN (`contacts`' LAN peers), else through the rendezvous at `base`; each connection's
/// socket binds `bind` and offers `advertise` as its host candidates.
pub(crate) fn spawn(
    d: Delivery,
    contacts: crate::contact::Contacts,
    base: Option<String>,
    bind: IpAddr,
    advertise: Vec<IpAddr>,
    health: crate::rendezvous::SharedHealth,
    stop: Arc<AtomicBool>,
) -> io::Result<thread::JoinHandle<()>> {
    let outbox = DiskOutbox::new(
        FsStorage::new(&d.outbox)?,
        SyncConfig::default(),
        Arc::new(SystemClock::new()),
    );
    let lan = contacts.lan().clone();
    thread::Builder::new()
        .name("delivery".into())
        .spawn(move || {
            let mut service = Service::with_presence(Box::new(move |h: &HostId| {
                contacts.install_online(h, crate::wall_ms())
            }));
            while !stop.load(Ordering::Relaxed) {
                let stun = health.lock().ok().and_then(|h| h.stun);
                let mut route = |to: &HostId, sealed: &[u8]| {
                    crate::lan::exchange(&lan, base.as_deref(), to, sealed, Duration::from_secs(10))
                };
                service.round(
                    &d,
                    &outbox,
                    &mut route,
                    &Dialing {
                        bind,
                        advertise: &advertise,
                        stun,
                    },
                    &stop,
                );
                let until = Instant::now() + ROUND;
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(100));
                }
            }
        })
}

/// The delegation among `all` that lets `key` speak for `device`.
pub fn delegation_for(key: &[u8; 32], device: &str, all: &[Delegation]) -> Option<Delegation> {
    let public = castcorder_link::wire::b64(&identity::public_key(key));
    all.iter()
        .find(|d| identity::verify_delegation(d, &public).is_ok_and(|p| p == device))
        .cloned()
}

/// Who signs the offer.
pub struct Signer {
    /// The install's device key.
    pub key: [u8; 32],
    /// The call window's delegation for the items' device, if they are not
    /// the install key's own.
    pub delegation: Option<Delegation>,
}

/// Where a connection's socket binds and what it offers.
pub struct Dialing<'a> {
    /// The address the socket binds.
    pub bind: IpAddr,
    /// The host candidates offered (with the socket's port).
    pub advertise: &'a [IpAddr],
    /// The STUN server asked for a server-reflexive candidate.
    pub stun: Option<SocketAddr>,
}

/// Deliver `items` (all owed to `link`'s host) from `outbox` over one
/// sync-only connection, its offer carried by `exchange`, while
/// `keep_going` answers (with the pace to send at, if any). Confirmed items
/// leave `outbox`.
#[allow(clippy::too_many_arguments)]
pub fn deliver<S: Storage>(
    signer: &Signer,
    link: &CallLink,
    items: &[Held],
    outbox: &DiskOutbox<S>,
    hashes: &mut Hashes,
    exchange: &mut Exchange<'_>,
    dialing: &Dialing<'_>,
    keep_going: &dyn Fn() -> Option<Option<u64>>,
) -> Result<Report, String> {
    let mut report = Report::default();
    let mut ob: GuestOutbox<S::File> = GuestOutbox::new(link.host.short(), SyncConfig::default());
    let mut held: BTreeMap<String, Held> = BTreeMap::new();
    for h in items {
        if add(&mut ob, outbox, hashes, h, &mut report) {
            held.insert(h.offer.name.clone(), h.clone());
        }
    }
    if held.is_empty() {
        return Ok(report);
    }

    let socket = UdpDatagramSocket::bind(SocketAddr::new(dialing.bind, 0))
        .map_err(|e| format!("cannot bind a UDP socket: {e}"))?;
    let port = castcorder_port_net::DatagramSocket::local_addr(&socket).port();
    let advertise: Vec<SocketAddr> = dialing
        .advertise
        .iter()
        .map(|ip| SocketAddr::new(*ip, port))
        .collect();
    let reflexive = dialing
        .stun
        .and_then(|server| crate::contact_link::reflexive(&socket, server));
    let (mut dialer, sdp) = Dialer::with_reflexive(
        socket,
        SystemClock::new(),
        &advertise,
        reflexive,
        DialTiming::default(),
    )?;
    let answer = offer(signer, link, &sdp, crate::wall_ms(), exchange)?;
    dialer.accept_answer(&answer)?;
    let opened = Instant::now();
    while !dialer.is_open() {
        if let Some(why) = dialer.gone() {
            return Err(format!("the connection did not open: {why:?}"));
        }
        if opened.elapsed() >= OPEN_WAIT {
            dialer.close();
            return Err("the connection did not open in time".into());
        }
        dialer.poll();
        thread::sleep(Duration::from_millis(2));
    }
    info!(host = %link.host.short(), items = held.len(), "delivery: sync-only connection open");

    let mut rpc = RpcClient::new(dialer.control());
    let mut data = dialer.data();
    let mut asked: BTreeMap<RequestId, TrackOffer> = BTreeMap::new();
    let ask = |h: &Held| Request::OfferCallTrack {
        call: CallRef {
            room: h.room.clone(),
            call: h.call.clone(),
        },
        offer: h.offer.clone(),
    };
    for o in ob.pending() {
        let Some(h) = held.get(&o.name) else { continue };
        let id = rpc
            .send(ask(h))
            .map_err(|e| format!("offer not sent: {e:?}"))?;
        asked.insert(id, o);
    }
    let mut listed = Instant::now();
    let mut tokens = MIN_BURST;
    let mut refilled = Instant::now();
    let mut moved = Instant::now();
    let result = loop {
        if held.is_empty() {
            break Ok(());
        }
        // What was handed over since: offered here, so that it takes its
        // place in the order instead of waiting for all of this.
        if listed.elapsed() >= ROUND {
            listed = Instant::now();
            let scope = &items[0].scope;
            for h in outbox.list().unwrap_or_default() {
                if h.scope != *scope
                    || h.offer.device != items[0].offer.device
                    || ob.contains(&h.offer.name)
                    || report.set_aside.contains(&item_id(&h.scope, &h.offer))
                    || !add(&mut ob, outbox, hashes, &h, &mut report)
                {
                    continue;
                }
                let sent = rpc.send(ask(&h));
                match sent {
                    Ok(id) => asked.insert(id, h.offer.clone()),
                    Err(e) => {
                        return finish(&mut dialer, Err(format!("offer not sent: {e:?}")));
                    }
                };
                held.insert(h.offer.name.clone(), h);
            }
        }
        let Some(pace) = keep_going() else {
            report.held = true;
            break Ok(());
        };
        let now = Instant::now();
        let dt = now.duration_since(refilled).as_secs_f64();
        refilled = now;
        if let Some(rate) = pace {
            let rate = rate as f64;
            tokens = (tokens + rate * dt).min((rate * 0.1).max(MIN_BURST));
        }
        dialer.poll();
        if let Some(why) = dialer.gone() {
            break Err(format!("the connection closed: {why:?}"));
        }
        if let Err(e) = rpc.poll() {
            break Err(format!("control channel failed: {e:?}"));
        }
        let ids: Vec<RequestId> = asked.keys().copied().collect();
        for id in ids {
            let Some(r) = rpc.take_response(id) else {
                continue;
            };
            let o = asked.remove(&id).expect("asked");
            moved = Instant::now();
            match r {
                Response::TrackAccepted { .. } => {}
                Response::Error { kind, message, .. } => {
                    warn!(item = %o.name, ?kind, %message, "delivery: the host refused an item; it stays here");
                    report.refused += 1;
                    if let Some(h) = held.remove(&o.name) {
                        report.set_aside.push(item_id(&h.scope, &h.offer));
                    }
                }
                other => debug!(item = %o.name, answer = ?other, "delivery: unexpected answer"),
            }
        }
        let mut confirmed = Vec::new();
        loop {
            match data.try_recv() {
                Ok(Some(m)) => {
                    moved = Instant::now();
                    confirmed.extend(ob.handle(&m));
                }
                Ok(None) => break,
                Err(e) => return finish(&mut dialer, Err(format!("data channel: {e:?}"))),
            }
        }
        while data.buffered() < MAX_BUFFERED && (pace.is_none() || tokens > 0.0) {
            let Some(m) = ob.poll_transmit() else { break };
            if pace.is_some() {
                tokens -= m.len() as f64;
            }
            if let Err(e) = data.send(m) {
                return finish(&mut dialer, Err(format!("data channel: {e:?}")));
            }
            moved = Instant::now();
        }
        for c in confirmed {
            if let Some(h) = held.remove(&c.name) {
                outbox
                    .delivered(&h.scope, &h.offer)
                    .map_err(|e| format!("delivered but not dropped: {e}"))?;
                report.delivered += 1;
            }
        }
        if moved.elapsed() >= STALL {
            break Err("nothing moved for a minute".into());
        }
        thread::sleep(Duration::from_millis(1));
    };
    finish(&mut dialer, result.map(|()| report))
}

/// Put `h` into `ob`. One whose copy here cannot be read, or is not what was
/// offered, is set aside instead: it must not hold up the others.
fn add<S: Storage>(
    ob: &mut GuestOutbox<S::File>,
    outbox: &DiskOutbox<S>,
    hashes: &mut Hashes,
    h: &Held,
    report: &mut Report,
) -> bool {
    let hashed = outbox
        .data(h)
        .and_then(|mut f| Ok((hashes.of(h, &mut f)?, f)));
    let problem = match hashed {
        Ok((o, file)) if *o.root.as_bytes() == h.offer.root && o.tree.size() == h.offer.size => {
            ob.add_hashed(h.offer.clone(), file, o);
            return true;
        }
        Ok(_) => "it no longer matches its offer".to_string(),
        Err(e) => e.to_string(),
    };
    warn!(item = %h.offer.name, %problem, "delivery: the copy here cannot be sent; skipped");
    report.set_aside.push(item_id(&h.scope, &h.offer));
    false
}

fn finish(
    dialer: &mut Dialer<UdpDatagramSocket, SystemClock>,
    r: Result<Report, String>,
) -> Result<Report, String> {
    dialer.close();
    r
}

/// Seal a sync-only offer of `sdp` for `link`'s host, signed for the items'
/// device, send it through `exchange`, and return the answer SDP.
pub fn offer(
    signer: &Signer,
    link: &CallLink,
    sdp: &str,
    now_ms: u64,
    exchange: &mut Exchange<'_>,
) -> Result<String, String> {
    let to: &HostId = &link.host;
    let mut proof = identity::sign_offer(&signer.key, &to.encode(), None, now_ms, sdp);
    proof.delegation = signer.delegation.clone();
    let plain = OfferPlain {
        secret: link.secret.encode(),
        name: "Castcorder".into(),
        sdp: sdp.to_string(),
        device: device_id(&identity::public_key(&signer.key)),
        password: None,
        proof: Some(proof),
        sync_only: true,
        status: false,
        call: None,
        cert: None,
        link: None,
        contact: None,
        contact_link: false,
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
        Some(AnswerPlain::Rejected(why)) => Err(format!("refused: {why}")),
        _ => Err("not an answer to a sync-only offer".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_port_disk::SimDisk;
    use castcorder_protocol::{SourceId, SourceKind, TakeId};

    /// A host that is away for days is tried every five minutes: the
    /// recordings it is owed are not read through each time.
    #[test]
    fn an_item_is_read_once_however_often_its_host_is_tried() {
        let disk = SimDisk::new(3);
        let mut f = disk.open("t").unwrap();
        f.write_at(0, b"a recording").unwrap();
        let held = Held {
            scope: "link-abc".into(),
            room: "show".into(),
            call: "c1".into(),
            offer: TrackOffer {
                device: "dev".into(),
                take: TakeId(1),
                source: SourceId("mic".into()),
                kind: SourceKind::Audio,
                name: "t".into(),
                size: 11,
                root: [9; 32],
                format: "wav".into(),
            },
        };
        let mut hashes = Hashes::default();
        let first = hashes.of(&held, &mut f).unwrap();
        // Only a second reading could tell that the file is another now.
        f.write_at(0, b"A RECORDING").unwrap();
        assert_eq!(hashes.of(&held, &mut f).unwrap().root, first.root);
    }

    #[test]
    fn only_link_scopes_name_a_host() {
        assert_eq!(scope_host("link-abc"), Some("abc"));
        assert_eq!(scope_host("link-"), None);
        assert_eq!(scope_host("https://10.0.0.2:27800/offer"), None);
    }

    #[test]
    fn a_hold_covers_everything_or_one_host() {
        assert!(!Hold::default().holds("a"));
        assert!(
            Hold {
                all: true,
                ..Default::default()
            }
            .holds("a")
        );
        let h = Hold {
            host: Some("a".into()),
            ..Default::default()
        };
        assert!(h.holds("a") && !h.holds("b"));
    }
}
