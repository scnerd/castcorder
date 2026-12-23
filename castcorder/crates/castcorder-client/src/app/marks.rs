//! Marks during a take (`Request::Mark`), for producers: the dock's Mark
//! button and the M key drop one at once, then a small sheet asks what it
//! is. It goes by itself: the mark is kept with or without a name. The
//! Recordings panel lists them all, to name or remove later.

use std::time::Duration;

use castcorder_protocol::{Request, TakeId, TakeMark};
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

use super::Ui;
use super::lifecycle::producer_request;
use super::view::Icon;
use crate::marks::{Key, NAMES, at, label};

/// How long the sheet waits for a name, and stays once it has one.
const ASK: Duration = Duration::from_secs(10);
const NAMED: Duration = Duration::from_millis(1500);

/// Whether this page can mark now: a producer, while a take records.
fn can_mark(ui: Ui) -> bool {
    ui.role.get_untracked().producer && ui.take_started_us.get_untracked().is_some()
}

fn drop_mark(ui: Ui) {
    if can_mark(ui) {
        producer_request(ui, Request::Mark, false);
    }
}

fn edit(ui: Ui, take: u32, mark: u32, name: Option<String>) {
    let take = TakeId(take);
    producer_request(ui, Request::EditMark { take, mark, name }, false);
}

/// The host marked it: ask what it is.
pub(super) fn marked(ui: Ui, take: u32, mark: u32) {
    ui.new_mark.set(Some((take, mark)));
    close_after(ui, (take, mark), ASK);
}

/// Close the sheet if it still shows `of` then, unless a name is being typed.
fn close_after(ui: Ui, of: (u32, u32), after: Duration) {
    set_timeout(
        move || {
            if ui.new_mark.get_untracked() != Some(of) {
                return;
            }
            if typing(document().active_element().as_ref()) {
                close_after(ui, of, after);
            } else {
                ui.new_mark.set(None);
            }
        },
        after,
    );
}

/// Name the mark the sheet shows; it says so for a moment.
fn name_new(ui: Ui, name: &str) {
    if let Some((take, mark)) = ui.new_mark.get_untracked() {
        edit(ui, take, mark, Some(name.to_string()));
        close_after(ui, (take, mark), NAMED);
    }
}

/// Whether keys typed at `e` are text.
fn typing(e: Option<&web_sys::Element>) -> bool {
    e.is_some_and(|e| {
        matches!(e.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT")
            || e.has_attribute("contenteditable")
    })
}

/// The keys (`crate::marks::key`), for the life of the page.
pub(super) fn install_keys(ui: Ui) {
    let on =
        Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
            let target = ev
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
            if ev.repeat()
                || ev.ctrl_key()
                || ev.alt_key()
                || ev.meta_key()
                || typing(target.as_ref())
            {
                return;
            }
            let fresh = ui.new_mark.get_untracked().is_some();
            match crate::marks::key(&ev.key(), fresh) {
                Some(Key::Mark) => drop_mark(ui),
                Some(Key::Name(i)) => name_new(ui, NAMES[i]),
                None => {}
            }
        });
    let _ = document().add_event_listener_with_callback("keydown", on.as_ref().unchecked_ref());
    on.forget();
}

/// The dock's button, while a take records, with the sheet over it.
#[component]
pub(super) fn MarkButton(ui: Ui) -> impl IntoView {
    super::popups::register(
        "mark",
        ".mark-item",
        move || ui.new_mark.try_get_untracked().is_some_and(|m| m.is_some()),
        move || {
            let _ = ui.new_mark.try_set(None);
        },
    );
    let shown = move || {
        let (take, id) = ui.new_mark.get()?;
        let mark = ui.marks.with(|m| {
            m.get(&take)
                .and_then(|v| v.iter().find(|m| m.id == id).cloned())
        })?;
        Some((take, mark))
    };
    view! {
        <div class="dock-item mark-item" hidden=move || ui.take_started_us.get().is_none() && ui.new_mark.get().is_none()>
            {move || shown().map(|(take, m)| {
                let named = !m.name.is_empty();
                let id = m.id;
                view! {
                    <div class="dialog mark-sheet" id="mark-sheet" role="status">
                        <div class="dialog-head">
                            <h2 id="mark-said">{if named { format!("{} at {}", m.name, at(&m)) } else { format!("Marked {}", at(&m)) }}</h2>
                            <button id="mark-undo" class="btn tiny ghost" on:click=move |_| { edit(ui, take, id, None); ui.new_mark.set(None) }>"Undo"</button>
                        </div>
                        {(!named).then(|| view! {
                            <div class="mark-names">
                                {NAMES.into_iter().enumerate().map(|(i, n)| view! {
                                    <button class="btn" on:click=move |_| name_new(ui, n)>{n}<kbd>{i + 1}</kbd></button>
                                }).collect_view()}
                            </div>
                            <input id="mark-name" type="text" maxlength="60" placeholder="Or type a name" aria-label="Name this mark"
                                on:change=move |ev| name_new(ui, &event_target_value(&ev)) />
                        })}
                    </div>
                }
            })}
            <button id="mark" class="dock-btn" aria-label="Mark this moment" aria-keyshortcuts="M"
                title="Mark this moment for the edit (M)"
                disabled=move || ui.take_started_us.get().is_none() on:click=move |_| drop_mark(ui)>
                <Icon name="flag"/></button>
            <span class="dock-label">"Mark"<kbd class="desk-key">"M"</kbd></span>
        </div>
    }
}

/// Every mark of the call's takes, newest take first, in the Recordings
/// panel.
#[component]
pub(super) fn MarkList(ui: Ui) -> impl IntoView {
    let rows = move || -> Vec<(u32, TakeMark)> {
        ui.marks.with(|m| {
            m.iter()
                .rev()
                .flat_map(|(t, v)| v.iter().map(|m| (*t, m.clone())))
                .collect()
        })
    };
    view! {
        <Show when=move || ui.marks.with(|m| m.values().any(|v| !v.is_empty()))>
            <h3 class="marks-head">"Marks"</h3>
            <p class="small muted">"In each take's aligned folder, as labels for Audacity and markers for Audition."</p>
            <ul id="marks" class="list small">
                <For each=rows key=|(t, m)| (*t, m.id, m.name.clone()) let((take, m))>
                    {
                        let id = m.id;
                        view! {
                            <li class="mark-row" data-take=take.to_string() title=format!("Marked by {}", m.by)>
                                <span class="mark-at">{format!("Take {take}, {}", at(&m))}</span>
                                <input type="text" maxlength="60" placeholder=label(&TakeMark { name: String::new(), ..m.clone() }) aria-label="Mark's name" prop:value=m.name.clone()
                                    on:change=move |ev| edit(ui, take, id, Some(event_target_value(&ev))) />
                                <button class="btn tiny ghost" aria-label="Remove this mark" on:click=move |_| edit(ui, take, id, None)>
                                    <Icon name="x" small=true/></button>
                            </li>
                        }
                    }
                </For>
            </ul>
        </Show>
    }
}
