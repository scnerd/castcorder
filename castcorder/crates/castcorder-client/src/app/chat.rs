//! The Chat panel: messages to everyone in the call, over the control
//! channel (`Request::Chat`, `Event::Chat`), so they get through when
//! audio does not. What is typed while the connection is down waits and is
//! sent when this page joins again, under the same nonce, so the host never
//! says it twice. A message from someone else while the panel is closed
//! counts as unread (the Chat button's badge) and shows in a banner for a
//! few seconds. Joining a call whose chat has messages opens the panel when
//! nothing else is open there.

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

thread_local! {
    /// When this page last joined (ms, `Date.now`).
    static JOINED_AT: std::cell::Cell<f64> = const { std::cell::Cell::new(f64::NEG_INFINITY) };
    /// Bumped with every banner: a timer closes only its own.
    static TOAST_GEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The pointer rests on the banner: it stays.
    static TOAST_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The host took this page in; the chat so far follows.
pub(super) fn joined() {
    JOINED_AT.with(|t| t.set(js_sys::Date::now()));
}

/// `Event::Chat`: add the lines. The chat so far, arriving as this page
/// joins, opens the Chat panel when nothing else is there
/// ([`crate::chat::open_on_join`]); otherwise someone else's lines count as
/// unread while the panel is closed, and the latest shows in a banner for a
/// few seconds.
pub(super) fn heard(ui: Ui, me: Option<u64>, lines: Vec<ChatLine>) {
    let latest = lines
        .iter()
        .rev()
        .find(|l| Some(l.participant.0) != me)
        .cloned();
    let mut new = 0;
    ui.chat.update(|c| new = crate::chat::merge(c, lines, me));
    let backlog = js_sys::Date::now() - JOINED_AT.with(|t| t.get()) < crate::chat::BACKLOG_MS;
    let width = ui.width.get_untracked();
    let room_beside = width > super::view::PHONE_WIDTH
        && !(super::view::transcript_wanted(ui.transcript_open.get_untracked(), width)
            && width < super::view::TWO_PANELS_WIDTH);
    if backlog
        && crate::chat::open_on_join(
            new,
            ui.panel.get_untracked() == Panel::Auto,
            ui.role.get_untracked().producer,
            room_beside,
        )
    {
        ui.panel.set(Panel::Chat);
        return;
    }
    if new > 0 && ui.panel.get_untracked() != Panel::Chat {
        ui.chat_unread.update(|n| *n += new);
        if let Some(l) = latest {
            toast(ui, l);
        }
    }
}

/// Show `line` in the banner, for [`crate::chat::TOAST_MS`].
fn toast(ui: Ui, line: ChatLine) {
    ui.chat_toast.set(Some(line));
    arm_toast(ui);
}

/// Close the banner in [`crate::chat::TOAST_MS`] unless a newer one or the
/// pointer is on it by then.
fn arm_toast(ui: Ui) {
    let generation = TOAST_GEN.with(|g| {
        g.set(g.get().wrapping_add(1));
        g.get()
    });
    set_timeout(
        move || {
            if TOAST_GEN.with(|g| g.get()) == generation && !TOAST_HELD.with(|h| h.get()) {
                ui.chat_toast.set(None);
            }
        },
        std::time::Duration::from_millis(crate::chat::TOAST_MS),
    );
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

/// A message as shown: links, emphasis, code and quotes
/// ([`crate::chatfmt`]), built as elements, so nothing typed is read as
/// HTML. Links open outside the call: a new tab in a browser, the system
/// browser in the app.
fn said(text: &str) -> impl IntoView + use<> {
    use crate::chatfmt::Block;
    crate::chatfmt::parse(text)
        .into_iter()
        .map(|b| match b {
            Block::Text(s) => view! { <div class="said-p">{spans(s)}</div> }.into_any(),
            Block::Quote(s) => view! { <blockquote>{spans(s)}</blockquote> }.into_any(),
            Block::Code(c) => view! { <pre><code>{c}</code></pre> }.into_any(),
        })
        .collect_view()
}

fn spans(v: Vec<crate::chatfmt::Span>) -> impl IntoView + use<> {
    v.into_iter()
        .map(|s| {
            let st = s.style;
            let class = [(st.bold, "b"), (st.italic, "i"), (st.strike, "s")]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, c)| *c)
                .collect::<Vec<_>>()
                .join(" ");
            let words = if st.code {
                view! { <code class=class>{s.text}</code> }.into_any()
            } else {
                view! { <span class=class>{s.text}</span> }.into_any()
            };
            match s.href {
                Some(href) => view! {
                    <a class="chat-link" href=href.clone() title=href target="_blank" rel="noopener noreferrer">{words}</a>
                }
                .into_any(),
                None => words,
            }
        })
        .collect_view()
}

/// Enter sends; Shift+Enter starts a new line.
fn key(ev: leptos::ev::KeyboardEvent, ui: Ui) {
    if ev.key() == "Enter" && !ev.shift_key() && !ev.is_composing() {
        ev.prevent_default();
        send(ui);
    }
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
                        <div class="said">{said(&l.text)}</div>
                    </li>
                </For>
                <For each=move || ui.chat_pending.get() key=|p| p.nonce let:p>
                    <li class="chat-line mine pending">
                        <span class="who">{move || ui.name.get()}</span>
                        <span class="when">{move || if ui.joined.get() { "Sending..." } else { "Sends when you reconnect" }}</span>
                        <div class="said">{said(&p.text)}</div>
                    </li>
                </For>
            </ul>
            <p id="chat-error" class="small chat-error" role="alert" hidden=move || ui.chat_error.get().is_empty()>
                {move || ui.chat_error.get()}</p>
            <form id="chat-form" class="chat-form" on:submit=move |ev| { ev.prevent_default(); send(ui) }>
                <textarea id="chat-input" rows="1" autocomplete="off" maxlength="2000"
                    placeholder="Message everyone" aria-label="Message everyone in the call"
                    title="Enter sends, Shift+Enter starts a new line. **bold**, *italic*, `code`; links work."
                    prop:value=move || ui.chat_draft.get()
                    on:keydown=move |ev| key(ev, ui)
                    on:input=move |ev| ui.chat_draft.set(event_target_value(&ev))></textarea>
                <button id="chat-send" class="btn primary" type="submit"
                    disabled=move || ui.chat_draft.get().trim().is_empty()>"Send"</button>
            </form>
        </div>
    }
}

/// The latest unread message, below the top bar, for a few seconds (longer
/// while the pointer rests on it), until the panel opens or it is dismissed.
#[component]
pub(super) fn ChatToast(ui: Ui) -> impl IntoView {
    move || {
        ui.chat_toast.get().map(|l| {
            let words = crate::chatfmt::plain(&l.text);
            let text: String = if words.chars().count() > 160 {
                words.chars().take(160).chain("...".chars()).collect()
            } else {
                words
            };
            view! {
                <div id="chat-toast" class="banner chat-toast" role="status"
                    on:mouseenter=move |_| TOAST_HELD.with(|h| h.set(true))
                    on:mouseleave=move |_| { TOAST_HELD.with(|h| h.set(false)); arm_toast(ui) }>
                    <span><strong>{format!("{} says", l.name)}</strong>{text}</span>
                    <button id="chat-toast-open" class="btn primary" on:click=move |_| ui.panel.set(Panel::Chat)>"Reply"</button>
                    <button id="chat-toast-dismiss" class="btn" on:click=move |_| ui.chat_toast.set(None)>"Dismiss"</button>
                </div>
            }
        })
    }
}
