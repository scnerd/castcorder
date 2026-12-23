//! "End call for everyone" (walkthrough, 2026-12-23), and what a page says
//! while its room waits because the host is in another room's call. One call
//! runs per host, and until then no producer could end one: a guest who
//! stayed on blocked every other room, and the host's own page said
//! "Waiting for a producer to let you in".

use leptos::prelude::*;
use leptos::task::spawn_local;

use super::home::{HomeData, home_request, is_local_page};
use super::{Ui, join::WAITING_RETRY_MS};
use crate::endcall::{ELSEWHERE, consequence, still_live};

/// A button that asks first, then ends the call.
#[component]
pub(super) fn EndCall(
    /// The take recording now.
    #[prop(into)]
    take: Signal<Option<u32>>,
    /// End it.
    on_end: Callback<()>,
) -> impl IntoView {
    let asking = RwSignal::new(false);
    let keep = NodeRef::<leptos::html::Button>::new();
    view! {
        <div class="end-call">
            <button id="end-call" class="btn outline danger" hidden=move || asking.get()
                title="Everyone leaves the call; recordings still being sent go on"
                on:click=move |_| {
                    asking.set(true);
                    request_animation_frame(move || if let Some(b) = keep.get_untracked() { let _ = b.focus(); });
                }>"End call for everyone..."</button>
            <div class="end-call-ask" role="alertdialog" aria-label="End call for everyone" hidden=move || !asking.get()
                on:keydown=move |ev| if ev.key() == "Escape" { asking.set(false) }>
                <span class="small">{move || consequence(take.get())}</span>
                <span class="row">
                    <button id="end-call-cancel" class="btn" node_ref=keep on:click=move |_| asking.set(false)>"Cancel"</button>
                    <button id="end-call-confirm" class="btn danger"
                        on:click=move |_| { asking.set(false); on_end.run(()) }>"End call"</button>
                </span>
            </div>
        </div>
    }
}

/// On the host machine's own page, while its room waits for another room's
/// call to end: which one, who is still in it, and a way out.
#[component]
pub(super) fn BusyElsewhere(ui: Ui) -> impl IntoView {
    // The live room: its name, what is said of it, and the take under way.
    let live = RwSignal::new(None::<(String, String, Option<u32>)>);
    let failed = RwSignal::new(String::new());
    let look = move || {
        if !is_local_page() || ui.connection.get_untracked() != ELSEWHERE {
            return;
        }
        spawn_local(async move {
            let Ok(t) = home_request("GET", "/rooms", None).await else {
                return;
            };
            let now = serde_json::from_str::<HomeData>(&t)
                .ok()
                .and_then(|d| d.rooms.into_iter().find(|r| r.live))
                .map(|r| {
                    let shown = if r.title.is_empty() {
                        &r.name
                    } else {
                        &r.title
                    };
                    (
                        r.name.clone(),
                        still_live(shown, &r.here),
                        r.recording.map(|t| t.take),
                    )
                });
            if live.try_get_untracked().is_some_and(|was| was != now) {
                live.set(now);
            }
        });
    };
    Effect::new(move |_| {
        if ui.connection.get() == ELSEWHERE {
            failed.set(String::new());
            look();
        }
    });
    if let Ok(h) = set_interval_with_handle(
        look,
        std::time::Duration::from_millis(WAITING_RETRY_MS as u64),
    ) {
        on_cleanup(move || h.clear());
    }
    let end = Callback::new(move |()| {
        let Some((room, ..)) = live.get_untracked() else {
            return;
        };
        spawn_local(async move {
            let body = serde_json::json!({ "room": room }).to_string();
            // The waiting page's next try, seconds later, gets in.
            if let Err(e) = home_request("POST", "/rooms/end", Some(body)).await {
                let _ = failed.try_set(e);
            }
        });
    });
    let shown = move || ui.connection.get() == ELSEWHERE && live.with(Option::is_some);
    view! {
        <Show when=shown>
            <div class="banner" id="busy-elsewhere" role="status">
                <span>{move || live.get().map(|(_, words, _)| words).unwrap_or_default()}</span>
                <span class="lobby-error" role="alert" hidden=move || failed.with(String::is_empty)>{move || failed.get()}</span>
                <EndCall take=Signal::derive(move || live.get().and_then(|(_, _, t)| t)) on_end=end/>
            </div>
        </Show>
    }
}
