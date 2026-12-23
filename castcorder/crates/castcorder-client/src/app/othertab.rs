//! The lobby says when this browser is in the call already, in another tab or
//! window. Opening the link twice is easy (a second click in an email or a
//! chat), and joining from both put the person in the call twice: heard twice,
//! with an echo, and with two recordings of every take.
//!
//! Tabs of one browser talk over a `BroadcastChannel`: a lobby asks every two
//! seconds who is with its host (a host has one live call), and a tab in that
//! call answers. Nothing leaves the browser.

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BroadcastChannel, MessageEvent};

use super::{Ui, every, host_scope};
use crate::tabs::{Said, WAIT_MS, parse, say};

const CHANNEL: &str = "castcorder-tabs";
const ASK_EVERY_MS: i32 = 2000;

/// Answer other tabs, and while in the lobby keep the returned signal true as
/// long as another tab says it is in the call. Without `BroadcastChannel` (a
/// browser older than 2022) it stays false.
pub(super) fn watch(ui: Ui) -> RwSignal<bool> {
    let elsewhere = RwSignal::new(false);
    let Ok(channel) = BroadcastChannel::new(CHANNEL) else {
        return elsewhere;
    };
    let scope = move || host_scope(&ui.signal_url.get_untracked());
    let heard_ms = StoredValue::new(f64::NEG_INFINITY);

    let answers = channel.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        let Some(text) = ev.data().as_string() else {
            return;
        };
        match parse(&text, &scope()) {
            Some(Said::WhoIsIn) if ui.joined.get_untracked() => {
                let _ = answers.post_message(&say(Said::IAm, &scope()).into());
            }
            Some(Said::IAm) if !ui.joined.get_untracked() => {
                heard_ms.set_value(js_sys::Date::now());
                elsewhere.set(true);
            }
            _ => {}
        }
    });
    channel.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();

    let ask = move || {
        if ui.joined.get_untracked() {
            return;
        }
        if elsewhere.get_untracked() && js_sys::Date::now() - heard_ms.get_value() > WAIT_MS {
            elsewhere.set(false);
        }
        let _ = channel.post_message(&say(Said::WhoIsIn, &scope()).into());
    };
    ask();
    every(ASK_EVERY_MS, ask);
    elsewhere
}
