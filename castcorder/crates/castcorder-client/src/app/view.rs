//! See the parent module.
//!
//! The layout follows the "Castcorder UX" design (cast-72g): a lobby before
//! joining; in the call a top bar (recording state), the stage (one tile per
//! participant), an optional side panel (People, Recordings, Transcript) and
//! a dock (mute, camera, self view, takes, leave). Styles are in style.css.
//! Element ids are the browser tests' hooks: keep each one, exactly once.

use super::*;

/// What the Relay badge (tiles, People) means (cast-9ok).
pub(super) const RELAY_TITLE: &str = "Connected to the host through a relay server: it works, but may add delay. Video recordings wait to upload until the connection is direct; audio uploads as usual.";

/// Up to two initials of a display name, for avatars.
pub(super) fn initials(name: &str) -> String {
    let s: String = name
        .split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if s.is_empty() { "?".into() } else { s }
}

/// "Take 3" (and "with video") from the take status text.
pub(super) fn take_label(take: &str) -> String {
    let rest = take.strip_prefix("recording take ").unwrap_or(take);
    match rest.split_once(' ') {
        Some((n, _)) => format!("Take {n}, with video"),
        None => format!("Take {rest}"),
    }
}

/// At or below this width the page is laid out for a phone (style.css).
pub(super) const PHONE_WIDTH: f64 = 760.0;

/// From this width the Transcript panel and People or Recordings fit side by
/// side beside the stage (two 360 px panels).
pub(super) const TWO_PANELS_WIDTH: f64 = 1240.0;

/// From this width a producer's People panel opens by itself beside the
/// Transcript panel. At 1280 px the two left the stage 560 px, less than half
/// the page (walkthrough, 2026-12-23).
pub(super) const AUTO_PANELS_WIDTH: f64 = 1600.0;

pub(super) fn page_width() -> f64 {
    web_sys::window()
        .and_then(|w| w.inner_width().ok())
        .and_then(|v| v.as_f64())
        .unwrap_or(1280.0)
}

/// Whether the Transcript panel is wanted: the person's choice, else open
/// unless the page is a phone's (cast-2wqp).
pub(super) fn transcript_wanted(choice: Option<bool>, width: f64) -> bool {
    choice.unwrap_or(width > PHONE_WIDTH)
}

/// The side panel actually shown, given the person's choice, role, and
/// whether the Transcript panel takes the only room there is: then nothing
/// opens by itself beside it (cast-2wqp).
fn shown_panel(panel: Panel, producer: bool, transcript_first: bool) -> Panel {
    match panel {
        Panel::Auto if producer && !transcript_first => Panel::People,
        Panel::Auto | Panel::Closed => Panel::Closed,
        Panel::People if !producer => Panel::Closed,
        p => p,
    }
}

/// A stroke icon (24 px grid).
#[component]
pub(super) fn Icon(name: &'static str, #[prop(optional)] small: bool) -> impl IntoView {
    let class = if small { "ico sm" } else { "ico" };
    let paths = match name {
        "mic" => view! {
            <path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z"/>
            <path d="M19 10v2a7 7 0 0 1-14 0v-2"/><path d="M12 19v3"/>
        }
        .into_any(),
        "mic-off" => view! {
            <path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z"/>
            <path d="M19 10v2a7 7 0 0 1-14 0v-2"/><path d="M12 19v3"/><path d="M3 3l18 18"/>
        }
        .into_any(),
        "cam" => view! { <rect x="2" y="6" width="14" height="12" rx="2"/><path d="M16 10l6-4v12l-6-4"/> }
            .into_any(),
        "cam-off" => view! {
            <rect x="2" y="6" width="14" height="12" rx="2"/><path d="M16 10l6-4v12l-6-4"/><path d="M3 3l18 18"/>
        }
        .into_any(),
        "self" => view! {
            <rect x="3" y="4" width="18" height="14" rx="2"/><circle cx="12" cy="10" r="3"/><path d="M7 18a5 5 0 0 1 10 0"/>
        }
        .into_any(),
        "people" => view! {
            <circle cx="9" cy="8" r="4"/><path d="M2 21v-1a6 6 0 0 1 12 0v1"/><path d="M16 4a4 4 0 0 1 0 8"/>
            <path d="M22 21v-1a6 6 0 0 0-4-5.6"/>
        }
        .into_any(),
        "folder" => view! { <path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/> }
            .into_any(),
        "chat" => view! {
            <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>
        }
        .into_any(),
        "lines" => view! { <path d="M4 6h16M4 10h16M4 14h10M4 18h7"/> }.into_any(),
        "link" => view! {
            <path d="M10 13a5 5 0 0 0 7.07 0l3-3a5 5 0 0 0-7.07-7.07l-1.5 1.5"/>
            <path d="M14 11a5 5 0 0 0-7.07 0l-3 3a5 5 0 0 0 7.07 7.07l1.5-1.5"/>
        }
        .into_any(),
        "leave" => view! {
            <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><path d="M16 17l5-5-5-5"/><path d="M21 12H9"/>
        }
        .into_any(),
        "x" => view! { <path d="M18 6L6 18M6 6l12 12"/> }.into_any(),
        "flag" => view! { <path d="M5 21V4M5 4h12l-3 4 3 4H5"/> }.into_any(),
        "check" => view! { <path d="M5 12.5l4.5 4.5L19 7"/> }.into_any(),
        "sliders" => view! {
            <path d="M4 6h9M17 6h3M4 12h3M11 12h9M4 18h11M19 18h1"/>
            <circle cx="15" cy="6" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="17" cy="18" r="2"/>
        }
        .into_any(),
        "screen" => view! {
            <rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>
        }
        .into_any(),
        "globe" => view! {
            <circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>
        }
        .into_any(),
        _ => view! {
            <path d="M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/>
            <path d="M12 9v4"/><path d="M12 17h.01"/>
        }
        .into_any(),
    };
    view! { <svg class=class viewBox="0 0 24 24" aria-hidden="true">{paths}</svg> }
}

/// The link to this call that can be shared: the rendezvous link when there is
/// one, else the LAN https link (the host machine's page is told it by
/// `GET /role`; a producer on a LAN page is on it).
pub(super) fn call_link(ui: Ui) -> String {
    if let Some(link) = ui.room.get().and_then(|r| r.link) {
        return link;
    }
    let told = ui.host_link.get();
    if !told.is_empty() {
        return told;
    }
    let origin = window().location().origin().unwrap_or_default();
    if LINK.with(|l| l.borrow().is_none()) && origin.starts_with("https://") {
        format!("{origin}/")
    } else {
        String::new()
    }
}

/// The call link, always visible with a Copy button (hidden only while the
/// page knows no link at all).
#[component]
fn LinkBar(ui: Ui, id: &'static str) -> impl IntoView {
    // 0: idle, 1: copied, 2: the browser refused.
    let copied = RwSignal::new(0u8);
    let copy = move |_| {
        spawn_local(async move {
            let ok = copy_text(&call_link(ui)).await;
            copied.set(if ok { 1 } else { 2 });
            crate::mailbox::sleep_ms(2000).await;
            copied.set(0);
        });
    };
    view! {
        <div class="linkbar" hidden=move || call_link(ui).is_empty()>
            <span class="small muted">"Call link"</span>
            <code id=id title="The link guests open to join this call">{move || call_link(ui)}</code>
            <button class="btn tiny" data-copy-link data-state=move || copied.get().to_string() on:click=copy>
                <Icon name="link" small=true/>{move || match copied.get() { 1 => "Copied", 2 => "Could not copy", _ => "Copy" }}</button>
        </div>
    }
}

/// System / Dark / Light, remembered in this browser (or desktop webview).
#[component]
pub(super) fn ThemeToggle(ui: Ui) -> impl IntoView {
    let choice = move |t: &'static str| {
        view! {
            <button type="button" data-theme-set=t aria-pressed=move || if ui.theme.get() == t { "true" } else { "false" }
                on:click=move |_| { apply_theme(t); ui.theme.set(t.into()); }>
                {match t { "dark" => "Dark", "light" => "Light", _ => "System" }}</button>
        }
    };
    view! {
        <div class="seg theme-toggle" role="group" aria-label="Colour theme">
            {choice("system")}{choice("light")}{choice("dark")}
        </div>
    }
}

/// The Castcorder mark (a mic inside broadcast arcs), small cut.
#[component]
pub(super) fn Mark() -> impl IntoView {
    view! {
        <svg viewBox="0 0 64 64" width="28" height="28" aria-hidden="true">
            <rect width="64" height="64" rx="14" fill="#1c2027"/>
            <rect x="25" y="18" width="14" height="24" rx="7" fill="#ffffff"/>
            <path d="M14.7 42A20 20 0 1 1 49.3 42" fill="none" stroke="#ffffff" stroke-width="7" stroke-linecap="round"/>
            <path d="M32 48v8" fill="none" stroke="#ffffff" stroke-width="7" stroke-linecap="round"/>
        </svg>
    }
}

/// The producer controls, shown only while the host says this connection is
/// a producer (`Event::Role`), in plain language (cast-n56.6): one row per
/// person (avatar, name, Host/Producer/Guest, whether their machine records
/// and its free space) with a menu (Make producer, Remove from call); then
/// Room settings, Calls in this room and Connection details folded, the
/// last holding the developer detail (guest numbers, trust, take state).
/// Every control is a protocol request the host authorizes per device role.
#[component]
pub(super) fn Producer(ui: Ui) -> impl IntoView {
    let take = ui.take;
    let room = move || ui.room.get();
    let locked = move || room().is_some_and(|r| r.locked);
    let record_video = move || room().is_some_and(|r| r.record_video);
    let open = move || room().is_some_and(|r| r.open);
    let has_password = move || room().is_some_and(|r| r.password);
    let new_password = RwSignal::new(String::new());
    let menu = RwSignal::new(None::<u64>);
    super::popups::register(
        "row-menu",
        ".row-menu-wrap",
        move || menu.try_get_untracked().flatten().is_some(),
        move || {
            let _ = menu.try_set(None);
        },
    );
    let act = move |a: RoomAction| producer_request(ui, Request::Room(a), false);
    let set_password = move || {
        let typed = new_password.get_untracked();
        if !typed.is_empty() {
            act(RoomAction::SetPassword(Some(typed)));
            new_password.set(String::new());
        }
    };
    let rows = move || room().map(|r| r.participants).unwrap_or_default();
    let me = move || ui.participant.get().parse::<u64>().ok();
    // A row's second line: is their machine recording, and its room left.
    // Guests whose video cannot reach the host while their connection is
    // relayed (cast-btf), for the warning beside the Record video control.
    let relayed_names = move || -> Vec<String> {
        let relayed = ui.relayed.get();
        rows()
            .into_iter()
            .filter(|p| !p.host_machine && relayed.contains(&p.participant.0))
            .map(|p| p.name)
            .collect()
    };
    let video_warning = move || {
        let names = relayed_names();
        (record_video() && !names.is_empty()).then(|| crate::delivery::relay_video_warning(&names))
    };
    let state_of = move |id: u64| {
        ui.recorders
            .get()
            .into_iter()
            .find(|r| r.participant.0 == id)
            .map(|r| crate::recorders::chip(&r))
    };
    view! {
        <Show when=move || ui.role.get().producer>
            <div class="section">
                <h2>"People \u{b7} " <span id="guest-count">{move || rows().len()}</span></h2>
                <ul id="guests" class="list people-list">
                    <For each=rows key=|p| format!("{}{}{}", p.participant.0, p.producer, p.trusted) let:p>
                        <li class="person" data-name=p.name.clone() data-participant=p.participant.0.to_string()
                            data-trusted=p.trusted.to_string() data-producer=p.producer.to_string()>
                            <span class="avatar" aria-hidden="true" data-initials=initials(&p.name)></span>
                            <span class="person-text">
                                <span class="person-head">
                                    <span class="pname">{p.name.clone()}</span>
                                    {move || (me() == Some(p.participant.0)).then(|| view! { <span class="muted">" (you)"</span> })}
                                    <span class="chip role-chip">{if p.host_machine { "Host" } else if p.producer { "Producer" } else { "Guest" }}</span>
                                    {move || ui.relayed.get().contains(&p.participant.0).then(|| view! {
                                        <span class="chip relay-chip" title={RELAY_TITLE}>"Relay"</span>
                                    })}
                                </span>
                                <span class="person-state small muted">
                                    {move || state_of(p.participant.0).map(|(words, state)| view! {
                                        <span class="pstate" data-state=state>{words}</span>
                                    })}
                                    {move || ui.disk.get().into_iter().find(|d| d.participant == Some(p.participant)).map(|d| view! {
                                        <span class="pdisk" class:low=d.low>{format!("{} free, {} of recording", format_bytes(d.free_bytes), format_time_left(d.seconds_left))}</span>
                                    })}
                                </span>
                                {move || (me() != Some(p.participant.0)).then(|| super::devices::remote_sources(ui, p.participant.0))}
                            </span>
                            <Show when=move || !p.host_machine>
                                <div class="menu-wrap row-menu-wrap">
                                    <button class="row-menu btn tiny ghost" aria-label="More actions for this person"
                                        aria-expanded=move || if menu.get() == Some(p.participant.0) { "true" } else { "false" }
                                        on:click=move |_| menu.update(|m| *m = if *m == Some(p.participant.0) { None } else { Some(p.participant.0) })>"..."</button>
                                    <div class="popover row-pop" hidden=move || menu.get() != Some(p.participant.0)>
                                        <Show when=move || ui.role.get().host_machine && p.trusted>
                                            <button class="grant btn ghost" on:click=move |_| { menu.set(None); act(RoomAction::SetProducer { participant: p.participant, producer: !p.producer }) }>
                                                {if p.producer { "Revoke producer" } else { "Make producer" }}</button>
                                        </Show>
                                        <Show when=move || super::contact_offer::offerable(ui, p.participant.0)>
                                            <button class="add-contact btn ghost" on:click=move |_| { menu.set(None); super::contact_offer::offer(ui, p.participant.0) }>"Add as contact"</button>
                                        </Show>
                                        <button class="kick btn ghost danger" on:click=move |_| { menu.set(None); act(RoomAction::Kick { participant: p.participant }) }>"Remove from call"</button>
                                    </div>
                                </div>
                            </Show>
                        </li>
                    </For>
                </ul>
            </div>
            <p id="video-relay-warning" class="warn-text small" role="status"
                hidden=move || video_warning().is_none()>{move || video_warning().unwrap_or_default()}</p>
            <super::endcall::EndCall
                take=leptos::prelude::Signal::derive(move || ui.take.with(|t| crate::endcall::take_number(t)))
                on_end=Callback::new(move |()| act(RoomAction::EndCall))/>
            <details class="fold" id="room-settings">
                <summary><span>"Room settings"</span>
                    <span id="room-summary" class="small muted">{move || format!("{}{}{}",
                        if locked() { "Locked" } else { "Unlocked" },
                        if has_password() { ", password" } else { "" },
                        if open() { ", always open" } else { ", opens when a producer joins" })}</span></summary>
                <div class="fold-body">
                    <label class="settings-line start">
                        <input id="lock" type="checkbox" role="switch" class="switch"
                            prop:checked=locked on:change=move |ev| act(RoomAction::Lock(event_target_checked(&ev)))/>
                        <span class="settings-key">"Locked"</span>
                    </label>
                    <span class="small muted">"Only devices you trust can join."</span>
                    // Only the host machine may change whether the call is gated.
                    <Show when=move || ui.role.get().host_machine>
                        <label class="settings-line start">
                            <input id="open-toggle" type="checkbox" role="switch" class="switch"
                                prop:checked=open on:change=move |ev| act(RoomAction::SetOpen(event_target_checked(&ev)))/>
                            <span class="settings-key">"Always open"</span>
                        </label>
                        <span class="small muted">"Guests can come in before a producer is here. Off: they wait until one joins."</span>
                    </Show>
                    <label class="settings-line start">
                        <input id="record-video" type="checkbox" role="switch" class="switch"
                            prop:checked=record_video on:change=move |ev| act(RoomAction::SetRecordVideo(event_target_checked(&ev)))/>
                        <span class="settings-key">"Record video"</span>
                    </label>
                    <span class="small muted">"Everyone's camera is recorded on their machine, beside their audio. A change applies from the next take."</span>
                    <span class="small warn-text" id="record-video-relay-note"
                        hidden=move || video_warning().is_none()>{move || video_warning().unwrap_or_default()}</span>
                    <label class="settings-key" for="new-password">"Password"</label>
                    <div class="row password-row">
                        <input id="new-password" type="password" autocomplete="new-password"
                            placeholder=move || if has_password() { "Set. Type to change it" } else { "None" }
                            prop:value=move || new_password.get()
                            on:input=move |ev| new_password.set(event_target_value(&ev))
                            on:keydown=move |ev| if ev.key() == "Enter" { set_password() } />
                        <button id="set-password" class="btn" disabled=move || new_password.get().is_empty() on:click=move |_| set_password()>"Set"</button>
                        <Show when=has_password>
                            <button id="clear-password" class="btn outline" on:click=move |_| act(RoomAction::SetPassword(None))>"Remove"</button>
                        </Show>
                    </div>
                    <div class="row">
                        <button id="regen-link" class="btn outline" on:click=move |_| act(RoomAction::RegenerateLink)>"New call link"</button>
                    </div>
                    <span class="small muted">"Links you gave out before stop working. People in the call stay."</span>
                    <ul id="profile-warnings" class="list">
                        <For each=move || ui.profile_warnings.get() key=|w| w.clone() let:w>
                            <li class="warn-text">{w}</li>
                        </For>
                    </ul>
                </div>
            </details>
            <details class="fold" id="calls-section">
                <summary><span>"Calls in this room"</span>
                    <span class="small muted">{move || ui.calls.get().into_iter().find(|c| c.current).map(|c| format!("{}, {} take{}", home::when(c.started_ms), c.takes, if c.takes == 1 { "" } else { "s" })).unwrap_or_default()}</span></summary>
                <div class="fold-body">
                    <span class="small muted">"A call is one folder; rejoining continues it."</span>
                    <div class="row">
                        <button id="new-call" class="btn" title="Everyone moves into a new call: a new folder, takes from 1"
                            on:click=move |_| act(RoomAction::NewCall)>"Start new call"</button>
                    </div>
                    <ul id="calls" class="list">
                        <For each=move || { let mut v = ui.calls.get(); v.reverse(); v } key=|c| format!("{c:?}") let:c>
                            <li class="call-row" data-call=c.id.clone() class:next=c.current>
                                <span class="call-when">{home::when(c.started_ms)}</span>
                                <span class="small call-takes">{format!("{} take{}", c.takes, if c.takes == 1 { "" } else { "s" })}</span>
                                {if c.current {
                                    view! { <span class="chip ok">"This call"</span> }.into_any()
                                } else {
                                    let id = c.id.clone();
                                    view! { <button class="btn tiny continue-call" on:click=move |_| act(RoomAction::ContinueCall(id.clone()))>"Continue this call"</button> }.into_any()
                                }}
                            </li>
                        </For>
                    </ul>
                </div>
            </details>
            <details class="fold" id="connection-details">
                <summary><span>"Technical details"</span></summary>
                <div class="fold-body small">
                    <ul id="guests-detail" class="list">
                        <For each=rows key=|p| format!("{}{}{}", p.participant.0, p.producer, p.trusted) let:p>
                            <li>{format!("{} (guest {}){}{}{}", p.name, p.participant.0,
                                if p.host_machine { " [host machine]" } else { "" },
                                if p.producer && !p.host_machine { " [producer]" } else { "" },
                                if p.trusted { " [trusted]" } else { " [untrusted]" })}</li>
                        </For>
                    </ul>
                    <span class="muted">"This call: " <code id="current-call">{move || ui.call_ref.get().map(|c| c.call).unwrap_or_default()}</code></span>
                    <span class="muted">"Call link: " <code id="call-link">{move || room().and_then(|r| r.link).unwrap_or_else(|| "(LAN only)".into())}</code></span>
                    <span class="muted">"Take: " <span id="take-status">{move || take.get()}</span>
                        " " <code id="take-result" hidden=move || { let t = ui.producer_result.get(); t.starts_with('{') || t == "done" }>{move || ui.producer_result.get()}</code></span>
                    <span class="muted">"Host library: " <span id="library-disk">{move || ui.disk.get().into_iter().find(|d| d.participant.is_none()).map(|d| format!("{} free, {} of recording", format_bytes(d.free_bytes), format_time_left(d.seconds_left))).unwrap_or_else(|| "not known".into())}</span></span>
                </div>
            </details>
        </Show>
    }
}

/// Before joining (cast-n56.3): on the left a camera and microphone test
/// with the device pickers, on the right the room, a name (required), the
/// password (only once the host asked for one, or typed), the recording
/// notice and Join.
#[component]
fn Lobby(ui: Ui) -> impl IntoView {
    let test = lobby::test_ui();
    let gone = left::left_ui();
    let start_join = move || {
        lobby::stop();
        gone.summary.set(None);
        ui.join_note.set(String::new());
        ui.join_retry.set(false);
        spawn_local(async move {
            if let Err(e) = join(ui).await {
                ui.error("join", &e);
                ui.connection.set("failed".into());
            }
        })
    };
    let on_join = move |_| start_join();
    let calls = nocalls::supported();
    let named = move || !clean_name(&ui.name.get()).is_empty();
    let join_on_enter = move |ev: web_sys::KeyboardEvent| {
        if calls && ev.key() == "Enter" && untrack(|| named() && !ui.joined.get()) {
            start_join();
        }
    };
    let phone_notice = phone::lobby_notice();
    // The host refused the last attempt for its password (or one is typed).
    let asked_password = move || {
        ui.join_note.get() == refusal_note("wrong_password:")
            || ui.connection.get() == refusal_state("wrong_password:")
    };
    let show_password = move || asked_password() || !ui.password.get().is_empty();
    // Asked for: the next thing to do is type it (a wrong one is selected,
    // so typing replaces it).
    let password_box = NodeRef::<leptos::html::Input>::new();
    let asked_now = Memo::new(move |_| asked_password());
    Effect::new(move |_| {
        if asked_now.get() {
            request_animation_frame(move || {
                if let Some(b) = password_box.get_untracked() {
                    let _ = b.focus();
                    b.select();
                }
            });
        }
    });
    let note = move || {
        let n = ui.join_note.get();
        if asked_password() && ui.password.get().is_empty() {
            "This call has a password. Type it above, then press Try again.".to_string()
        } else {
            n
        }
    };
    // What happened to the last attempt (refused, failed), in words.
    let status = move || crate::connecting::lobby(&ui.connection.get());
    // The background sync after Leave (or on a page opened to finish one).
    let sync_text = move || {
        let left = ui.sync_left.get();
        if left > 0 {
            crate::leftcall::sending_line(ui.sync_recordings.get(), &ui.sync.get())
        } else {
            ui.sync_done.get()
        }
    };
    let last_error = move || ui.errors.get().last().cloned().unwrap_or_default();
    let testing = move || test.state.get() != "off";
    let video_shown = move || test.state.get() == "on" && ui.camera.get();
    // On the host machine's own page the home knows the room's name.
    if home::is_local_page() {
        let room = ui.room_name.get_untracked();
        if !room.is_empty() {
            spawn_local(async move {
                let t = home::local_room_title(&room).await;
                if !t.is_empty() && ui.room_title.get_untracked().is_empty() {
                    ui.room_title.set(t);
                }
            });
        }
    }
    let link = rejoin::ask_link(ui);
    let elsewhere = othertab::watch(ui);
    let room_title = move || {
        let r = ui.shown_room();
        if r.is_empty() {
            let opens = link.opens.get();
            if !opens.is_empty() {
                return opens;
            }
            rejoin::known_title().unwrap_or_else(|| "A Castcorder call".to_string())
        } else {
            r
        }
    };
    view! {
        <div class="lobby" hidden=move || ui.joined.get()>
            <div class="brand"><Mark/> "Castcorder"</div>
            <Show when=move || gone.summary.get().is_none() fallback=move || view! { <LeftPage ui=ui on_join=on_join sync_text=sync_text/> }>
            <div class="lobby-main">
                <div class="lobby-preview" hidden=!calls>
                    <div class="preview-box">
                        <video id="lobby-video" autoplay=true playsinline=true prop:muted=true hidden=move || !video_shown()></video>
                        <div class="tile-avatar" hidden=video_shown>
                            <span class="tile-initials">{move || { let n = clean_name(&ui.name.get()); if n.is_empty() { "?".to_string() } else { initials(&n) } }}</span>
                        </div>
                        <span class="preview-label" hidden=video_shown>
                            {move || if !testing() { "Camera preview" } else if ui.camera.get() { "Opening your camera..." } else { "Camera off" }}</span>
                    </div>
                    <div class="mic-test">
                        <div id="mic-meter" class="mic-meter" role="meter" aria-label="Microphone level" aria-valuemin="0" aria-valuemax="100"
                            aria-valuenow=move || test.level.get().to_string() data-level=move || test.level.get().to_string()>
                            <span style:width=move || format!("{}%", test.level.get())></span>
                        </div>
                        <span id="mic-heard" class="small" class:ok-text=move || test.heard.get()>
                            {move || match test.state.get() {
                                "off" => "Test your microphone and camera before you join.",
                                "starting" => "Opening your microphone...",
                                _ if test.heard.get() => "We hear you",
                                _ => "Say something: the bar moves when we hear you.",
                            }}</span>
                        <button id="test-devices" type="button" class="btn outline"
                            on:click=move |_| if testing() { lobby::stop() } else { lobby::start(ui) }>
                            {move || if testing() { "Stop test" } else { "Test mic and camera" }}</button>
                    </div>
                    <span class="small warn-text" id="test-note" hidden=move || test.note.get().is_empty()>{move || test.note.get()}</span>
                    <div class="lobby-pickers"><devices::LobbyDevices ui=ui/></div>
                    <label class="check">
                        <input id="lobby-camera" type="checkbox" role="switch" class="switch" prop:checked=move || ui.camera.get() on:change=move |_| toggle_camera(ui) />
                        "Camera on when I join"
                    </label>
                </div>
                <div class="lobby-form">
                    <div class="lobby-head">
                        <span class="small muted">"You're joining"</span>
                        // One h1 in the page at a time (tests click it as a user gesture).
                        <Show when=move || !ui.joined.get() fallback=move || view! { <p class="lobby-title">{room_title}</p> }>
                            <h1>{move || if ui.room_name.get().is_empty() {
                                room_title().into_any()
                            } else {
                                view! { <span id="lobby-room">{room_title}</span> }.into_any()
                            }}</h1>
                        </Show>
                        <Show when=home::is_local_page>
                            <a class="small lobby-room" href="/" id="back-to-rooms">"All rooms"</a>
                        </Show>
                        <Show when=move || link.old.get() && ui.connection.with(|c| c == "idle" || c == "left")>
                            <span class="small warn-text" id="lobby-old-link" role="status">"This call link no longer works. Ask the host for a new one."</span>
                        </Show>
                        <Show when=move || elsewhere.get() && ui.connection.with(|c| c == "idle" || c == "left")>
                            <span class="small warn-text" id="lobby-other-tab" role="status">"You are in this call already, in another tab or window. Joining here too adds you a second time."</span>
                        </Show>
                        // Someone late, or back after a reload or a crash: every
                        // second in the lobby is missing from their recording.
                        <Show when=move || link.recording.get() != 0 && !link.offline.get() && ui.connection.with(|c| c == "idle" || c == "left")>
                            <span class="small warn-text" id="lobby-recording" role="status">{move || format!("Take {} is being recorded now. You are recorded from the moment you join.", link.recording.get())}</span>
                        </Show>
                        <Show when=move || ui.connection.with(|c| c == "idle" || c == "left") && rejoin::starts_fresh()>
                            <span class="small" id="lobby-fresh" role="status">"Joining starts a fresh call."</span>
                        </Show>
                        <Show when=move || link.offline.get() && ui.connection.with(|c| c == "idle" || c == "left")>
                            <span class="small warn-text" id="lobby-offline" role="status">"The host isn't online yet. You can join now: you get in by yourself once they are."</span>
                        </Show>
                    </div>
                    {(!calls).then(|| view! { <nocalls::NoCalls ui=ui/> })}
                    // Still asked for where the host's own microphone can join.
                    <div class="field" hidden=!calls && !home::is_local_page()>
                        <label for="name">"Your name"</label>
                        <input id="name" maxlength="32" placeholder="How others will see you" autocomplete="name" prop:value=move || ui.name.get()
                            on:input=move |ev| ui.name.set(event_target_value(&ev)) on:keydown=join_on_enter />
                    </div>
                    <div class="field" hidden=move || !show_password()>
                        <label for="password">"Call password"</label>
                        <input id="password" node_ref=password_box type="password" placeholder="From the host" prop:value=move || ui.password.get()
                            on:input=move |ev| ui.password.set(event_target_value(&ev)) on:keydown=join_on_enter />
                    </div>
                    <LinkBar ui=ui id="call-link-lobby"/>
                    <div class="notice" role="note" hidden=!calls>
                        <span class="info" aria-hidden="true">"i"</span>
                        // One notice, not two: Join stays on a phone's screen.
                        <span><b>"Wear headphones, or everyone else ends up in your recording too."</b>
                            " This call is recorded. This device records your microphone, and your camera if it is on, at full quality and sends the files to the host after each take. Producers can see and switch which microphone and camera you use."</span>
                    </div>
                    {(!phone_notice.is_empty()).then(|| view! {
                        <div class="notice warn" role="note" id="phone-notice">
                            <span class="info" aria-hidden="true">"!"</span>
                            <span>{phone_notice}</span>
                        </div>
                    })}
                    <button id="join" class="btn primary big" hidden=!calls disabled=move || ui.joined.get() || !named() on:click=on_join>"Join call"</button>
                    <span class="small muted" id="name-needed" hidden=move || !calls || named()>"Type your name to join."</span>
                    <div id="join-note" class="lobby-error" role="alert" hidden=move || ui.join_note.get().is_empty()>
                        <span>{note}</span>
                        <button id="join-retry" class="btn" hidden=move || !ui.join_retry.get() || !named() on:click=on_join>"Try again"</button></div>
                    <span class="lobby-status" hidden=move || !ui.join_note.get().is_empty()>{status}</span>
                    <span class="lobby-status" id="sync-state" hidden=move || sync_text().is_empty()>{sync_text}</span>
                    <span class="lobby-error" hidden=move || ui.errors.get().is_empty() || !ui.join_note.get().is_empty()>{last_error}</span>
                    // Below Join: it can appear after the lobby is drawn.
                    {calls.then(|| view! { <devices::LobbyAllowNames ui=ui/> })}
                    <details class="advanced" hidden=!calls>
                        <summary>"Connection settings"</summary>
                        <div class="field">
                            <label for="signal">"Host address"</label>
                            <input id="signal" prop:value=move || ui.signal_url.get()
                                on:input=move |ev| ui.signal_url.set(event_target_value(&ev)) />
                        </div>
                    </details>
                    // In a call it is in the Devices dialog (one copy of its ids).
                    <Show when=move || !ui.joined.get()>
                        <native::NativeMic room=ui.room_name.get_untracked() name=ui.name/>
                    </Show>
                </div>
            </div>
            </Show>
            <rejoin::MyRooms ui=ui/>
        </div>
    }
}

/// Seconds on the left page, with nothing left to send, before it returns to the rooms.
const AUTO_HOME_SECS: u32 = 20;

/// After Leave (cast-n56.4): what was left, the recordings on their way to
/// the host, Rejoin and Your calls (the rooms list below).
#[component]
fn LeftPage(
    ui: Ui,
    on_join: impl Fn(web_sys::MouseEvent) + Copy + Send + Sync + 'static,
    sync_text: impl Fn() -> String + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let gone = left::left_ui();
    let summary = move || gone.summary.get();
    // The whole for the bar: the most files left at once since Leave.
    Effect::new(move |_| {
        let l = ui.sync_left.get();
        if l > gone.most.get_untracked() {
            gone.most.set(l);
        }
    });
    let progress = move || crate::leftcall::progress(ui.sync_left.get(), gone.most.get());
    let sending = move || ui.sync_left.get() > 0;
    // The bar and the count above say how far; this says why nothing moves,
    // or how it ended.
    let sync_words = move || {
        if !sending() {
            return sync_text();
        }
        let mid_take = summary().is_some_and(|s| s.mid_take);
        let moving = progress().0 > 0 || ui.progress.with(|p| !p.is_empty());
        crate::leftcall::waiting_line(mid_take, moving, ui.sync_info.get(), &ui.sync.get())
            .to_string()
    };
    let your_calls = move |_| {
        if let Some(el) = window()
            .document()
            .and_then(|d| d.get_element_by_id("my-rooms"))
        {
            el.scroll_into_view();
        }
    };
    // On the host machine the page returns to the rooms by itself (cast-afu):
    // after AUTO_HOME_SECS, counted only while no recordings are on their way
    // and until the person stays.
    let local = home::is_local_page();
    // In the app's call window the home is the app's own window: the way
    // back hides this window and brings the home forward.
    let in_app = !local && super::contact_offer::bridge().is_some();
    // A guest in a plain browser: this page is all that sends their
    // recordings, so it says first, and large, whether they can go.
    let guest = super::background::page_must_stay();
    let goodbye = move || {
        crate::leftcall::Goodbye::of(
            ui.sync_info.get(),
            ui.sync_left.get(),
            ui.sync_recordings.get(),
        )
    };
    let staying = RwSignal::new(false);
    // The call's files are on this machine: where to find them, right after
    // the call. Not before anything was recorded.
    let folder = move || {
        ui.call_ref.get().filter(|_| {
            local
                && ui
                    .takes
                    .with(|t| t.as_ref().is_some_and(|t| !t.takes.is_empty()))
        })
    };
    let folder_note = RwSignal::new(String::new());
    let open_folder = move |_| {
        let Some(c) = untrack(folder) else { return };
        staying.set(true);
        spawn_local(async move {
            let body = serde_json::json!({ "room": c.room, "call": c.call }).to_string();
            folder_note.set(
                match home::home_request("POST", "/folder/open", Some(body)).await {
                    Ok(_) => String::new(),
                    Err(e) => e,
                },
            );
        });
    };
    let go_home = move || {
        if local {
            let _ = window().location().set_href("/");
        } else {
            spawn_local(async move {
                if let Err(e) = super::contact_offer::invoke("show_home", crate::js::object()).await
                {
                    tracing::warn!(error = %e, "the home window did not come forward");
                }
            });
        }
    };
    let remaining = RwSignal::new(AUTO_HOME_SECS);
    if (local || in_app)
        && let Ok(handle) = set_interval_with_handle(
            move || {
                if staying.get_untracked() {
                    return;
                }
                if ui.sync_left.get_untracked() > 0 {
                    remaining.set(AUTO_HOME_SECS);
                    return;
                }
                let r = remaining.get_untracked().saturating_sub(1);
                remaining.set(r);
                if r == 0 {
                    staying.set(true);
                    go_home();
                }
            },
            std::time::Duration::from_secs(1),
        )
    {
        on_cleanup(move || handle.clear());
    }
    view! {
        <div class="left-main" id="left-call">
            <div class="left-card">
                <span class="small muted">{move || if summary().is_some_and(|s| s.ended.is_some()) { "Call ended" } else { "You left" }}</span>
                <h1>{move || summary().map(|s| if s.room.is_empty() { "the call".to_string() } else { s.room }).unwrap_or_default()}</h1>
                {move || summary().and_then(|s| s.ended).map(|line| view! { <span id="left-ended">{line}</span> })}
                <span class="muted" id="left-summary">{move || summary().map(|s| crate::leftcall::line(&s)).unwrap_or_default()}</span>
                <div class="left-sync" class:guest=guest data-state=move || goodbye().key()
                    hidden=move || !guest && sync_text().is_empty()>
                    {guest.then(|| view! {
                        <strong id="left-goodbye" role="status">{move || goodbye().headline()}</strong>
                    })}
                    <div class="left-sync-head" hidden=move || guest && !sending()>
                        <strong hidden=guest>{move || if sending() { "Sending your recordings to the host" } else { "Your recordings" }}</strong>
                        <span hidden=move || !sending()>{move || format!("{}%", progress().2)}</span>
                    </div>
                    <div class="disk-bar" hidden=move || !sending() role="progressbar" aria-label="Recordings sent"
                        aria-valuenow=move || progress().2.to_string() aria-valuemin="0" aria-valuemax="100">
                        <span style:width=move || format!("{}%", progress().2)></span>
                    </div>
                    <span class="small muted" id="left-files" hidden=move || !sending()>
                        {move || crate::leftcall::left_line(ui.sync_recordings.get(), local || in_app)}</span>
                    <span class="small" id="sync-state" hidden=move || sync_words().is_empty()>{sync_words}</span>
                </div>
                {move || summary().and_then(|s| crate::leftcall::others_line(&s.others, local || in_app)).map(|line| view! {
                    <span class="small warn-text" id="left-others">{line}</span>
                })}
                <div class="row" hidden=move || folder().is_none()>
                    <button id="left-folder" class="btn outline" on:click=open_folder>"Open recordings folder"</button>
                    <span class="small warn-text">{move || folder_note.get()}</span>
                </div>
                <div class="row">
                    <button id="join" class="btn" class:primary=!guest class:outline=guest on:click=on_join>"Rejoin"</button>
                    <button id="your-calls" class="btn outline" on:click=your_calls hidden=move || rejoin::load().is_empty()>"Your calls"</button>
                    <button id="left-settings" class="btn ghost" on:click=move |_| gone.summary.set(None)>"Change name or devices"</button>
                </div>
                <Show when=move || local || in_app>
                    <div class="row left-home">
                        <a id="left-home" class="btn primary" href="/" on:click=move |ev| {
                            if !local {
                                ev.prevent_default();
                                go_home();
                            }
                        }>"Back to your rooms"</a>
                        <span class="small muted" id="left-home-note" hidden=move || staying.get() || sending()>
                            {move || format!("Going there in {}s.", remaining.get())}
                            " "<button id="left-stay" class="linklike" on:click=move |_| staying.set(true)>"Stay here"</button>
                        </span>
                    </div>
                </Show>
            </div>
        </div>
    }
}

/// Bars in the own tile's level (the newest of the dock's readings).
const SELF_WAVE: usize = 12;

/// In the call: top bar, stage, side panel, dock.
#[component]
fn Call(ui: Ui) -> impl IntoView {
    let producer = move || ui.role.get().producer;
    let take_rec = move || ui.take.get().starts_with("recording");
    let local_rec = move || {
        let r = ui.recording.get();
        r.starts_with("recording") || r.starts_with("starting")
    };
    // The Transcript panel (cast-2wqp) is its own side panel. Where it and
    // another do not both fit, it wins unless the person opened the other.
    {
        let on_resize = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            ui.width.set(page_width());
        });
        let _ =
            window().add_event_listener_with_callback("resize", on_resize.as_ref().unchecked_ref());
        on_resize.forget();
    }
    let one_fits = move || ui.width.get() < TWO_PANELS_WIDTH;
    // Both open by themselves only where the stage keeps most of the page.
    let auto_one = move || ui.width.get() < AUTO_PANELS_WIDTH;
    let transcript_want = move || transcript_wanted(ui.transcript_open.get(), ui.width.get());
    let panel = move || shown_panel(ui.panel.get(), producer(), transcript_want() && auto_one());
    let transcript_shown = move || transcript_want() && (!one_fits() || panel() == Panel::Closed);
    let toggle = move |p: Panel| {
        let now = shown_panel(
            ui.panel.get_untracked(),
            ui.role.get_untracked().producer,
            transcript_wanted(ui.transcript_open.get_untracked(), ui.width.get_untracked())
                && ui.width.get_untracked() < AUTO_PANELS_WIDTH,
        );
        ui.panel.set(if now == p { Panel::Closed } else { p });
    };
    let toggle_transcript = move || {
        if transcript_shown() {
            ui.transcript_open.set(Some(false));
        } else {
            ui.transcript_open.set(Some(true));
            if one_fits() {
                ui.panel.set(Panel::Closed);
            }
        }
    };
    let pressed = move |p: Panel| if panel() == p { "true" } else { "false" };
    // The stage's tiles fit its size (cast-m429), checked a few times a
    // second: remote tiles come and go outside Leptos.
    if let Ok(handle) = set_interval_with_handle(
        super::stage::relayout,
        std::time::Duration::from_millis(250),
    ) {
        on_cleanup(move || handle.clear());
    }
    // Opening the Chat panel reads what was unread.
    Effect::new(move |_| {
        if panel() == Panel::Chat {
            ui.chat_unread.set(0);
            ui.chat_toast.set(None);
        }
    });
    let unread = move || match ui.chat_unread.get() {
        0 => String::new(),
        n if n > 99 => "99+".into(),
        n => n.to_string(),
    };
    // Opening a side panel closes the Devices dialog (cast-3u9).
    Effect::new(move |_| {
        if !matches!(ui.panel.get(), Panel::Closed | Panel::Auto) {
            ui.devices.open.set(false);
        }
    });
    // This device's video waits on a relayed connection (cast-btf): the host
    // does not pull video that way, and the track list holds audio only.
    let video_waiting = move || {
        !ui.video_pending.get().is_empty()
            && ui
                .participant
                .get()
                .parse::<u64>()
                .is_ok_and(|me| ui.relayed.get().contains(&me))
    };
    let connection_note = move || {
        let c = ui.connection.get();
        if c == "connected" {
            return None;
        }
        if c == "failed" {
            let why = ui.errors.get().last().cloned().unwrap_or_default();
            return Some((
                "Couldn't join the call. Leave and try again.".to_string(),
                format!(" {why}"),
            ));
        }
        let (head, more) = if c.starts_with("waiting") {
            crate::endcall::waiting_words(&c, home::is_local_page())
        } else if c.starts_with("reconnecting") || c.starts_with("disconnected") {
            if local_rec() {
                (
                    crate::connecting::headline(&c),
                    "You're still recording on this computer, so nothing you say is lost. Keep this page open.",
                )
            } else {
                (crate::connecting::headline(&c), "")
            }
        } else {
            ("Connecting to the call...", "")
        };
        Some((head.to_string(), format!(" {more}")))
    };
    // This participant's track chip, as the host says it stands.
    let own_chip = move || {
        let me = ui.participant.get().parse::<u64>().ok();
        ui.recorders
            .get()
            .into_iter()
            .find(|r| Some(r.participant.0) == me)
            .map(|r| crate::recorders::chip(&r))
    };
    // Producers, during a take: how many microphones record, of how many.
    // Who dropped out since it started is counted apart: the host's list
    // holds only those in the call.
    let dropouts = RwSignal::new(crate::dropouts::Dropouts::default());
    Effect::new(move |_| {
        let recording = take_rec();
        let present: Option<Vec<_>> = ui.room.get().map(|r| {
            r.participants
                .into_iter()
                .map(|p| (p.device, p.name))
                .collect()
        });
        // No list (this page is reconnecting): nobody is known to be missing.
        if present.is_some() || !recording {
            dropouts.update(|d| d.update(recording, &present.unwrap_or_default()));
        }
    });
    let gone = Memo::new(move |_| dropouts.with(|d| d.names()));
    let gone_dismissed = RwSignal::new(Vec::<String>::new());
    Effect::new(move |_| {
        if gone.get().is_empty() {
            gone_dismissed.set(Vec::new());
        }
    });
    let gone_text = move || {
        let names = gone.get();
        (producer() && names != gone_dismissed.get())
            .then(|| crate::dropouts::text(&names))
            .flatten()
    };
    let rollup = move || {
        let list = ui.recorders.get();
        (producer() && take_rec() && !list.is_empty()).then(|| {
            let (n, m) = crate::recorders::rollup(&list);
            let gone = gone.with(Vec::len);
            (
                crate::recorders::rollup_text(&list, gone),
                n < m || gone > 0,
            )
        })
    };
    let invite_open = RwSignal::new(false);
    let phone_more = RwSignal::new(false);
    super::popups::register_flag("invite", ".invite-wrap", invite_open);
    super::popups::register_flag("phone-more", ".more-dock", phone_more);
    let top_title = move || {
        let r = ui.shown_room();
        if r.is_empty() {
            "Castcorder".to_string()
        } else {
            r
        }
    };
    let role_word = move || {
        let r = ui.role.get();
        if r.host_machine {
            "Host"
        } else if r.producer {
            "Producer"
        } else {
            "Guest"
        }
    };
    let can_start = move || ui.take.get().starts_with("idle");
    let can_stop = move || ui.take.get().starts_with("recording");
    // Bar `i` of the dock waveform (fixed spans; only their heights change,
    // so a level reading never rebuilds the DOM).
    let bar = move |i: usize| {
        let p = ui.levels.with(|v| {
            let pad = WAVE_LEN.saturating_sub(v.len());
            if i < pad { 0.0 } else { v[i - pad] }
        });
        let norm = p;
        format!("height: {}px", (2.0 + norm * 22.0).round())
    };
    let wave_caption = move || match (local_rec(), ui.muted.get()) {
        (true, true) => "Your track: recording while muted",
        (true, false) => "Your track: recording",
        (false, _) => "Your microphone: not recording",
    };
    // This device's own connection goes through a relay (cast-9ok).
    let self_relayed = move || {
        ui.participant
            .get()
            .parse::<u64>()
            .is_ok_and(|me| ui.relayed.get().contains(&me))
    };
    view! {
        <div class="call" hidden=move || !ui.joined.get()>
            <header class="topbar" class:recording=take_rec>
                <div class="top-left">
                    // One h1 in the page at a time (tests click it as a user gesture).
                    <Show when=move || ui.joined.get() fallback=move || view! { <strong>{top_title}</strong> }><h1 id="call-room">{top_title}</h1></Show>
                    // Told by the host on joining: until then (waiting, or reconnecting)
                    // it is not known, and "Guest" would be wrong for a producer.
                    <span class="chip role-chip" id="role-chip" hidden=move || ui.participant.get().is_empty()>{role_word}</span>
                    {move || rollup().map(|(text, short)| view! {
                        <button id="track-rollup" class="chip" class:warn=short title="Whose machines are recording this take"
                            on:click=move |_| ui.panel.set(Panel::People)>{text}</button>
                    })}
                    <button id="video-waiting-chip" class="chip warn" hidden=move || producer() || !video_waiting()
                        title="Your video uploads once your connection is direct; audio uploads as usual"
                        on:click=move |_| ui.panel.set(Panel::Recordings)>
                        "Your video is waiting for a direct connection"</button>
                    <button class="chip warn" hidden=move || ui.errors.get().is_empty()
                        on:click=move |_| ui.panel.set(Panel::Recordings)>
                        <Icon name="alert" small=true/>
                        {move || { let n = ui.errors.get().len(); format!("{n} problem{}", if n == 1 { "" } else { "s" }) }}</button>
                </div>
                // A fixed slot: the bar does not move when a take starts.
                <div class="rec-slot">
                    <div class="pill rec" role="status" hidden=move || !take_rec()>
                        <span class="dot"></span>"REC"<span>{move || take_label(&ui.take.get())}</span>
                        <span class="rec-time" id="rec-elapsed" hidden=move || ui.elapsed.get().is_empty()>{move || ui.elapsed.get()}</span>
                    </div>
                    <div class="pill idle" role="status" hidden=take_rec>
                        <span class="dot"></span>"Not recording"
                        <span id="transcript-on" class="pill-note" hidden=move || !ui.transcript_on.get()
                            title="What people say is transcribed and kept with the call, between takes too">
                            "Transcribing"</span>
                    </div>
                </div>
                <div class="right">
                    <Show when=producer>
                        <div class="menu-wrap invite-wrap">
                            <button id="invite" class="btn" aria-expanded=move || if invite_open.get() { "true" } else { "false" }
                                on:click=move |_| invite_open.update(|o| *o = !*o)>
                                <Icon name="link" small=true/>"Invite"</button>
                            <div class="popover invite-pop" hidden=move || !invite_open.get()>
                                <LinkBar ui=ui id="call-link-top"/>
                                <span class="small muted">"Anyone with this link can ask to join."</span>
                                <Show when=move || ui.role.get().host_machine>
                                    <super::person::InviteContacts open=invite_open
                                        room=leptos::prelude::Signal::derive(move || ui.call_ref.get().map(|c| c.room).unwrap_or_else(|| ui.room_name.get()))/>
                                </Show>
                            </div>
                        </div>
                        <button class="btn" id="open-people" aria-pressed=move || pressed(Panel::People) on:click=move |_| toggle(Panel::People)>
                            <Icon name="people" small=true/>"People"</button>
                    </Show>
                    <button class="btn" id="open-recordings" aria-pressed=move || pressed(Panel::Recordings) on:click=move |_| toggle(Panel::Recordings)>
                        <Icon name="folder" small=true/>"Recordings"</button>
                    <button class="btn" id="open-chat" aria-pressed=move || pressed(Panel::Chat) on:click=move |_| toggle(Panel::Chat)
                        aria-label=move || match ui.chat_unread.get() { 0 => "Chat".to_string(), n => format!("Chat, {n} unread") }>
                        <Icon name="chat" small=true/>"Chat"
                        <span class="badge" id="chat-unread" hidden=move || ui.chat_unread.get() == 0>{unread}</span></button>
                    <button class="btn" id="open-transcript" aria-pressed=move || if transcript_shown() { "true" } else { "false" }
                        on:click=move |_| toggle_transcript()>
                        <Icon name="lines" small=true/>"Transcript"</button>
                </div>
            </header>

            <div class="body">
                <main class="main">
                    <div id="warning" class="banner" role="alert" hidden=move || ui.warning.get().is_empty()>
                        {move || ui.warning.get()}</div>
                    <div id="call-notes" class="banner" role="status" hidden=move || ui.notes.get().is_empty()>
                        <span>{move || ui.notes.get().join(" ")}</span>
                        <button id="call-notes-dismiss" class="btn" on:click=move |_| ui.notes.set(Vec::new())>"Dismiss"</button></div>
                    <super::contact_offer::ContactOfferBanner ui=ui/>
                    <super::chat::ChatToast ui=ui/>
                    <div id="disk-warning" class="banner" role="status" hidden=move || !ui.disk.get().iter().any(|d| d.low)>
                        <Icon name="alert" small=true/>
                        <span><strong>"Low disk space"</strong>
                            {move || ui.disk.get().into_iter().filter(|d| d.low).map(|d| format!("{}: {} of recording left. ", d.name, format_time_left(d.seconds_left))).collect::<String>()}
                            "Recording goes on; free some space if you can."</span>
                    </div>
                    {move || gone_text().map(|(head, more)| view! {
                        <div id="dropouts" class="banner" role="status"><Icon name="alert" small=true/>
                            <span><strong>{head}</strong>{more}</span>
                            <button id="dropouts-dismiss" class="btn" on:click=move |_| gone_dismissed.set(gone.get_untracked())>"Dismiss"</button></div>
                    })}
                    {move || ui.refused.get().map(|why| view! {
                        <div id="refused" class="banner" role="alert"><Icon name="alert" small=true/>
                            <span><strong>"That did not happen: "</strong>{why}"."</span>
                            <button id="refused-dismiss" class="btn" on:click=move |_| ui.refused.set(None)>"Dismiss"</button></div>
                    })}
                    {move || ui.ended_unseen.get().map(|n| {
                        let (head, more) = crate::connecting::ended_unseen(n, producer());
                        view! {
                            <div id="take-ended" class="banner" role="alert"><Icon name="alert" small=true/>
                                <span><strong>{head}</strong>{more}</span>
                                <button id="take-ended-dismiss" class="btn" on:click=move |_| ui.ended_unseen.set(None)>"Dismiss"</button></div>
                        }
                    })}
                    {move || connection_note().map(|(head, more)| view! {
                        <div class="banner" role="status"><span><strong>{head}</strong>{more}</span></div>
                    })}
                    <super::endcall::BusyElsewhere ui=ui/>
                    <devices::StorageFull ui=ui/>
                    <devices::SilentMic ui=ui/>
                    <devices::LoudMic ui=ui/>
                    <devices::SpillMic ui=ui/>
                    <devices::MutedTalking ui=ui/>
                    <recordings::SyncBanner ui=ui/>
                    <recordings::TakeToast ui=ui/>
                    <div class="stage">
                        <div class="tile" class:self-off=move || ui.camera_state.get() != "on"
                            class:self-hidden=move || !ui.self_view.get()>
                            <div class="tile-avatar"><span class="tile-initials">{move || initials(&ui.name.get())}</span></div>
                            <video id="self-video" autoplay=true muted=true prop:muted=true playsinline=true width="320" height="180"></video>
                            <div class="tile-note" hidden=move || !ui.muted.get()>"Muted in the call. Your track keeps recording."</div>
                            // Hidden from you only: not the camera-off avatar (cast-n56.5).
                            <div class="self-hidden-note" id="self-hidden-note">"Self view hidden. Others still see you."</div>
                            <div class="tile-name">{move || format!("{} (you)", ui.name.get())}</div>
                            <button type="button" class="tile-pin" aria-pressed="false" aria-label="Pin yourself: show your tile large"
                                on:click=move |_| super::stage::toggle_pin(super::stage::SELF)>"Pin"</button>
                            <div class="tile-relay" title={RELAY_TITLE}
                                hidden=move || !self_relayed()>"Relay"</div>
                            // Your own level, from the same readings as the dock's waveform.
                            <div class="tile-level" id="self-level">
                                <div class="tile-wave">{(WAVE_LEN - SELF_WAVE..WAVE_LEN).map(|i| view! { <span style=move || bar(i)></span> }).collect_view()}</div>
                            </div>
                            {move || own_chip().map(|(words, state)| view! {
                                <div id="self-track" class="tile-track" role="status" data-state=state>
                                    <span class="dot"></span><span>{words}</span></div>
                            })}
                        </div>
                        <div id="remote"></div>
                    </div>
                </main>

                <aside class="side" hidden=move || panel() == Panel::Closed>
                    <div class="side-head">
                        <h2>{move || match panel() {
                            Panel::People => "People and call",
                            Panel::Recordings => "Recordings",
                            Panel::Chat => "Chat",
                            _ => "",
                        }}</h2>
                        <button class="btn tiny outline" aria-label="Close panel" on:click=move |_| ui.panel.set(Panel::Closed)>
                            <Icon name="x" small=true/></button>
                    </div>
                    <div class="side-body">
                        <div class="section" hidden=move || panel() != Panel::People>
                            <Producer ui=ui/>
                        </div>
                        <div class="section chat-section" hidden=move || panel() != Panel::Chat>
                            <super::chat::Chat ui=ui/>
                        </div>
                        <div class="section" hidden=move || panel() != Panel::Recordings>
                            <Show when=producer>
                                <recordings::Recordings ui=ui/>
                            </Show>
                            <recordings::FromEarlierCalls ui=ui/>
                            // Every page's own tracks, the host machine's too: they
                            // reach the host from this page's outbox like anyone's.
                            <recordings::YourRecordings ui=ui/>
                        </div>
                        <details class="diag" hidden=move || panel() == Panel::Chat>
                            <summary>"Connection details"</summary>
                            <dl>
                                <dt>"Connection"</dt><dd id="state">{move || ui.connection.get()}</dd>
                                <dt>"Participant"</dt><dd id="participant">{move || ui.participant.get()}</dd>
                                <dt>"Recording"</dt><dd id="recording">{move || if local_rec() { "REC " } else { "" }}
                                    {move || ui.recording.get()}</dd>
                                <dt>"Video"</dt><dd id="video-recording">{move || ui.video_rec.get()}</dd>
                                <dt>"Camera"</dt><dd id="camera-state">{move || {
                                    let s = ui.camera_state.get();
                                    if s.is_empty() { if ui.camera.get() { "on at join".to_string() } else { "off".to_string() } } else { s }
                                }}</dd>
                                <dt>"Mic level"</dt><dd>
                                    <meter id="level" min="0" max="60" value=move || (ui.level.get().max(1e-5).log10() * 20.0 + 60.0).clamp(0.0, 60.0)></meter>
                                    " " <span id="level-db">{move || db(ui.level.get())}</span></dd>
                                <dt>"Local tracks"</dt><dd>
                                    <ul id="tracks" class="list">
                                        <For each=move || ui.tracks.get() key=|t| format!("{}{}{}", t.name, t.seconds, t.recording) let:t>
                                            <li data-name=t.name.clone()>
                                                {format!("{} {:.2} s{}{}", t.name, t.seconds,
                                                    if t.recording { " (recording)" } else { "" },
                                                    if t.recovered { " (recovered)" } else { "" })}
                                            </li>
                                        </For>
                                    </ul></dd>
                                <dt>"Errors"</dt><dd><code id="errors">{move || ui.errors.get().join(" | ")}</code></dd>
                            </dl>
                        </details>
                    </div>
                </aside>
                <aside class="transcript-side" id="transcript-side" hidden=move || !transcript_shown()>
                    <div class="side-head">
                        <h2>"Transcript"</h2>
                        <button class="btn tiny outline" aria-label="Close transcript" on:click=move |_| ui.transcript_open.set(Some(false))>
                            <Icon name="x" small=true/></button>
                    </div>
                    <super::transcript::Transcript ui=ui/>
                </aside>
            </div>

            <footer class="dock">
                <div class="dock-side">
                    <div class="wave" class:rec=local_rec role="img" aria-label=wave_caption>
                        {(0..WAVE_LEN).map(|i| view! { <span style=move || bar(i)></span> }).collect_view()}
                    </div>
                    <div class="wave-caption" class:rec=local_rec>
                        <strong>{move || ui.name.get()}</strong>
                        <span>{wave_caption}</span>
                    </div>
                </div>
                <div class="dock-center">
                    <div class="dock-item">
                        <Show when=move || ui.mute_tip.get()>
                            <div class="tip" role="dialog" aria-label="What mute does">
                                <strong>"Muted for the others"</strong>
                                <p>"They can't hear you, but your track is still recording on this computer, so anything you say stays in it."</p>
                                <button class="btn" on:click=move |_| dismiss_mute_tip(ui)>"Got it"</button>
                            </div>
                        </Show>
                        <button id="mute" class="dock-btn" aria-pressed=move || if ui.muted.get() { "true" } else { "false" }
                            aria-label=move || if ui.muted.get() { "Unmute in the call" } else { "Mute in the call (your track keeps recording)" }
                            on:click=move |_| toggle_mute(ui)>
                            {move || if ui.muted.get() { view! { <Icon name="mic-off"/> }.into_any() } else { view! { <Icon name="mic"/> }.into_any() }}
                        </button>
                        <span class="dock-label">{move || if ui.muted.get() { "Unmute" } else { "Mute" }}</span>
                    </div>
                    <div class="dock-item">
                        <button id="camera" class="dock-btn" aria-pressed=move || if ui.camera.get() { "false" } else { "true" }
                            aria-label=move || if ui.camera.get() { "Turn camera off" } else { "Turn camera on" }
                            on:click=move |_| toggle_camera(ui)>
                            {move || if ui.camera.get() { view! { <Icon name="cam"/> }.into_any() } else { view! { <Icon name="cam-off"/> }.into_any() }}
                        </button>
                        <span class="dock-label">{move || if ui.camera.get() { "Stop video" } else { "Start video" }}</span>
                    </div>
                    <div class="dock-item desk-only">
                        <button id="self-view" class="dock-btn" aria-pressed=move || if ui.self_view.get() { "false" } else { "true" }
                            aria-label=move || if ui.self_view.get() { "Hide self view (others still see you)" } else { "Show self view" }
                            on:click=move |_| ui.self_view.update(|v| *v = !*v)>
                            <Icon name="self"/>
                        </button>
                        <span class="dock-label">{move || if ui.self_view.get() { "Hide me" } else { "Show me" }}</span>
                    </div>
                    <div class="dock-item desk-only">
                        <Show when=move || ui.devices.open.get()>
                            <devices::DevicesDialog ui=ui/>
                        </Show>
                        <button id="devices" class="dock-btn" aria-pressed=move || if ui.devices.open.get() { "true" } else { "false" }
                            aria-label="Devices: microphone, camera, speakers and backup microphones"
                            on:click=move |_| devices::toggle_dialog(ui)>
                            <Icon name="sliders"/>
                        </button>
                        <span class="dock-label">"Devices"</span>
                    </div>
                    // On a phone (cast-n56.7): People (Recordings for a guest) and
                    // More, which holds Hide me, Devices, Recordings and Transcript.
                    <div class="dock-item phone-only">
                        <button id="dock-people" class="dock-btn" aria-pressed=move || pressed(if producer() { Panel::People } else { Panel::Recordings })
                            on:click=move |_| { phone_more.set(false); toggle(if producer() { Panel::People } else { Panel::Recordings }) }>
                            {move || if producer() { view! { <Icon name="people"/> }.into_any() } else { view! { <Icon name="folder"/> }.into_any() }}
                        </button>
                        <span class="dock-label">{move || if producer() { "People" } else { "Recordings" }}</span>
                    </div>
                    <div class="dock-item phone-only more-dock">
                        <Show when=move || phone_more.get()>
                            <div class="dialog more-sheet" id="more-sheet" role="menu">
                                <button id="more-self-view" class="btn ghost" on:click=move |_| { phone_more.set(false); ui.self_view.update(|v| *v = !*v) }>
                                    <Icon name="self" small=true/>{move || if ui.self_view.get() { "Hide me (others still see you)" } else { "Show me" }}</button>
                                <button id="more-devices" class="btn ghost" on:click=move |_| { phone_more.set(false); devices::toggle_dialog(ui) }>
                                    <Icon name="sliders" small=true/>"Devices"</button>
                                <Show when=producer>
                                    <button id="more-recordings" class="btn ghost" on:click=move |_| { phone_more.set(false); toggle(Panel::Recordings) }>
                                        <Icon name="folder" small=true/>"Recordings"</button>
                                </Show>
                                <button id="more-transcript" class="btn ghost" on:click=move |_| { phone_more.set(false); toggle_transcript() }>
                                    <Icon name="lines" small=true/>"Transcript"</button>
                                <button id="more-chat" class="btn ghost" on:click=move |_| { phone_more.set(false); toggle(Panel::Chat) }>
                                    <Icon name="chat" small=true/>"Chat"
                                    <span class="badge" hidden=move || ui.chat_unread.get() == 0>{unread}</span></button>
                            </div>
                        </Show>
                        <button id="dock-more" class="dock-btn" aria-expanded=move || if phone_more.get() { "true" } else { "false" }
                            on:click=move |_| phone_more.update(|o| *o = !*o)>"..."
                            <span class="badge dock-badge" id="more-unread" hidden=move || ui.chat_unread.get() == 0>{unread}</span></button>
                        <span class="dock-label">"More"</span>
                    </div>
                    <Show when=producer>
                        <span class="dock-sep" aria-hidden="true"></span>
                        <div class="dock-item">
                            <button id="take-start" class="take-btn start" hidden=can_stop disabled=move || !can_start()
                                on:click=move |_| producer_request(ui, Request::StartTake, false)>"Start take"</button>
                            <button id="take-stop" class="take-btn stop" hidden=move || !can_stop() disabled=move || !can_stop()
                                on:click=move |_| producer_request(ui, Request::StopTake, false)>
                                {move || format!("Stop {}", take_label(&ui.take.get()).to_lowercase())}</button>
                            <span class="dock-label">{move || if can_stop() { "Stops it for everyone" } else { "Every machine starts its tracks" }}</span>
                        </div>
                        <super::marks::MarkButton ui=ui/>
                    </Show>
                </div>
                <div class="dock-side end">
                    <super::leaveask::LeaveButton ui=ui/>
                </div>
            </footer>
        </div>
    }
}

#[component]
pub(super) fn App() -> impl IntoView {
    let origin = window().location().origin().unwrap_or_default();
    // A call link: `./v/<version>/#<host-id>.<call-secret>` (the fragment never
    // reaches a server). Then signal through this origin's rendezvous.
    let hash = window().location().hash().unwrap_or_default();
    let link = CallLink::parse_fragment(&hash).ok();
    // A link code (`#link.<host-id>.<secret>`) opens the page that links
    // this browser to a person, not a call; a contact code
    // (`#contact.<host-id>.<secret>`) says to paste it into the app.
    let link_page = hash.starts_with("#link.") || hash.starts_with("#contact.");
    // A LAN page's fragment carries the room's call secret.
    let lan_secret = hash
        .strip_prefix("#lan.")
        .filter(|s| castcorder_link::CallSecret::parse(s).is_ok())
        .map(str::to_string);
    if !link_page {
        super::person::auto_link();
    }
    let bad_link = hash.len() > 1 && link.is_none() && !link_page && lan_secret.is_none();
    // A LAN or host machine page joins the room its `?room=` names.
    let room_param = query_param("room").unwrap_or_default();
    let default_signal = if link.is_some() {
        format!("{}/ws", origin.replacen("http", "ws", 1))
    } else if room_param.is_empty() {
        format!("{origin}/offer")
    } else {
        format!(
            "{origin}/offer?room={}",
            String::from(js_sys::encode_uri_component(&room_param))
        )
    };
    LINK.with(|l| *l.borrow_mut() = link);
    LAN_SECRET.with(|l| *l.borrow_mut() = lan_secret);
    let ui = Ui {
        name: RwSignal::new(query_param("name").or_else(stored_name).unwrap_or_default()),
        signal_url: RwSignal::new(query_param("signal").unwrap_or(default_signal)),
        joined: RwSignal::new(false),
        connection: RwSignal::new("idle".into()),
        participant: RwSignal::new(String::new()),
        recording: RwSignal::new("idle".into()),
        level: RwSignal::new(0.0),
        tracks: RwSignal::new(Vec::new()),
        tracks_json: RwSignal::new(String::new()),
        inbound_json: RwSignal::new("[]".into()),
        errors: RwSignal::new(Vec::new()),
        warning: RwSignal::new(String::new()),
        notes: RwSignal::new(Vec::new()),
        join_note: RwSignal::new(String::new()),
        join_retry: RwSignal::new(false),
        password: RwSignal::new(String::new()),
        role: RwSignal::new(Role::default()),
        room: RwSignal::new(None),
        call_ref: RwSignal::new(None),
        calls: RwSignal::new(Vec::new()),
        room_name: RwSignal::new(room_param.clone()),
        room_title: RwSignal::new(String::new()),
        ended_unseen: RwSignal::new(None),
        take: RwSignal::new(String::new()),
        disk: RwSignal::new(Vec::new()),
        take_started_us: RwSignal::new(None),
        elapsed: RwSignal::new(String::new()),
        persons: RwSignal::new(Vec::new()),
        contact_offer: RwSignal::new(None),
        transcript: RwSignal::new(Vec::new()),
        transcript_drafts: RwSignal::new(Vec::new()),
        transcript_query: RwSignal::new(String::new()),
        transcript_on: RwSignal::new(false),
        chat: RwSignal::new(Vec::new()),
        chat_pending: RwSignal::new(Vec::new()),
        marks: RwSignal::new(Default::default()),
        new_mark: RwSignal::new(None),
        chat_unread: RwSignal::new(0),
        chat_toast: RwSignal::new(None),
        chat_draft: RwSignal::new(String::new()),
        chat_error: RwSignal::new(String::new()),
        producer_result: RwSignal::new(String::new()),
        refused: RwSignal::new(None),
        debug_result: RwSignal::new(String::new()),
        // `?camera=off` joins with the camera off.
        camera: RwSignal::new(query_param("camera").as_deref() != Some("off")),
        camera_state: RwSignal::new(String::new()),
        video_rec: RwSignal::new(String::new()),
        profile_warnings: RwSignal::new(Vec::new()),
        recorders: RwSignal::new(Vec::new()),
        relayed: RwSignal::new(Vec::new()),
        sources: RwSignal::new(Vec::new()),
        takes: RwSignal::new(None),
        progress: RwSignal::new(Default::default()),
        delivered: RwSignal::new(Default::default()),
        video_pending: RwSignal::new(Vec::new()),
        sync: RwSignal::new(String::new()),
        sync_left: RwSignal::new(0),
        sync_recordings: RwSignal::new(0),
        sync_info: RwSignal::new(Default::default()),
        sync_done: RwSignal::new(String::new()),
        muted: RwSignal::new(false),
        mute_tip: RwSignal::new(false),
        theme: RwSignal::new(stored_theme()),
        host_link: RwSignal::new(String::new()),
        panel: RwSignal::new(Panel::Auto),
        transcript_open: RwSignal::new(None),
        width: RwSignal::new(page_width()),
        self_view: RwSignal::new(true),
        levels: RwSignal::new(VecDeque::new()),
        devices: devices::DeviceUi::new(),
    };
    if bad_link {
        ui.warning
            .set("This call link is damaged: ask the host for it again.".into());
    }
    if LINK.with(|l| l.borrow().is_none()) {
        spawn_local(watch_host_link(ui));
    }
    if let Err(e) = start_worker(ui) {
        ui.error("worker", &e);
    }
    super::background::warn_before_unload(ui);
    devices::bind(ui);
    // Load the device key early: a key that cannot load is said before Join.
    spawn_local(async move {
        if let Err(e) = crate::identity::device().await {
            ui.error("device key", &e);
        }
    });
    // On the host machine the lobby starts with the name saved on the home.
    if home::is_local_page() && ui.name.get_untracked().trim().is_empty() {
        spawn_local(async move {
            if let Some(n) = person::host_person_name().await
                && ui.name.get_untracked().trim().is_empty()
            {
                ui.name.set(n);
            }
        });
    }
    // Page-wide listeners, installed once (never per join).
    let listen = |target: &web_sys::EventTarget, event: &str, f: Box<dyn FnMut()>| {
        let cb = Closure::<dyn FnMut()>::wrap(f);
        let _ = target.add_event_listener_with_callback(event, cb.as_ref().unchecked_ref());
        cb.forget();
    };
    if let Some(d) = window().document() {
        listen(&d, "click", Box::new(resume_audio));
        listen(&d, "visibilitychange", Box::new(move || on_wake(ui)));
        let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
            close_mute_tip_on(ui, &ev);
        });
        let _ = d.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }
    listen(&window(), "online", Box::new(move || on_wake(ui)));
    // Outside click and Escape close every popup and dialog (cast-3u9, cast-1ft).
    popups::register_flag("devices", "#devices-dialog", ui.devices.open);
    popups::install();
    super::marks::install_keys(ui);
    super::contact_offer::report_busy(ui);
    super::delegate::vouch_for_install();
    // The tab title and icon say "recording" too, for a guest in another tab.
    Effect::new(move |_| {
        let take = ui.take.get();
        // Not after Leave, though the others' take may go on.
        let rec = ui.joined.get() && take.starts_with("recording");
        if let Some(doc) = window().document() {
            doc.set_title(&if rec {
                format!("REC {} - Castcorder", take_label(&take).to_lowercase())
            } else {
                "Castcorder".into()
            });
            if let Some(icon) = doc.get_element_by_id("favicon") {
                let href = if rec {
                    "favicon-rec.svg"
                } else {
                    "favicon.svg"
                };
                let _ = icon.set_attribute("href", href);
            }
        }
    });

    view! {
        <div class="app">
            {if link_page {
                view! { <person::LinkPage ui=ui/> }.into_any()
            } else if home::is_home_page() {
                view! { <home::Home ui=ui/> }.into_any()
            } else {
                view! { <Lobby ui=ui/><Call ui=ui/> }.into_any()
            }}
        </div>
        <p hidden>
            // Debug: send StartTake whatever the role (the host must refuse a
            // non-producer on the control channel).
            <button id="debug-start-take" on:click=move |_| producer_request(ui, Request::StartTake, true)>"debug start take"</button>
            <code id="debug-result">{move || ui.debug_result.get()}</code>
        </p>
        <pre id="debug-tracks" hidden>{move || ui.tracks_json.get()}</pre>
        <pre id="debug-inbound" hidden>{move || ui.inbound_json.get()}</pre>
    }
}

/// Entry point of the UI binary.
pub fn main() {
    console_error_panic_hook::set_once();
    crate::logging::init("page");
    leptos::mount::mount_to_body(App);
    every(500, || flush_logs(false));
}
