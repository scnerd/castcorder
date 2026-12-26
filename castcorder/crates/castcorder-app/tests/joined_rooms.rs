//! The home's "Rooms you joined" (docs/design.md "Rejoining"), across the
//! host's real boundaries: a host and an app install on one real rendezvous,
//! real TCP, TLS and UDP, real str0m guests.
//!
//! - The app asks a joined room's host how it is with its own key and its
//!   call window's delegation, and is told what that window would be: live
//!   and who is in it, a producer only once the window's device is one, the
//!   call link only when trusted, offline when the host is stopped.
//! - Only a producer's home invites a contact to a joined room.
//! - A producer who joins with `new` as the call starts a fresh one, once
//!   however often its connection is tried; anyone else is refused, and in a
//!   live room it lands in the live call.

#[path = "../../castcorder-transport/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use castcorder_host::delivery::{Delivery, Hold, Owed};
use castcorder_host::person::lan_post;
use castcorder_host::{Config, Running};
use castcorder_link::identity::{self, Delegation};
use castcorder_port_clock::SystemClock;
use castcorder_port_net::UdpDatagramSocket;
use castcorder_protocol::rpc::{MessageChannel, RpcClient};
use castcorder_protocol::{Event, PROTOCOL_VERSION, Request, Response};
use castcorder_rendezvous::mailbox::Limits;
use castcorder_rendezvous::server::{Config as RvConfig, bind};
use serde_json::{Value, json};
use support::TestGuest;

type Shared = Rc<RefCell<TestGuest<UdpDatagramSocket, SystemClock>>>;

/// The call window's device key, and the app's own.
const WINDOW: [u8; 32] = [1; 32];
const APP: [u8; 32] = [7; 32];

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(50));
    }
}

/// The real rendezvous on a loopback port, for the rest of the process.
fn rendezvous() -> SocketAddr {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let bound = rt
            .block_on(bind(RvConfig {
                listen: "127.0.0.1:0".parse().unwrap(),
                stun: None,
                clients: vec![],
                limits: Limits::default(),
                public_host: None,
                trust_forwarded_for: false,
                turn: None,
                metering: None,
            }))
            .unwrap();
        tx.send(bound.http).unwrap();
        let _ = rt.block_on(bound.run());
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap()
}

fn start(root: &Path, name: &str, rv: SocketAddr, delivery: Option<Delivery>) -> Running {
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join(name);
    c.room = "show".into();
    c.open = true;
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    c.rendezvous = Some(format!("http://{rv}"));
    c.delivery = delivery;
    castcorder_host::start(c, |_| {}).unwrap()
}

/// What the app gives its host: the call window's delegation.
struct App(Delegation);

impl Owed for App {
    fn links(&self) -> Vec<String> {
        Vec::new()
    }
    fn delegations(&self) -> Vec<Delegation> {
        vec![self.0.clone()]
    }
    fn hold(&self) -> Hold {
        Hold::default()
    }
}

/// A request of the host machine's own page.
fn home(host: &Running, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(host.http_addr()).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nX-Castcorder-Native: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
    (out[9..12].parse().unwrap(), body)
}

/// How the only room `app` joined is, as its home asks.
fn joined(app: &Running) -> Value {
    let (code, text) = home(app, "GET", "/joined-rooms/status", "");
    assert_eq!(code, 200, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1, "{text}");
    v[0].clone()
}

/// The guest's control channel.
struct End(Shared);

impl MessageChannel for End {
    type Error = String;
    fn send(&mut self, m: Vec<u8>) -> Result<(), String> {
        let ok = self.0.borrow_mut().send_control(&m);
        ok.then_some(()).ok_or_else(|| "channel closed".into())
    }
    fn try_recv(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut g = self.0.borrow_mut();
        Ok((!g.control_in.is_empty()).then(|| g.control_in.remove(0)))
    }
}

/// Offer to `host`'s room over the LAN (a guest, never the host machine) as
/// the device of `key`, naming `call`; the guest and the call it landed in
/// once joined, or the refusal.
fn join(
    host: &Running,
    key: &[u8; 32],
    call: Option<&str>,
) -> Result<(Shared, RpcClient<End>, String), String> {
    let socket = UdpDatagramSocket::bind_loopback().unwrap();
    let (mut guest, offer) = TestGuest::new(socket, SystemClock::new());
    let proof = identity::sign_offer(key, host.host_id(), None, now_ms(), &offer);
    let body = json!({
        "type": "offer",
        "sdp": offer,
        "secret": host.call_secret("show").unwrap(),
        "proof": serde_json::to_value(&proof).unwrap(),
        "call": call,
    });
    let (code, answer) = lan_post(
        &host.lan_links()[0],
        &format!("/offer?name=g{}&room=show", key[0]),
        "application/json",
        &body.to_string(),
    )
    .unwrap();
    if code != 200 {
        return Err(answer);
    }
    let answer: Value = serde_json::from_str(&answer).unwrap();
    guest.accept_answer(answer["sdp"].as_str().unwrap());
    let end = Instant::now() + Duration::from_secs(15);
    while !(guest.connected && guest.channels_open()) {
        assert!(Instant::now() < end, "the guest did not connect");
        guest.step();
        sleep(Duration::from_millis(1));
    }
    let g = Rc::new(RefCell::new(guest));
    let mut rpc = RpcClient::new(End(g.clone()));
    let id = rpc
        .send(Request::Join {
            display_name: format!("g{}", key[0]),
            protocol_version: PROTOCOL_VERSION,
        })
        .unwrap();
    let (mut in_it, mut told) = (false, None);
    let end = Instant::now() + Duration::from_secs(15);
    while !in_it || told.is_none() {
        assert!(Instant::now() < end, "no Joined and Event::Call");
        g.borrow_mut().step();
        rpc.poll().unwrap();
        if let Some(r) = rpc.take_response(id) {
            assert!(matches!(r, Response::Joined { .. }), "{r:?}");
            in_it = true;
        }
        while let Some(e) = rpc.next_event() {
            if let Event::Call(c) = e {
                told = Some(c.call);
            }
        }
        sleep(Duration::from_millis(1));
    }
    Ok((g, rpc, told.unwrap()))
}

fn empties(host: &Running) {
    wait("the room to empty", || !host.rooms().iter().any(|r| r.live));
}

#[test]
fn a_joined_room_is_shown_as_its_host_sees_the_call_window() {
    let root = std::env::temp_dir().join(format!("castcorder-app-joined-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let rv = rendezvous();
    let host = start(&root, "host", rv, None);
    let window = identity::device_id(&identity::public_key(&WINDOW));
    let app = start(
        &root,
        "app",
        rv,
        Some(Delivery {
            outbox: root.join("outbox"),
            key: APP,
            owed: Arc::new(App(identity::sign_delegation(
                &WINDOW,
                &identity::public_key(&APP),
                now_ms(),
            ))),
        }),
    );
    wait("the host's call link", || host.room_link("show").is_some());
    let link = host.room_link("show").unwrap();
    app.save_joined_rooms(
        &json!([{ "url": link, "host": host.host_id(), "room": "show" },
                { "url": link, "host": host.host_id(), "room": "gone", "removed": true }])
        .to_string(),
    )
    .unwrap();

    // Never in the room: the host is online and says nothing of it.
    let j = joined(&app);
    assert_eq!(
        (&j["state"], &j["status"]),
        (&json!("online"), &Value::Null)
    );

    // The call window is in its call, a guest.
    let (g, rpc, first) = join(&host, &WINDOW, None).unwrap();
    let j = joined(&app);
    assert_eq!(j["status"]["live"], json!(true), "{j}");
    assert_eq!(j["status"]["in_call"], json!(["g1"]));
    assert_eq!(j["status"]["producer"], json!(false));
    assert!(
        j["status"]["link"].is_null() && j["status"]["fresh"].is_null(),
        "{j}"
    );
    let guest = join(&host, &[2; 32], None).unwrap();
    drop((g, rpc, guest));
    empties(&host);
    // It is no producer: no fresh call, and no inviting from its home.
    let e = join(&host, &WINDOW, Some("new")).err().unwrap();
    assert!(e.starts_with("not_current:"), "{e}");
    let invite = json!({ "person": "p", "room": "show", "host": host.host_id() }).to_string();
    let (code, why) = home(&app, "POST", "/contacts/invite", &invite);
    assert_eq!(
        (code, why.contains("only a producer")),
        (409, true),
        "{why}"
    );

    // Made a producer there (as the host machine's grant is saved).
    host.stop();
    wait("the app to see its host offline", || {
        joined(&app)["state"] == "offline"
    });
    let file = root.join("host/show/room.json");
    let mut room: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    room["devices"][&window]["trusted"] = json!(true);
    room["devices"][&window]["producer"] = json!(true);
    std::fs::write(&file, room.to_string()).unwrap();
    let host = start(&root, "host", rv, None);
    wait("the app to see its host online", || {
        joined(&app)["state"] == "online"
    });
    let j = joined(&app);
    assert_eq!(j["status"]["producer"], json!(true), "{j}");
    assert_eq!(j["status"]["fresh"], json!(true), "{j}");
    assert_eq!(j["status"]["link"], json!(link), "trusted: told the link");
    assert_eq!(j["status"]["current"], json!(first));
    // Now only the person is wrong.
    let (code, why) = home(&app, "POST", "/contacts/invite", &invite);
    assert_eq!((code, why.contains("only a contact")), (409, true), "{why}");
    // A room it was removed from, or never joined, is not invited to.
    for room in ["gone", "other"] {
        let body = json!({ "person": "p", "room": room, "host": host.host_id() }).to_string();
        let (code, why) = home(&app, "POST", "/contacts/invite", &body);
        assert_eq!((code, why.contains("has not joined")), (409, true), "{why}");
    }

    // It starts a fresh call; tried again before anyone else came, the same.
    let (g, rpc, second) = join(&host, &WINDOW, Some("new")).unwrap();
    assert_ne!(second, first);
    drop((g, rpc));
    empties(&host);
    let (g, rpc, again) = join(&host, &WINDOW, Some("new")).unwrap();
    assert_eq!(again, second, "no empty call left behind");
    // A guest comes too: the room is live, so `new` lands with them.
    let (g2, rpc2, with) = join(&host, &[2; 32], None).unwrap();
    assert_eq!(with, second);
    assert!(
        joined(&app)["status"]["fresh"].is_null(),
        "live: not from here"
    );
    drop((g, rpc));
    let (g, rpc, live) = join(&host, &WINDOW, Some("new")).unwrap();
    assert_eq!(live, second, "in a live room it lands in the live call");
    drop((g, rpc, g2, rpc2));
    empties(&host);
    // Someone else was in it: the next fresh call is another.
    let (g, rpc, third) = join(&host, &WINDOW, Some("new")).unwrap();
    assert!(third != second && third != first);
    drop((g, rpc));

    host.stop();
    app.stop();
    let _ = std::fs::remove_dir_all(&root);
}
