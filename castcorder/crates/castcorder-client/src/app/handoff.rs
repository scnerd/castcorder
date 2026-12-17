//! An app guest's call window copies its outbox into the install's own
//! outbox on disk (docs/transfers.md, slice SVC-DISK, cast-5udb.1), so the
//! app process holds every item it owes and, from slice 3 (cast-5vyz),
//! delivers them itself to every host, with no page open.
//!
//! - Only in the app's call window on the project's pages (the bridge is
//!   there; never a plain browser, never the host machine's own pages).
//! - Each time the storage worker lists the outbox (`outbox {offers, rooms,
//!   calls}`), every item is checked with the app (`outbox_status`); one it
//!   does not hold yet is read from the worker a MiB at a time
//!   (`handoff-read`), sent as raw bytes (`outbox_write`, from where a cut
//!   copy got to) and closed with `outbox_finish`, which holds it only if
//!   every byte matches the offer. One item at a time, never while a take
//!   records here (the worker records too).
//! - Once the app says it delivers what it holds (`outbox_ready`, asked once
//!   per load; cast-5udb.6), an item it holds is dropped from this page's
//!   outbox (`handoff-drop`: no longer pending, its local copy deleted)
//!   whenever the page is not in a call, and background sync never connects:
//!   the install's delivery service sends it, to every host it owes, with
//!   no page. In a call the page keeps its copies and its call connection
//!   delivers as before (the service sends nothing then); a confirmed
//!   delivery (`synced {offer}`) drops the app's copy (`outbox_delivered`).
//! - An app without an outbox (or an older one) answers no: the page keeps
//!   its copies and delivers them itself, as in a browser.

use std::collections::{BTreeMap, VecDeque};

use castcorder_protocol::TrackOffer;
use js_sys::{Promise, Uint8Array};
use wasm_bindgen_futures::JsFuture;

use super::contact_offer::{bridge, invoke};
use super::*;

/// The largest piece read and sent at once.
const PIECE: u64 = 1 << 20;

/// How long to wait while a take records before looking again.
const RECORDING_WAIT_MS: i32 = 5_000;

struct Item {
    offer: TrackOffer,
    hex: String,
    room: String,
    call: String,
}

thread_local! {
    /// The items the outbox last listed, not yet checked this round.
    static QUEUE: RefCell<VecDeque<Item>> = const { RefCell::new(VecDeque::new()) };
    /// A copy round runs.
    static RUNNING: Cell<bool> = const { Cell::new(false) };
    /// Worker reads waiting for their `handoff-data`, by id.
    static WAITING: RefCell<BTreeMap<u32, js_sys::Function>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT: Cell<u32> = const { Cell::new(0) };
    /// What the app answered `outbox_ready` (`None`: not yet).
    static READY: Cell<Option<bool>> = const { Cell::new(None) };
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

/// Whether the install delivers this page's items: `Some(false)` outside the
/// app (or an app without an outbox), `None` while the app has not
/// answered yet.
pub(super) fn app_delivers() -> Option<bool> {
    if !enabled() {
        return Some(false);
    }
    if !ASKED.replace(true) {
        spawn_local(async {
            let ready = match invoke("outbox_ready", object()).await {
                Ok(v) => v.as_bool().unwrap_or(false),
                Err(e) => {
                    // An app from before cast-5udb.6 has no such command.
                    info!(error = %e, "the app does not deliver this page's items; the page does");
                    false
                }
            };
            info!(ready, "the app delivers this page's items");
            READY.set(Some(ready));
        });
    }
    READY.get()
}

/// Whether this page copies its outbox to the app: the app's call window.
pub(super) fn enabled() -> bool {
    bridge().is_some() && !super::home::is_local_page()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The storage worker listed the outbox: copy what the app does not hold.
pub(super) fn on_outbox(ui: Ui, msg: &JsValue) {
    if !enabled() {
        return;
    }
    let (rooms, calls) = (
        Array::from(&get(msg, "rooms")),
        Array::from(&get(msg, "calls")),
    );
    let mut items = VecDeque::new();
    for (i, bytes) in Array::from(&get(msg, "offers")).iter().enumerate() {
        let bytes = Uint8Array::new(&bytes).to_vec();
        let Ok(offer) = castcorder_protocol::decode::<TrackOffer>(&bytes) else {
            continue;
        };
        items.push_back(Item {
            offer,
            hex: hex(&bytes),
            room: rooms.get(i as u32).as_string().unwrap_or_default(),
            call: calls.get(i as u32).as_string().unwrap_or_default(),
        });
    }
    QUEUE.with(|q| *q.borrow_mut() = items);
    if !RUNNING.replace(true) {
        spawn_local(async move {
            run(ui).await;
            RUNNING.set(false);
        });
    }
}

/// The worker answered a read (`handoff-data {id, bytes | error}`).
pub(super) fn on_data(msg: &JsValue) {
    let id = num(msg, "id") as u32;
    if let Some(resolve) = WAITING.with(|w| w.borrow_mut().remove(&id)) {
        let _ = resolve.call1(&JsValue::NULL, msg);
    }
}

/// The page's delivery confirmed an item (`synced {offer}`): the app drops
/// its copy.
pub(super) fn delivered(ui: Ui, msg: &JsValue) {
    let offer = string(msg, "offer");
    if !enabled() || offer.is_empty() {
        return;
    }
    let scope = host_scope(&ui.signal_url.get_untracked());
    spawn_local(async move {
        let args = object();
        set(&args, "scope", scope);
        set(&args, "offer", offer);
        if let Err(e) = invoke("outbox_delivered", args).await {
            warn!(error = %e, "the app's copy of a delivered item was not dropped");
        }
    });
}

async fn run(ui: Ui) {
    let scope = host_scope(&ui.signal_url.get_untracked());
    loop {
        // A take that went on after this page left records nothing here.
        if ui.joined.get_untracked() && ui.take.get_untracked().starts_with("recording") {
            sleep(RECORDING_WAIT_MS).await;
            continue;
        }
        let Some(item) = QUEUE.with(|q| q.borrow_mut().pop_front()) else {
            return;
        };
        match copy(&scope, &item).await {
            Ok(()) => {
                if !ui.joined.get_untracked() && app_delivers() == Some(true) {
                    let msg = worker_cmd("handoff-drop");
                    set(&msg, "offer", item.hex.as_str());
                    post_worker(&msg, None);
                }
            }
            Err(e) => {
                warn!(item = %item.offer.name, error = %e, "not copied to the app's outbox; tried again at the next listing")
            }
        }
    }
}

/// Copy one item, unless the app holds it already: `Ok` once the app holds
/// it.
async fn copy(scope: &str, item: &Item) -> Result<(), String> {
    let args = object();
    set(&args, "scope", scope);
    set(&args, "offer", item.hex.as_str());
    let status = Array::from(&invoke("outbox_status", args).await?);
    if status.get(0).is_truthy() {
        return Ok(());
    }
    let mut at = status.get(1).as_f64().unwrap_or(0.0) as u64;
    let size = item.offer.size;
    if at > 0 {
        info!(item = %item.offer.name, at, size, "resuming a copy to the app's outbox");
    }
    while at < size {
        let bytes = read(&item.offer.name, at, PIECE.min(size - at)).await?;
        if bytes.length() == 0 {
            return Err("the item ended early".into());
        }
        let headers = object();
        set(&headers, "x-scope", scope);
        set(&headers, "x-offer", item.hex.as_str());
        set(&headers, "x-offset", at.to_string());
        let options = object();
        set(&options, "headers", headers);
        invoke_raw("outbox_write", &bytes, &options).await?;
        at += u64::from(bytes.length());
    }
    let args = object();
    set(&args, "scope", scope);
    set(&args, "room", item.room.as_str());
    set(&args, "call", item.call.as_str());
    set(&args, "offer", item.hex.as_str());
    invoke("outbox_finish", args).await?;
    info!(item = %item.offer.name, size, "copied to the app's outbox");
    Ok(())
}

/// Read `len` bytes of the outbox item `name` at `offset` from the worker.
async fn read(name: &str, offset: u64, len: u64) -> Result<Uint8Array, String> {
    let id = NEXT.get().wrapping_add(1);
    NEXT.set(id);
    let p = Promise::new(&mut |resolve, _| {
        WAITING.with(|w| w.borrow_mut().insert(id, resolve));
    });
    let msg = worker_cmd("handoff-read");
    set(&msg, "id", id);
    set(&msg, "name", name);
    set(&msg, "offset", offset as f64);
    set(&msg, "len", len as f64);
    post_worker(&msg, None);
    let answer = JsFuture::from(p).await.map_err(|e| describe(&e))?;
    let error = string(&answer, "error");
    if !error.is_empty() {
        return Err(error);
    }
    Ok(Uint8Array::new(&get(&answer, "bytes")))
}

/// `invoke` with a raw body and options (headers).
async fn invoke_raw(cmd: &str, body: &Uint8Array, options: &JsValue) -> Result<JsValue, String> {
    let t = bridge().ok_or("not in the app")?;
    let p =
        call(&t, "invoke", &[&JsValue::from_str(cmd), body, options]).map_err(|e| describe(&e))?;
    JsFuture::from(Promise::from(p))
        .await
        .map_err(|e| e.as_string().unwrap_or_else(|| describe(&e)))
}

async fn sleep(ms: i32) {
    let p = Promise::new(&mut |resolve, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
    });
    let _ = JsFuture::from(p).await;
}
