//! A str0m participant joined to a real host through its LAN listener,
//! shared by the app tests that need someone in a call.
#![allow(dead_code)]

#[path = "../../../castcorder-transport/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use castcorder_host::Running;
use castcorder_host::person::lan_post;
use castcorder_link::identity;
use castcorder_port_clock::SystemClock;
use castcorder_port_net::UdpDatagramSocket;
use castcorder_protocol::rpc::{MessageChannel, RpcClient};
use castcorder_protocol::{Event, PROTOCOL_VERSION, ParticipantId, Request, Response};
use support::TestGuest;

pub type Guest = TestGuest<UdpDatagramSocket, SystemClock>;
pub type Shared = Rc<RefCell<Guest>>;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// The guest's control channel.
pub struct End(pub Shared);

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
pub struct Part {
    pub guest: Shared,
    pub rpc: RpcClient<End>,
    pub events: Vec<Event>,
    pub id: ParticipantId,
}

impl Part {
    /// Offer to `host`'s room through its LAN listener as the key `secret`
    /// (with `cert`, if any) as `name`, not joined yet.
    pub fn connect(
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
    pub fn join(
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

    pub fn step(&mut self) {
        self.guest.borrow_mut().step();
        self.rpc.poll().unwrap();
        while let Some(e) = self.rpc.next_event() {
            self.events.push(e);
        }
    }

    /// Send `req` and step until its answer arrives.
    pub fn call(&mut self, req: Request) -> Response {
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
    pub fn until<T>(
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
