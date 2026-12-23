//! Background sync (docs/design.md "Background sync"): while the page is
//! open and this device is in no call, a sync-only connection delivers what
//! the outbox still holds for this host.
//!
//! - It starts after Leave, and when the page opens without joining (the
//!   storage worker's `ready`): the outbox is asked for every pending item of
//!   this host (`outbox {call, legacy}` with the host's scope, so every item
//!   recorded in a call names it). Items from before rooms name no call and
//!   wait for a join.
//! - On the host machine that includes the home (2026-12-16): its scope is
//!   the host's own `/offer`, the same as its room pages'. Going back to the
//!   rooms after Leave (or the app restarting onto its home) used to stop
//!   the host machine's own upload until a room page was opened again; now
//!   it goes on as long as the app runs.
//! - With something to deliver, it connects with the call connection's code
//!   ([`connect`]) in sync-only mode: data channels only, no microphone or
//!   camera, no Join; the offer says `sync_only` and the host admits it by
//!   device key beside any live call. Each item goes as `OfferCallTrack`.
//!   A lost connection is retried with the usual backoff.
//! - Every confirmed item asks the outbox again. Once nothing deliverable is
//!   left (delivered, or refused by the host and kept here) the connection
//!   closes. A refusal of the device itself (kicked) stops it.
//! - The lobby shows what it is doing (`#sync-state`). Joining stops it.
//!
//! - In the app's call window, once the app says it delivers what it holds
//!   (cast-5udb.6), it never connects: the items are copied to the install
//!   and leave this page ([`super::handoff`]).
//!
//! Test hook: while `window.__castcorderHoldSync` is set, it does not
//! connect (an e2e makes a call live elsewhere first).

use super::*;

thread_local! {
    /// The deliverable items the outbox last listed.
    static LISTED: RefCell<Vec<(OfferKey, Option<String>)>> = const { RefCell::new(Vec::new()) };
    /// Seconds since the outbox was last listed while not connected.
    static IDLE_TICKS: Cell<u32> = const { Cell::new(0) };
}

/// The storage worker is ready: a page opened without joining delivers what
/// its outbox holds for this host, the host machine's home included.
pub(super) fn worker_ready(ui: Ui) {
    if ui.joined.get_untracked() {
        return;
    }
    // A join started meanwhile wins: never start under a join in flight.
    let before = join_epoch();
    spawn_local(async move {
        let key = match crate::identity::device().await {
            Ok(k) => k,
            Err(e) => {
                warn!(error = %describe(&e), "no device key; no background sync");
                return;
            }
        };
        if join_epoch() != before || ui.joined.get_untracked() || with_engine(|e| e.sync_only) {
            return;
        }
        let url = ui.signal_url.get_untracked();
        let scope = host_scope(&url);
        let name = stored_name().unwrap_or_else(|| default_name(&key.id));
        let ctx = Ctx {
            call: scope.clone(),
            host_scope: scope,
            url,
            device: key.id.clone(),
            key: Some(key),
            name,
            password: None,
        };
        start(ui, ctx);
    });
}

/// Start background sync with the call connection's context (after Leave)
/// or a fresh one (page load).
pub(super) fn start(ui: Ui, ctx: Ctx) {
    let epoch = join_epoch().wrapping_add(1);
    JOIN_EPOCH.set(epoch);
    let ctx = Ctx {
        call: ctx.host_scope.clone(),
        ..ctx
    };
    info!(host = %ctx.host_scope, device = %ctx.device, "background sync: checking the outbox");
    with_engine(|e| {
        e.ctx = ctx.clone();
        e.sync_only = true;
        e.sync_refused = false;
        e.sync_delivered = 0;
        e.refused.clear();
        e.attempts = 0;
    });
    LISTED.with(|l| l.borrow_mut().clear());
    ui.sync.set(String::new());
    ui.sync_left.set(0);
    ui.sync_done.set(String::new());
    let tick = every(1000, move || tick(ui, epoch));
    with_engine(|e| e.timers.extend(tick));
    ask_outbox();
}

/// Joining: the sync-only connection, if any, gives way.
pub(super) fn stop(ui: Ui) {
    if !with_engine(|e| e.sync_only) {
        return;
    }
    info!("background sync stopped: joining");
    JOIN_EPOCH.set(JOIN_EPOCH.get().wrapping_add(1));
    disconnect();
    let (timers, retry) = with_engine(|e| {
        e.sync_only = false;
        e.refused.clear();
        (std::mem::take(&mut e.timers), e.retry.take())
    });
    for id in timers {
        window().clear_interval_with_handle(id);
    }
    if let Some(id) = retry {
        window().clear_timeout_with_handle(id);
    }
    LISTED.with(|l| l.borrow_mut().clear());
    ui.sync.set(String::new());
    ui.sync_left.set(0);
    ui.sync_done.set(String::new());
}

/// Ask the worker for every pending item of this host.
fn ask_outbox() {
    let scope = with_engine(|e| e.ctx.host_scope.clone());
    let msg = worker_cmd("outbox");
    set(&msg, "call", scope.as_str());
    set(&msg, "legacy", scope.as_str());
    post_worker(&msg, None);
}

/// The worker listed the outbox (`outbox {offers, rooms, calls}`).
pub(super) fn on_outbox(ui: Ui, msg: &JsValue) {
    if !with_engine(|e| e.sync_only) {
        return;
    }
    let (rooms, calls) = (
        Array::from(&get(msg, "rooms")),
        Array::from(&get(msg, "calls")),
    );
    let mut items = Vec::new();
    for (i, bytes) in Array::from(&get(msg, "offers")).iter().enumerate() {
        let room = rooms.get(i as u32).as_string().unwrap_or_default();
        let call = calls.get(i as u32).as_string().unwrap_or_default();
        let bytes = Uint8Array::new(&bytes).to_vec();
        if room.is_empty() || call.is_empty() {
            continue;
        }
        if let Ok(offer) = castcorder_protocol::decode::<TrackOffer>(&bytes) {
            let recording = crate::delivery::recording_of(&offer);
            items.push((offer_key(&offer), recording));
        }
    }
    LISTED.with(|l| *l.borrow_mut() = items);
    recount(ui);
}

/// The host confirmed an item (its local copy is deleted): list again.
pub(super) fn synced(ui: Ui) {
    if !with_engine(|e| e.sync_only) {
        return;
    }
    with_engine(|e| e.sync_delivered += 1);
    ui.sync_done.set(String::new());
    ask_outbox();
}

/// The sync-only control channel opened: offer the outbox.
pub(super) fn connected(ui: Ui) {
    with_engine(|e| e.attempts = 0);
    ui.sync.set("connected".into());
    ask_outbox();
}

/// The host refused this device (kicked from the room): stop.
pub(super) fn refused(ui: Ui, why: &str) {
    warn!(reason = %why, "background sync refused by the host; recordings stay on this device");
    disconnect();
    with_engine(|e| e.sync_refused = true);
    ui.sync_left.set(0);
    ui.sync.set(String::new());
    ui.sync_done.set(format!(
        "The host did not take your recordings ({}). They stay on this device.",
        refusal_state(why)
    ));
}

/// Work out what is left; connect, or close once nothing is.
pub(super) fn recount(ui: Ui) {
    let (sync_only, stopped, connected, waiting, refused, delivered) = with_engine(|e| {
        (
            e.sync_only,
            e.sync_refused,
            e.pc.is_some(),
            e.retry.is_some(),
            e.refused.clone(),
            e.sync_delivered,
        )
    });
    if !sync_only || stopped {
        return;
    }
    let listed = LISTED.with(|l| l.borrow().clone());
    let kept = listed.iter().filter(|(k, _)| refused.contains(k)).count();
    let left = listed.len() - kept;
    let recordings = |refused_ones: bool| {
        listed
            .iter()
            .filter(|(k, _)| refused.contains(k) == refused_ones)
            .filter_map(|(_, r)| r.as_deref())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    ui.sync_left.set(left);
    ui.sync_recordings.set(recordings(false));
    if left == 0 {
        if connected {
            info!(
                delivered,
                kept, "background sync done; closing the sync-only connection"
            );
            disconnect();
            ui.sync.set(String::new());
        }
        let kept = recordings(true);
        if kept > 0 {
            ui.sync_done.set(format!(
                "{} could not be delivered: the host refused {}. {} on this device.",
                crate::leftcall::recordings(kept),
                if kept == 1 { "it" } else { "them" },
                if kept == 1 { "It stays" } else { "They stay" },
            ));
        } else if delivered > 0 {
            ui.sync_done
                .set("All your recordings reached the host.".into());
        }
        return;
    }
    if connected || waiting || get(&window(), "__castcorderHoldSync").is_truthy() {
        return;
    }
    // In the app, the install delivers what this page hands it (cast-5udb.6):
    // no sync-only connection from the page; the items leave its list as
    // they are copied over.
    match super::handoff::app_delivers() {
        Some(false) => {}
        Some(true) => {
            ui.sync.set(String::new());
            return;
        }
        None => return,
    }
    let epoch = join_epoch();
    info!(left, "background sync: connecting sync-only");
    connect(ui, epoch);
}

/// Every second: heartbeat and watch the connection; while not connected,
/// look again (a hold released, an item finalised).
fn tick(ui: Ui, epoch: u32) {
    if stale(epoch) {
        return;
    }
    if with_engine(|e| e.pc.is_some()) {
        send_signal(&Signal::Hb);
        check_connection(ui, epoch);
    } else {
        // A track still being finalised when last listed shows up later.
        let n = IDLE_TICKS.get() + 1;
        IDLE_TICKS.set(n % RELIST_SECONDS);
        if n == RELIST_SECONDS && !with_engine(|e| e.sync_refused) {
            ask_outbox();
        }
        recount(ui);
    }
}

/// How often an idle background sync lists the outbox again.
const RELIST_SECONDS: u32 = 10;

/// A browser page still sending recordings asks before it closes or goes
/// elsewhere (2026-12-16): in a plain browser nothing else of this device
/// is left running to finish them, and while a take records (a reload ends
/// this device's track). Not the host machine's own pages (its
/// home goes on sending) nor the app's call window (closing it hides it;
/// it goes on sending from the tray).
pub(super) fn warn_before_unload(ui: Ui) {
    if home::is_local_page() || super::contact_offer::bridge().is_some() {
        return;
    }
    let cb = Closure::<dyn FnMut(web_sys::BeforeUnloadEvent)>::new(
        move |ev: web_sys::BeforeUnloadEvent| {
            let left = ui.sync_left.get_untracked();
            if ui.joined.get_untracked() && ui.take.with_untracked(|t| t.starts_with("recording")) {
                info!("page closing while a take records; asked first");
                ev.prevent_default();
                ev.set_return_value(TAKE_WARNING);
            } else if left > 0 {
                info!(
                    left,
                    "page closing with recordings still to send; asked first"
                );
                ev.prevent_default();
                ev.set_return_value(UNLOAD_WARNING);
            }
        },
    );
    let _ = window().add_event_listener_with_callback("beforeunload", cb.as_ref().unchecked_ref());
    cb.forget();
}

/// The same while a take records: closing ends this device's track.
const TAKE_WARNING: &str = "A take is recording. Closing this page stops your part of it.";

/// What a browser may show when a page with recordings still to send closes
/// (most show their own words instead).
const UNLOAD_WARNING: &str = "Your recordings are still being sent to the host. Closing this page pauses them until you open it again in this browser.";
