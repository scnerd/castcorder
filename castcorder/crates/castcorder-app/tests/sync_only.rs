//! Background sync over a sync-only connection (docs/design.md "Background
//! sync", cast-xsh), across the host's real boundaries: real TCP and UDP, a
//! library on disk, real str0m guests and the real outbox protocol.
//!
//! - A guest records a take in one room's call and leaves before it syncs.
//! - Another room's call goes live. The guest comes back sync-only (data
//!   channels only): admitted beside that live call, not counted in it, and
//!   its take lands verified, bit-exact, in the call it was recorded in.
//! - A sync-only connection can do nothing but deliver: other requests and a
//!   track for a call the device was never in are refused.
//! - Once kicked from the room (its saved bans), the device's sync-only
//!   offer is refused.

#[path = "../../castcorder-transport/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use castcorder_core::outbox::GuestOutbox;
use castcorder_core::sync::SyncConfig;
use castcorder_host::{Config, Running};
use castcorder_link::identity;
use castcorder_port_clock::SystemClock;
use castcorder_port_disk::{SimDisk, SimFile, Storage, StorageFile};
use castcorder_port_net::UdpDatagramSocket;
use castcorder_protocol::rpc::{MessageChannel, RpcClient};
use castcorder_protocol::{
    CallRef, ErrorKind, Event, PROTOCOL_VERSION, ParticipantId, Request, Response, RoomAction,
    SourceId, SourceKind, TakeId, TrackOffer,
};
use support::TestGuest;

type Guest = TestGuest<UdpDatagramSocket, SystemClock>;
type Shared = Rc<RefCell<Guest>>;

fn request(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    exchange(s, method, path, body)
}

/// The same over the LAN (HTTPS) listener: a guest that is not the host
/// machine.
fn request_lan(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let s = castcorder_host::unverified_client("127.0.0.1", s).unwrap();
    exchange(s, method, path, body)
}

fn exchange(mut s: impl Read + Write, method: &str, path: &str, body: &str) -> (u16, String) {
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nX-Castcorder-Native: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out[9..12].parse().unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, body)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// The device id of the guest key `key`.
fn device_of(host: &Running, key: u8) -> String {
    let sdp = "v=0";
    let proof = identity::sign_offer(&[key; 32], host.host_id(), None, now_ms(), sdp);
    identity::verify_offer(&proof, host.host_id(), sdp, now_ms()).unwrap()
}

/// Offer to `room` from the device of `key` (sync-only or a call
/// connection); the guest once its channels are open, or the refusal.
fn connect(host: &Running, room: &str, key: u8, sync: bool) -> Result<Shared, (u16, String)> {
    connect_via(host, room, key, sync, false, None)
}

/// The LAN listener's address (`https://ip:port/`).
fn lan_addr(host: &Running) -> SocketAddr {
    let link = host.lan_links()[0].clone();
    link.trim_start_matches("https://")
        .trim_end_matches('/')
        .parse()
        .unwrap()
}

/// [`connect`], through the LAN listener when `lan` (not the host machine).
fn connect_via(
    host: &Running,
    room: &str,
    key: u8,
    sync: bool,
    lan: bool,
    delegation: Option<&identity::Delegation>,
) -> Result<Shared, (u16, String)> {
    let socket = UdpDatagramSocket::bind_loopback().unwrap();
    let (mut guest, offer) = if sync {
        TestGuest::sync_only(socket, SystemClock::new())
    } else {
        TestGuest::new(socket, SystemClock::new())
    };
    let mut proof = identity::sign_offer(&[key; 32], host.host_id(), None, now_ms(), &offer);
    proof.delegation = delegation.cloned();
    let body = serde_json::json!({
        "type": "offer",
        "sdp": offer,
        "secret": host.call_secret(room).unwrap(),
        "sync": sync,
        "proof": serde_json::from_str::<serde_json::Value>(
            &castcorder_link::wire::to_json(&proof)
        ).unwrap(),
    })
    .to_string();
    let path = format!("/offer?name=g{key}&room={room}");
    let (code, answer) = if lan {
        request_lan(lan_addr(host), "POST", &path, &body)
    } else {
        request(host.http_addr(), "POST", &path, &body)
    };
    if code != 200 {
        return Err((code, answer));
    }
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    guest.accept_answer(answer["sdp"].as_str().unwrap());
    let end = Instant::now() + Duration::from_secs(15);
    while !(guest.connected && guest.channels_open()) {
        assert!(Instant::now() < end, "the guest did not connect");
        guest.step();
        sleep(Duration::from_millis(1));
    }
    Ok(Rc::new(RefCell::new(guest)))
}

/// The guest's "control" (`data` false) or "data" channel.
struct End {
    guest: Shared,
    data: bool,
}

impl MessageChannel for End {
    type Error = String;
    fn send(&mut self, m: Vec<u8>) -> Result<(), String> {
        let mut g = self.guest.borrow_mut();
        let ok = if self.data {
            g.send_data(&m)
        } else {
            g.send_control(&m)
        };
        ok.then_some(()).ok_or_else(|| "channel closed".into())
    }
    fn try_recv(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut g = self.guest.borrow_mut();
        let q = if self.data {
            &mut g.data_in
        } else {
            &mut g.control_in
        };
        Ok((!q.is_empty()).then(|| q.remove(0)))
    }
}

impl castcorder_transfer::channel::Buffered for End {
    fn buffered(&self) -> usize {
        self.guest.borrow_mut().data_buffered()
    }
}

fn rpc(guest: &Shared) -> RpcClient<End> {
    RpcClient::new(End {
        guest: guest.clone(),
        data: false,
    })
}

/// Step the guest until the response to `id` arrives.
fn answer(
    guest: &Shared,
    rpc: &mut RpcClient<End>,
    id: castcorder_protocol::RequestId,
) -> Response {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        guest.borrow_mut().step();
        rpc.poll().unwrap();
        if let Some(r) = rpc.take_response(id) {
            return r;
        }
        assert!(Instant::now() < end, "no answer from the host");
        sleep(Duration::from_millis(1));
    }
}

fn live_room(host: &Running) -> Option<String> {
    let (code, body) = request(host.http_addr(), "GET", "/rooms", "");
    assert_eq!(code, 200, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    v["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["live"] == true)
        .map(|r| r["name"].as_str().unwrap().to_string())
}

fn status(host: &Running) -> serde_json::Value {
    let (code, body) = request(host.http_addr(), "GET", "/status", "");
    assert_eq!(code, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "{what}");
        sleep(Duration::from_millis(50));
    }
}

fn data(size: usize) -> Vec<u8> {
    let mut d = vec![0u8; size];
    castcorder_transfer::fill_pseudo_random(77, 0, &mut d);
    d
}

#[test]
fn a_guest_that_left_syncs_over_a_sync_only_connection_beside_another_rooms_call() {
    let root = std::env::temp_dir().join(format!("castcorder-app-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join("library");
    c.room = "show".into();
    c.open = true;
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    let host = castcorder_host::start(c, |_| {}).unwrap();
    let (code, body) = request(
        host.http_addr(),
        "POST",
        "/rooms",
        r#"{"name":"Late night"}"#,
    );
    assert_eq!(code, 200, "{body}");
    // Open rooms: the first one in opens them.
    for room in ["show", "Late-night"] {
        let dir = root.join("library").join(room);
        let mut v: serde_json::Value = std::fs::read_to_string(dir.join("room.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        v["open"] = true.into();
        std::fs::write(dir.join("room.json"), v.to_string()).unwrap();
    }
    let alice = device_of(&host, 1);

    // Alice joins the late show and is told her call; a take records.
    let a = connect(&host, "Late-night", 1, false).unwrap();
    let mut a_rpc = rpc(&a);
    let id = a_rpc
        .send(Request::Join {
            display_name: "Alice".into(),
            protocol_version: PROTOCOL_VERSION,
        })
        .unwrap();
    assert!(matches!(
        answer(&a, &mut a_rpc, id),
        Response::Joined { .. }
    ));
    let mut call = None;
    let end = Instant::now() + Duration::from_secs(10);
    while call.is_none() {
        assert!(Instant::now() < end, "no Event::Call");
        a.borrow_mut().step();
        a_rpc.poll().unwrap();
        while let Some(e) = a_rpc.next_event() {
            if let Event::Call(c) = e {
                call = Some(c);
            }
        }
        sleep(Duration::from_millis(1));
    }
    let call = call.unwrap();
    assert_eq!(call.room, "Late-night");
    let (code, body) = request(host.http_addr(), "POST", "/take/start", "");
    assert_eq!(code, 200, "{body}");
    let (code, body) = request(host.http_addr(), "POST", "/take/stop", "");
    assert_eq!(code, 200, "{body}");

    // Her track, recorded on her device, and she leaves before it syncs.
    let disk = SimDisk::new(5);
    let track = data(300 * 1024 + 11);
    let mut f = disk.open("t1.wav").unwrap();
    f.write_at(0, &track).unwrap();
    f.sync().unwrap();
    let cfg = SyncConfig::default();
    let mut outbox: GuestOutbox<SimFile> = GuestOutbox::new("host", cfg);
    let offer = outbox
        .add(
            TrackOffer {
                device: alice.clone(),
                take: TakeId(1),
                source: SourceId("mic".into()),
                kind: SourceKind::Audio,
                name: "t1".into(),
                size: 0,
                root: [0; 32],
                format: "wav".into(),
            },
            disk.open("t1.wav").unwrap(),
        )
        .unwrap();
    drop(a_rpc);
    drop(a);
    wait("the late show empties", || live_room(&host).is_none());

    // Bob opens the show: it is live.
    let b = connect(&host, "show", 2, false).unwrap();
    assert_eq!(live_room(&host).as_deref(), Some("show"));
    // Bob is in the call with a big track of his own to deliver, which his
    // device never sends (a slow uplink): his transfer stays unfinished the
    // whole test. Alice's must not wait behind it: each device's uplink is
    // its own, so the host pulls from every connection at once.
    let mut b_rpc = rpc(&b);
    join(&b, &mut b_rpc, "Bob");
    let b_disk = SimDisk::new(6);
    let b_track = data(2 * 1024 * 1024 + 5);
    let mut bf = b_disk.open("b1.wav").unwrap();
    bf.write_at(0, &b_track).unwrap();
    bf.sync().unwrap();
    let mut b_outbox: GuestOutbox<SimFile> = GuestOutbox::new("host", SyncConfig::default());
    let b_offer = b_outbox
        .add(
            TrackOffer {
                device: device_of(&host, 2),
                take: TakeId(9),
                source: SourceId("bobmic".into()),
                kind: SourceKind::Audio,
                name: "b1".into(),
                size: 0,
                root: [0; 32],
                format: "wav".into(),
            },
            b_disk.open("b1.wav").unwrap(),
        )
        .unwrap();
    let id = b_rpc.send(Request::OfferTrack(b_offer)).unwrap();
    assert!(
        matches!(answer(&b, &mut b_rpc, id), Response::TrackAccepted { .. }),
        "Bob's track is offered and left unsent"
    );

    // Alice comes back sync-only for the late show: admitted beside the
    // show's live call, not one of its guests.
    let s = connect(&host, "Late-night", 1, true).expect("sync-only admitted");
    let st = status(&host);
    let syncers = st["sync_only"].as_array().unwrap();
    assert_eq!(syncers.len(), 1, "{st}");
    assert_eq!(syncers[0]["room"], "Late-night");
    assert_eq!(syncers[0]["device"], alice.as_str());
    assert_eq!(
        st["guests"].as_array().unwrap().len(),
        1,
        "only Bob is in a call: {st}"
    );
    assert_eq!(live_room(&host).as_deref(), Some("show"));

    let mut s_rpc = rpc(&s);
    // Nothing but delivering.
    let id = s_rpc.send(Request::StartTake).unwrap();
    assert!(
        matches!(
            answer(&s, &mut s_rpc, id),
            Response::Error {
                kind: ErrorKind::NotAllowed,
                ..
            }
        ),
        "a sync-only connection cannot start a take"
    );
    // A call she was never in: the show's.
    let show_call = host.current_call().unwrap().1;
    let id = s_rpc
        .send(Request::OfferCallTrack {
            call: CallRef {
                room: "show".into(),
                call: show_call,
            },
            offer: offer.clone(),
        })
        .unwrap();
    assert!(
        matches!(
            answer(&s, &mut s_rpc, id),
            Response::Error {
                kind: ErrorKind::NotAllowed,
                ..
            }
        ),
        "a track for a call she was never in is refused"
    );
    // Her late show take.
    let id = s_rpc
        .send(Request::OfferCallTrack {
            call: call.clone(),
            offer: offer.clone(),
        })
        .unwrap();
    assert!(
        matches!(answer(&s, &mut s_rpc, id), Response::TrackAccepted { .. }),
        "her own call's track is accepted"
    );
    // The home says it is arriving, though its call is not the open one (it
    // read "next in line" until the track was whole).
    wait("the home shows it arriving", || {
        s.borrow_mut().step();
        let (code, body) = request(host.http_addr(), "GET", "/rooms", "");
        assert_eq!(code, 200, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        v["rooms"].as_array().unwrap().iter().any(|r| {
            r["incoming"].as_array().unwrap().iter().any(|t| {
                t["call"] == call.call.as_str() && t["take"] == 1 && t["state"] == "receiving"
            })
        })
    });
    let mut data_end = End {
        guest: s.clone(),
        data: true,
    };
    let mut confirmed = Vec::new();
    let end = Instant::now() + Duration::from_secs(30);
    while confirmed.is_empty() {
        assert!(Instant::now() < end, "the take did not sync");
        s.borrow_mut().step();
        b.borrow_mut().step();
        confirmed.extend(outbox.pump(&mut data_end, 256 * 1024).unwrap());
        sleep(Duration::from_millis(1));
    }
    assert_eq!(confirmed[0].name, "t1");
    let take = root
        .join("library")
        .join("Late-night")
        .join(&call.call)
        .join("take01");
    let manifest = std::fs::read_to_string(take.join("manifest.jsonl")).unwrap();
    assert!(
        manifest
            .lines()
            .any(|l| l.starts_with("{\"Verified\"") && l.contains(&alice)),
        "{manifest}"
    );
    let wav = std::fs::read_dir(&take)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "wav"))
        .expect("the take's track");
    assert_eq!(std::fs::read(wav).unwrap(), track, "bit-exact");
    assert!(
        !root
            .join("library")
            .join("show")
            .join(host.current_call().unwrap().1)
            .join("take01")
            .exists(),
        "nothing went into the show"
    );
    assert_eq!(live_room(&host).as_deref(), Some("show"));
    drop(s_rpc);
    drop(data_end);
    drop(s);
    wait("the sync-only connection goes", || {
        status(&host)["sync_only"].as_array().unwrap().is_empty()
    });

    // Kicked from the late show (its saved bans): refused sync-only.
    let room_json = root.join("library").join("Late-night").join("room.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&room_json).unwrap()).unwrap();
    v["devices"][alice.as_str()]["banned"] = true.into();
    std::fs::write(&room_json, v.to_string()).unwrap();
    // (This test's offers reach the host's localhost listener, the host
    // machine's, which no ban refuses at admission; that rule is the room's
    // unit test. Each item is still refused.)
    let s = connect(&host, "Late-night", 1, true).unwrap();
    let mut s_rpc = rpc(&s);
    let id = s_rpc
        .send(Request::OfferCallTrack {
            call: call.clone(),
            offer: TrackOffer {
                name: "t2".into(),
                ..offer
            },
        })
        .unwrap();
    match answer(&s, &mut s_rpc, id) {
        Response::Error {
            kind: ErrorKind::NotAllowed,
            message,
        } => assert!(message.starts_with("kicked:"), "{message}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    let manifest = std::fs::read_to_string(take.join("manifest.jsonl")).unwrap();
    assert!(!manifest.contains("\"t2\""), "nothing recorded: {manifest}");
    drop(s_rpc);
    drop(s);
    drop(b);
    host.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// Join `guest` to its room's call; its participant id and the call.
fn join(guest: &Shared, rpc: &mut RpcClient<End>, name: &str) -> (u64, Option<CallRef>) {
    let id = rpc
        .send(Request::Join {
            display_name: name.into(),
            protocol_version: PROTOCOL_VERSION,
        })
        .unwrap();
    let Response::Joined { participant } = answer(guest, rpc, id) else {
        panic!("{name} did not join");
    };
    let mut call = None;
    let end = Instant::now() + Duration::from_secs(10);
    while call.is_none() {
        assert!(Instant::now() < end, "no Event::Call");
        guest.borrow_mut().step();
        rpc.poll().unwrap();
        while let Some(e) = rpc.next_event() {
            if let Event::Call(c) = e {
                call = Some(c);
            }
        }
        sleep(Duration::from_millis(1));
    }
    (participant.0, call)
}

#[test]
fn a_kick_also_closes_the_kicked_devices_sync_only_connection_and_its_pull() {
    let root = std::env::temp_dir().join(format!("castcorder-app-kick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join("library");
    c.room = "show".into();
    c.open = true;
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    let host = castcorder_host::start(c, |_| {}).unwrap();
    let alice = device_of(&host, 1);

    // Bob is the host machine (a producer); Alice a LAN guest in the call.
    let b = connect(&host, "show", 2, false).unwrap();
    let mut b_rpc = rpc(&b);
    join(&b, &mut b_rpc, "Bob");
    let a = connect_via(&host, "show", 1, false, true, None).unwrap();
    let mut a_rpc = rpc(&a);
    let (alice_id, call) = join(&a, &mut a_rpc, "Alice");
    let call = call.unwrap();
    let (code, body) = request(host.http_addr(), "POST", "/take/start", "");
    assert_eq!(code, 200, "{body}");
    let (code, body) = request(host.http_addr(), "POST", "/take/stop", "");
    assert_eq!(code, 200, "{body}");

    // Alice's device also holds a sync-only connection, pulling a big track.
    let s = connect_via(&host, "show", 1, true, true, None).expect("sync-only admitted");
    assert_eq!(status(&host)["sync_only"].as_array().unwrap().len(), 1);
    let disk = SimDisk::new(5);
    let track = data(4 * 1024 * 1024 + 11);
    let mut f = disk.open("t1.wav").unwrap();
    f.write_at(0, &track).unwrap();
    f.sync().unwrap();
    let mut outbox: GuestOutbox<SimFile> = GuestOutbox::new("host", SyncConfig::default());
    let offer = outbox
        .add(
            TrackOffer {
                device: alice.clone(),
                take: TakeId(1),
                source: SourceId("mic".into()),
                kind: SourceKind::Audio,
                name: "t1".into(),
                size: 0,
                root: [0; 32],
                format: "wav".into(),
            },
            disk.open("t1.wav").unwrap(),
        )
        .unwrap();
    let mut s_rpc = rpc(&s);
    let id = s_rpc
        .send(Request::OfferCallTrack {
            call: call.clone(),
            offer,
        })
        .unwrap();
    assert!(matches!(
        answer(&s, &mut s_rpc, id),
        Response::TrackAccepted { .. }
    ));
    let mut data_end = End {
        guest: s.clone(),
        data: true,
    };
    // The pull is under way (a few chunks), not finished.
    for _ in 0..5 {
        s.borrow_mut().step();
        b.borrow_mut().step();
        a.borrow_mut().step();
        assert!(
            outbox.pump(&mut data_end, 64 * 1024).unwrap().is_empty(),
            "the pull must still be in progress"
        );
        sleep(Duration::from_millis(1));
    }

    // Bob kicks Alice: her call connection and her sync-only connection go.
    let id = b_rpc
        .send(Request::Room(RoomAction::Kick {
            participant: ParticipantId(alice_id),
        }))
        .unwrap();
    assert!(matches!(answer(&b, &mut b_rpc, id), Response::Done));
    let end = Instant::now() + Duration::from_secs(20);
    while !status(&host)["sync_only"].as_array().unwrap().is_empty() {
        assert!(
            Instant::now() < end,
            "the kicked device's sync-only connection is still there"
        );
        s.borrow_mut().step();
        b.borrow_mut().step();
        a.borrow_mut().step();
        let _ = outbox.pump(&mut data_end, 64 * 1024);
        sleep(Duration::from_millis(5));
    }
    // Nothing of the interrupted pull counts as landed.
    let manifest = std::fs::read_to_string(
        root.join("library")
            .join("show")
            .join(&call.call)
            .join("take01")
            .join("manifest.jsonl"),
    )
    .unwrap_or_default();
    assert!(
        !manifest
            .lines()
            .any(|l| l.starts_with("{\"Verified\"") && l.contains(&alice)),
        "{manifest}"
    );
    drop((s_rpc, data_end, s, a_rpc, a, b_rpc, b));
    host.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// cast-5udb.2 (docs/transfers.md, slice SVC-KEY): an app's call window
/// records under its own WebCrypto key, which the app process cannot use.
/// With the window's signed delegation, the install's key connects
/// sync-only as that device and delivers its take; without it, the same key
/// is a stranger to the call and its item is refused.
// transfers: T1
#[test]
fn the_install_key_delivers_its_call_window_s_take_with_the_window_s_delegation() {
    let root = std::env::temp_dir().join(format!("castcorder-app-svckey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join("library");
    c.room = "show".into();
    c.open = true;
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    let host = castcorder_host::start(c, |_| {}).unwrap();
    // The call window (key 1) joins the show; a take records; it leaves.
    let window = device_of(&host, 1);
    let w = connect(&host, "show", 1, false).unwrap();
    let mut w_rpc = rpc(&w);
    let (_, call) = join(&w, &mut w_rpc, "Window");
    let call = call.expect("told its call");
    let (code, body) = request(host.http_addr(), "POST", "/take/start", "");
    assert_eq!(code, 200, "{body}");
    let (code, body) = request(host.http_addr(), "POST", "/take/stop", "");
    assert_eq!(code, 200, "{body}");
    drop(w_rpc);
    drop(w);
    wait("the show empties", || live_room(&host).is_none());

    // Its track, now held by the install (cast-5udb.1).
    let disk = SimDisk::new(7);
    let track = data(200 * 1024 + 3);
    let mut f = disk.open("t1.wav").unwrap();
    f.write_at(0, &track).unwrap();
    f.sync().unwrap();
    let mut outbox: GuestOutbox<SimFile> = GuestOutbox::new("host", SyncConfig::default());
    let offer = outbox
        .add(
            TrackOffer {
                device: window.clone(),
                take: TakeId(1),
                source: SourceId("mic".into()),
                kind: SourceKind::Audio,
                name: "t1".into(),
                size: 0,
                root: [0; 32],
                format: "wav".into(),
            },
            disk.open("t1.wav").unwrap(),
        )
        .unwrap();
    let offer_it = |s: &Shared| {
        let mut r = rpc(s);
        let id = r
            .send(Request::OfferCallTrack {
                call: call.clone(),
                offer: offer.clone(),
            })
            .unwrap();
        (answer(s, &mut r, id), r)
    };

    // The install's key (8) alone: a device that was never in that call.
    let stranger = connect(&host, "show", 8, true).expect("sync-only admitted by key");
    let (r, _) = offer_it(&stranger);
    assert!(
        matches!(
            r,
            Response::Error {
                kind: ErrorKind::NotAllowed,
                ..
            }
        ),
        "without the delegation the window's take is refused: {r:?}"
    );
    drop(stranger);
    wait("the stranger's connection goes", || {
        status(&host)["sync_only"].as_array().unwrap().is_empty()
    });

    // A delegation for another key does not carry over to key 8.
    let install = |k: u8| -> [u8; 32] {
        let key = identity::sign_offer(&[k; 32], "x", None, 0, "").key;
        castcorder_link::wire::unb64(&key)
            .unwrap()
            .try_into()
            .unwrap()
    };
    let wrong = identity::sign_delegation(&[1; 32], &install(9), now_ms());
    let (code, body) = connect_via(&host, "show", 8, true, false, Some(&wrong))
        .err()
        .expect("refused");
    assert_ne!(code, 200);
    assert!(body.contains("bad_device"), "{body}");

    // With the window's delegation: admitted as the window's device.
    let d = identity::sign_delegation(&[1; 32], &install(8), now_ms());
    let s = connect_via(&host, "show", 8, true, false, Some(&d)).expect("admitted");
    let st = status(&host);
    assert_eq!(st["sync_only"][0]["device"], window.as_str(), "{st}");
    let (r, _rpc) = offer_it(&s);
    assert!(matches!(r, Response::TrackAccepted { .. }), "{r:?}");
    let mut data_end = End {
        guest: s.clone(),
        data: true,
    };
    let mut confirmed = Vec::new();
    let end = Instant::now() + Duration::from_secs(30);
    while confirmed.is_empty() {
        assert!(Instant::now() < end, "the take did not sync");
        s.borrow_mut().step();
        confirmed.extend(outbox.pump(&mut data_end, 256 * 1024).unwrap());
        sleep(Duration::from_millis(1));
    }
    let take = root
        .join("library")
        .join("show")
        .join(&call.call)
        .join("take01");
    let manifest = std::fs::read_to_string(take.join("manifest.jsonl")).unwrap();
    assert!(
        manifest
            .lines()
            .any(|l| l.starts_with("{\"Verified\"") && l.contains(&window)),
        "filed under the window's device: {manifest}"
    );
    drop(data_end);
    drop(s);
    host.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// A host for the delivery test, under `root`, its room "show" open.
fn delivery_host(root: &std::path::Path) -> Running {
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join("library");
    c.room = "show".into();
    c.open = true;
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    castcorder_host::start(c, |_| {}).unwrap()
}

/// The links, delegations and holds the app gives the service.
struct AppSide {
    links: Vec<String>,
    delegations: Vec<identity::Delegation>,
    hold: std::sync::Mutex<castcorder_host::delivery::Hold>,
}

impl castcorder_host::delivery::Owed for AppSide {
    fn links(&self) -> Vec<String> {
        self.links.clone()
    }
    fn delegations(&self) -> Vec<identity::Delegation> {
        self.delegations.clone()
    }
    fn hold(&self) -> castcorder_host::delivery::Hold {
        self.hold.lock().unwrap().clone()
    }
}

/// cast-5vyz (docs/transfers.md, slice 3): an app's call window recorded in
/// a call on host A, then in one on host B, and the install holds both takes
/// on disk (slice cast-5udb.1). With no window or page, the install's
/// delivery service dials each host sync-only with its own key and the
/// window's delegation, and both takes land verified under the window's
/// device; delivered items leave the disk outbox. While the window's own
/// host is left to the window (a hold), only the other host is dialled.
// transfers: T1
#[test]
fn the_install_delivers_what_its_call_window_owes_two_hosts_with_no_window() {
    use castcorder_core::disk_outbox::DiskOutbox;
    use castcorder_host::delivery::{Delivery, Dialing, Hold, Service};
    use castcorder_link::{CallLink, CallSecret, HostId};

    let root = std::env::temp_dir().join(format!("castcorder-app-deliver-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let hosts = [
        delivery_host(&root.join("a")),
        delivery_host(&root.join("b")),
    ];
    let outbox = DiskOutbox::new(
        castcorder_port_disk::FsStorage::new(root.join("outbox")).unwrap(),
        SyncConfig::default(),
        std::sync::Arc::new(castcorder_port_clock::SystemClock::new()),
    );
    let mut links = Vec::new();
    let mut owed = Vec::new();
    let peers = castcorder_host::lan::Peers::default();
    for (i, host) in hosts.iter().enumerate() {
        // The call window (key 1) joins the show, a take records, it leaves.
        let window = device_of(host, 1);
        let w = connect(host, "show", 1, false).unwrap();
        let mut w_rpc = rpc(&w);
        let (_, call) = join(&w, &mut w_rpc, "Window");
        let call = call.expect("told its call");
        let (code, body) = request(host.http_addr(), "POST", "/take/start", "");
        assert_eq!(code, 200, "{body}");
        let (code, body) = request(host.http_addr(), "POST", "/take/stop", "");
        assert_eq!(code, 200, "{body}");
        drop(w_rpc);
        drop(w);
        wait("the show empties", || live_room(host).is_none());

        // The take as the install holds it, owed to this host.
        let id = HostId::parse(host.host_id()).unwrap();
        let scope = format!("link-{}", id.short());
        let track = data(300 * 1024 + 7 * i);
        let disk = SimDisk::new(7);
        let mut f = disk.open("t.wav").unwrap();
        f.write_at(0, &track).unwrap();
        f.sync().unwrap();
        let mut ob: GuestOutbox<SimFile> = GuestOutbox::new("x", SyncConfig::default());
        let offer = ob
            .add(
                TrackOffer {
                    device: window.clone(),
                    take: TakeId(1),
                    source: SourceId("mic".into()),
                    kind: SourceKind::Audio,
                    name: format!("t{i}"),
                    size: 0,
                    root: [0; 32],
                    format: "wav".into(),
                },
                disk.open("t.wav").unwrap(),
            )
            .unwrap();
        outbox.write(&scope, &offer, 0, &track).unwrap();
        outbox
            .finish(&scope, &call.room, &call.call, &offer)
            .unwrap();
        links.push(
            CallLink {
                host: id,
                secret: CallSecret::parse(&host.call_secret("show").unwrap()).unwrap(),
            }
            .url("https://rendezvous.invalid", "0"),
        );
        // Heard on the LAN: the offer goes straight to its LAN listener.
        peers.found(&format!("h{i}"), host.host_id(), vec![lan_addr(host)]);
        owed.push((root.join(["a", "b"][i]), call, window));
    }
    assert_eq!(outbox.list().unwrap().len(), 2);

    let install: [u8; 32] = [8; 32];
    let side = Arc::new(AppSide {
        links,
        delegations: vec![identity::sign_delegation(
            &[1; 32],
            &identity::public_key(&install),
            now_ms(),
        )],
        hold: std::sync::Mutex::new(Hold {
            host: Some(HostId::parse(hosts[0].host_id()).unwrap().short()),
            ..Default::default()
        }),
    });
    let d = Delivery {
        outbox: root.join("outbox"),
        key: install,
        owed: side.clone(),
    };
    let mut service = Service::default();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut route = |to: &HostId, sealed: &[u8]| {
        castcorder_host::lan::exchange(&peers, None, to, sealed, Duration::from_secs(10))
    };
    let dialing = Dialing {
        bind: std::net::Ipv4Addr::LOCALHOST.into(),
        advertise: &[std::net::Ipv4Addr::LOCALHOST.into()],
        stun: None,
    };
    let verified = |(lib, call, window): &(std::path::PathBuf, CallRef, String)| {
        let take = lib
            .join("library")
            .join("show")
            .join(&call.call)
            .join("take01");
        std::fs::read_to_string(take.join("manifest.jsonl"))
            .unwrap_or_default()
            .lines()
            .any(|l| l.starts_with("{\"Verified\"") && l.contains(window.as_str()))
    };

    // Host A is the window's: left to it. Only B is dialled.
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(
        r[0].1.as_ref().map(|r| r.delivered),
        Ok(1),
        "B's take delivered: {r:?}"
    );
    assert!(verified(&owed[1]), "B holds it, filed under the window");
    assert!(!verified(&owed[0]), "A was left to the window");
    assert_eq!(outbox.list().unwrap().len(), 1, "B's copy dropped");

    // The window moves on: A too, with no window at all.
    *side.hold.lock().unwrap() = Hold::default();
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].1.as_ref().map(|r| r.delivered), Ok(1), "{r:?}");
    assert!(verified(&owed[0]), "A holds it, filed under the window");
    assert!(outbox.list().unwrap().is_empty(), "nothing left owed");
    // transfers: T2 (the install keeps both delivered copies 7 days)
    let kept = std::fs::read_dir(root.join("outbox"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".data")
        })
        .count();
    assert_eq!(kept, 2, "both delivered copies are kept");

    for h in hosts {
        h.stop();
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// cast-5udb.3 (docs/transfers.md T5.1, T6): while a take records on this
/// device the service sends nothing to any host; while the device is in a
/// live call it sends at the pace the call window measured for the link,
/// not as fast as the connection takes it; out of a call, at full speed.
// transfers: T5
// transfers: T6
#[test]
fn the_install_holds_while_a_take_records_and_paces_in_a_call() {
    use castcorder_core::disk_outbox::DiskOutbox;
    use castcorder_host::delivery::{Delivery, Dialing, Hold, Service};
    use castcorder_link::{CallLink, CallSecret, HostId};

    let root = std::env::temp_dir().join(format!("castcorder-app-pace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let host = delivery_host(&root.join("a"));
    let outbox = DiskOutbox::new(
        castcorder_port_disk::FsStorage::new(root.join("outbox")).unwrap(),
        SyncConfig::default(),
        std::sync::Arc::new(castcorder_port_clock::SystemClock::new()),
    );
    let window = device_of(&host, 1);
    let w = connect(&host, "show", 1, false).unwrap();
    let mut w_rpc = rpc(&w);
    let (_, call) = join(&w, &mut w_rpc, "Window");
    let call = call.expect("told its call");
    for path in ["/take/start", "/take/stop"] {
        let (code, body) = request(host.http_addr(), "POST", path, "");
        assert_eq!(code, 200, "{body}");
    }
    drop(w_rpc);
    drop(w);
    wait("the show empties", || live_room(&host).is_none());

    // Two takes of 256 KiB each, owed to the host.
    let id = HostId::parse(host.host_id()).unwrap();
    let scope = format!("link-{}", id.short());
    let disk = SimDisk::new(9);
    let owe_of = |call: &str, name: &str, size: usize| {
        let track = data(size);
        let file = format!("{name}.wav");
        let mut f = disk.open(&file).unwrap();
        f.write_at(0, &track).unwrap();
        f.sync().unwrap();
        let mut ob: GuestOutbox<SimFile> = GuestOutbox::new("x", SyncConfig::default());
        let offer = ob
            .add(
                TrackOffer {
                    device: window.clone(),
                    take: TakeId(1),
                    source: SourceId(name.into()),
                    kind: SourceKind::Audio,
                    name: name.into(),
                    size: 0,
                    root: [0; 32],
                    format: "wav".into(),
                },
                disk.open(&file).unwrap(),
            )
            .unwrap();
        outbox.write(&scope, &offer, 0, &track).unwrap();
        outbox.finish(&scope, "show", call, &offer).unwrap();
    };
    let owe = |name: &str, seed: usize| owe_of(&call.call, name, 256 * 1024 + seed);
    owe("t0", 1);
    let peers = castcorder_host::lan::Peers::default();
    peers.found("h", host.host_id(), vec![lan_addr(&host)]);
    let install: [u8; 32] = [8; 32];
    let side = Arc::new(AppSide {
        links: vec![
            CallLink {
                host: id,
                secret: CallSecret::parse(&host.call_secret("show").unwrap()).unwrap(),
            }
            .url("https://rendezvous.invalid", "0"),
        ],
        delegations: vec![identity::sign_delegation(
            &[1; 32],
            &identity::public_key(&install),
            now_ms(),
        )],
        hold: std::sync::Mutex::new(Hold {
            all: true,
            ..Default::default()
        }),
    });
    let d = Delivery {
        outbox: root.join("outbox"),
        key: install,
        owed: side.clone(),
    };
    let mut service = Service::default();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut route = |to: &HostId, sealed: &[u8]| {
        castcorder_host::lan::exchange(&peers, None, to, sealed, Duration::from_secs(10))
    };
    let dialing = Dialing {
        bind: std::net::Ipv4Addr::LOCALHOST.into(),
        advertise: &[std::net::Ipv4Addr::LOCALHOST.into()],
        stun: None,
    };

    // A take records here: nothing goes.
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert!(r.is_empty(), "held while a take records: {r:?}");
    assert_eq!(outbox.list().unwrap().len(), 1);

    // Out of a call: full speed.
    *side.hold.lock().unwrap() = Hold::default();
    let t = Instant::now();
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    let fast = t.elapsed();
    assert_eq!(r[0].1.as_ref().map(|r| r.delivered), Ok(1), "{r:?}");

    // In a call, paced at 64 KiB/s: 256 KiB take about four seconds.
    owe("t1", 2);
    *side.hold.lock().unwrap() = Hold {
        pace: Some(64 * 1024),
        ..Default::default()
    };
    let t = Instant::now();
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    let paced = t.elapsed();
    assert_eq!(r[0].1.as_ref().map(|r| r.delivered), Ok(1), "{r:?}");
    assert!(
        paced >= Duration::from_secs(3),
        "paced to the call's link: {paced:?} (unpaced {fast:?})"
    );
    assert!(
        fast < paced / 2,
        "unpaced is much faster: {fast:?} vs {paced:?}"
    );
    assert!(outbox.list().unwrap().is_empty());

    // An original is under way when its copy is handed over: the copy goes
    // over the same connection, before the rest of the original (T7).
    owe("t2-original", 640 * 1024);
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_secs(1));
            owe("t2", 3);
        });
        service.round(&d, &outbox, &mut route, &dialing, &stop)
    });
    assert_eq!(r[0].1.as_ref().map(|r| r.delivered), Ok(2), "{r:?}");
    let manifest = root.join("a/library/show").join(&call.call);
    let manifest = std::fs::read_to_string(manifest.join("take01/manifest.jsonl")).unwrap();
    let verified = |name: &str| {
        manifest
            .lines()
            .position(|l| l.starts_with("{\"Verified\"") && l.contains(&format!("\"{name}\"")))
            .unwrap_or_else(|| panic!("{name} is not verified: {manifest}"))
    };
    assert!(
        verified("t2") < verified("t2-original"),
        "the copy came first: {manifest}"
    );

    // One the host refuses (a call this device was never in) stays, and is
    // not offered again every round.
    *side.hold.lock().unwrap() = Hold::default();
    owe_of("20200101-000000", "t3", 1000);
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert_eq!(r[0].1.as_ref().map(|r| r.refused), Ok(1), "{r:?}");
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert!(r.is_empty(), "it waits before it is offered again: {r:?}");
    owe("t4", 4);
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert_eq!(
        r[0].1.as_ref().map(|r| (r.delivered, r.refused)),
        Ok((1, 0)),
        "and holds up nothing else: {r:?}"
    );
    host.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// cast-5udb.4 (docs/transfers.md T1): a host the service could not reach
/// waits out its backoff, unless presence shows it come online: then it is
/// dialled at once, and what is owed lands.
// transfers: T1
#[test]
fn the_install_dials_a_host_at_once_when_it_comes_online() {
    use castcorder_core::disk_outbox::DiskOutbox;
    use castcorder_host::delivery::{Delivery, Dialing, Service};
    use castcorder_link::{CallLink, CallSecret, HostId};
    use std::sync::atomic::{AtomicBool, Ordering};

    let root = std::env::temp_dir().join(format!("castcorder-app-online-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let host = delivery_host(&root.join("a"));
    let outbox = DiskOutbox::new(
        castcorder_port_disk::FsStorage::new(root.join("outbox")).unwrap(),
        SyncConfig::default(),
        std::sync::Arc::new(castcorder_port_clock::SystemClock::new()),
    );
    let window = device_of(&host, 1);
    let w = connect(&host, "show", 1, false).unwrap();
    let mut w_rpc = rpc(&w);
    let (_, call) = join(&w, &mut w_rpc, "Window");
    let call = call.expect("told its call");
    for path in ["/take/start", "/take/stop"] {
        let (code, body) = request(host.http_addr(), "POST", path, "");
        assert_eq!(code, 200, "{body}");
    }
    drop(w_rpc);
    drop(w);
    wait("the show empties", || live_room(&host).is_none());
    let id = HostId::parse(host.host_id()).unwrap();
    let scope = format!("link-{}", id.short());
    let track = data(64 * 1024);
    let disk = SimDisk::new(5);
    let mut f = disk.open("t.wav").unwrap();
    f.write_at(0, &track).unwrap();
    f.sync().unwrap();
    let mut ob: GuestOutbox<SimFile> = GuestOutbox::new("x", SyncConfig::default());
    let offer = ob
        .add(
            TrackOffer {
                device: window.clone(),
                take: TakeId(1),
                source: SourceId("mic".into()),
                kind: SourceKind::Audio,
                name: "t".into(),
                size: 0,
                root: [0; 32],
                format: "wav".into(),
            },
            disk.open("t.wav").unwrap(),
        )
        .unwrap();
    outbox.write(&scope, &offer, 0, &track).unwrap();
    outbox
        .finish(&scope, &call.room, &call.call, &offer)
        .unwrap();

    let install: [u8; 32] = [8; 32];
    let side = Arc::new(AppSide {
        links: vec![
            CallLink {
                host: id,
                secret: CallSecret::parse(&host.call_secret("show").unwrap()).unwrap(),
            }
            .url("https://rendezvous.invalid", "0"),
        ],
        delegations: vec![identity::sign_delegation(
            &[1; 32],
            &identity::public_key(&install),
            now_ms(),
        )],
        hold: Default::default(),
    });
    let d = Delivery {
        outbox: root.join("outbox"),
        key: install,
        owed: side,
    };
    let online = Arc::new(AtomicBool::new(false));
    let shown = online.clone();
    let mut service = Service::with_presence(Box::new(move |h: &HostId| {
        *h == id && shown.load(Ordering::SeqCst)
    }));
    let stop = AtomicBool::new(false);
    let reachable = AtomicBool::new(false);
    let peers = castcorder_host::lan::Peers::default();
    peers.found("h", host.host_id(), vec![lan_addr(&host)]);
    let mut route = |to: &HostId, sealed: &[u8]| {
        if !reachable.load(Ordering::SeqCst) {
            return Err("not reachable".to_string());
        }
        castcorder_host::lan::exchange(&peers, None, to, sealed, Duration::from_secs(10))
    };
    let dialing = Dialing {
        bind: std::net::Ipv4Addr::LOCALHOST.into(),
        advertise: &[std::net::Ipv4Addr::LOCALHOST.into()],
        stun: None,
    };

    // Not reachable: it fails and backs off.
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert!(r.len() == 1 && r[0].1.is_err(), "{r:?}");
    // Reachable again, but still backing off and not shown online: waits.
    reachable.store(true, Ordering::SeqCst);
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert!(r.is_empty(), "within its backoff: {r:?}");
    // Presence shows it come online: dialled at once.
    online.store(true, Ordering::SeqCst);
    let r = service.round(&d, &outbox, &mut route, &dialing, &stop);
    assert_eq!(
        r.first().map(|(_, r)| r.as_ref().map(|r| r.delivered)),
        Some(Ok(1)),
        "dialled the moment it came online: {r:?}"
    );
    assert!(outbox.list().unwrap().is_empty());
    host.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// A second of 48 kHz mono 16-bit sound recorded by the real recorder to
/// `name` in `dir`; `finished` as on a normal stop, else as a crash leaves it.
fn record<S: Storage>(dir: &S, name: &str, finished: bool) {
    use castcorder_port_capture::{AudioFormat, SampleFormat};
    use castcorder_recorder::{WavWriter, WriterOptions};
    let format = AudioFormat {
        sample_rate: 48_000,
        channels: 1,
        sample_format: SampleFormat::I16,
    };
    let samples: Vec<u8> = (0..48_000i32)
        .flat_map(|i| (((i % 200) - 100) as i16 * 100).to_le_bytes())
        .collect();
    let mut w =
        WavWriter::create(dir.open(name).unwrap(), format, WriterOptions::default()).unwrap();
    w.write(&samples).unwrap();
    if finished {
        w.finalize().unwrap();
    }
}

/// The timing file of a track recorded as `file`, whose clock is the host's and which
/// starts at `start_us`.
fn timing_file(file: &str, start_us: i64) -> Vec<u8> {
    use castcorder_core::timing::{self, TimingLine};
    let line = |l: TimingLine| l.to_line();
    let mut text = line(TimingLine::Header(timing::Header {
        version: timing::VERSION,
        call: "call".into(),
        device: "host".into(),
        take: 1,
        track: file.into(),
        source: "mic".into(),
        sample_rate: 48_000,
        channels: 1,
        device_clock: "host".into(),
        host_clock: "host".into(),
        host_timeline: 1,
    }));
    text += &line(TimingLine::Segment {
        segment: 1,
        file: file.into(),
    });
    text += &line(TimingLine::Ref(timing::RefPoint::on_host(0, start_us)));
    text += &line(TimingLine::End { frames: 48_000 });
    text.into_bytes()
}

/// The day after the show: the host's app was quit and started again, nobody
/// has opened the call since, and a guest who dropped out comes back and
/// delivers. The track is lined up like any other, and the note that names
/// the guest as missing goes. Found in the walkthroughs of 2026-12-23: the
/// track arrived whole and was never aligned.
///
/// Then the host quits before a take is aligned, and once more with its own
/// microphone's track not even finalised: the next start finishes both, with
/// nobody joining.
#[test]
fn takes_are_lined_up_after_a_restart_with_no_call_open() {
    let root = std::env::temp_dir().join(format!("castcorder-app-late-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let start = || {
        let mut c = Config::new(dist.clone());
        c.library = root.join("library");
        c.room = "show".into();
        c.open = true;
        c.bind = std::net::Ipv4Addr::LOCALHOST.into();
        c.https_port = 0;
        c.http_port = 0;
        c.udp_port = 0;
        castcorder_host::start(c, |_| {}).unwrap()
    };
    let host = start();
    let greg = device_of(&host, 1);
    let g = connect(&host, "show", 1, false).unwrap();
    let mut g_rpc = rpc(&g);
    let call = join(&g, &mut g_rpc, "Greg").1.expect("told his call");
    let started_us = now_ms() as i64 * 1000;
    for what in ["start", "stop"] {
        let (code, body) = request(host.http_addr(), "POST", &format!("/take/{what}"), "");
        assert_eq!(code, 200, "{body}");
    }
    drop(g_rpc);
    drop(g);
    wait("the show empties", || live_room(&host).is_none());
    host.stop();
    let take = root.join("library/show").join(&call.call).join("take01");
    let aligned = take.join("aligned");
    let note = aligned.join("STILL ARRIVING.txt");
    std::fs::create_dir_all(&aligned).unwrap();
    std::fs::write(&note, "Greg").unwrap();

    let host = start();
    let s = connect(&host, "show", 1, true).expect("sync-only admitted");
    let mut s_rpc = rpc(&s);
    let disk = SimDisk::new(3);
    let mut outbox: GuestOutbox<SimFile> = GuestOutbox::new("host", SyncConfig::default());
    record(&disk, "t1", true);
    let mut f = disk.open("t1-timing").unwrap();
    f.write_at(0, &timing_file("t1.wav", started_us)).unwrap();
    f.sync().unwrap();
    for (name, format) in [("t1", "wav"), ("t1-timing", "timing.jsonl")] {
        let offer = TrackOffer {
            device: greg.clone(),
            take: TakeId(1),
            source: SourceId("mic".into()),
            kind: SourceKind::Audio,
            name: name.into(),
            size: 0,
            root: [0; 32],
            format: format.into(),
        };
        let offer = outbox.add(offer, disk.open(name).unwrap()).unwrap();
        let id = s_rpc
            .send(Request::OfferCallTrack {
                call: call.clone(),
                offer,
            })
            .unwrap();
        let r = answer(&s, &mut s_rpc, id);
        assert!(matches!(r, Response::TrackAccepted { .. }), "{r:?}");
    }
    let mut data_end = End {
        guest: s.clone(),
        data: true,
    };
    let mut delivered = 0;
    wait("the track arrives", || {
        s.borrow_mut().step();
        delivered += outbox.pump(&mut data_end, 256 * 1024).unwrap().len();
        delivered == 2
    });
    let summary = aligned.join("take01_alignment.json");
    let lined_up = |who: &str| {
        std::fs::read_to_string(&summary).is_ok_and(|t| t.contains(&format!("\"who\": \"{who}\"")))
    };
    wait("the late track is lined up", || lined_up("g1"));
    wait("nobody is missing any more", || !note.exists());
    drop((s_rpc, data_end, s));
    host.stop();

    // Quit before the take was lined up.
    std::fs::remove_file(&summary).unwrap();
    let host = start();
    wait("the next start lines it up", || lined_up("g1"));
    host.stop();

    // Quit (or crashed) while the host's own microphone recorded.
    let mic = "take01_host_mic.wav";
    let dir = castcorder_port_disk::FsStorage::new(&take).unwrap();
    record(&dir, mic, false);
    std::fs::write(
        take.join("take01_host_mic.timing.jsonl"),
        timing_file(mic, started_us),
    )
    .unwrap();
    let host = start();
    wait("the host's own track is recovered and lined up", || {
        lined_up("host") && lined_up("g1")
    });
    host.stop();

    // A finished take's aligned folder the user deletes stays deleted.
    std::fs::remove_dir_all(&aligned).unwrap();
    let host = start();
    sleep(Duration::from_millis(500));
    assert!(!aligned.exists(), "not made again");
    host.stop();
    let _ = std::fs::remove_dir_all(&root);
}
