//! Contact links (docs/design.md "Contact links", cast-40e.4) across the
//! real boundaries: two app installs with their own libraries and persons,
//! each holding its connection to a real Rust rendezvous, and a contact link
//! between them on real UDP (str0m both sides): the offer sealed through
//! the rendezvous mailbox, the answer from the other install's host thread.
//!
//! - Ann and Bob pair. Bob trusts Ann's person in his room "show" (and has
//!   another room "other" that does not): over a contact link Ann learns
//!   that Bob shares "show" with her, with its call link, and not "other".
//! - Asked again, the same link answers.
//! - Bob stops trusting her: "show" is no longer shared.
//! - Ann invites Bob to her room's call: the invite reaches his install with
//!   her room's call link and is delivered; he dismisses it.
//! - Bob appears offline: Ann has no install of his to ask, and a new invite
//!   waits until he is back online.
//! - The rendezvous is redeployed while Ann asks what they share: she still
//!   hears once it is back within seconds (asked again, not "not reachable").
//! - Ann's room trusts Bob's person: when someone joins her call, Bob is
//!   invited by itself (cast-ogcq), once.

mod part;

use std::net::SocketAddr;
use std::path::Path;

use part::Part;
use std::thread::sleep;
use std::time::{Duration, Instant};

use castcorder_host::presence::Timing;
use castcorder_host::{Config, Running};
use castcorder_rendezvous::mailbox::Limits;
use castcorder_rendezvous::server::{Config as RvConfig, bind};

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(50));
    }
}

/// The real rendezvous on a loopback port, on its own runtime, until
/// [`Rv::kill`] (as a redeploy does: every connection dropped at once).
struct Rv {
    addr: SocketAddr,
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl Rv {
    fn kill(self) {
        let _ = self.stop.send(());
        self.thread.join().expect("rendezvous thread");
    }
}

fn rendezvous_on(listen: SocketAddr) -> Rv {
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let bound = rt
            .block_on(bind(RvConfig {
                listen,
                stun: None,
                clients: vec![],
                limits: Limits::default(),
                public_host: None,
                trust_forwarded_for: false,
                turn: None,
                metering: None,
            }))
            .expect("bind");
        tx.send(bound.http).unwrap();
        rt.spawn(bound.run());
        let _ = stopped.recv();
        // Dropping the runtime drops every connection and the listener.
    });
    let addr = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("rendezvous up");
    Rv { addr, stop, thread }
}

fn rendezvous() -> Rv {
    rendezvous_on("127.0.0.1:0".parse().unwrap())
}

fn start(root: &Path, name: &str, rv: SocketAddr) -> Running {
    start_with(root, name, rv, false)
}

/// [`start`], its rooms open (`--open`: guests need no producer present).
fn start_with(root: &Path, name: &str, rv: SocketAddr, open: bool) -> Running {
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join(name);
    c.room = "show".into();
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    c.open = open;
    c.rendezvous = Some(format!("http://{rv}"));
    c.presence = Timing {
        // Slow enough to stay inside the rendezvous's per-IP rate limit,
        // which both installs share on loopback.
        heartbeat: Duration::from_secs(3),
        stale: Duration::from_secs(8),
        retry: Duration::from_secs(2),
        look: Duration::from_secs(3),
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
fn contact_links_tell_shared_rooms_and_carry_invites() {
    let root = std::env::temp_dir().join(format!(
        "castcorder-app-contact-link-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let rv = rendezvous();
    let a = start(&root, "a", rv.addr);
    let b = start(&root, "b", rv.addr);
    a.set_person_names(Some("Ann"), Some("Desk")).unwrap();
    b.set_person_names(Some("Bob"), Some("Laptop")).unwrap();
    let (ann, bob) = (a.person().id, b.person().id);

    wait("Ann's rendezvous link", || {
        a.contact_code().unwrap().len() == 2
    });
    let links = a.contact_code().unwrap();
    let lan = links.iter().find(|l| !l.contains("/v/")).unwrap();
    b.add_contact(lan).unwrap();
    wait("Bob to be added", || b.contacts().contacts.len() == 1);
    wait("Ann to see Bob", || online(&a) == ["Laptop"]);

    b.create_room("other").unwrap();
    b.trust_person("show", &ann, true).unwrap();
    wait("Bob's call link", || b.room_link("show").is_some());

    let shared = a.shared_rooms(&bob).unwrap();
    assert!(shared.failed.is_empty(), "{:?}", shared.failed);
    assert_eq!(shared.installs.len(), 1);
    assert_eq!(shared.installs[0].device, "Laptop");
    let rooms: Vec<&str> = shared.installs[0]
        .rooms
        .iter()
        .map(|r| r.room.as_str())
        .collect();
    assert_eq!(rooms, ["show"], "only the room that trusts Ann");
    let show = &shared.installs[0].rooms[0];
    assert_eq!(
        show.link,
        b.room_link("show"),
        "trusted: told the call link"
    );
    assert!(!show.live && !show.busy && show.in_call.is_empty());

    // The same link answers again.
    let again = a.shared_rooms(&bob).unwrap();
    assert_eq!(again.installs, shared.installs);

    // No longer trusted: nothing shared.
    b.trust_person("show", &ann, false).unwrap();
    let none = a.shared_rooms(&bob).unwrap();
    assert!(none.failed.is_empty(), "{:?}", none.failed);
    assert!(none.installs[0].rooms.is_empty(), "{:?}", none.installs);

    // Ann invites Bob to her room's call: it reaches his install over a
    // contact link, with her room's call link.
    wait("Ann's call link", || a.room_link("show").is_some());
    a.invite(&bob, "show").unwrap();
    wait("the invite at Bob", || b.contacts().invites.len() == 1);
    let got = b.contacts().invites[0].clone();
    assert_eq!(
        (got.from.as_str(), got.room.as_str(), got.person.as_str()),
        ("Ann", "show", ann.as_str())
    );
    assert_eq!(Some(got.link), a.room_link("show"));
    wait("Ann to see it delivered", || {
        a.contacts().invited.first().is_some_and(|i| i.delivered)
    });
    b.dismiss_invite(got.id).unwrap();
    assert!(b.contacts().invites.is_empty());
    assert!(
        a.invite(&ann, "show").is_err(),
        "only a contact can be invited"
    );

    // Bob appears offline: no install of his to ask, and an invite waits.
    b.set_appear_offline(true).unwrap();
    wait("Ann to see Bob offline", || online(&a).is_empty());
    let gone = a.shared_rooms(&bob).unwrap();
    assert!(gone.installs.is_empty() && gone.failed.is_empty());
    a.invite(&bob, "show").unwrap();
    sleep(Duration::from_secs(2));
    assert!(
        !a.contacts().invited[0].delivered,
        "not while Bob is offline"
    );
    assert!(b.contacts().invites.is_empty());
    // Back online, he gets it.
    b.set_appear_offline(false).unwrap();
    wait("the waiting invite at Bob", || {
        b.contacts().invites.len() == 1
    });
    // Ann hears so once his answer is back (it can trail his copy).
    wait("Ann to see the waiting invite delivered", || {
        a.contacts().invited.first().is_some_and(|i| i.delivered)
    });

    a.stop();
    b.stop();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_contact_install_back_within_seconds_still_answers() {
    let root = std::env::temp_dir().join(format!(
        "castcorder-app-contact-link-back-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let rv = rendezvous();
    let at = rv.addr;
    let a = start(&root, "a", at);
    let b = start(&root, "b", at);
    a.set_person_names(Some("Ann"), Some("Desk")).unwrap();
    b.set_person_names(Some("Bob"), Some("Laptop")).unwrap();
    let (ann, bob) = (a.person().id, b.person().id);
    wait("Ann's rendezvous link", || {
        a.contact_code().unwrap().len() == 2
    });
    let links = a.contact_code().unwrap();
    let lan = links.iter().find(|l| !l.contains("/v/")).unwrap();
    b.add_contact(lan).unwrap();
    wait("Ann to see Bob", || online(&a) == ["Laptop"]);
    b.trust_person("show", &ann, true).unwrap();
    wait("Bob's call link", || b.room_link("show").is_some());

    // The rendezvous is redeployed (killed outright). Ann's presence pings
    // Bob while it is down and gets no answer (cast-x3t8: that must not show
    // Bob offline, it says nothing about him); then she asks, still while it
    // is down. Bob still shows online (not yet stale). The rendezvous is back
    // on the same address soon after and Bob registers again.
    let pinged = a.contacts().presence_traffic.sent;
    rv.kill();
    wait("Ann to ping Bob while the rendezvous is down", || {
        a.contacts().presence_traffic.sent > pinged
    });
    sleep(Duration::from_millis(500));
    let (shared, rv) = std::thread::scope(|s| {
        let asking = s.spawn(|| a.shared_rooms(&bob).unwrap());
        sleep(Duration::from_secs(1));
        let rv = rendezvous_on(at);
        (asking.join().unwrap(), rv)
    });
    assert!(
        shared.failed.is_empty(),
        "asked again once Bob's install was back: {:?}",
        shared.failed
    );
    assert_eq!(shared.installs.len(), 1);
    assert_eq!(shared.installs[0].rooms[0].room, "show");

    a.stop();
    b.stop();
    rv.kill();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_rooms_trusted_people_are_invited_when_its_call_starts() {
    let root = std::env::temp_dir().join(format!(
        "castcorder-app-contact-link-auto-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let rv = rendezvous();
    // Ann's room open, so Cy can start its call without her there.
    let a = start_with(&root, "a", rv.addr, true);
    let b = start(&root, "b", rv.addr);
    a.set_person_names(Some("Ann"), Some("Desk")).unwrap();
    b.set_person_names(Some("Bob"), Some("Laptop")).unwrap();
    let bob = b.person().id;
    wait("Ann's rendezvous link", || {
        a.contact_code().unwrap().len() == 2
    });
    let links = a.contact_code().unwrap();
    let lan = links.iter().find(|l| !l.contains("/v/")).unwrap();
    b.add_contact(lan).unwrap();
    wait("Bob to be added", || b.contacts().contacts.len() == 1);
    wait("Ann to see Bob", || online(&a) == ["Laptop"]);
    a.trust_person("show", &bob, true).unwrap();
    wait("Ann's call link", || a.room_link("show").is_some());

    // Nobody in Ann's call: nobody invited.
    sleep(Duration::from_secs(3));
    assert!(b.contacts().invites.is_empty(), "no call, no invite");

    // Cy joins it: Bob hears, with who is in it, without Ann inviting him.
    let mut cy = Part::join(&a, &[8; 32], None, "Cy");
    let end = Instant::now() + Duration::from_secs(30);
    while b.contacts().invites.is_empty() {
        assert!(
            Instant::now() < end,
            "Bob was not invited when the call started"
        );
        cy.step();
        sleep(Duration::from_millis(20));
    }
    let got = b.contacts().invites[0].clone();
    assert_eq!((got.from.as_str(), got.room.as_str()), ("Ann", "show"));
    assert_eq!(got.in_call, ["Cy"]);
    assert_eq!(Some(got.link.clone()), a.room_link("show"));
    // Once per call: dismissed, it does not come back while the call goes on.
    b.dismiss_invite(got.id).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        cy.step();
        sleep(Duration::from_millis(20));
    }
    assert!(b.contacts().invites.is_empty(), "invited once per call");

    drop(cy);
    a.stop();
    b.stop();
    let _ = std::fs::remove_dir_all(&root);
}
