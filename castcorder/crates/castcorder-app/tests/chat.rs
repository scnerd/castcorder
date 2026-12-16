//! The call's text chat across the host's real boundaries: real TCP, TLS
//! and UDP, real str0m guests, the host's real control channel. No guest
//! sends any audio: chat does not depend on it, which is the point (a
//! participant whose audio failed can still reach the others).
//!
//! - Bea and Cy join an open room. Bea types; both are sent the message
//!   with her name, as plain text however it looks (markup is not cleaned
//!   into anything, line breaks and control characters are).
//! - A connection that has not joined cannot chat; nor can anyone say
//!   nothing, or flood the chat.
//! - Bea's connection goes; she rejoins and resends what she typed: what
//!   had arrived is not said twice.
//! - Dan joins late and is sent the chat so far, which the call's folder
//!   keeps.

#[path = "../../castcorder-transport/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use castcorder_host::person::lan_post;
use castcorder_host::{Config, Running};
use castcorder_link::identity;
use castcorder_port_clock::SystemClock;
use castcorder_port_net::UdpDatagramSocket;
use castcorder_protocol::rpc::{MessageChannel, RpcClient};
use castcorder_protocol::{
    ChatLine, ErrorKind, Event, PROTOCOL_VERSION, ParticipantId, Request, Response,
};
use support::TestGuest;

type Guest = TestGuest<UdpDatagramSocket, SystemClock>;
type Shared = Rc<RefCell<Guest>>;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn start(root: &Path, name: &str) -> Running {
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
    castcorder_host::start(c, |_| {}).unwrap()
}

/// The guest's control channel.
struct End(Shared);

impl MessageChannel for End {
    type Error = String;
    fn send(&mut self, m: Vec<u8>) -> Result<(), String> {
        self.0
            .borrow_mut()
            .send_control(&m)
            .then_some(())
            .ok_or_else(|| "channel closed".into())
    }
    fn try_recv(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut g = self.0.borrow_mut();
        Ok((!g.control_in.is_empty()).then(|| g.control_in.remove(0)))
    }
}

/// A joined participant: its connection, its RPC client and every event it
/// was sent.
struct Part {
    guest: Shared,
    rpc: RpcClient<End>,
    events: Vec<Event>,
    id: ParticipantId,
}

impl Part {
    /// Offer to `host`'s room through its LAN listener as the key `secret`
    /// (with `cert`, if any) as `name`, not joined yet.
    fn connect(
        host: &Running,
        secret: &[u8; 32],
        cert: Option<&castcorder_link::DeviceCert>,
        name: &str,
    ) -> Part {
        let socket = UdpDatagramSocket::bind_loopback().unwrap();
        let (mut guest, offer) = TestGuest::new(socket, SystemClock::new());
        let proof = identity::sign_offer(secret, host.host_id(), None, now_ms(), &offer);
        let mut body = serde_json::json!({
            "type": "offer",
            "sdp": offer,
            "secret": host.call_secret("show").unwrap(),
            "proof": serde_json::from_str::<serde_json::Value>(
                &castcorder_link::wire::to_json(&proof)
            ).unwrap(),
        });
        if let Some(c) = cert {
            body["cert"] = serde_json::from_str(&castcorder_link::wire::to_json(c)).unwrap();
        }
        let (code, answer) = lan_post(
            &host.lan_links()[0],
            &format!("/offer?name={name}&room=show"),
            "application/json",
            &body.to_string(),
        )
        .unwrap();
        assert_eq!(code, 200, "{answer}");
        let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
        guest.accept_answer(answer["sdp"].as_str().unwrap());
        let end = Instant::now() + Duration::from_secs(15);
        while !(guest.connected && guest.channels_open()) {
            assert!(Instant::now() < end, "the guest did not connect");
            guest.step();
            sleep(Duration::from_millis(1));
        }
        let guest = Rc::new(RefCell::new(guest));
        Part {
            rpc: RpcClient::new(End(guest.clone())),
            guest,
            events: Vec::new(),
            id: ParticipantId(0),
        }
    }

    /// Connect as [`Part::connect`] and join as `name`.
    fn join(
        host: &Running,
        secret: &[u8; 32],
        cert: Option<&castcorder_link::DeviceCert>,
        name: &str,
    ) -> Part {
        let mut p = Part::connect(host, secret, cert, name);
        match p.call(Request::Join {
            display_name: name.into(),
            protocol_version: PROTOCOL_VERSION,
        }) {
            Response::Joined { participant } => p.id = participant,
            other => panic!("not joined: {other:?}"),
        }
        p
    }

    fn step(&mut self) {
        self.guest.borrow_mut().step();
        self.rpc.poll().unwrap();
        while let Some(e) = self.rpc.next_event() {
            self.events.push(e);
        }
    }

    /// Send `req` and step until its answer arrives.
    fn call(&mut self, req: Request) -> Response {
        let id = self.rpc.send(req).unwrap();
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            self.step();
            if let Some(r) = self.rpc.take_response(id) {
                return r;
            }
            assert!(Instant::now() < end, "no answer from the host");
            sleep(Duration::from_millis(1));
        }
    }

    /// Step `parts` until `f` finds what it looks for in this one's events.
    fn until<T>(
        &mut self,
        others: &mut [&mut Part],
        mut f: impl FnMut(&[Event]) -> Option<T>,
    ) -> T {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            self.step();
            for o in others.iter_mut() {
                o.step();
            }
            if let Some(t) = f(&self.events) {
                return t;
            }
            assert!(Instant::now() < end, "the event did not arrive");
            sleep(Duration::from_millis(1));
        }
    }
}

fn chat(events: &[Event]) -> Vec<ChatLine> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Chat(l) => Some(l.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Step everyone for a while, so anything in flight lands.
fn settle(parts: &mut [&mut Part]) {
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        for p in parts.iter_mut() {
            p.step();
        }
        sleep(Duration::from_millis(5));
    }
}

fn say(p: &mut Part, nonce: u64, text: &str) -> Response {
    p.call(Request::Chat {
        nonce,
        text: text.into(),
    })
}

#[test]
fn participants_chat_without_any_audio_and_latecomers_see_it() {
    let root = std::env::temp_dir().join(format!("castcorder-app-chat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("h").join("show")).unwrap();
    std::fs::write(
        root.join("h").join("show").join("room.json"),
        r#"{"open":true}"#,
    )
    .unwrap();
    let h = start(&root, "h");
    let mut bea = Part::join(&h, &[7; 32], None, "Bea");
    let mut cy = Part::join(&h, &[8; 32], None, "Cy");

    let typed = "<img src=x onerror=alert(1)>\nlost your audio\u{7}?";
    assert_eq!(say(&mut bea, 41, typed), Response::Done);
    let got = cy.until(&mut [&mut bea], |events| {
        let l = chat(events);
        (!l.is_empty()).then_some(l)
    });
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(
        got[0].text,
        "<img src=x onerror=alert(1)>\nlost your audio?"
    );
    assert_eq!((got[0].participant, got[0].name.as_str()), (bea.id, "Bea"));
    assert_eq!(got[0].seq, 0);
    // The sender is sent it too: that is how her page knows it is said.
    let mine = bea.until(&mut [&mut cy], |events| {
        let l = chat(events);
        (!l.is_empty()).then_some(l)
    });
    assert_eq!(mine, got);

    // Not joined, nothing to say, too fast: refused, and nobody is sent it.
    let mut eve = Part::connect(&h, &[6; 32], None, "Eve");
    match say(&mut eve, 1, "hi") {
        Response::Error { kind, .. } => assert_eq!(kind, ErrorKind::InvalidState),
        other => panic!("{other:?}"),
    }
    match say(&mut cy, 1, " \n\t ") {
        Response::Error { kind, .. } => assert_eq!(kind, ErrorKind::InvalidState),
        other => panic!("{other:?}"),
    }
    let mut flood = Vec::new();
    for n in 0..12 {
        flood.push(say(&mut cy, 100 + n, &format!("spam {n}")));
    }
    assert!(
        flood[..10].iter().all(|r| *r == Response::Done),
        "{flood:?}"
    );
    assert!(
        matches!(
            flood[10],
            Response::Error {
                kind: ErrorKind::NotAllowed,
                ..
            }
        ),
        "{flood:?}"
    );
    settle(&mut [&mut bea, &mut cy, &mut eve]);
    assert_eq!(chat(&bea.events).len(), 11, "{:?}", chat(&bea.events));
    assert!(chat(&eve.events).is_empty(), "{:?}", chat(&eve.events));
    drop(eve);

    // Bea's connection goes. She rejoins and resends her message (her page
    // never heard it was said), then says something new.
    bea.guest.borrow_mut().send_text(r#"{"type":"bye"}"#);
    settle(&mut [&mut bea, &mut cy]);
    drop(bea);
    let mut bea = Part::join(&h, &[7; 32], None, "Bea");
    let again = bea.until(&mut [&mut cy], |events| {
        let l = chat(events);
        (l.len() == 11).then_some(l)
    });
    assert_eq!(again[0], got[0], "a rejoiner is sent the chat so far");
    assert_eq!(say(&mut bea, 41, typed), Response::Done);
    assert_eq!(say(&mut bea, 42, "back now"), Response::Done);
    let seen = cy.until(&mut [&mut bea], |events| {
        let l = chat(events);
        (l.len() >= 12).then_some(l)
    });
    settle(&mut [&mut bea, &mut cy]);
    let seen_all = chat(&cy.events);
    assert_eq!(
        seen_all.len(),
        12,
        "the resend was said twice: {seen_all:?}"
    );
    assert_eq!(seen[11].text, "back now");
    assert_eq!(seen[11].seq, 11);

    // A latecomer gets the chat so far, in order; the call's folder keeps it.
    let mut dan = Part::join(&h, &[9; 32], None, "Dan");
    let so_far = dan.until(&mut [&mut bea, &mut cy], |events| {
        let l = chat(events);
        (l.len() >= 12).then_some(l)
    });
    assert_eq!(so_far, seen_all);
    let saved = std::fs::read_to_string(h.call_dir().join("chat.jsonl")).unwrap();
    assert_eq!(saved.lines().count(), 12, "{saved}");
    assert!(saved.contains("back now"), "{saved}");

    drop((bea, cy, dan));
    h.stop();
    let _ = std::fs::remove_dir_all(&root);
}
