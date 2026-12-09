//! The Chat panel: messages to everyone in the call, over the control
//! channel (`Request::Chat`, `Event::Chat`), so they get through when
//! audio does not. What is typed while the connection is down waits and is
//! sent when this page joins again, under the same nonce, so the host never
//! says it twice. A message from someone else while the panel is closed
//! counts as unread (the Chat button's badge) and shows in a banner.

use castcorder_protocol::rpc::RpcClient;
use castcorder_protocol::{ChatLine, RequestId, Response};
use leptos::prelude::*;
use tracing::warn;

use super::{DcChannel, Panel, Ui, with_engine};
use crate::chat::Pending;

/// Send every typed message not already on its way to the host.
pub(super) fn send_pending(
    rpc: &mut RpcClient<DcChannel>,
    in_flight: &mut Vec<(RequestId, u64)>,
    pending: &[Pending],
) {
    for p in pending {
        if in_flight.iter().any(|(_, n)| *n == p.nonce) {
            continue;
        }
        match rpc.send(castcorder_protocol::Request::Chat {
            nonce: p.nonce,
            text: p.text.clone(),
        }) {
            Ok(id) => in_flight.push((id, p.nonce)),
            Err(err) => warn!(error = ?err, "chat message not sent"),
        }
    }
}

/// The host's answers to this page's messages: said (the line itself came
/// as `Event::Chat`), or refused, which is shown and puts the text back.
pub(super) fn answers(
    rpc: &mut RpcClient<DcChannel>,
    in_flight: &mut Vec<(RequestId, u64)>,
    ui: Ui,
) {
    for (id, nonce) in std::mem::take(in_flight) {
        match rpc.take_response(id) {
            None => in_flight.push((id, nonce)),
            Some(r) => {
                let mut text = String::new();
                ui.chat_pending.update(|v| {
                    if let Some(i) = v.iter().position(|p| p.nonce == nonce) {
                        text = v.remove(i).text;
                    }
                });
                match r {
                    Response::Done => {}
                    Response::Error { message, .. } => {
                        warn!(message = %message, "chat message refused");
                        ui.chat_error.set(format!("Not sent: {message}"));
                        if ui.chat_draft.get_untracked().trim().is_empty() {
                            ui.chat_draft.set(text);
                        }
                    }
                    other => warn!(response = ?other, "unexpected answer to a chat message"),
                }
            }
        }
    }
}

/// `Event::Chat`: add the lines; someone else's count as unread while the
/// panel is closed, and the latest shows in the banner.
pub(super) fn heard(ui: Ui, me: Option<u64>, lines: Vec<ChatLine>) {
    let latest = lines
        .iter()
        .rev()
        .find(|l| Some(l.participant.0) != me)
        .cloned();
    let mut new = 0;
    ui.chat.update(|c| new = crate::chat::merge(c, lines, me));
    if new > 0 && ui.panel.get_untracked() != Panel::Chat {
        ui.chat_unread.update(|n| *n += new);
        ui.chat_toast.set(latest);
    }
}

/// Send what is typed in the box.
fn send(ui: Ui) {
    let Some(text) = crate::chat::typed(&ui.chat_draft.get_untracked()) else {
        return;
    };
    let nonce = (js_sys::Math::random() * 2f64.powi(32)) as u64 * (1 << 32)
        + (js_sys::Math::random() * 2f64.powi(32)) as u64;
    ui.chat_draft.set(String::new());
    ui.chat_error.set(String::new());
    ui.chat_pending.update(|v| v.push(Pending { nonce, text }));
    let pending = ui.chat_pending.get_untracked();
    with_engine(|e| {
        if e.participant.is_none() {
            return;
        }
        if let Some(rpc) = e.rpc.as_mut() {
            send_pending(rpc, &mut e.chat_requests, &pending);
        }
    });
}

fn local_time(host_us: i64) -> String {
    let offset = js_sys::Date::new_0().get_timezone_offset() as i64;
    crate::chat::clock_label(host_us, offset)
}

/// The panel's body: the messages, then the box to type in.
#[component]
pub(super) fn Chat(ui: Ui) -> impl IntoView {
    let list = NodeRef::<leptos::html::Ul>::new();
    // Keep the newest in view.
    Effect::new(move |_| {
        ui.chat.track();
        ui.chat_pending.track();
        if let Some(el) = list.get() {
            el.set_scroll_top(el.scroll_height());
        }
    });
    let me = move || ui.participant.get().parse::<u64>().ok();
    view! {
        <div id="chat" class="chat">
            <p id="chat-empty" class="muted small"
                hidden=move || !ui.chat.get().is_empty() || !ui.chat_pending.get().is_empty()>
                "Messages go to everyone in this call, and are kept with its recordings. They get through even when audio does not."</p>
            <ul id="chat-lines" class="chat-lines" node_ref=list>
                <For each=move || ui.chat.get() key=|l| l.seq let:l>
                    <li class="chat-line" class:mine=move || me() == Some(l.participant.0) data-seq=l.seq>
                        <span class="who">{l.name.clone()}</span>
                        <span class="when">{local_time(l.host_us)}</span>
                        <div class="said">{l.text.clone()}</div>
                    </li>
                </For>
                <For each=move || ui.chat_pending.get() key=|p| p.nonce let:p>
                    <li class="chat-line mine pending">
                        <span class="who">{move || ui.name.get()}</span>
                        <span class="when">{move || if ui.joined.get() { "Sending..." } else { "Sends when you reconnect" }}</span>
                        <div class="said">{p.text.clone()}</div>
                    </li>
                </For>
            </ul>
            <p id="chat-error" class="small chat-error" role="alert" hidden=move || ui.chat_error.get().is_empty()>
                {move || ui.chat_error.get()}</p>
            <form id="chat-form" class="chat-form" on:submit=move |ev| { ev.prevent_default(); send(ui) }>
                <input id="chat-input" type="text" autocomplete="off" maxlength="2000"
                    placeholder="Message everyone" aria-label="Message everyone in the call"
                    prop:value=move || ui.chat_draft.get()
                    on:input=move |ev| ui.chat_draft.set(event_target_value(&ev))/>
                <button id="chat-send" class="btn primary" type="submit"
                    disabled=move || ui.chat_draft.get().trim().is_empty()>"Send"</button>
            </form>
        </div>
    }
}

/// The latest unread message, below the top bar, until the panel opens or
/// it is dismissed.
#[component]
pub(super) fn ChatToast(ui: Ui) -> impl IntoView {
    move || {
        ui.chat_toast.get().map(|l| {
            let text: String = if l.text.chars().count() > 160 {
                l.text.chars().take(160).chain("...".chars()).collect()
            } else {
                l.text.clone()
            };
            view! {
                <div id="chat-toast" class="banner chat-toast" role="status">
                    <span><strong>{format!("{} says", l.name)}</strong>{text}</span>
                    <button id="chat-toast-open" class="btn primary" on:click=move |_| ui.panel.set(Panel::Chat)>"Reply"</button>
                    <button id="chat-toast-dismiss" class="btn" on:click=move |_| ui.chat_toast.set(None)>"Dismiss"</button>
                </div>
            }
        })
    }
}
