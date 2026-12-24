//! See the parent module.

use super::*;

/// Bytes queued on "data" above which the outbox waits for bufferedamountlow.
pub(super) const DATA_MAX_BUFFERED: f64 = 1024.0 * 1024.0;
/// The bufferedamountlow threshold of "data".
pub(super) const DATA_LOW: u32 = 256 * 1024;

/// The least room the pacer gives out at a time: a frame must fit.
const PACE_MIN_ROOM: f64 = 20.0 * 1024.0;

/// How many more bytes "data" should take now.
pub(super) fn data_room() -> f64 {
    with_engine(|e| {
        e.data
            .as_ref()
            .filter(|d| d.ready_state() == web_sys::RtcDataChannelState::Open)
            .map(|d| (DATA_MAX_BUFFERED - f64::from(d.buffered_amount())).max(0.0))
            .unwrap_or(0.0)
    })
}

thread_local! {
    /// Paces the outbox while this device is in a live call (castcorder_client::pacer).
    static PACER: std::cell::RefCell<crate::pacer::Pacer> =
        std::cell::RefCell::new(crate::pacer::Pacer::new(now_s()));
    /// A retry of [`pull_frames`] is scheduled.
    static RETRYING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn now_s() -> f64 {
    js_sys::Date::now() / 1000.0
}

/// Whether this connection is in a call, whose live media the uploads must
/// not starve. A sync-only connection (after the call, from the tray) is
/// not, and neither is the host machine's own page: its uploads go over
/// loopback and share no link with anyone's media (2026-12-16: paced at
/// 1 MB/s, the host's own 71-minute track would have taken 27 minutes).
fn in_live_call() -> bool {
    // `window.__castcorderNoPacing` is the tests' switch for showing what
    // unpaced uploads do to a call on a constrained link (journey.mjs).
    let off = get(&window().into(), "__castcorderNoPacing").as_bool() == Some(true);
    !off && !home::is_local_page() && with_engine(|e| e.participant.is_some() && !e.sync_only)
}

/// `window.__castcorderHoldUpload` is the tests' switch for holding this
/// page's uploads: pulls are retried meanwhile, so clearing it lets them go on.
fn upload_held() -> bool {
    get(&window().into(), "__castcorderHoldUpload").as_bool() == Some(true)
}

/// Let the worker send on "data" what it has room for now, and while in a
/// call, what the pacer has: `room` in `msg`, and in `granted` how much of the
/// pacer's allowance that took. The allowance is taken here, not when the
/// frames come back, so two requests on the way never get the same bytes; the
/// worker returns `granted` with the frames and [`send_frames`] settles it.
/// Returns the room.
fn grant_room(msg: &JsValue) -> f64 {
    let (room, granted) = send_room();
    if granted > 0.0 {
        PACER.with(|p| p.borrow_mut().grant(granted));
    }
    set(msg, "room", room);
    set(msg, "granted", granted);
    room
}

/// How many more bytes may be sent on "data" now, and how many of them are
/// from the pacer's allowance (all or none).
fn send_room() -> (f64, f64) {
    if upload_held() {
        return (0.0, 0.0);
    }
    let room = data_room();
    if room > 0.0 && in_live_call() {
        // Less than a frame's worth is no room: the worker would send nothing
        // and nobody would ask again, so wait for the bucket to fill (a retry
        // is scheduled by the caller).
        let paced = PACER.with(|p| p.borrow_mut().room(now_s()));
        let room = if paced < PACE_MIN_ROOM {
            0.0
        } else {
            room.min(paced)
        };
        (room, room)
    } else {
        (room, 0.0)
    }
}

/// From the connection's stats, once a second: the round trip and the
/// browser's outgoing estimate, which set how fast uploads may go in a call.
pub(super) fn observe_link(rtt_s: Option<f64>, available_bps: f64) {
    // In the app, the install's delivery service sends beside this page on
    // the same uplink (cast-5udb.3): each gets half of what the link was
    // found to carry, and the app hears the rate once a second.
    let shared = in_live_call() && super::handoff::app_delivers() == Some(true);
    let (rate, n) = PACER.with(|p| {
        let mut p = p.borrow_mut();
        p.observe(rtt_s, available_bps);
        p.set_share(if shared { 0.5 } else { 1.0 });
        if !shared {
            p.set_elsewhere(false);
        }
        (p.rate(), p.observations())
    });
    if shared {
        spawn_local(async move {
            let args = object();
            set(&args, "rate", rate * 0.5);
            match super::contact_offer::invoke("upload_pace", args).await {
                // An app from before this answer says nothing: it may be sending.
                Ok(v) => PACER.with(|p| {
                    p.borrow_mut().set_elsewhere(v.as_bool().unwrap_or(true));
                }),
                Err(e) => tracing::debug!(error = %e, "the app was not told the upload pace"),
            }
        });
    }
    if n % 10 == 0 && in_live_call() {
        info!(
            upload_kb_s = (rate / 1024.0) as u64,
            rtt_ms = rtt_s.map(|s| (s * 1000.0) as u64),
            estimate_kbit_s = (available_bps / 1000.0) as u64,
            "uploads paced during the call"
        );
    }
}

/// The call just began (or the connection was remade): start the pacer over.
pub(super) fn reset_pacer() {
    PACER.with(|p| *p.borrow_mut() = crate::pacer::Pacer::new(now_s()));
}

/// Paced out of room while "data" itself has some: look again shortly.
fn pull_again_soon() {
    // One retry at a time: every message from the host may ask for one.
    if data_room() > 0.0 && (in_live_call() || upload_held()) && !RETRYING.replace(true) {
        let cb = wasm_bindgen::closure::Closure::once_into_js(|| {
            RETRYING.set(false);
            pull_frames();
        });
        let _ =
            window().set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), 100);
    }
}

/// Ask the worker for more outbox frames if "data" has room.
pub(super) fn pull_frames() {
    let msg = worker_cmd("xfer-pull");
    if grant_room(&msg) > 0.0 {
        post_worker(&msg, None);
    } else {
        pull_again_soon();
    }
}

/// Offer the worker's outbox (`outbox {offers, rooms, calls}`) to the host,
/// each item once per connection (by [`OfferKey`], never by root alone:
/// byte-identical items are offered one by one): `OfferTrack` for this
/// call's tracks and those from before rooms, `OfferCallTrack` for another
/// call's.
/// The outbox's listed offers that are video (`outbox {offers}`), by track:
/// what waits on the host to pull it, which the track list (audio only) lacks.
pub(super) fn video_offers(msg: &JsValue) -> Vec<String> {
    Array::from(&get(msg, "offers"))
        .iter()
        .filter_map(|bytes| {
            castcorder_protocol::decode::<TrackOffer>(&Uint8Array::new(&bytes).to_vec()).ok()
        })
        .filter(|o| o.kind == SourceKind::Video)
        .map(|o| crate::delivery::track_of(&o.name).to_string())
        .collect()
}

pub(super) fn offer_tracks(msg: &JsValue) {
    let ctx = with_engine(|e| e.ctx.clone());
    let (rooms, calls, scopes) = (
        Array::from(&get(msg, "rooms")),
        Array::from(&get(msg, "calls")),
        Array::from(&get(msg, "scopes")),
    );
    for (i, bytes) in Array::from(&get(msg, "offers")).iter().enumerate() {
        // Which call it is for is decided here, as it is sent, from the call
        // this connection is in now: the worker prepared it earlier, and a
        // producer moving everyone to a new call in between (a take just
        // stopped) would otherwise have it recorded in the new call.
        let (room, call) = match scopes.get(i as u32).as_string() {
            Some(scope) => crate::scope::offer_call(&scope, &ctx.call, &ctx.host_scope),
            None => (
                rooms.get(i as u32).as_string().unwrap_or_default(),
                calls.get(i as u32).as_string().unwrap_or_default(),
            ),
        };
        let bytes = Uint8Array::new(&bytes).to_vec();
        let Ok(offer) = castcorder_protocol::decode::<TrackOffer>(&bytes) else {
            warn!("bad offer from worker");
            continue;
        };
        with_engine(|e| {
            let Some(rpc) = e.rpc.as_mut() else {
                return;
            };
            if e.participant.is_none() && !e.sync_only {
                return;
            }
            // A sync-only connection is in no call: it delivers only tracks
            // that name theirs (those from before rooms wait for a join).
            if e.sync_only && (room.is_empty() || call.is_empty()) {
                return;
            }
            let key = offer_key(&offer);
            if !e.offered.insert(key.clone()) {
                return;
            }
            let request = if room.is_empty() || call.is_empty() {
                info!(call = %ctx.call, device = %ctx.device, take = offer.take.0, track = %offer.name, size = offer.size, "offering track to the host");
                Request::OfferTrack(offer)
            } else {
                info!(call = %ctx.call, device = %ctx.device, take = offer.take.0, track = %offer.name, size = offer.size,
                    recorded_in = %format!("{room}/{call}"), "offering another call's track to the host");
                Request::OfferCallTrack {
                    call: castcorder_protocol::CallRef {
                        room: room.clone(),
                        call: call.clone(),
                    },
                    offer,
                }
            };
            match rpc.send(request) {
                Ok(id) => e.offer_requests.push((id, key)),
                Err(err) => warn!(error = ?err, "OfferTrack not sent"),
            }
        });
    }
}

/// Send the worker's outbox frames on "data", then ask for more if there is
/// room. `granted` is what [`grant_room`] took from the pacer for them.
pub(super) fn send_frames(frames: &JsValue, granted: f64) {
    PACER.with(|p| p.borrow_mut().settle(granted));
    if Array::from(frames).length() == 0 {
        return;
    }
    let sent = with_engine(|e| {
        let Some(d) = e.data.as_ref() else {
            return false;
        };
        let paced = e.participant.is_some() && !e.sync_only;
        let paced = paced && get(&window().into(), "__castcorderNoPacing").as_bool() != Some(true);
        for f in Array::from(frames).iter() {
            let buf: js_sys::ArrayBuffer = f.unchecked_into();
            if paced {
                PACER.with(|p| p.borrow_mut().spent(f64::from(buf.byte_length())));
            }
            if let Err(err) = d.send_with_array_buffer(&buf) {
                warn!(error = %describe(&err), "data send failed");
                return false;
            }
        }
        true
    });
    if sent && data_room() > DATA_MAX_BUFFERED - f64::from(DATA_LOW) {
        pull_frames();
    }
}

/// A message from the host on "data": to the worker's outbox.
pub(super) fn on_data_message(ev: MessageEvent) {
    let buf = ev.data();
    let msg = worker_cmd("xfer-in");
    set(&msg, "bytes", &buf);
    let room = grant_room(&msg);
    post_worker(&msg, Some(&Array::of1(&buf)));
    if room <= 0.0 {
        pull_again_soon();
    }
}
