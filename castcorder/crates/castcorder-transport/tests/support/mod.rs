//! A guest-side peer for tests: a plain str0m `Rtc` that follows the transport's
//! wire contract (first offer with audio, video, "control" and "data"; answers
//! host offers; heartbeats on control). Generic over the ports, so the same guest
//! runs on `SimNetwork` and on real UDP.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use castcorder_port_clock::Clock;
use castcorder_port_net::DatagramSocket;
use castcorder_transport::signal::Signal;
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{
    Direction, Frequency, KeyframeRequestKind, MediaKind, MediaTime, Mid, Rid, Simulcast,
    SimulcastLayer,
};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

/// A frame the guest received from the host.
#[derive(Clone, Debug)]
pub struct Received {
    pub mid: Mid,
    /// The stream id the host gave the track (`<device>-<guest id>`).
    pub stream: String,
    pub kind: MediaKind,
    pub data: Vec<u8>,
    /// The RTP time it arrived with (90 kHz for video).
    pub rtp_time: u64,
}

pub struct TestGuest<S, C> {
    pub rtc: Rtc,
    socket: S,
    clock: C,
    base: Instant,
    pending: Option<SdpPendingOffer>,
    control: Option<ChannelId>,
    data: Option<ChannelId>,
    pub audio_mid: Mid,
    pub video_mid: Mid,
    /// Whether to send a heartbeat every second.
    pub heartbeat: bool,
    next_heartbeat: Duration,
    rtp_time: u64,
    streams: BTreeMap<Mid, String>,
    pub connected: bool,
    pub received: Vec<Received>,
    /// Keyframe requests the host sent for this guest's own video.
    pub keyframe_requests: usize,
    /// The layer (rid) of each of those requests, in order.
    pub keyframe_layers: Vec<Option<Rid>>,
    pub offers_received: usize,
    /// The SDP of the latest renegotiation offer from the host.
    pub last_offer: Option<String>,
    pub host_heartbeats: usize,
    pub control_in: Vec<Vec<u8>>,
    pub data_in: Vec<Vec<u8>>,
    /// A second socket the guest moves to at the next host offer (see
    /// [`TestGuest::migrate_at_next_offer`]).
    migrate: Option<(S, Duration, SocketAddr)>,
    /// The socket it moved to, the time until which it still sends its
    /// media and data on the old pair, and that pair's remote address.
    moved: Option<(S, Duration, SocketAddr)>,
}

fn crypto() -> Arc<str0m::crypto::CryptoProvider> {
    Arc::new(str0m::crypto::from_feature_flags())
}

impl<S: DatagramSocket, C: Clock> TestGuest<S, C> {
    /// A guest and its first offer (SDP text).
    pub fn new(socket: S, clock: C) -> (Self, String) {
        Self::with_simulcast(socket, clock, false)
    }

    /// A guest whose video is sent as two simulcast layers, "h" and "l" (with
    /// `simulcast`), as a Chromium guest sends it.
    pub fn with_simulcast(socket: S, clock: C, simulcast: bool) -> (Self, String) {
        Self::build(socket, clock, Some(simulcast))
    }

    /// A sync-only guest: its first offer has the two data channels alone.
    pub fn sync_only(socket: S, clock: C) -> (Self, String) {
        Self::build(socket, clock, None)
    }

    /// With media (`Some(simulcast)`) or data channels only (`None`).
    fn build(socket: S, clock: C, media: Option<bool>) -> (Self, String) {
        Self::build_with(socket, clock, media, crypto(), Duration::ZERO)
    }

    /// A guest with media and its first offer, on `crypto` (a simulation
    /// passes a seeded one: castcorder-transport `sim`).
    pub fn with_crypto(
        socket: S,
        clock: C,
        crypto: Arc<str0m::crypto::CryptoProvider>,
    ) -> (Self, String) {
        // str0m's SCTP starts its INIT timer on the real clock (sctp-proto's
        // Endpoint::connect), so the INIT goes out after a delay that
        // depends on how fast the test runs. Anchored a day ahead, that timer
        // has always expired on simulated time: the INIT is sent at the next
        // retry, which the simulated clock alone decides.
        Self::build_with(
            socket,
            clock,
            Some(false),
            crypto,
            Duration::from_secs(86_400),
        )
    }

    fn build_with(
        socket: S,
        clock: C,
        media: Option<bool>,
        crypto: Arc<str0m::crypto::CryptoProvider>,
        ahead: Duration,
    ) -> (Self, String) {
        let base = Instant::now() + ahead;
        let now = base + clock.monotonic();
        let mut rtc = Rtc::builder()
            .set_crypto_provider(crypto)
            .set_sctp_max_buffered_amount(4 * 1024 * 1024)
            .clear_codecs()
            .enable_opus(true, false)
            .enable_vp8(true)
            .build(now);
        rtc.add_local_candidate(Candidate::host(socket.local_addr(), "udp").unwrap());
        let mut api = rtc.sdp_api();
        let (audio_mid, video_mid) = match media {
            Some(simulcast) => {
                let audio_mid = api.add_media(
                    MediaKind::Audio,
                    Direction::SendOnly,
                    Some("own".into()),
                    None,
                    None,
                );
                let video_mid = api.add_media(
                    MediaKind::Video,
                    Direction::SendOnly,
                    Some("own".into()),
                    None,
                    simulcast.then(|| Simulcast {
                        send: vec![SimulcastLayer::new("h"), SimulcastLayer::new("l")],
                        recv: vec![],
                    }),
                );
                (audio_mid, video_mid)
            }
            // No media: these mids name nothing.
            None => (Mid::from("none-a"), Mid::from("none-v")),
        };
        api.add_channel("control".into());
        api.add_channel("data".into());
        let (offer, pending) = api.apply().unwrap();
        let g = Self {
            rtc,
            socket,
            clock,
            base,
            pending: Some(pending),
            control: None,
            data: None,
            audio_mid,
            video_mid,
            heartbeat: true,
            next_heartbeat: Duration::ZERO,
            rtp_time: 0,
            streams: BTreeMap::new(),
            connected: false,
            received: vec![],
            keyframe_requests: 0,
            keyframe_layers: vec![],
            offers_received: 0,
            last_offer: None,
            host_heartbeats: 0,
            control_in: vec![],
            data_in: vec![],
            migrate: None,
            moved: None,
        };
        (g, offer.to_sdp_string())
    }

    /// Behave like a browser that renews its relay allocation with the host's
    /// ICE restart: at the next host offer the guest answers with a new
    /// candidate on `socket` (the old one is left out of the answer) and
    /// answers the host's checks there, but keeps sending its media and data
    /// to `old_remote` from its old address for `linger`, as a browser does
    /// until it moves to its new pair.
    pub fn migrate_at_next_offer(&mut self, socket: S, linger: Duration, old_remote: SocketAddr) {
        self.migrate = Some((socket, linger, old_remote));
    }

    pub fn accept_answer(&mut self, sdp: &str) {
        let answer = SdpAnswer::from_sdp_string(sdp).unwrap();
        let pending = self.pending.take().unwrap();
        self.rtc.sdp_api().accept_answer(pending, answer).unwrap();
    }

    fn now(&self) -> Instant {
        self.base + self.clock.monotonic()
    }

    pub fn local_addr(&self) -> std::net::SocketAddr {
        self.socket.local_addr()
    }

    pub fn channels_open(&self) -> bool {
        self.control.is_some() && self.data.is_some()
    }

    /// Read everything waiting (polling after each datagram), run timers, and
    /// send a heartbeat when due.
    pub fn step(&mut self) {
        let now = self.now();
        while let Ok(Some((payload, source))) = self.socket.try_recv_from() {
            let Ok(contents) = payload.as_slice().try_into() else {
                continue;
            };
            let input = Input::Receive(
                now,
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: self.socket.local_addr(),
                    contents,
                },
            );
            // Once moved, nothing is heard on the old address: the old
            // allocation answers no ICE check of the restarted session.
            if self.moved.is_none() && self.rtc.accepts(&input) {
                self.rtc.handle_input(input).unwrap();
                self.poll();
            }
        }
        let mut moved_in = vec![];
        let mut moved_addr = None;
        if let Some((socket, _, _)) = &self.moved {
            moved_addr = Some(socket.local_addr());
            while let Ok(Some(d)) = socket.try_recv_from() {
                moved_in.push(d);
            }
        }
        for (payload, source) in moved_in {
            let Ok(contents) = payload.as_slice().try_into() else {
                continue;
            };
            let input = Input::Receive(
                now,
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: moved_addr.expect("read from the moved socket"),
                    contents,
                },
            );
            if self.rtc.accepts(&input) {
                self.rtc.handle_input(input).unwrap();
                self.poll();
            }
        }
        self.rtc.handle_input(Input::Timeout(now)).unwrap();
        let d = self.clock.monotonic();
        if self.heartbeat && self.control.is_some() && d >= self.next_heartbeat {
            self.send_text(&Signal::Hb.to_json());
            self.next_heartbeat = d + Duration::from_secs(1);
        }
        self.poll();
    }

    fn poll(&mut self) {
        while self.rtc.is_alive() {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(t) => {
                    let lingering = self
                        .moved
                        .as_ref()
                        .filter(|(_, until, _)| self.clock.monotonic() < *until)
                        // Media and data, not the ICE checks of the new pair.
                        .filter(|_| t.contents.first().is_some_and(|b| *b >= 20));
                    if let Some((_, _, old_remote)) = lingering {
                        let _ = self.socket.send_to(&t.contents, *old_remote);
                        continue;
                    }
                    let socket = match &self.moved {
                        Some((s, _, _)) if s.local_addr() == t.source => s,
                        _ => &self.socket,
                    };
                    let _ = socket.send_to(&t.contents, t.destination);
                }
                Output::Event(e) => self.handle_event(e),
            }
        }
    }

    fn handle_event(&mut self, e: Event) {
        match e {
            Event::Connected => self.connected = true,
            Event::ChannelOpen(id, label) => match label.as_str() {
                "control" => self.control = Some(id),
                "data" => self.data = Some(id),
                _ => {}
            },
            Event::MediaAdded(m) => {
                let stream = self
                    .rtc
                    .media(m.mid)
                    .map(|x| x.stream_id().to_string())
                    .unwrap_or_default();
                self.streams.insert(m.mid, stream);
            }
            Event::MediaData(d) => {
                let kind = if d.params.spec().codec == Codec::Opus {
                    MediaKind::Audio
                } else {
                    MediaKind::Video
                };
                self.received.push(Received {
                    mid: d.mid,
                    stream: self.streams.get(&d.mid).cloned().unwrap_or_default(),
                    kind,
                    data: d.data.to_vec(),
                    rtp_time: d.time.numer(),
                });
            }
            Event::KeyframeRequest(r) if r.mid == self.video_mid => {
                self.keyframe_requests += 1;
                self.keyframe_layers.push(r.rid);
            }
            Event::ChannelData(d) if Some(d.id) == self.control => {
                if d.binary {
                    self.control_in.push(d.data);
                    return;
                }
                match Signal::from_json(&d.data) {
                    Some(Signal::Hb) => self.host_heartbeats += 1,
                    Some(Signal::Offer { sdp }) => {
                        self.offers_received += 1;
                        self.last_offer = Some(sdp.clone());
                        let offer = SdpOffer::from_sdp_string(&sdp).unwrap();
                        let moved = self.migrate.take().map(|(socket, linger, old_remote)| {
                            let addr = socket.local_addr();
                            self.rtc
                                .add_local_candidate(Candidate::host(addr, "udp").unwrap());
                            (socket, linger, old_remote)
                        });
                        let answer = self.rtc.sdp_api().accept_offer(offer).unwrap();
                        let mut answer = answer.to_sdp_string();
                        if let Some((socket, linger, old_remote)) = moved {
                            // Only the new candidate is offered.
                            let old = self.socket.local_addr();
                            let (ip, port) = (old.ip().to_string(), old.port().to_string());
                            answer = answer
                                .split_inclusive('\n')
                                .filter(|l| {
                                    let f: Vec<&str> = l.split_whitespace().collect();
                                    !(l.starts_with("a=candidate:")
                                        && f.get(4) == Some(&ip.as_str())
                                        && f.get(5) == Some(&port.as_str()))
                                })
                                .collect();
                            self.moved =
                                Some((socket, self.clock.monotonic() + linger, old_remote));
                        }
                        let json = Signal::Answer { sdp: answer }.to_json();
                        self.send_text(&json);
                    }
                    other => panic!("unexpected control frame {other:?}"),
                }
            }
            Event::ChannelData(d) if Some(d.id) == self.data => self.data_in.push(d.data),
            _ => {}
        }
    }

    pub fn send_text(&mut self, text: &str) -> bool {
        let Some(id) = self.control else { return false };
        self.rtc
            .channel(id)
            .unwrap()
            .write(false, text.as_bytes())
            .unwrap()
    }

    pub fn send_control(&mut self, bytes: &[u8]) -> bool {
        let Some(id) = self.control else { return false };
        self.rtc.channel(id).unwrap().write(true, bytes).unwrap()
    }

    pub fn send_data(&mut self, bytes: &[u8]) -> bool {
        let Some(id) = self.data else { return false };
        self.rtc.channel(id).unwrap().write(true, bytes).unwrap()
    }

    /// Bytes queued on "data" not yet sent.
    pub fn data_buffered(&mut self) -> usize {
        let Some(id) = self.data else { return 0 };
        self.rtc
            .channel(id)
            .map(|mut c| c.buffered_amount())
            .unwrap_or(0)
    }

    fn pt_for(&mut self, mid: Mid, codec: Codec) -> Option<str0m::media::Pt> {
        let w = self.rtc.writer(mid)?;
        w.payload_params()
            .find(|p| p.spec().codec == codec)
            .map(|p| p.pt())
    }

    /// Send one 20 ms Opus frame with exactly these bytes.
    pub fn send_audio(&mut self, payload: &[u8]) {
        let now = self.now();
        let Some(pt) = self.pt_for(self.audio_mid, Codec::Opus) else {
            return;
        };
        self.rtp_time += 960;
        let t = MediaTime::new(self.rtp_time, Frequency::FORTY_EIGHT_KHZ);
        let w = self.rtc.writer(self.audio_mid).unwrap();
        w.write(pt, now, t, payload.to_vec()).unwrap();
    }

    /// Send one VP8 keyframe-shaped frame of `len` bytes, tagged with `tag`.
    pub fn send_video(&mut self, tag: u8, len: usize) {
        let now = self.now();
        let Some(pt) = self.pt_for(self.video_mid, Codec::Vp8) else {
            return;
        };
        // VP8 key frame header: frame tag with the key bit clear, start code,
        // then 320x180.
        let mut frame = vec![0x50, 0x2a, 0x00, 0x9d, 0x01, 0x2a, 0x40, 0x01, 0xb4, 0x00];
        frame.resize(len, tag);
        let t = MediaTime::new(self.rtp_time * 90 / 48, Frequency::NINETY_KHZ);
        let w = self.rtc.writer(self.video_mid).unwrap();
        w.write(pt, now, t, frame).unwrap();
    }

    /// Send one VP8 frame of `len` bytes on simulcast layer `rid` (see
    /// [`TestGuest::with_simulcast`]): a key frame or a delta frame, its
    /// payload filled with `tag`. The RTP time follows the audio clock.
    pub fn send_video_layer(&mut self, rid: &str, keyframe: bool, tag: u8, len: usize) {
        let now = self.now();
        let Some(pt) = self.pt_for(self.video_mid, Codec::Vp8) else {
            return;
        };
        let mut frame = if keyframe {
            vec![0x50, 0x2a, 0x00, 0x9d, 0x01, 0x2a, 0x40, 0x01, 0xb4, 0x00]
        } else {
            // The frame tag's P bit set: an inter frame.
            vec![0x51, 0x2a, 0x00]
        };
        frame.resize(len, tag);
        let t = MediaTime::new(self.rtp_time * 90 / 48, Frequency::NINETY_KHZ);
        let w = self.rtc.writer(self.video_mid).unwrap().rid(Rid::from(rid));
        w.write(pt, now, t, frame).unwrap();
    }

    /// Ask the host for a keyframe on a track it forwards to us.
    pub fn request_keyframe(&mut self, mid: Mid) {
        let mut w = self.rtc.writer(mid).unwrap();
        w.request_keyframe(None, KeyframeRequestKind::Pli).unwrap();
    }

    pub fn received_from(&self, prefix: &str, kind: MediaKind) -> Vec<&Received> {
        self.received
            .iter()
            .filter(|r| r.kind == kind && r.stream.starts_with(prefix))
            .collect()
    }
}
