//! Finding other installs on the same network, so the sealed offers between
//! them (presence pings, contact links, a person's own installs) go straight
//! to each other instead of through the rendezvous (docs/design.md "LAN
//! discovery").
//!
//! - Each install announces itself with standard DNS-SD over multicast DNS
//!   (RFC 6762/6763, the `mdns-sd` crate): service [`SERVICE`] on its LAN
//!   listener's port, its host id in the TXT record (`id`), and its
//!   interfaces' addresses in the answer itself. Nothing looks a name up in
//!   DNS, so a machine whose resolver rewrites names (a DNS translator) is
//!   found all the same.
//! - It browses for the others and keeps what it hears in [`Peers`]: host id
//!   to addresses and port. What a peer announces is only a hint: an offer
//!   is sealed to the host key it is meant for, so an impostor announcing
//!   someone else's id can neither read it nor answer it.
//! - [`exchange`] carries one sealed offer: to the peer's LAN listener
//!   (`POST /mailbox`) when it was found, else, or when that fails, through
//!   the rendezvous. The LAN listener answers with the very handler the
//!   rendezvous mailbox uses (castcorder-host `rendezvous::answer_offer`),
//!   so being on the LAN changes how an offer travels, never what the
//!   device that sent it may do.
//! - An install that appears offline stops announcing (and its listener
//!   answers no presence ping), so contacts on the LAN cannot see it either.
//! - [`NameResolver`] answers the other half: browsers (and the app's own
//!   call window) hide a guest's LAN address in its ICE candidates behind a
//!   random `<uuid>.local` name. It asks for that name over multicast DNS,
//!   as browsers themselves do, so the host can check the guest's LAN
//!   address too and a call on one network goes direct (cast-qtg0).

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use castcorder_link::HostId;
use castcorder_link::wire::{b64, unb64};
use mdns_sd::{HostnameResolutionEvent, ServiceDaemon, ServiceEvent, ServiceInfo};
use tracing::{debug, info, warn};

/// The DNS-SD service type every install announces.
pub const SERVICE: &str = "_castcorder._tcp.local.";

/// The TXT key that carries the host id.
const ID_KEY: &str = "id";

/// How long to wait for a peer's LAN listener to accept: a peer that left
/// must not hold up the way through the rendezvous.
const CONNECT: Duration = Duration::from_millis(800);

/// What was heard on the LAN: each announced instance (by its DNS-SD full
/// name) with the host id it claims and where its LAN listener is.
#[derive(Clone, Default)]
pub struct Peers {
    inner: Arc<Mutex<BTreeMap<String, Heard>>>,
}

/// One announced instance: the host id it claims and its LAN listener's
/// addresses.
struct Heard {
    id: String,
    addrs: Vec<SocketAddr>,
}

impl Peers {
    /// Instance `fullname` announces host `id` at `addrs`.
    pub fn found(&self, fullname: &str, id: &str, addrs: Vec<SocketAddr>) {
        if let Ok(mut g) = self.inner.lock() {
            g.insert(
                fullname.to_string(),
                Heard {
                    id: id.to_string(),
                    addrs,
                },
            );
        }
    }

    /// Instance `fullname` left.
    pub fn removed(&self, fullname: &str) {
        if let Ok(mut g) = self.inner.lock() {
            g.remove(fullname);
        }
    }

    /// Where install `to` was heard on the LAN (empty: it was not).
    pub fn addrs(&self, to: &HostId) -> Vec<SocketAddr> {
        let id = to.encode();
        self.inner
            .lock()
            .map(|g| {
                g.values()
                    .filter(|h| h.id == id)
                    .flat_map(|h| h.addrs.iter().copied())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// How a LAN listener answered a sealed offer.
enum Lan {
    /// The sealed answer.
    Answer(Vec<u8>),
    /// It opened the offer and tells nothing back (see
    /// `rendezvous::Answered::Silent`).
    Silent,
}

/// `POST /mailbox` on the LAN listener at `addr`.
fn post(addr: SocketAddr, sealed: &[u8], wait: Duration) -> Result<Lan, String> {
    let (status, body) = crate::person::lan_post_within(
        &format!("https://{addr}"),
        "/mailbox",
        "text/plain",
        &b64(sealed),
        Some(CONNECT),
        wait,
    )?;
    match status {
        200 => unb64(body.trim())
            .map(Lan::Answer)
            .ok_or_else(|| "the answer is not base64url".into()),
        204 => Ok(Lan::Silent),
        s => Err(format!("refused ({s}): {}", body.trim())),
    }
}

/// Which way an [`exchange`] went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Straight to the peer's LAN listener.
    Lan,
    /// Through the rendezvous.
    Rendezvous,
}

/// Carry one sealed offer to install `to`: straight to its LAN listener when
/// it was heard on the LAN, else (or when no address of it answers) through
/// the rendezvous at `base`. Waits at most `wait` for the answer either way.
/// An install reached on the LAN that answers nothing is final, as silence
/// through the rendezvous would be.
pub fn exchange(
    peers: &Peers,
    base: Option<&str>,
    to: &HostId,
    sealed: &[u8],
    wait: Duration,
) -> Result<Vec<u8>, String> {
    exchange_route(peers, base, to, sealed, wait).map(|(answer, _)| answer)
}

/// [`exchange`], and which way it went.
pub fn exchange_route(
    peers: &Peers,
    base: Option<&str>,
    to: &HostId,
    sealed: &[u8],
    wait: Duration,
) -> Result<(Vec<u8>, Route), String> {
    for addr in peers.addrs(to) {
        match post(addr, sealed, wait) {
            Ok(Lan::Answer(a)) => {
                debug!(device = %to.short(), %addr, "sealed offer answered on the LAN");
                return Ok((a, Route::Lan));
            }
            Ok(Lan::Silent) => return Err("the other device did not answer".into()),
            Err(e) => debug!(device = %to.short(), %addr, error = %e, "LAN route failed"),
        }
    }
    let base = base.ok_or("not found on this network, and no rendezvous to reach it by")?;
    crate::rendezvous::exchange_within(base, to, sealed, wait).map(|a| (a, Route::Rendezvous))
}

/// The DNS-SD instance (and host) name of install `id`: unique enough on a
/// LAN, never looked up in DNS.
fn instance(id: &HostId) -> String {
    let hex: String = id.0[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("castcorder-{hex}")
}

/// The LAN addresses to try for a resolved instance. A loopback address is
/// kept only when it was heard on the loopback interface itself: another
/// install on this machine (macOS delivers a same-machine announcement only
/// there). The same address heard on a real interface is the announcer's own
/// loopback, which is no route to it, so it is dropped.
fn reachable(s: &mdns_sd::ResolvedService, port: u16) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for ip in s.get_addresses() {
        let mdns_sd::ScopedIp::V4(v4) = ip else {
            continue;
        };
        let addr = *v4.addr();
        let ok = if addr.is_unspecified() {
            false
        } else if addr.is_loopback() {
            !v4.interface_ids().is_empty()
                && v4.interface_ids().iter().all(|i| i.name.starts_with("lo"))
        } else {
            true
        };
        if ok {
            out.push(SocketAddr::new(IpAddr::V4(addr), port));
        }
    }
    out
}

/// What one install announces.
pub struct Announce {
    /// Its host id.
    pub id: HostId,
    /// Its LAN listener's port.
    pub port: u16,
    /// The addresses to announce; empty: every interface's, kept current as
    /// they change.
    pub ips: Vec<IpAddr>,
}

impl Announce {
    fn info(&self) -> Result<ServiceInfo, String> {
        let name = instance(&self.id);
        let props = [(ID_KEY, self.id.encode()), ("v", "1".to_string())];
        let info = ServiceInfo::new(
            SERVICE,
            &name,
            &format!("{name}.local."),
            &self.ips[..],
            self.port,
            &props[..],
        )
        .map_err(|e| e.to_string())?;
        Ok(if self.ips.is_empty() {
            info.enable_addr_auto()
        } else {
            info
        })
    }
}

/// Resolves `.local` names over multicast DNS: the names browsers give
/// their host ICE candidates. One daemon, started on first use and shared;
/// cheap to clone.
#[derive(Clone, Default)]
pub struct NameResolver {
    daemon: Arc<Mutex<Option<ServiceDaemon>>>,
}

/// How long one name is asked for before giving up on it.
const RESOLVE_WAIT: Duration = Duration::from_secs(3);

impl NameResolver {
    /// The addresses `name` (`<uuid>.local`) answers to on the LAN: empty
    /// when nothing answers within [`RESOLVE_WAIT`] or multicast DNS cannot
    /// start. Blocks; call it off the call thread.
    pub fn resolve(&self, name: &str) -> Vec<IpAddr> {
        let host = format!("{}.", name.trim_end_matches('.'));
        let events = {
            let mut d = self.daemon.lock().unwrap_or_else(|e| e.into_inner());
            if d.is_none() {
                match ServiceDaemon::new() {
                    Ok(n) => *d = Some(n),
                    Err(e) => {
                        warn!(error = %e, "multicast DNS: cannot resolve guests' LAN names");
                        return vec![];
                    }
                }
            }
            let Some(daemon) = d.as_ref() else {
                return vec![];
            };
            match daemon.resolve_hostname(&host, Some(RESOLVE_WAIT.as_millis() as u64)) {
                Ok(rx) => rx,
                Err(e) => {
                    debug!(name = %host, error = %e, "multicast DNS name not asked");
                    return vec![];
                }
            }
        };
        let until = std::time::Instant::now() + RESOLVE_WAIT;
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            match events.recv_timeout(left) {
                Ok(HostnameResolutionEvent::AddressesFound(_, ips)) => {
                    let ips: Vec<IpAddr> = ips
                        .iter()
                        .map(|ip| ip.to_ip_addr())
                        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
                        .collect();
                    if !ips.is_empty() {
                        return ips;
                    }
                }
                Ok(HostnameResolutionEvent::SearchTimeout(_))
                | Ok(HostnameResolutionEvent::SearchStopped(_))
                | Err(_) => return vec![],
                Ok(_) => {}
            }
        }
    }
}

/// Announce `me` and browse for the other installs into `peers` until `stop`
/// is set, announcing only while `hidden` is false (appear offline). Then
/// say goodbye. Fails when multicast DNS cannot start (no usable interface):
/// everything then goes through the rendezvous, as before.
pub fn spawn(
    me: Announce,
    peers: Peers,
    hidden: impl Fn() -> bool + Send + 'static,
    stop: Arc<AtomicBool>,
) -> Result<thread::JoinHandle<()>, String> {
    let daemon = ServiceDaemon::new().map_err(|e| format!("multicast DNS: {e}"))?;
    let info = me.info()?;
    let events = daemon.browse(SERVICE).map_err(|e| e.to_string())?;
    let own = me.id.encode();
    thread::Builder::new()
        .name("lan-discovery".into())
        .spawn(move || {
            let fullname = info.get_fullname().to_string();
            let mut announced = false;
            while !stop.load(Ordering::SeqCst) {
                let want = !hidden();
                if want != announced {
                    let r = if want {
                        daemon.register(info.clone()).map(|_| ())
                    } else {
                        daemon.unregister(&fullname).map(|_| ())
                    };
                    match r {
                        Ok(()) => {
                            announced = want;
                            info!(announced, "LAN discovery");
                        }
                        Err(e) => warn!(error = %e, "LAN announcement not changed"),
                    }
                }
                match events.recv_timeout(Duration::from_millis(250)) {
                    Ok(ServiceEvent::ServiceResolved(s)) => {
                        let Some(id) = s.get_property_val_str(ID_KEY) else {
                            continue;
                        };
                        if id == own {
                            continue;
                        }
                        let port = s.get_port();
                        let addrs = reachable(&s, port);
                        debug!(peer = %s.get_fullname(), addrs = ?addrs, "install found on the LAN");
                        peers.found(s.get_fullname(), id, addrs);
                    }
                    Ok(ServiceEvent::ServiceRemoved(_, fullname)) => {
                        debug!(peer = %fullname, "install left the LAN");
                        peers.removed(&fullname);
                    }
                    Ok(_) => {}
                    Err(_) if events.is_disconnected() => break,
                    Err(_) => {}
                }
            }
            if announced {
                let _ = daemon
                    .unregister(&fullname)
                    .map(|rx| rx.recv_timeout(Duration::from_secs(1)));
            }
            let _ = daemon
                .shutdown()
                .map(|rx| rx.recv_timeout(Duration::from_secs(1)));
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    fn id(n: u8) -> HostId {
        castcorder_link::HostKey::from_secret([n; 32]).id()
    }

    /// A "rendezvous" that counts the connections made to it and closes
    /// each at once.
    fn counting_rendezvous() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        thread::spawn(move || {
            for s in listener.incoming() {
                c.fetch_add(1, Ordering::SeqCst);
                drop(s);
            }
        });
        (base, count)
    }

    #[test]
    fn peers_are_kept_by_instance_and_looked_up_by_host_id() {
        let peers = Peers::default();
        let a: SocketAddr = "192.0.2.1:27800".parse().unwrap();
        let b: SocketAddr = "192.0.2.2:27800".parse().unwrap();
        assert!(peers.addrs(&id(1)).is_empty());
        peers.found("one._castcorder._tcp.local.", &id(1).encode(), vec![a]);
        peers.found("two._castcorder._tcp.local.", &id(2).encode(), vec![b]);
        assert_eq!(peers.addrs(&id(1)), [a]);
        // Heard again (a new address): replaced, not added.
        peers.found("one._castcorder._tcp.local.", &id(1).encode(), vec![b]);
        assert_eq!(peers.addrs(&id(1)), [b]);
        peers.removed("one._castcorder._tcp.local.");
        assert!(peers.addrs(&id(1)).is_empty());
        assert_eq!(peers.addrs(&id(2)), [b]);
    }

    /// Not on the LAN: the rendezvous, once. On the LAN at an address that
    /// no longer answers: that is tried, then the rendezvous. Neither: an
    /// error, not a hang.
    #[test]
    fn an_install_not_reachable_on_the_lan_is_reached_through_the_rendezvous() {
        let (base, count) = counting_rendezvous();
        let peers = Peers::default();
        let wait = Duration::from_secs(2);
        let r = exchange_route(&peers, Some(&base), &id(1), b"sealed", wait);
        assert!(r.is_err_and(|e| e.starts_with(crate::rendezvous::UNREACHABLE)));
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // A port nothing listens on any more.
        let gone = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        peers.found("one", &id(1).encode(), vec![gone]);
        let started = Instant::now();
        let r = exchange_route(&peers, Some(&base), &id(1), b"sealed", wait);
        assert!(r.is_err_and(|e| e.starts_with(crate::rendezvous::UNREACHABLE)));
        assert_eq!(
            count.load(Ordering::SeqCst),
            2,
            "fell back to the rendezvous"
        );
        assert!(started.elapsed() < Duration::from_secs(5));

        let r = exchange_route(&peers, None, &id(1), b"sealed", wait);
        assert!(r.is_err());
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    /// Two installs announcing on real multicast DNS find each other by host
    /// id and port (never their own), and one that stops is forgotten.
    #[test]
    fn installs_find_each_other_over_multicast_dns() {
        let stop_a = Arc::new(AtomicBool::new(false));
        let stop_b = Arc::new(AtomicBool::new(false));
        let (peers_a, peers_b) = (Peers::default(), Peers::default());
        let (a, b) = (id(41), id(42));
        let ha = spawn(
            Announce {
                id: a,
                port: 41001,
                ips: vec![],
            },
            peers_a.clone(),
            || false,
            stop_a.clone(),
        )
        .expect("multicast DNS starts");
        let hb = spawn(
            Announce {
                id: b,
                port: 41002,
                ips: vec![],
            },
            peers_b.clone(),
            || false,
            stop_b.clone(),
        )
        .expect("multicast DNS starts");
        let until = Instant::now() + Duration::from_secs(20);
        while (peers_a.addrs(&b).is_empty() || peers_b.addrs(&a).is_empty())
            && Instant::now() < until
        {
            thread::sleep(Duration::from_millis(100));
        }
        assert!(peers_a.addrs(&b).iter().all(|s| s.port() == 41002));
        assert!(!peers_a.addrs(&b).is_empty(), "A found B");
        assert!(!peers_b.addrs(&a).is_empty(), "B found A");
        assert!(peers_a.addrs(&a).is_empty(), "A is not its own peer");

        // B stops: its goodbye takes it off A's list.
        stop_b.store(true, Ordering::SeqCst);
        hb.join().unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !peers_a.addrs(&b).is_empty() && Instant::now() < until {
            thread::sleep(Duration::from_millis(100));
        }
        assert!(peers_a.addrs(&b).is_empty(), "A forgot B");
        stop_a.store(true, Ordering::SeqCst);
        ha.join().unwrap();
    }

    /// A guest's `<uuid>.local` name, answered on real multicast DNS by
    /// another responder, resolves to that machine's LAN addresses
    /// (cast-qtg0); a name nobody answers resolves to nothing.
    #[test]
    fn a_local_name_resolves_over_multicast_dns() {
        let name = format!("qtg0-{}.local", std::process::id());
        let responder = ServiceDaemon::new().expect("multicast DNS starts");
        let info = ServiceInfo::new(
            SERVICE,
            "qtg0-resolve-test",
            &format!("{name}."),
            &[] as &[IpAddr],
            41003,
            None,
        )
        .unwrap()
        .enable_addr_auto();
        responder.register(info).unwrap();
        let r = NameResolver::default();
        let until = Instant::now() + Duration::from_secs(20);
        let mut ips = vec![];
        while ips.is_empty() && Instant::now() < until {
            ips = r.resolve(&name);
        }
        assert!(!ips.is_empty(), "{name} resolved");
        assert!(ips.iter().all(|ip| !ip.is_loopback()));
        assert!(r.resolve("qtg0-nobody-answers.local").is_empty());
        let _ = responder.shutdown();
    }
}
