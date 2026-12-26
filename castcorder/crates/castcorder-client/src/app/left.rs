//! After Leave (cast-n56.4): the page says "You left ROOM" with the time in
//! the call and the takes recorded, how far the recordings are on their way
//! to the host (keep the tab open until done), Rejoin and Your calls, above
//! the rooms this browser joined. Only Leave leads here: a refusal or a lost
//! connection goes back to the lobby with its reason beside Join.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use leptos::prelude::*;

use super::Ui;
use crate::leftcall::Summary;

#[derive(Clone, Copy)]
pub(super) struct LeftUi {
    /// Set by Leave, cleared by Rejoin or "Change settings".
    pub(super) summary: RwSignal<Option<Summary>>,
    /// The most files left at once since Leave (the progress bar's whole).
    pub(super) most: RwSignal<usize>,
}

thread_local! {
    static LEFT: Cell<Option<LeftUi>> = const { Cell::new(None) };
    static JOINED_MS: Cell<f64> = const { Cell::new(0.0) };
    static TAKES: RefCell<BTreeSet<u32>> = const { RefCell::new(BTreeSet::new()) };
}

pub(super) fn left_ui() -> LeftUi {
    LEFT.with(|l| {
        l.get().unwrap_or_else(|| {
            let ui = LeftUi {
                summary: RwSignal::new(None),
                most: RwSignal::new(0),
            };
            l.set(Some(ui));
            ui
        })
    })
}

/// The call was joined (a new call or a rejoin): count from now.
pub(super) fn joined() {
    JOINED_MS.set(js_sys::Date::now());
    TAKES.with(|t| t.borrow_mut().clear());
    left_ui().summary.set(None);
}

/// This device recorded `take` in the call.
pub(super) fn recorded(take: u32) {
    TAKES.with(|t| t.borrow_mut().insert(take));
}

/// Whether this device recorded anything in the call last joined.
pub(super) fn recorded_any() -> bool {
    TAKES.with(|t| !t.borrow().is_empty())
}

/// Everyone else whose recordings the host still waits for, as a producer
/// last heard.
fn others(ui: Ui) -> Vec<String> {
    if !ui.role.get_untracked().producer {
        return Vec::new();
    }
    let me = ui.name.get_untracked();
    ui.takes
        .get_untracked()
        .map(|s| crate::syncbanner::others(&s, me.trim(), None))
        .unwrap_or_default()
        .into_iter()
        .map(|o| o.name)
        .collect()
}

/// The person pressed Leave: say what they left, then leave.
pub(super) fn leave(ui: Ui) {
    go(ui, None);
}

/// The call was ended for everyone by `by`: leave as after Leave, saying so.
pub(super) fn ended(ui: Ui, by: &str) {
    if ui.joined.get_untracked() {
        let me = ui.name.get_untracked();
        go(ui, Some(crate::endcall::ended_line(by, me.trim())));
    }
}

fn go(ui: Ui, ended: Option<String>) {
    let started = JOINED_MS.get();
    let minutes = if started > 0.0 {
        ((js_sys::Date::now() - started) / 60_000.0).round() as u64
    } else {
        0
    };
    let room = leptos::prelude::untrack(|| ui.shown_room());
    let l = left_ui();
    l.most.set(0);
    l.summary.set(Some(Summary {
        room,
        minutes,
        takes: TAKES.with(|t| t.borrow().len()),
        others: others(ui),
        // Ending the call stopped the take.
        mid_take: ended.is_none() && ui.take.with_untracked(|t| t.starts_with("recording")),
        ended,
    }));
    super::leave(ui);
    ui.ended_unseen.set(None);
    ui.refused.set(None);
}
