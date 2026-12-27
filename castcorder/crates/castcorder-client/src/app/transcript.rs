//! The Transcript panel (cast-7hm.3): the call's live transcript, speaker
//! labelled, for the whole call across takes, with a search box. It keeps
//! every line the host sent (no timeout); the host sends a joiner the
//! transcript so far.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::Ui;

/// A line as shown: who, what, and whether it is still a draft.
type Said = (String, String, bool);

#[component]
pub(super) fn Transcript(ui: Ui) -> impl IntoView {
    // The panel follows the newest line while the reader is at the bottom,
    // and stays put once they scroll up to read; "Jump to latest" returns.
    let body = NodeRef::<leptos::html::Div>::new();
    let stuck = RwSignal::new(true);
    let at_bottom = move || {
        body.get()
            .is_none_or(|b| b.scroll_height() - b.scroll_top() - b.client_height() <= 40)
    };
    let to_bottom = move || {
        if let Some(b) = body.get() {
            b.set_scroll_top(b.scroll_height());
        }
    };
    Effect::new(move |_| {
        ui.transcript.track();
        ui.transcript_drafts.track();
        ui.transcript_query.track();
        if stuck.get_untracked() {
            // After the new lines are in the page.
            let cb = wasm_bindgen::closure::Closure::once_into_js(to_bottom);
            let _ = window()
                .set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), 0);
        }
    });
    let view = move || {
        let lines = ui.transcript.get();
        let drafts = ui.transcript_drafts.get();
        let query = ui.transcript_query.get();
        let total = lines.len();
        let takes: Vec<(u32, Vec<Said>)> = crate::transcript::view(&lines, &drafts, &query)
            .into_iter()
            .map(|(t, v)| {
                (
                    t,
                    v.into_iter()
                        .map(|(l, draft)| (l.name.clone(), l.text.clone(), draft))
                        .collect(),
                )
            })
            .collect();
        let shown: usize = takes
            .iter()
            .map(|(_, v)| v.iter().filter(|l| !l.2).count())
            .sum();
        let summary = if total == 0 && drafts.is_empty() {
            "Nothing yet. Speech appears here, even between takes.".to_string()
        } else if total == 0 {
            "Listening...".to_string()
        } else if total == 1 && query.trim().is_empty() {
            "1 line".to_string()
        } else if query.trim().is_empty() {
            format!("{total} lines")
        } else {
            format!("{shown} of {total} lines")
        };
        view! {
            <p id="transcript-count" class="muted">{summary}</p>
            <div id="transcript">
                {takes.into_iter().map(|(take, lines)| view! {
                    <section class="transcript-take" data-take=take>
                        <h4>{if take == 0 { "Between takes".to_string() } else { format!("Take {take}") }}</h4>
                        <ul>
                            {lines.into_iter().map(|(name, text, draft)| view! {
                                <li class="transcript-line" class:draft=draft>
                                    <strong class="who">{name}</strong>" "
                                    <span class="said">{text}</span>
                                </li>
                            }).collect_view()}
                        </ul>
                    </section>
                }).collect_view()}
            </div>
        }
    };
    let producer = move || ui.role.get().producer;
    let on = move || ui.transcript_on.get();
    let awaited = move || ui.transcript_awaited.get();
    view! {
      <div class="transcript-wrap">
        <div class="side-body" id="transcript-body" node_ref=body
            on:scroll=move |_| stuck.set(at_bottom())>
            // Producers can pause it (David, 2026-12-10): it records what people say.
            <div class="row transcript-state">
                <span id="transcript-state" class="small muted">
                    {move || if on() { "Transcribing everything said in the call." } else if ui.participant.get().is_empty() { "The transcript starts once you are in the call." } else if awaited() { "The transcript starts once the host's speech model is downloaded." } else { "Transcript paused." }}</span>
                <Show when=move || producer() && !awaited()>
                    <button id="transcript-toggle" class="btn tiny" aria-pressed=move || if on() { "false" } else { "true" }
                        on:click=move |_| super::lifecycle::producer_request(ui,
                            castcorder_protocol::Request::Room(castcorder_protocol::RoomAction::SetTranscribe(!ui.transcript_on.get_untracked())), false)>
                        {move || if on() { "Pause" } else { "Resume" }}</button>
                </Show>
            </div>
            <input id="transcript-search" type="search" placeholder="Search the transcript"
                aria-label="Search the transcript"
                prop:value=move || ui.transcript_query.get()
                on:input=move |ev| ui.transcript_query.set(event_target_value(&ev))/>
            {view}
        </div>
        <button id="transcript-latest" class="btn tiny primary" hidden=move || stuck.get()
            on:click=move |_| { stuck.set(true); to_bottom(); }>"Jump to latest"</button>
      </div>
    }
}
