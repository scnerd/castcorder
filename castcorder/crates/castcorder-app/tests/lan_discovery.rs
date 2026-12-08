//! Installs on one network reach each other without the rendezvous
//! (docs/design.md "LAN discovery"): two app installs on every interface,
//! each announcing itself over real multicast DNS and holding its connection
//! to a real Rust rendezvous, reached through a proxy the test can cut.
//!
//! - Ann and Bob find each other on the LAN and pair over Ann's LAN listener.
//! - The proxy then refuses every new connection, so no offer can go
//!   through the rendezvous: their presence pings are still answered,
//!   straight from each other's LAN listener, so each keeps seeing the
//!   other online.
//! - Bob appears offline: he stops announcing and stops answering, and Ann
//!   sees him go.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use castcorder_host::presence::Timing;
use castcorder_host::{Config, Running};
use castcorder_rendezvous::mailbox::{Limits, Rate};
use castcorder_rendezvous::server::{Config as RvConfig, bind};

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(50));
    }
}

/// The real rendezvous on a loopback port, on its own runtime.
fn rendezvous() -> SocketAddr {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async move {
            let bound = bind(RvConfig {
                listen: "127.0.0.1:0".parse().unwrap(),
                stun: None,
                clients: vec![],
                limits: Limits {
                    ip: Rate {
                        per_minute: 6000,
                        burst: 600,
                    },
                    ..Limits::default()
                },
                public_host: None,
                trust_forwarded_for: false,
                turn: None,
                metering: None,
            })
            .await
            .expect("bind");
            tx.send(bound.http).unwrap();
            bound.run().await.expect("serve");
        });
    });
    rx.recv_timeout(Duration::from_secs(10))
        .expect("rendezvous up")
}

/// A TCP proxy to `to`. Once `cut`, it closes each new connection at once
/// (connections already open stay).
struct Proxy {
    addr: SocketAddr,
    cut: Arc<AtomicBool>,
}

fn proxy(to: SocketAddr) -> Proxy {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let cut = Arc::new(AtomicBool::new(false));
    let c = cut.clone();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            if c.load(Ordering::SeqCst) {
                drop(client);
                continue;
            }
            let Ok(server) = TcpStream::connect(to) else {
                continue;
            };
            let pipe = |mut from: TcpStream, mut to: TcpStream| {
                std::thread::spawn(move || {
                    let mut buf = [0u8; 16 * 1024];
                    while let Ok(n) = from.read(&mut buf) {
                        if n == 0 || to.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = to.shutdown(std::net::Shutdown::Both);
                });
            };
            pipe(client.try_clone().unwrap(), server.try_clone().unwrap());
            pipe(server, client);
        }
    });
    Proxy { addr, cut }
}

fn start(root: &Path, name: &str, rv: SocketAddr) -> Running {
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join(name);
    c.room = "show".into();
    // Every interface, as the app runs: only then is it on the LAN.
    c.bind = std::net::Ipv4Addr::UNSPECIFIED.into();
    c.lan_discovery = true;
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    c.rendezvous = Some(format!("http://{rv}"));
    c.presence = Timing {
        heartbeat: Duration::from_secs(2),
        stale: Duration::from_secs(5),
        retry: Duration::from_secs(2),
        look: Duration::from_secs(2),
        wait: Duration::from_secs(2),
        bye: Duration::from_secs(2),
    };
    castcorder_host::start(c, |_| {}).unwrap()
}

/// The device names `of` shows online for its only contact (the open home).
fn online(of: &Running) -> Vec<String> {
    of.contacts_looked()
        .contacts
        .first()
        .map(|c| c.presence.online.clone())
        .unwrap_or_default()
}

#[test]
fn contacts_on_one_network_reach_each_other_without_the_rendezvous() {
    let root = std::env::temp_dir().join(format!("castcorder-app-lan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let rv = proxy(rendezvous());
    let a = start(&root, "a", rv.addr);
    let b = start(&root, "b", rv.addr);
    a.set_person_names(Some("Ann"), Some("Desk")).unwrap();
    b.set_person_names(Some("Bob"), Some("Laptop")).unwrap();

    wait("Ann and Bob to find each other on the LAN", || {
        a.found_on_lan(b.host_id()) && b.found_on_lan(a.host_id())
    });
    wait("Ann's rendezvous link", || {
        a.contact_code().unwrap().len() == 2
    });
    let links = a.contact_code().unwrap();
    b.add_contact(links.iter().find(|l| !l.contains("/v/")).unwrap())
        .unwrap();
    wait("Bob to be added", || b.contacts().contacts.len() == 1);
    wait("Ann to see Bob", || online(&a) == ["Laptop"]);
    wait("Bob to see Ann", || online(&b) == ["Desk"]);

    // No offer can go through the rendezvous any more.
    rv.cut.store(true, Ordering::SeqCst);
    let mut probe = TcpStream::connect(rv.addr).unwrap();
    assert_eq!(
        probe.read(&mut [0u8; 1]).unwrap_or(0),
        0,
        "the rendezvous is cut"
    );
    let lan = |r: &Running| r.contacts().presence_traffic.lan;
    let (lan_a, lan_b) = (lan(&a), lan(&b));
    // Longer than what was heard holds (`stale`), several heartbeats each:
    // each would show the other offline if its pings went unanswered.
    let until = Instant::now() + Duration::from_secs(8);
    while Instant::now() < until {
        assert_eq!(online(&a), ["Laptop"], "Ann still sees Bob");
        assert_eq!(online(&b), ["Desk"], "Bob still sees Ann");
        sleep(Duration::from_millis(200));
    }
    assert!(lan(&a) > lan_a, "Ann's pings were answered on the LAN");
    assert!(lan(&b) > lan_b, "Bob's pings were answered on the LAN");

    // Bob appears offline: Ann sees him go, on the LAN too.
    b.set_appear_offline(true).unwrap();
    wait("Ann to see Bob offline", || online(&a).is_empty());
    wait("Bob to stop announcing", || !a.found_on_lan(b.host_id()));

    a.stop();
    b.stop();
    let _ = std::fs::remove_dir_all(&root);
}
