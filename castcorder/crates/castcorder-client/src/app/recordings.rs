//! Where tracks are and whether they reached the host.
//!
//! - Producers: every take's tracks as the host reports them
//!   (`Event::Tracks`): "Take 1 - 12:34 - saved" and each person's delivery,
//!   the files folded below. The host machine's
//!   own page also gets the call's folder and an "Open recordings folder"
//!   button (`POST /folder/open`, guarded like `/native`); a producer on
//!   another device never learns the host's paths.
//! - Every guest: its own tracks from its outbox ("Your recordings"):
//!   recording, waiting to sync, uploading N%, delivered to host.

use std::collections::BTreeMap;

use castcorder_protocol::TrackState;

use super::view::Icon;
use super::*;
use crate::delivery::{Delivery, rows, track_state_label};

/// A machine-readable name for a host track state (`data-state`).
fn state_key(s: TrackState) -> &'static str {
    match s {
        TrackState::Recording => "recording",
        TrackState::Pending => "pending",
        TrackState::Receiving { .. } => "receiving",
        TrackState::Verified => "verified",
        TrackState::Aligned => "aligned",
        TrackState::Offline => "offline",
        TrackState::NoRoom => "no-room",
        TrackState::NotRecorded => "not-recorded",
    }
}

/// A machine-readable name for a local track's delivery (`data-state`).
fn delivery_key(d: Delivery) -> &'static str {
    match d {
        Delivery::Recording => "recording",
        Delivery::Waiting => "waiting",
        Delivery::Uploading(_) => "uploading",
        Delivery::Delivered => "delivered",
    }
}

/// Ask the host to open the call's folder in its file manager, or the tracks
/// of `take` to edit.
async fn open_folder(take: Option<u32>) -> Result<(), String> {
    let init = object();
    set(&init, "method", "POST");
    let headers = object();
    set(&headers, super::native::NATIVE_HEADER, "1");
    set(&init, "headers", headers);
    if let Some(take) = take {
        let body = serde_json::json!({ "take": take }).to_string();
        set(&init, "body", body.as_str());
    }
    let fetch = call(
        &window(),
        "fetch",
        &[&JsValue::from_str("/folder/open"), &init],
    )
    .map_err(|e| describe(&e))?;
    let resp = JsFuture::from(Promise::from(fetch))
        .await
        .map_err(|e| describe(&e))?;
    if get(&resp, "ok").is_truthy() {
        return Ok(());
    }
    let text = call(&resp, "text", &[]).map_err(|e| describe(&e))?;
    let text = JsFuture::from(Promise::from(text))
        .await
        .map_err(|e| describe(&e))?;
    Err(text.as_string().unwrap_or_default())
}

/// The producers' "Recordings" panel.
#[component]
pub(super) fn Recordings(ui: Ui) -> impl IntoView {
    let state = move || ui.takes.get();
    let folder = move || state().and_then(|s| s.folder);
    let takes = move || state().map(|s| s.takes).unwrap_or_default();
    let result = RwSignal::new(String::new());
    let open = move |take: Option<u32>| {
        spawn_local(async move {
            match open_folder(take).await {
                Ok(()) => result.set("opened".into()),
                Err(e) => result.set(e),
            }
        })
    };
    view! {
        <Show when=move || folder().is_some()>
            <p id="recordings-folder-row" class="small">
                <span>"Saved on this computer in " <code id="recordings-folder">{move || folder().unwrap_or_default()}</code></span>
                <button id="open-folder" class="btn" on:click=move |_| open(None)>"Open recordings folder"</button>
                <span id="open-folder-result">{move || result.get()}</span>
            </p>
        </Show>
        <Show when=move || state().is_some() && folder().is_none()>
            <p class="small muted">"Tracks are saved on the host's computer."</p>
        </Show>
        <Show when=move || state().is_some() && takes().is_empty()>
            <div class="empty">"No takes yet. Each take appears here with everyone's tracks as they reach the host."</div>
        </Show>
        // Newest first: "Take 3 - 12:34 - saved", then each person's delivery;
        // the files themselves are folded away (cast-n56.8).
        <ul id="recordings" class="list takes">
            <For each=move || { let mut t = takes(); t.reverse(); t } key=|t| format!("{:?}", t) let:t>
                {
                    let all = crate::takes::state(&t);
                    let people = crate::takes::people(&t);
                    view! {
                        <li class="take" data-take=t.take.0.to_string() data-state=all.key()
                            data-length=t.length_s.map(|s| s.to_string()).unwrap_or_default()>
                            <div class="take-head">
                                <span class="take-line" data-state=all.key()>{crate::takes::line(&t)}</span>
                                {(folder().is_some() && t.tracks.iter().any(|tr| tr.state == TrackState::Aligned)).then(|| {
                                    let n = t.take.0;
                                    view! {
                                        <button class="btn tiny open-take" title="One file per microphone, lined up with each other: drop them all into your editor at 0:00"
                                            on:click=move |_| open(Some(n))>"Open to edit"</button>
                                    }
                                })}
                            </div>
                            <ul class="take-people">
                                {people.into_iter().map(|p| view! {
                                    <li class="take-person" data-participant=p.name.clone() data-state=p.state.key()>
                                        <span class="take-person-name">{p.name.clone()}</span>
                                        <span class="disk-bar take-bar" role="progressbar" aria-valuemin="0" aria-valuemax="100"
                                            aria-valuenow=p.state.percent().to_string()>
                                            <span style=format!("width: {}%", p.state.percent())></span></span>
                                        <span class="take-person-state">{p.state.label()}</span>
                                    </li>
                                }).collect_view()}
                            </ul>
                            <details class="take-files">
                                <summary>{format!("Files ({})", t.dir)}</summary>
                                <ul class="list small">
                                    {t.tracks.into_iter().map(|tr| view! {
                                        <li class="track" data-participant=tr.participant.clone() data-file=tr.file.clone()
                                            data-state=state_key(tr.state)>
                                            {format!("{}: {} - {}", tr.participant,
                                                if !tr.file.is_empty() { tr.file.clone() } else { match tr.state {
                                                    TrackState::Recording => "(being recorded)",
                                                    TrackState::NotRecorded => "(no file)",
                                                    _ => "(nothing sent yet)",
                                                }.to_string() },
                                                track_state_label(tr.state))}
                                        </li>
                                    }).collect_view()}
                                </ul>
                            </details>
                        </li>
                    }
                }
            </For>
        </ul>
        <super::marks::MarkList ui=ui/>
    }
}

/// How often [`FromEarlierCalls`] asks while the panel is open.
const EARLIER_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// The host machine's Recordings panel: what earlier calls still owe, so the
/// host can ask someone who is right there. Nothing on any other device.
#[component]
pub(super) fn FromEarlierCalls(ui: Ui) -> impl IntoView {
    let rows: RwSignal<Vec<super::home::Earlier>> = RwSignal::new(Vec::new());
    let ask = move || {
        let Some(c) = ui.call_ref.get_untracked() else {
            return;
        };
        if ui.panel.get_untracked() != Panel::Recordings {
            return;
        }
        spawn_local(async move {
            match super::home::owed_from_earlier(&c.room, &c.call).await {
                Ok(now) => {
                    if rows.with_untracked(|r| *r != now) {
                        rows.set(now);
                    }
                }
                Err(e) => warn!(error = %e, "what earlier calls owe is not known"),
            }
        });
    };
    if super::home::is_local_page() {
        Effect::new(move |_| {
            ui.panel.track();
            ui.call_ref.track();
            ask();
        });
        if let Ok(handle) = set_interval_with_handle(ask, EARLIER_EVERY) {
            on_cleanup(move || handle.clear());
        }
    }
    view! {
        <Show when=move || rows.with(|r| !r.is_empty())>
            <h3>"Still to arrive from earlier calls"</h3>
            <p class="small muted">"Each arrives by itself while Castcorder, or the call page in the same browser as before, is open on that person's device."</p>
            <ul id="earlier-calls" class="list small">
                <For each=move || rows.get() key=|r| r.clone() let:r>
                    <li data-state=r.key>{format!("{}: {}", r.what, r.label)}</li>
                </For>
            </ul>
        </Show>
    }
}

/// "Take 3 saved" once a take stops (cast-n56.8): while its tracks are on
/// their way it says so, then it says saved and goes after a few seconds.
/// Producers follow every track of the take; anyone else, their own.
#[component]
pub(super) fn TakeToast(ui: Ui) -> impl IntoView {
    let stopped: RwSignal<Option<u32>> = RwSignal::new(None);
    let recording: StoredValue<Option<u32>> = StoredValue::new(None);
    Effect::new(move |_| {
        let t = ui.take.get();
        let now = t
            .strip_prefix("recording take ")
            .and_then(|r| r.split(' ').next())
            .and_then(|n| n.parse::<u32>().ok());
        match (now, recording.get_value()) {
            (Some(n), _) => {
                recording.set_value(Some(n));
                stopped.set(None);
            }
            (None, Some(n)) if t == "idle" => {
                recording.set_value(None);
                stopped.set(Some(n));
            }
            _ => {}
        }
    });
    let state = move || {
        let n = stopped.get()?;
        if ui.role.get().producer {
            let takes = ui.takes.get()?;
            let t = takes.takes.iter().find(|t| t.take.0 == n)?;
            Some((n, crate::takes::state(t)))
        } else {
            let prefix = format!("take{n:04}-");
            let left = ui.tracks.get().iter().any(|t| t.name.starts_with(&prefix));
            let there = ui
                .delivered
                .with(|d| d.iter().any(|t| t.starts_with(&prefix)));
            crate::takes::own(left, there).map(|s| (n, s))
        }
    };
    // Gone a few seconds after it says saved, or that the rest waits for
    // someone who is not here (the banner goes on saying so).
    Effect::new(move |_| {
        if let Some((n, crate::takes::Saved::Saved | crate::takes::Saved::Offline)) = state() {
            set_timeout(
                move || {
                    if stopped.get_untracked() == Some(n) {
                        stopped.set(None);
                    }
                },
                std::time::Duration::from_secs(6),
            );
        }
    });
    view! {
        <Show when=move || state().is_some()>
            <div id="take-toast" class="toast" role="status"
                data-take=move || state().map(|(n, _)| n.to_string()).unwrap_or_default()
                data-state=move || state().map(|(_, s)| s.key()).unwrap_or_default()>
                <Icon name="check" small=true/>
                <span>{move || state().map(|(n, s)| crate::takes::toast(n, s, ui.role.get().producer)).unwrap_or_default()}</span>
                <button class="btn tiny ghost" aria-label="Dismiss" on:click=move |_| stopped.set(None)>
                    <Icon name="x" small=true/></button>
            </div>
        </Show>
    }
}

/// This device's tracks and where each stands: the track list (audio), and
/// the video that waits for the host to pull it. Without the video a guest
/// read "delivered" on every line while their camera's file was still here.
pub(super) fn my_rows(ui: Ui) -> Vec<(String, Delivery)> {
    let mut listed: Vec<(String, bool)> = ui
        .tracks
        .get()
        .into_iter()
        .map(|t| (t.name, t.recording))
        .collect();
    listed.extend(ui.video_pending.get().into_iter().map(|n| (n, false)));
    let progress: BTreeMap<String, u8> = ui.progress.get();
    rows(&listed, &progress, &ui.delivered.get())
}

/// Every guest's own tracks and whether they reached the host.
#[component]
pub(super) fn YourRecordings(ui: Ui) -> impl IntoView {
    let list = move || my_rows(ui);
    let relayed = move || {
        ui.participant
            .get()
            .parse::<u64>()
            .is_ok_and(|me| ui.relayed.get().contains(&me))
    };
    let worded = move || {
        let rows = list();
        let names: Vec<&str> = rows.iter().map(|(n, _)| n.as_str()).collect();
        let words = crate::delivery::all_in_words(&names);
        rows.into_iter()
            .zip(words)
            .map(|((n, d), w)| (n, d, w))
            .collect::<Vec<_>>()
    };
    // A video track (or its timing) that has not reached the host while this
    // device's connection is relayed: the host will not pull it that way.
    let held = move |name: &str, d: Delivery| {
        relayed()
            && crate::delivery::is_video_item(name)
            && matches!(d, Delivery::Waiting | Delivery::Uploading(_))
    };
    let any_held = move || {
        relayed() && !ui.video_pending.get().is_empty() || list().iter().any(|(n, d)| held(n, *d))
    };
    view! {
        <h3>"Your recordings"</h3>
        <p id="video-relay-note" class="small warn-text" role="status" hidden=move || !any_held()
            data-video-pending=move || ui.video_pending.get().len().to_string() data-relayed=move || relayed().to_string()>
            "Your video is waiting: this connection goes through a relay server, and video is too large to send that way. "
            "It stays safe on this device and uploads by itself once your connection is direct. "
            "Your audio uploads as usual. Keep this page open, or come back to it in this same browser."
        </p>
        <p class="small muted">"Your recordings are saved in this browser first and sent to the host after each take; "
           "each is removed here once the host has it. Keep this page open (or come back to it "
           "in this same browser) until every recording says delivered."</p>
        <ul id="your-recordings" class="list small">
            <For each=worded key=|(n, d, words)| format!("{n}{d:?}{words}") let:row>
                <li data-name=row.0.clone() data-state=delivery_key(row.1)>
                    {
                        let (name, d, words) = row.clone();
                        move || if held(&name, d) {
                            format!("{words}: waiting for a direct connection")
                        } else {
                            format!("{words}: {}", d.label())
                        }
                    }
                </li>
            </For>
        </ul>
    }
}

/// The take recording now.
fn recording_now(ui: Ui) -> Option<u32> {
    ui.take_started_us.get()?;
    match super::with_engine(|e| e.status) {
        Some(TakeStatus::Recording { take, .. }) => Some(take.0),
        _ => None,
    }
}

/// The call view's banner while files are not yet with the host (David,
/// 2026-12-16): this device's own, and for a producer everyone else's,
/// in the main view rather than only in the Recordings panel.
#[component]
pub(super) fn SyncBanner(ui: Ui) -> impl IntoView {
    let mine = move || crate::syncbanner::mine(&my_rows(ui), recording_now(ui));
    let others = move || {
        if !ui.role.get().producer {
            return Vec::new();
        }
        let me = ui.name.get();
        ui.takes
            .get()
            .map(|s| crate::syncbanner::others(&s, me.trim(), recording_now(ui)))
            .unwrap_or_default()
    };
    let shown = move || mine().is_some() || !others().is_empty();
    view! {
        <div id="sync-banner" class="banner sync-banner" role="status" hidden=move || !shown()
            data-mine=move || mine().map(|(n, _)| n.to_string()).unwrap_or_default()
            data-others=move || others().len().to_string()>
            <Icon name="alert" small=true/>
            <span>
                <span id="sync-banner-mine" hidden=move || mine().is_none()>
                    {move || mine().map(|(n, p)| crate::syncbanner::mine_text(n, p)).unwrap_or_default()}</span>
                " "
                <span id="sync-banner-others" hidden=move || others().is_empty()>
                    {move || crate::syncbanner::others_text(&others())}</span>
            </span>
            <button id="sync-banner-show" class="btn" on:click=move |_| ui.panel.set(Panel::Recordings)>"Show files"</button>
        </div>
    }
}
