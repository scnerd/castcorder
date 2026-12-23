//! Leave during a take, for a producer with others in the call: ask first
//! whether to stop it (the take goes on for everyone who stays, and until
//! 2026-12-23 nothing said so). Alone, or as a guest, Leave just leaves.

use castcorder_protocol::{Request, RoomAction};
use leptos::prelude::*;

use super::{Ui, left};

/// How long to wait for the take to stop before saying it did not.
const STOP_WAIT_MS: i32 = 4_000;

fn recording(ui: Ui) -> bool {
    ui.take.with(|t| t.starts_with("recording"))
}

/// Everyone else in the call, as the host told this producer: (name, producer).
fn others(ui: Ui) -> Vec<(String, bool)> {
    let me = ui.participant.get().parse::<u64>().ok();
    ui.room
        .get()
        .map(|r| {
            r.participants
                .into_iter()
                .filter(|p| Some(p.participant.0) != me)
                .map(|p| (p.name, p.producer))
                .collect()
        })
        .unwrap_or_default()
}

/// The Leave button and its question.
#[component]
pub(super) fn LeaveButton(ui: Ui) -> impl IntoView {
    let asking = RwSignal::new(false);
    let stopping = RwSignal::new(false);
    let failed = RwSignal::new(false);
    super::popups::register_flag("leave-ask", ".leave-wrap", asking);
    let press = move |_| {
        let ask = untrack(|| ui.role.get().producer && recording(ui) && !others(ui).is_empty());
        if ask {
            failed.set(false);
            asking.update(|o| *o = !*o);
        } else {
            left::leave(ui);
        }
    };
    // The take stopped: by "Stop and leave", which leaves now, or by another
    // producer, and there is nothing left to ask.
    Effect::new(move |_| {
        if recording(ui) {
            return;
        }
        asking.set(false);
        if stopping.get_untracked() {
            stopping.set(false);
            if ui.joined.get_untracked() {
                left::leave(ui);
            }
        }
    });
    let stop_and_leave = move |_| {
        failed.set(false);
        stopping.set(true);
        super::lifecycle::producer_request(ui, Request::StopTake, false);
        leptos::task::spawn_local(async move {
            crate::mailbox::sleep_ms(STOP_WAIT_MS).await;
            if stopping.try_get_untracked() == Some(true) {
                stopping.set(false);
                failed.set(true);
                asking.set(true);
            }
        });
    };
    let take = move || super::view::take_label(&ui.take.get()).to_lowercase();
    let goes_on = move || {
        let producers: Vec<String> = others(ui)
            .into_iter()
            .filter(|(_, producer)| *producer)
            .map(|(name, _)| name)
            .collect();
        crate::leftcall::take_goes_on(&producers, ui.role.get().host_machine)
    };
    view! {
        <div class="leave-wrap">
            <Show when=move || asking.get()>
                <div id="leave-ask" class="dialog leave-ask" role="alertdialog" aria-labelledby="leave-ask-title">
                    <div class="dialog-head"><h2 id="leave-ask-title">{move || format!("Stop {} first?", take())}</h2></div>
                    <span class="small">{goes_on}</span>
                    <span class="small lobby-error" role="alert" hidden=move || !failed.get()>
                        "The host did not stop the take. Check the connection and try again."</span>
                    <button id="leave-stop" class="btn primary" disabled=move || stopping.get() on:click=stop_and_leave>
                        {move || if stopping.get() { "Stopping...".to_string() } else { format!("Stop {} and leave", take()) }}</button>
                    <button id="leave-recording" class="btn outline" disabled=move || stopping.get()
                        on:click=move |_| { asking.set(false); left::leave(ui) }>"Leave it recording"</button>
                    <button id="leave-end-all" class="btn outline" disabled=move || stopping.get()
                        title="The take stops and everyone leaves"
                        on:click=move |_| {
                            asking.set(false);
                            super::lifecycle::producer_request(ui, Request::Room(RoomAction::EndCall), false);
                        }>"End call for everyone"</button>
                    <button id="leave-cancel" class="btn ghost" disabled=move || stopping.get()
                        on:click=move |_| asking.set(false)>"Stay in the call"</button>
                </div>
            </Show>
            <button id="leave" class="btn outline big" disabled=move || !ui.joined.get()
                aria-expanded=move || if asking.get() { "true" } else { "false" } on:click=press>
                <super::view::Icon name="leave"/>"Leave call"</button>
        </div>
    }
}
