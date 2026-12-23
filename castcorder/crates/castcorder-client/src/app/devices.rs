//! Device selection (cast-94c): which microphone, camera and speakers this
//! browser profile uses, and the backup microphones it records beside the
//! main one.
//!
//! Each participant has one live source per kind and a set of recorded
//! sources (CONTEXT "Source"). Here the picked microphone is the live source
//! the others hear and also the main recorded source (`mic`); the picked
//! camera is the live video. Backup microphones are further recorded sources
//! (`mic-2`, `mic-3`, ...), never live: each is opened raw, like the main
//! microphone, and records through a worker of its own (`crate::worker`
//! named `backup`) into a track of its own, which the storage worker offers
//! like any other.
//!
//! Picks are remembered per browser profile in localStorage
//! (`castcorder.devices`: per kind its device id and name; a device whose id
//! changed is found again by name). With nothing picked the constraints are
//! exactly what they always were (the browser's default device), and a
//! picked device that is gone falls back to the default with a warning in
//! the log.
//!
//! Switching the microphone mid-call opens the new device first (a refused
//! one changes nothing), then swaps the audio sender's track (replaceTrack:
//! no renegotiation, mute kept). Mid-take the main track ends its segment
//! and continues in a new segment from the new device, as after a dropout,
//! so each segment holds one device's audio at one format with its own
//! timing metadata, and its sidecar names the device (`sourceLabel`).
//! Speakers apply to every participant's `<audio>` through setSinkId where
//! the browser has it.
//!
//! A backup that cannot be opened or recorded here (Firefox has no
//! MediaStreamTrackProcessor, a device may be busy) is kept in the list as
//! unavailable: a warning says what still works, and at each take start the
//! producers are told it cannot meet the recording profile
//! (`Request::ProfileUnmet`, `SourceAck` Unavailable). The take goes on.

use std::collections::BTreeMap;

use castcorder_protocol::{
    BackupSource, BackupState, DeviceName, ProfileIssue, SourceChange, SourceList,
};

use super::lifecycle::producer_request;

use super::*;
use crate::mutedtalk::MutedTalk;
use crate::session::source_track_name;
use castcorder_core::micsound::{Hearing, Sound};
use castcorder_core::spill::Spill;

const PREFS_KEY: &str = "castcorder.devices";

/// How many clock exchanges a new backup worker is given at once (later ones
/// reach it as they arrive).
const CLOCK_REPLAY: usize = 64;

/// How long Leave lets a backup worker close its last segment.
const BACKUP_CLOSE_MS: i32 = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Mic,
    Camera,
    Speakers,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Mic => "mic",
            Kind::Camera => "camera",
            Kind::Speakers => "speakers",
        }
    }

    fn browser_kind(self) -> &'static str {
        match self {
            Kind::Mic => "audioinput",
            Kind::Camera => "videoinput",
            Kind::Speakers => "audiooutput",
        }
    }
}

/// One device as the browser lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Device {
    pub id: String,
    pub label: String,
}

/// One backup microphone as the Devices dialog shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BackupRow {
    source: String,
    label: String,
    /// `opening`, `ready`, `starting`, `recording`, `removing` or
    /// `unavailable`.
    state: String,
    /// Why it cannot record (unavailable only).
    why: String,
}

/// The devices' reactive state (plain values only).
#[derive(Clone, Copy)]
pub(super) struct DeviceUi {
    mics: RwSignal<Vec<Device>>,
    cams: RwSignal<Vec<Device>>,
    outs: RwSignal<Vec<Device>>,
    /// The pick per kind: a device id, or empty for the system default.
    mic: RwSignal<String>,
    cam: RwSignal<String>,
    out: RwSignal<String>,
    /// The browser lists devices without names until one is allowed.
    unnamed: RwSignal<bool>,
    /// The Devices dialog is open.
    pub(super) open: RwSignal<bool>,
    backups: RwSignal<Vec<BackupRow>>,
    /// The live microphone's name, as opened.
    live_mic: RwSignal<String>,
    /// What the last switch or backup did, in words.
    status: RwSignal<String>,
    /// The latest peak of each recorded microphone, by source.
    levels: RwSignal<BTreeMap<String, f64>>,
    /// The recorded microphones that give no sound, by source.
    silent: RwSignal<Vec<String>>,
    /// The banner about them was dismissed (until that list changes).
    silent_dismissed: RwSignal<bool>,
    /// The recorded microphones that are too loud, by source.
    loud: RwSignal<Vec<String>>,
    /// The banner about them was dismissed (until a microphone changes: it
    /// comes and goes with how loud people talk).
    loud_dismissed: RwSignal<bool>,
    /// The sources recording now whose audio or video is not saved: this
    /// device has no room left.
    unsaved: RwSignal<std::collections::BTreeSet<String>>,
    /// That happened, and the banner was not dismissed.
    storage_full: RwSignal<bool>,
    /// The live microphone picks up the others from the speakers.
    spill: RwSignal<bool>,
    /// The banner about it was dismissed (until a microphone changes).
    spill_dismissed: RwSignal<bool>,
    /// This person talks while muted ([`crate::mutedtalk`]).
    muted_talk: RwSignal<bool>,
    /// Its banner was dismissed (until they unmute).
    muted_talk_dismissed: RwSignal<bool>,
}

impl DeviceUi {
    pub(super) fn new() -> Self {
        Self {
            mics: RwSignal::new(Vec::new()),
            cams: RwSignal::new(Vec::new()),
            outs: RwSignal::new(Vec::new()),
            mic: RwSignal::new(String::new()),
            cam: RwSignal::new(String::new()),
            out: RwSignal::new(String::new()),
            unnamed: RwSignal::new(false),
            open: RwSignal::new(false),
            backups: RwSignal::new(Vec::new()),
            live_mic: RwSignal::new(String::new()),
            levels: RwSignal::new(BTreeMap::new()),
            silent: RwSignal::new(Vec::new()),
            silent_dismissed: RwSignal::new(false),
            loud: RwSignal::new(Vec::new()),
            loud_dismissed: RwSignal::new(false),
            unsaved: RwSignal::new(Default::default()),
            storage_full: RwSignal::new(false),
            spill: RwSignal::new(false),
            spill_dismissed: RwSignal::new(false),
            muted_talk: RwSignal::new(false),
            muted_talk_dismissed: RwSignal::new(false),
            status: RwSignal::new(String::new()),
        }
    }

    /// The live microphone as opened (its name).
    pub(super) fn set_live_mic(&self, label: String) {
        self.live_mic.set(label);
    }

    fn list(&self, kind: Kind) -> RwSignal<Vec<Device>> {
        match kind {
            Kind::Mic => self.mics,
            Kind::Camera => self.cams,
            Kind::Speakers => self.outs,
        }
    }

    fn pick(&self, kind: Kind) -> RwSignal<String> {
        match kind {
            Kind::Mic => self.mic,
            Kind::Camera => self.cam,
            Kind::Speakers => self.out,
        }
    }
}

// ---- Remembered picks ----

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

fn prefs() -> JsValue {
    storage()
        .and_then(|s| s.get_item(PREFS_KEY).ok().flatten())
        .and_then(|t| js_sys::JSON::parse(&t).ok())
        .filter(JsValue::is_object)
        .unwrap_or_else(object)
}

/// The remembered pick of `kind`: its device id and name.
fn saved(kind: Kind) -> Option<Device> {
    let p = get(&prefs(), kind.key());
    let id = string(&p, "id");
    (!id.is_empty()).then(|| Device {
        id,
        label: string(&p, "label"),
    })
}

fn save(kind: Kind, device: Option<&Device>) {
    let p = prefs();
    match device {
        Some(d) => {
            let o = object();
            set(&o, "id", d.id.as_str());
            set(&o, "label", d.label.as_str());
            set(&p, kind.key(), o);
        }
        None => {
            let _ = Reflect::delete_property(
                p.unchecked_ref::<js_sys::Object>(),
                &JsValue::from_str(kind.key()),
            );
        }
    }
    if let Some(s) = storage() {
        let _ = s.set_item(PREFS_KEY, &stringify(&p));
    }
}

/// The device id to open for `kind`, if one is picked (none: the default).
pub(super) fn picked(kind: Kind) -> Option<String> {
    saved(kind).map(|d| d.id)
}

/// `{exact: id}`: a deviceId constraint.
pub(super) fn exact(id: &str) -> JsValue {
    let o = object();
    set(&o, "exact", id);
    o
}

/// The picked device is not there (unplugged, or its id changed).
pub(super) fn device_gone(e: &JsValue) -> bool {
    matches!(
        string(e, "name").as_str(),
        "OverconstrainedError" | "NotFoundError"
    )
}

// ---- Listing ----

/// List the devices again (at start, on `devicechange`, when the dialog
/// opens, after a join) and match the remembered picks against them.
pub(super) async fn refresh(ui: Ui) {
    let Ok(md) = window().navigator().media_devices() else {
        return;
    };
    let listed = match call(&md, "enumerateDevices", &[]) {
        Ok(p) => JsFuture::from(p.unchecked_into::<Promise>()).await,
        Err(e) => Err(e),
    };
    let listed = match listed {
        Ok(l) => l,
        Err(e) => {
            warn!(error = %describe(&e), "devices not listed");
            return;
        }
    };
    let mut lists: BTreeMap<&str, Vec<Device>> = BTreeMap::new();
    let mut unnamed = false;
    for d in Array::from(&listed).iter() {
        let id = string(&d, "deviceId");
        let label = string(&d, "label");
        if label.is_empty() {
            unnamed = true;
        }
        // Chromium's "default" and "communications" entries repeat a real
        // device: the "System default" choice stands for them.
        if id.is_empty() || id == "default" || id == "communications" {
            continue;
        }
        lists
            .entry(kind_of(&string(&d, "kind")))
            .or_default()
            .push(Device { id, label });
    }
    let d = ui.devices;
    d.unnamed.set(unnamed);
    for kind in [Kind::Mic, Kind::Camera, Kind::Speakers] {
        let mut list = lists.remove(kind.browser_kind()).unwrap_or_default();
        let pick = match saved(kind) {
            Some(s) if list.iter().any(|x| x.id == s.id) => s.id,
            // Its id changed (a browser may do that): the same name.
            Some(s) if !s.label.is_empty() && list.iter().any(|x| x.label == s.label) => {
                let x = list
                    .iter()
                    .find(|x| x.label == s.label)
                    .cloned()
                    .unwrap_or_default();
                save(kind, Some(&x));
                x.id
            }
            // Not listed: the browser names no device until one is allowed
            // (Firefox after a reload), or it is unplugged. It stays picked
            // (a join falls back to the default if it is really gone).
            Some(s) => {
                let label = if unnamed {
                    s.label.clone()
                } else {
                    format!("{} (not connected)", s.label)
                };
                list.push(Device {
                    id: s.id.clone(),
                    label,
                });
                s.id
            }
            None => String::new(),
        };
        if d.list(kind).get_untracked() != list {
            d.list(kind).set(list);
        }
        d.pick(kind).set(pick);
    }
}

fn kind_of(browser_kind: &str) -> &'static str {
    match browser_kind {
        "audioinput" => "audioinput",
        "videoinput" => "videoinput",
        "audiooutput" => "audiooutput",
        _ => "",
    }
}

/// List the devices now and whenever they change.
pub(super) fn init(ui: Ui) {
    spawn_local(refresh(ui));
    if let Ok(md) = window().navigator().media_devices() {
        let cb = Closure::<dyn FnMut()>::new(move || spawn_local(refresh(ui)));
        let _ = md.add_event_listener_with_callback("devicechange", cb.as_ref().unchecked_ref());
        cb.forget();
    }
}

/// The lobby's "Show device names": the browser names devices only once one
/// is allowed, so open the microphone (and camera) for a moment.
async fn allow(ui: Ui) {
    let Ok(md) = window().navigator().media_devices() else {
        return;
    };
    let c = MediaStreamConstraints::new();
    c.set_audio(&JsValue::TRUE);
    c.set_video(&JsValue::TRUE);
    let mut r = match md.get_user_media_with_constraints(&c) {
        Ok(p) => JsFuture::from(p).await,
        Err(e) => Err(e),
    };
    if r.is_err() {
        // No camera, or it was refused: the microphone alone.
        c.set_video(&JsValue::FALSE);
        r = match md.get_user_media_with_constraints(&c) {
            Ok(p) => JsFuture::from(p).await,
            Err(e) => Err(e),
        };
    }
    match r {
        Ok(s) => stop_tracks(&[Some(s.unchecked_into())], &[]),
        Err(e) => ui
            .devices
            .status
            .set(format!("Devices not allowed ({})", describe(&e))),
    }
    refresh(ui).await;
}

// ---- Picking ----

/// The person picked `id` (empty: the system default) for `kind`: remember
/// it and, in a call, use it now.
fn pick(ui: Ui, kind: Kind, id: String) {
    let d = ui.devices;
    let device = d
        .list(kind)
        .get_untracked()
        .into_iter()
        .find(|x| x.id == id);
    save(kind, device.as_ref());
    d.pick(kind).set(id);
    info!(kind = kind.key(), device = %device.as_ref().map(|x| x.label.as_str()).unwrap_or("system default"), "device picked");
    if !ui.joined.get_untracked() {
        // The lobby's device test follows the pick.
        if kind != Kind::Speakers {
            super::lobby::restart(ui);
        }
        return;
    }
    let epoch = join_epoch();
    match kind {
        Kind::Mic => spawn_local(switch_mic(ui, epoch)),
        Kind::Camera => {
            if ui.camera.get_untracked() {
                // The camera's recording (if any) ends with the old camera.
                stop_video();
                spawn_local(camera_on(ui, epoch));
            }
        }
        Kind::Speakers => apply_sinks(),
    }
}

/// Switch the live microphone (and the main recorded source) to the picked
/// device: see the module docs.
async fn switch_mic(ui: Ui, epoch: u32) {
    let d = ui.devices;
    // A capture path still being chosen (at join, or after a reopen) is
    // left to finish: switching under it would leave neither recording.
    let mut waited = 0;
    while with_engine(|e| e.capture.is_none() && e.raw.is_some()) && waited < 20_000 {
        crate::mailbox::sleep_ms(100).await;
        waited += 100;
        if stale(epoch) {
            return;
        }
    }
    if with_engine(|e| std::mem::replace(&mut e.restarting, true)) {
        d.status
            .set("The microphone is busy reopening; pick it again in a moment.".into());
        return;
    }
    let (raw, live) = match open_media().await {
        Ok((raw, live)) if stale(epoch) => {
            stop_tracks(&[Some(raw), Some(live)], &[]);
            return;
        }
        Ok(x) => x,
        Err(e) => {
            warn!(error = %describe(&e), "microphone switch refused; keeping the current one");
            d.status.set(format!(
                "That microphone could not be opened ({}); still using {}.",
                describe(&e),
                d.live_mic.get_untracked()
            ));
            with_engine(|e| e.restarting = false);
            return;
        }
    };
    phone::watch(ui, &raw, epoch);
    let label = first_audio(&raw).map(|t| t.label()).unwrap_or_default();
    let (ctx, take, old_raw, old_live, sources, audio, worklet) = with_engine(|e| {
        e.capture = None;
        (
            e.ctx.clone(),
            e.recording.take(),
            e.raw.replace(handle(&raw)),
            e.live.replace(handle(&live)),
            std::mem::take(&mut e.sources),
            e.audio.take(),
            e.worklet.take(),
        )
    });
    info!(call = %ctx.call, device = %ctx.device, recording = ?take, microphone = %label,
        "switching the microphone (a recording take continues in a new segment)");
    if take.is_some() {
        // This segment ends here; the next starts on the new device.
        flush_logs(false);
        post_worker(&worker_cmd("stop"), None);
    }
    post_worker(&worker_cmd("close-source"), None);
    if take.is_some() {
        // The worker may still be reading the old microphone's queued audio
        // for the segment just stopped: its capture stays open until then.
        stop_tracks(&[old_live], &[]);
        stop_tracks_after_drain(&[old_raw], sources);
    } else {
        stop_tracks(&[old_raw, old_live], &sources);
    }
    close_audio(audio, worklet);
    put_mic_on_sender();
    apply_mute(ui);
    d.live_mic.set(label.clone());
    forget_sound(ui, "mic");
    start_capture(ui, raw, epoch).await;
    if stale(epoch) {
        return;
    }
    if let Some(take) = take {
        let still = with_engine(|e| e.status)
            .is_some_and(|s| matches!(s, TakeStatus::Recording { take: t, .. } if t == take));
        if still && with_engine(|e| e.recording.is_none()) {
            start_mic_track(ui, take);
        }
    }
    with_engine(|e| e.restarting = false);
    d.status.set(format!("Microphone: {label}"));
    // A backup on that device would record it twice: the list says so.
    refresh_rows();
}

/// Put the live microphone's track on the call's audio sender.
fn put_mic_on_sender() {
    let (live, sender) = with_engine(|e| (e.live.as_ref().map(handle), e.audio_sender.clone()));
    if let (Some(live), Some(s)) = (live, sender)
        && let Some(t) = first_audio(&live)
    {
        quiet(call(&s, "replaceTrack", &[&t]), "replaceTrack");
    }
}

// ---- Speakers ----

/// The browser can route a media element's output (setSinkId).
pub(super) fn sink_supported() -> bool {
    get(
        &get(&get(&window(), "HTMLMediaElement"), "prototype"),
        "setSinkId",
    )
    .is_function()
}

/// Route `el` (a participant's `<audio>`) to the picked speakers.
pub(super) fn apply_sink(el: &JsValue) {
    if !sink_supported() {
        return;
    }
    let id = picked(Kind::Speakers).unwrap_or_default();
    if id.is_empty() && string(el, "sinkId").is_empty() {
        return;
    }
    quiet(
        call(el, "setSinkId", &[&JsValue::from_str(&id)]),
        "setSinkId",
    );
}

fn apply_sinks() {
    let Some(doc) = window().document() else {
        return;
    };
    if let Ok(list) = call(
        &doc,
        "querySelectorAll",
        &[&JsValue::from_str("#remote audio")],
    ) {
        for el in Array::from(&list).iter() {
            apply_sink(&el);
        }
    }
}

// ---- Backup microphones ----

/// One backup microphone: its device, worker and capture.
struct Backup {
    source: String,
    device: String,
    label: String,
    worker: Option<Worker>,
    ready: bool,
    stream: Option<MediaStream>,
    clones: Vec<MediaStreamTrack>,
    audio: Option<AudioContext>,
    worklet: Option<AudioWorkletNode>,
    /// The capture path, or why it cannot record here; None while opening.
    capture: Option<Result<&'static str, String>>,
    /// The take its worker records.
    recording: Option<TakeId>,
    /// Starting: the worker has not said `recording` yet.
    starting: bool,
    /// The take for which "cannot meet the profile" was reported.
    reported: Option<TakeId>,
    /// Removed while recording: it goes once its segment is closed.
    removing: bool,
}

thread_local! {
    static BACKUPS: RefCell<Vec<Backup>> = const { RefCell::new(Vec::new()) };
    /// The latest clock exchanges, replayed to a new backup worker.
    static CLOCK: RefCell<VecDeque<JsValue>> = const { RefCell::new(VecDeque::new()) };
    /// Whether each open microphone, by source, gives no sound or too much.
    /// The live microphone against what the page plays of the others.
    static SPILL: RefCell<Spill> = RefCell::new(Spill::default());
    static MUTED_TALK: RefCell<MutedTalk> = RefCell::new(MutedTalk::default());
    /// For what the meters' loop finds (set at init).
    static UI: Cell<Option<Ui>> = const { Cell::new(None) };
    static SOUND: RefCell<BTreeMap<String, Sound>> = const { RefCell::new(BTreeMap::new()) };
    /// The Devices dialog's signals, for the rows (set at init).
    static ROWS: Cell<Option<RwSignal<Vec<BackupRow>>>> = const { Cell::new(None) };
}

/// A level from one recorded microphone (`mic` is the live one): its meter
/// in the Devices dialog, and whether it gives no sound or too much. A change is
/// told here, and during a take to the producers through the host.
pub(super) fn heard(ui: Ui, source: &str, peak: f64) {
    ui.devices.levels.update(|l| {
        l.insert(source.to_string(), peak);
    });
    let now = js_sys::Date::now();
    if source == "mic" {
        spill_changed(ui, SPILL.with(|s| s.borrow_mut().recorded(peak, now)));
        let muted = ui.muted.get_untracked();
        let talk = MUTED_TALK.with(|m| m.borrow_mut().heard(peak, muted, now));
        if talk != ui.devices.muted_talk.get_untracked() {
            ui.devices.muted_talk.set(talk);
        }
        if !muted && ui.devices.muted_talk_dismissed.get_untracked() {
            ui.devices.muted_talk_dismissed.set(false);
        }
    }
    let changed = SOUND.with(|s| {
        let mut s = s.borrow_mut();
        if !s.contains_key(source) {
            s.insert(source.to_string(), Sound::default());
        }
        s.get_mut(source).and_then(|x| x.push(peak, now))
    });
    match changed {
        Some(Hearing::Silent) => warn!(source, "a microphone gives no sound"),
        Some(Hearing::Loud) => warn!(source, "a microphone is too loud"),
        Some(Hearing::Fine) => info!(source, "a microphone gives sound as it should"),
        None => return,
    }
    sound_changed(ui);
    tell_host(source);
}

/// During a take, tell the host how the microphone `source` stands.
fn tell_host(source: &str) {
    let take = if source == "mic" {
        with_engine(|e| e.recording)
    } else {
        with_backup(source, |b| b.recording).flatten()
    };
    if let Some(take) = take {
        ack_source(take, source, SourceKind::Audio, mic_state(source));
    }
}

/// A track of `source` closed, or its audio is saved again: the next one is
/// saved until its worker says otherwise.
pub(super) fn saved_afresh(ui: Ui, source: &str) {
    if ui.devices.unsaved.with_untracked(|u| u.contains(source)) {
        ui.devices.unsaved.update(|u| {
            u.remove(source);
        });
    }
}

/// A worker's `saving`: whether what `source` records reaches this device's
/// storage. Told to the guest ([`StorageFull`]) and to the host.
pub(super) fn on_saving(ui: Ui, d: &JsValue) {
    let (source, saving) = (string(d, "source"), get(d, "saving").is_truthy());
    if saving {
        saved_afresh(ui, &source);
    } else {
        ui.devices.unsaved.update(|u| {
            u.insert(source.clone());
        });
        ui.devices.storage_full.set(true);
    }
    if source == "cam" {
        if let Some(take) = with_engine(|e| e.video_take) {
            ack_source(take, "cam", SourceKind::Video, SourceState::Lost);
        }
    } else {
        tell_host(&source);
    }
}

/// The banner for a device with no room left. It stays until dismissed: part
/// of the recording is missing, also once there is room again.
#[component]
pub(super) fn StorageFull(ui: Ui) -> impl IntoView {
    let d = ui.devices;
    let words = move || {
        crate::micwords::storage_text(
            d.unsaved.with(|u| !u.is_empty()),
            ui.take_started_us.get().is_some(),
        )
    };
    view! {
        <Show when=move || d.storage_full.get()>
            <div id="storage-full" class="banner" role="alert"><super::view::Icon name="alert" small=true/>
                <span><strong>{move || words().0}</strong>{move || words().1}</span>
                <button id="storage-full-dismiss" class="btn" on:click=move |_| d.storage_full.set(false)>"Dismiss"</button></div>
        </Show>
    }
}

/// The loudest of what the page plays of the others now (the tiles' meters).
pub(super) fn played(peak: f64) {
    let now = js_sys::Date::now();
    let changed = SPILL.with(|s| s.borrow_mut().played(peak, now));
    MUTED_TALK.with(|m| m.borrow_mut().played(peak, now));
    if let Some(ui) = UI.get() {
        spill_changed(ui, changed);
    }
}

/// The live microphone picks up the others now, or no longer does.
fn spill_changed(ui: Ui, changed: Option<bool>) {
    let Some(on) = changed else { return };
    if on {
        warn!("the microphone picks up the others from the speakers");
    } else {
        info!("the microphone no longer picks up the others");
    }
    ui.devices.spill.set(on);
    tell_host("mic");
}

/// The live microphone is another one or gone: listen afresh.
fn forget_spill(ui: Ui) {
    SPILL.with(|s| *s.borrow_mut() = Spill::default());
    ui.devices.spill.set(false);
    ui.devices.spill_dismissed.set(false);
}

/// How a microphone that records stands: silent, too loud, with the others in
/// it, or fine.
pub(super) fn mic_state(source: &str) -> SourceState {
    if UI
        .get()
        .is_some_and(|ui| ui.devices.unsaved.with_untracked(|u| u.contains(source)))
    {
        return SourceState::NotSaved;
    }
    match SOUND.with(|s| s.borrow().get(source).map(Sound::hearing)) {
        Some(Hearing::Silent) => SourceState::Silent,
        Some(Hearing::Loud) => SourceState::Clipping,
        _ if source == "mic" && SPILL.with(|s| s.borrow().is_spilling()) => SourceState::Spill,
        _ => SourceState::Recording,
    }
}

/// `source` was opened anew or is gone: its sound is measured afresh.
fn forget_sound(ui: Ui, source: &str) {
    SOUND.with(|s| s.borrow_mut().remove(source));
    if source == "mic" {
        forget_spill(ui);
    }
    ui.devices.loud_dismissed.set(false);
    ui.devices.levels.update(|l| {
        l.remove(source);
    });
    sound_changed(ui);
}

/// Tell the banners which microphones are silent or too loud now.
fn sound_changed(ui: Ui) {
    let which = |is: Hearing| -> Vec<String> {
        SOUND.with(|s| {
            s.borrow()
                .iter()
                .filter(|(_, x)| x.hearing() == is)
                .map(|(k, _)| k.clone())
                .collect()
        })
    };
    let loud = which(Hearing::Loud);
    if loud != ui.devices.loud.get_untracked() {
        ui.devices.loud.set(loud);
    }
    let silent = which(Hearing::Silent);
    if silent != ui.devices.silent.get_untracked() {
        ui.devices.silent.set(silent);
        ui.devices.silent_dismissed.set(false);
    }
}

/// The banner for a microphone that gives no sound (nothing else in the call
/// says so: its track records, and nobody hears it).
#[component]
pub(super) fn SilentMic(ui: Ui) -> impl IntoView {
    let d = ui.devices;
    let shown = move || {
        if d.silent_dismissed.get() {
            return None;
        }
        let labels = mic_names(d, &d.silent.get());
        crate::micwords::silent_text(&labels, ui.take_started_us.get().is_some())
    };
    move || {
        shown().map(|(head, more)| view! {
            <div id="silent-mic" class="banner" role="alert"><super::view::Icon name="alert" small=true/>
                <span><strong>{head}</strong>{more}</span>
                <Show when=move || !d.open.get()>
                    <button id="silent-mic-devices" class="btn" on:click=move |_| toggle_dialog(ui)>"Devices"</button>
                </Show>
                <button id="silent-mic-dismiss" class="btn" on:click=move |_| d.silent_dismissed.set(true)>"Dismiss"</button></div>
        })
    }
}

/// The banner for a microphone that is too loud: whoever talks into it hears
/// nothing wrong, and by the time an editor does it cannot be repaired.
#[component]
pub(super) fn LoudMic(ui: Ui) -> impl IntoView {
    let d = ui.devices;
    let shown = move || {
        (!d.loud_dismissed.get())
            .then(|| crate::micwords::loud_text(&mic_names(d, &d.loud.get())))
            .flatten()
    };
    move || {
        shown().map(|(head, more)| view! {
            <div id="loud-mic" class="banner" role="alert"><super::view::Icon name="alert" small=true/>
                <span><strong>{head}</strong>{more}</span>
                <button id="loud-mic-dismiss" class="btn" on:click=move |_| d.loud_dismissed.set(true)>"Dismiss"</button></div>
        })
    }
}

/// The banner for a microphone that records the others from the speakers: the
/// call cancels that echo, so nobody hears it before the edit.
#[component]
pub(super) fn SpillMic(ui: Ui) -> impl IntoView {
    let d = ui.devices;
    move || {
        (d.spill.get() && !d.spill_dismissed.get()).then(|| {
            let (head, more) = crate::micwords::spill_text(ui.take_started_us.get().is_some());
            view! {
                <div id="spill-mic" class="banner" role="alert"><super::view::Icon name="alert" small=true/>
                    <span><strong>{head}</strong>{more}</span>
                    <button id="spill-mic-dismiss" class="btn" on:click=move |_| d.spill_dismissed.set(true)>"Dismiss"</button></div>
            }
        })
    }
}

/// The banner for someone who talks while muted.
#[component]
pub(super) fn MutedTalking(ui: Ui) -> impl IntoView {
    let d = ui.devices;
    move || {
        (d.muted_talk.get() && ui.muted.get() && !d.muted_talk_dismissed.get()).then(|| {
            let more = if ui.take_started_us.get().is_some() {
                " The others can't hear you. Your track still records what you say."
            } else {
                " The others can't hear you."
            };
            view! {
                <div id="muted-talking" class="banner" role="alert"><super::view::Icon name="alert" small=true/>
                    <span><strong>"You're muted."</strong>{more}</span>
                    <button id="muted-talking-unmute" class="btn" on:click=move |_| super::media::toggle_mute(ui)>"Unmute"</button>
                    <button id="muted-talking-dismiss" class="btn" on:click=move |_| d.muted_talk_dismissed.set(true)>"Dismiss"</button></div>
            }
        })
    }
}

/// The names of the open microphones `sources`, as people know them.
fn mic_names(d: DeviceUi, sources: &[String]) -> Vec<String> {
    sources
        .iter()
        .map(|s| {
            let label = if s == "mic" {
                d.live_mic.get()
            } else {
                let rows = d.backups.get();
                rows.iter()
                    .find(|r| &r.source == s)
                    .map(|r| r.label.clone())
                    .unwrap_or_default()
            };
            if label.is_empty() {
                "your microphone".to_string()
            } else {
                label
            }
        })
        .collect()
}

/// One recorded microphone's level in the Devices dialog.
fn meter(ui: Ui, source: String) -> impl IntoView {
    let level = move || {
        let peak = ui.devices.levels.with(|l| l.get(&source).copied());
        (crate::levels::norm_db(peak.unwrap_or(0.0)) * 100.0).round() as u32
    };
    let width = level.clone();
    view! {
        <div class="mic-meter dev-meter" role="meter" aria-label="Level" aria-valuemin="0" aria-valuemax="100"
            aria-valuenow=move || level().to_string()>
            <span style:width=move || format!("{}%", width())></span>
        </div>
    }
}

fn with_backup<R>(source: &str, f: impl FnOnce(&mut Backup) -> R) -> Option<R> {
    BACKUPS.with(|b| {
        b.borrow_mut()
            .iter_mut()
            .find(|x| x.source == source)
            .map(f)
    })
}

pub(super) fn backup_worker(source: &str) -> Option<Worker> {
    with_backup(source, |b| b.worker.clone()).flatten()
}

pub(super) fn keep_clone(source: &str, t: &MediaStreamTrack) {
    if with_backup(source, |b| b.clones.push(handle(t))).is_none() {
        t.stop();
    }
}

pub(super) fn keep_audio(source: &str, ctx: &AudioContext, node: Option<AudioWorkletNode>) {
    with_backup(source, |b| {
        b.audio = Some(ctx.clone());
        if node.is_some() {
            b.worklet = node;
        }
    });
}

/// One clock exchange (called inside the engine: touches no engine state):
/// every backup worker gets it, and new ones get the latest at once.
pub(super) fn clock_sample(o: &JsValue) {
    CLOCK.with(|c| {
        let mut c = c.borrow_mut();
        c.push_back(o.clone());
        while c.len() > CLOCK_REPLAY {
            c.pop_front();
        }
    });
    BACKUPS.with(|b| {
        for w in b.borrow().iter().filter_map(|x| x.worker.as_ref()) {
            let _ = w.post_message(o);
        }
    });
}

/// The dialog's rows from the backups as they stand.
fn refresh_rows() {
    let Some(rows) = ROWS.get() else {
        return;
    };
    let list = BACKUPS.with(|b| {
        b.borrow()
            .iter()
            .map(|x| {
                let (state, why) = match &x.capture {
                    None => ("opening", String::new()),
                    Some(Err(why)) => ("unavailable", why.clone()),
                    Some(Ok(_)) if x.removing => ("removing", String::new()),
                    Some(Ok(_)) if x.starting => ("starting", String::new()),
                    Some(Ok(_)) if x.recording.is_some() => ("recording", String::new()),
                    Some(Ok(_)) => ("ready", String::new()),
                };
                BackupRow {
                    source: x.source.clone(),
                    label: x.label.clone(),
                    state: state.into(),
                    why,
                }
            })
            .collect::<Vec<_>>()
    });
    rows.set(list);
}

/// The next free backup source id: `mic-2`, `mic-3`, ...
fn next_source() -> String {
    BACKUPS.with(|b| {
        let b = b.borrow();
        (2..)
            .map(|n| format!("mic-{n}"))
            .find(|s| !b.iter().any(|x| &x.source == s))
            .expect("a free source id")
    })
}

/// Add `device` as a backup microphone: its worker, the device opened raw,
/// a capture path; mid-take it records at once.
async fn add_backup(ui: Ui, device: String) {
    let epoch = join_epoch();
    let d = ui.devices;
    if !ui.joined.get_untracked() || device.is_empty() {
        return;
    }
    if BACKUPS.with(|b| b.borrow().iter().any(|x| x.device == device)) {
        return;
    }
    let label = d
        .mics
        .get_untracked()
        .into_iter()
        .find(|x| x.id == device)
        .map(|x| x.label)
        .unwrap_or_default();
    let source = next_source();
    let opts = WorkerOptions::new();
    opts.set_name("backup");
    let worker = match Worker::new_with_options("./worker_loader.js", &opts) {
        Ok(w) => w,
        Err(e) => {
            d.status
                .set(format!("No backup microphone: {}", describe(&e)));
            return;
        }
    };
    handle_worker_errors(&worker, "backup");
    let src = source.clone();
    let onmsg = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        on_backup_message(ui, &src, &e.data());
    });
    worker.set_onmessage(Some(onmsg.as_ref().unchecked_ref()));
    onmsg.forget();
    info!(source = %source, microphone = %label, "adding a backup microphone");
    BACKUPS.with(|b| {
        b.borrow_mut().push(Backup {
            source: source.clone(),
            device: device.clone(),
            label: label.clone(),
            worker: Some(worker),
            ready: false,
            stream: None,
            clones: Vec::new(),
            audio: None,
            worklet: None,
            capture: None,
            recording: None,
            starting: false,
            reported: None,
            removing: false,
        })
    });
    refresh_rows();
    let mut waited = 0;
    while with_backup(&source, |b| !b.ready).unwrap_or(false) && waited < 10_000 {
        crate::mailbox::sleep_ms(50).await;
        waited += 50;
    }
    if stale(epoch) || with_backup(&source, |_| ()).is_none() {
        return;
    }
    if with_backup(&source, |b| !b.ready).unwrap_or(true) {
        unavailable(ui, &source, "its recorder did not start".into());
        return;
    }
    // Its timing metadata needs the host's clock from the first chunk.
    if let Some(w) = backup_worker(&source) {
        CLOCK.with(|c| {
            for o in c.borrow().iter() {
                let _ = w.post_message(o);
            }
        });
    }
    let stream = get_user_media(&raw_constraints(Some(&device)), None).await;
    if stale(epoch) || with_backup(&source, |_| ()).is_none() {
        if let Ok(s) = stream {
            stop_tracks(&[Some(s)], &[]);
        }
        return;
    }
    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            unavailable(
                ui,
                &source,
                format!("it could not be opened ({})", describe(&e)),
            );
            return;
        }
    };
    with_backup(&source, |b| b.stream = Some(handle(&stream)));
    let Some(track) = first_audio(&stream) else {
        unavailable(ui, &source, "it gave no audio track".into());
        return;
    };
    let r = capture_paths(ui, &To::Backup(source.clone()), &track, epoch).await;
    if stale(epoch) || with_backup(&source, |_| ()).is_none() {
        return;
    }
    match r {
        Ok(path) => {
            info!(source = %source, microphone = %label, capture_path = path, settings = %stringify(&track.get_settings()), "backup microphone ready");
            with_backup(&source, |b| b.capture = Some(Ok(path)));
            d.status.set(format!("Backup microphone added: {label}"));
            refresh_rows();
            if let Some(take) = with_engine(|e| e.recording) {
                start_backup(ui, &source, take);
            }
        }
        Err(why) => unavailable(ui, &source, why),
    }
}

/// This backup cannot record here: release it, keep it listed, say what
/// still works, and tell the producers if a take records.
fn unavailable(ui: Ui, source: &str, why: String) {
    let label = with_backup(source, |b| {
        b.capture = Some(Err(why.clone()));
        release(b);
        if let Some(w) = b.worker.take() {
            w.terminate();
        }
        b.label.clone()
    })
    .unwrap_or_default();
    warn!(source, microphone = %label, reason = %why, "backup microphone cannot record here");
    ui.warning.set(format!(
        "Backup microphone {label} cannot record in this browser ({why}). Your main microphone still records."
    ));
    ui.devices
        .status
        .set(format!("Backup microphone {label} cannot record here."));
    refresh_rows();
    if let Some(take) = with_engine(|e| e.recording) {
        report_unavailable(ui, source, take);
    }
}

/// Tell the producers (once per take) that this backup cannot record.
fn report_unavailable(ui: Ui, source: &str, take: TakeId) {
    let Some(Some(why)) = with_backup(source, |b| {
        if b.reported == Some(take) {
            return None;
        }
        b.reported = Some(take);
        match &b.capture {
            Some(Err(why)) => Some(format!("backup microphone {}: {why}", b.label)),
            _ => None,
        }
    }) else {
        return;
    };
    ack_source(take, source, SourceKind::Audio, SourceState::Unavailable);
    producer_request(
        ui,
        Request::ProfileUnmet(ProfileIssue {
            take,
            source: SourceId(source.into()),
            kind: SourceKind::Audio,
            reason: why,
        }),
        true,
    );
}

/// Stop a backup's tracks and audio graph (its worker stays).
fn release(b: &mut Backup) {
    stop_tracks(&[b.stream.take()], &std::mem::take(&mut b.clones));
    close_audio(b.audio.take(), b.worklet.take());
}

/// Start a backup's track for `take`.
fn start_backup(ui: Ui, source: &str, take: TakeId) {
    let Some(Some((worker, track))) = with_backup(source, |b| {
        if b.recording.is_some() || b.removing || !matches!(b.capture, Some(Ok(_))) {
            return None;
        }
        b.recording = Some(take);
        b.starting = true;
        let track = b.stream.as_ref().and_then(first_audio);
        b.worker.clone().map(|w| (w, track))
    }) else {
        return;
    };
    let name = source_track_name(take, js_sys::Date::now() as u64, source);
    info!(take = take.0, source, track = %name, "take started: recording backup microphone");
    let meta = track_meta(ui, take, source, track.as_ref());
    if let Err(e) = worker.post_message(&start_msg(&name, meta)) {
        warn!(error = %describe(&e), "backup start not posted");
    }
    refresh_rows();
}

/// A take started: every backup records it (one that cannot is reported).
pub(super) fn start_backups(ui: Ui, take: TakeId) {
    let sources: Vec<(String, bool)> = BACKUPS.with(|b| {
        b.borrow()
            .iter()
            .map(|x| (x.source.clone(), matches!(x.capture, Some(Err(_)))))
            .collect()
    });
    for (source, failed) in sources {
        if failed {
            report_unavailable(ui, &source, take);
        } else {
            start_backup(ui, &source, take);
        }
    }
}

/// The take stopped: every backup closes its track.
pub(super) fn stop_backups() {
    BACKUPS.with(|b| {
        for x in b.borrow().iter().filter(|x| x.recording.is_some()) {
            if let Some(w) = &x.worker {
                let _ = w.post_message(&worker_cmd("stop"));
            }
        }
    });
}

fn on_backup_message(ui: Ui, source: &str, d: &JsValue) {
    match string(d, "type").as_str() {
        "ready" => {
            with_backup(source, |b| b.ready = true);
        }
        "level" => heard(ui, source, num(d, "peak")),
        "source-ok" | "source-failed" => resolve_source(d),
        "saving" => on_saving(ui, d),
        "recording" => {
            let take = with_backup(source, |b| {
                b.starting = false;
                b.recording
            })
            .flatten();
            if let Some(take) = take {
                ack_source(take, source, SourceKind::Audio, mic_state(source));
            }
            refresh_rows();
        }
        "stopped" => {
            saved_afresh(ui, source);
            let removing = with_backup(source, |b| {
                b.recording = None;
                b.starting = false;
                b.removing
            })
            .unwrap_or(false);
            if removing {
                finish_remove(ui, source);
            }
            refresh_rows();
            // The storage worker offers the finished track (its own scan
            // after the take may have found this file still open).
            post_worker(&worker_cmd("list"), None);
            let (idle, ctx) =
                with_engine(|e| (e.recording.is_none() && e.rpc.is_some(), e.ctx.clone()));
            if idle {
                let msg = worker_cmd("outbox");
                set(&msg, "call", ctx.call.as_str());
                set(&msg, "legacy", ctx.host_scope.as_str());
                post_worker(&msg, None);
            }
        }
        "log-text" => {
            let msg = worker_cmd("log");
            set(&msg, "text", string(d, "text"));
            post_worker(&msg, None);
        }
        "error" => ui
            .errors
            .update(|v| v.push(format!("{source}: {}", string(d, "message")))),
        _ => {}
    }
}

/// Remove a backup: mid-take its segment is closed first.
fn remove_backup(ui: Ui, source: &str) {
    let recording = with_backup(source, |b| {
        ui.devices.status.set(format!(
            "Backup microphone removed: {}. What it recorded is kept.",
            b.label
        ));
        info!(source, microphone = %b.label, "removing a backup microphone");
        if b.recording.is_some() {
            b.removing = true;
            if let Some(w) = &b.worker {
                let _ = w.post_message(&worker_cmd("stop"));
            }
            true
        } else {
            false
        }
    })
    .unwrap_or(false);
    if !recording {
        finish_remove(ui, source);
    }
    refresh_rows();
}

fn finish_remove(ui: Ui, source: &str) {
    forget_sound(ui, source);
    let gone = BACKUPS.with(|b| {
        let mut b = b.borrow_mut();
        let i = b.iter().position(|x| x.source == source)?;
        Some(b.remove(i))
    });
    if let Some(mut b) = gone {
        if let Some(w) = b.worker.take() {
            let _ = w.post_message(&worker_cmd("close-source"));
            w.terminate();
        }
        release(&mut b);
    }
}

/// Leave: every backup closes its segment (given a moment) and goes.
pub(super) fn leave_backups(ui: Ui) {
    let all = BACKUPS.with(|b| std::mem::take(&mut *b.borrow_mut()));
    for mut b in all {
        release(&mut b);
        let Some(w) = b.worker.take() else {
            continue;
        };
        if b.recording.is_some() {
            let _ = w.post_message(&worker_cmd("stop"));
            let cb = Closure::once_into_js(move || w.terminate());
            let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.unchecked_ref(),
                BACKUP_CLOSE_MS,
            );
        } else {
            w.terminate();
        }
    }
    SOUND.with(|s| s.borrow_mut().clear());
    forget_spill(ui);
    ui.devices.loud_dismissed.set(false);
    ui.devices.levels.set(BTreeMap::new());
    sound_changed(ui);
    ui.devices.open.set(false);
    ui.devices.status.set(String::new());
    refresh_rows();
}

// ---- Views ----

/// A `<select>` of `kind`'s devices with "System default" first.
fn picker(ui: Ui, kind: Kind, id: &'static str) -> impl IntoView {
    let d = ui.devices;
    let list = d.list(kind);
    let current = d.pick(kind);
    view! {
        <select id=id on:change=move |ev| pick(ui, kind, event_target_value(&ev))>
            <option value="" selected=move || current.get().is_empty()>"System default"</option>
            <For each=move || list.get() key=|x| x.id.clone() let:x>
                {
                    let value = x.id.clone();
                    let sel = x.id.clone();
                    let label = if x.label.is_empty() { "(unnamed device)".to_string() } else { x.label.clone() };
                    view! { <option value=value selected=move || current.get() == sel>{label}</option> }
                }
            </For>
        </select>
    }
}

/// The lobby's device pickers, remembered for this browser profile.
#[component]
pub(super) fn LobbyDevices(ui: Ui) -> impl IntoView {
    view! {
        <div class="field">
            <label for="pick-mic">"Microphone"</label>
            {picker(ui, Kind::Mic, "pick-mic")}
        </div>
        <div class="field">
            <label for="pick-cam">"Camera"</label>
            {picker(ui, Kind::Camera, "pick-cam")}
        </div>
        <Show when=sink_supported>
            <div class="field">
                <label for="pick-out">"Speakers"</label>
                {picker(ui, Kind::Speakers, "pick-out")}
            </div>
        </Show>
    }
}

/// The lobby's offer to name the devices. Whether the browser names them is
/// known only after the lobby is drawn (Firefox does not until allowed), and
/// the lobby centres its form vertically, so a row appearing anywhere in it
/// would move the Join button from under a pointer about to click it
/// (cast-9n7: a fresh guest's Join landed on the form and was lost). The row
/// is therefore always laid out and only shown or hidden, below Join so a
/// browser that names its devices sees no gap above it.
#[component]
pub(super) fn LobbyAllowNames(ui: Ui) -> impl IntoView {
    let d = ui.devices;
    view! {
        <div class="row" style:visibility=move || if d.unnamed.get() { "visible" } else { "hidden" }>
            <button id="devices-allow" class="btn outline" on:click=move |_| spawn_local(allow(ui))>"Show device names"</button>
            <span class="small muted">"The browser names your devices once you allow them."</span>
        </div>
    }
}

/// The in-call Devices dialog: the live sources, the recorded sources and
/// backup microphones, and on the host machine its own microphone.
#[component]
pub(super) fn DevicesDialog(ui: Ui) -> impl IntoView {
    let d = ui.devices;
    let backup_pick = RwSignal::new(String::new());
    // Microphones that could be a backup: not the live one, not one already added.
    let candidates = move || {
        let live = d.mic.get();
        let used: Vec<String> =
            BACKUPS.with(|b| b.borrow().iter().map(|x| x.device.clone()).collect());
        let _ = d.backups.get();
        d.mics
            .get()
            .into_iter()
            .filter(|x| x.id != live && !used.contains(&x.id))
            .collect::<Vec<_>>()
    };
    let add = move |_| {
        let id = backup_pick.get_untracked();
        let id = if id.is_empty() {
            candidates()
                .first()
                .map(|x| x.id.clone())
                .unwrap_or_default()
        } else {
            id
        };
        backup_pick.set(String::new());
        spawn_local(add_backup(ui, id));
    };
    view! {
        <div id="devices-dialog" class="dialog" role="dialog" aria-label="Devices">
            <div class="dialog-head">
                <h2>"Devices"</h2>
                <button id="devices-close" class="btn tiny outline" aria-label="Close devices" on:click=move |_| d.open.set(false)>
                    <super::view::Icon name="x"/></button>
            </div>
            <div class="section">
                <span class="section-title">"Live: what the others hear and see"</span>
                <div class="field">
                    <label for="dev-mic">"Microphone"</label>
                    {picker(ui, Kind::Mic, "dev-mic")}
                </div>
                <div class="field">
                    <label for="dev-cam">"Camera"</label>
                    {picker(ui, Kind::Camera, "dev-cam")}
                </div>
                <Show when=sink_supported fallback=|| view! { <span class="small muted">"This browser plays the call on its default speakers."</span> }>
                    <div class="field">
                        <label for="dev-out">"Speakers"</label>
                        {picker(ui, Kind::Speakers, "dev-out")}
                    </div>
                </Show>
            </div>
            <div class="section">
                <span class="section-title">"Recorded on this computer"</span>
                <ul id="dev-recorded" class="list">
                    <li class="dev-row" class:rec=move || ui.take_started_us.get().is_some() data-source="mic" data-state="main">
                        <span class="dev-name">{move || { let l = d.live_mic.get(); if l.is_empty() { "Microphone".to_string() } else { l } }}</span>
                        <span class="small muted">"Main track (your live microphone)"</span>
                        {meter(ui, "mic".to_string())}
                    </li>
                    <For each=move || d.backups.get() key=|r| (r.source.clone(), r.state.clone()) let:r>
                        {
                            let source = r.source.clone();
                            let shown = match r.state.as_str() {
                                "opening" => "Opening".to_string(),
                                "ready" => "Records from the next take".to_string(),
                                "starting" => "Starting".to_string(),
                                "recording" => "Recording".to_string(),
                                "removing" => "Finishing its track".to_string(),
                                _ => format!("Cannot record here: {}", r.why),
                            };
                            view! {
                                <li class="dev-row" class:warn=r.state == "unavailable" class:rec=r.state == "recording" data-source=r.source.clone() data-state=r.state.clone()>
                                    <span class="dev-name">{r.label.clone()}</span>
                                    <span class="small muted">{format!("Backup: {shown}")}</span>
                                    {meter(ui, r.source.clone())}
                                    <button class="btn tiny outline dev-remove" disabled=r.state == "removing" on:click=move |_| remove_backup(ui, &source)>"Remove"</button>
                                </li>
                            }
                        }
                    </For>
                </ul>
                <div class="row dev-add" hidden=move || candidates().is_empty()>
                    <select id="dev-backup" aria-label="Backup microphone" on:change=move |ev| backup_pick.set(event_target_value(&ev))>
                        <For each=candidates key=|x| x.id.clone() let:x>
                            {
                                let value = x.id.clone();
                                let sel = x.id.clone();
                                view! { <option value=value selected=move || backup_pick.get() == sel>{x.label.clone()}</option> }
                            }
                        </For>
                    </select>
                    <button id="dev-backup-add" class="btn" disabled=move || candidates().is_empty() on:click=add>"Add backup microphone"</button>
                </div>
                <span class="small muted">"A backup microphone records its own track beside your main one; the others never hear it."</span>
            </div>
            <span id="dev-status" class="small muted" role="status">{move || d.status.get()}</span>
            <Show when=home::is_local_page>
                <native::NativeMic room=ui.room_name.get_untracked()/>
            </Show>
        </div>
    }
}

/// The dock's Devices button: open (listing the devices again) or close.
pub(super) fn toggle_dialog(ui: Ui) {
    let open = !ui.devices.open.get_untracked();
    ui.devices.open.set(open);
    if open {
        spawn_local(refresh(ui));
    }
}

/// Wire the dialog's rows (once, at start), and report this device's
/// sources to the host whenever they change while joined (cast-swn).
pub(super) fn bind(ui: Ui) {
    ROWS.set(Some(ui.devices.backups));
    UI.set(Some(ui));
    init(ui);
    Effect::new(move |_| {
        let list = sources(ui, true);
        if !ui.participant.get().is_empty() {
            report_sources(list);
        }
    });
}

// ---- Remote sources (cast-swn) ----

/// A People row's Devices fold (producers): `participant`'s microphone and
/// camera pickers and backup microphones as their device reports them; each
/// change is a request the host relays to that device. Nothing until the
/// device has reported.
pub(super) fn remote_sources(ui: Ui, participant: u64) -> impl IntoView {
    let theirs = move || {
        ui.sources
            .get()
            .into_iter()
            .find(|p| p.participant.0 == participant)
            .map(|p| p.sources)
    };
    let send = move |change: SourceChange| {
        producer_request(
            ui,
            Request::ChangeSource {
                participant: ParticipantId(participant),
                change,
            },
            false,
        )
    };
    let options = move |list: Vec<DeviceName>, current: String| {
        list.into_iter()
            .map(|x| {
                let label = if x.label.is_empty() {
                    "(unnamed device)".to_string()
                } else {
                    x.label
                };
                let selected = x.id == current;
                view! { <option value=x.id selected=selected>{label}</option> }
            })
            .collect_view()
    };
    let summary = move || {
        theirs().map(|s| {
            let backups = s.backups.len();
            format!(
                "{}{}",
                if s.live_mic.is_empty() {
                    "Microphone".to_string()
                } else {
                    s.live_mic.clone()
                },
                match backups {
                    0 => String::new(),
                    1 => ", 1 backup".into(),
                    n => format!(", {n} backups"),
                }
            )
        })
    };
    view! {
        <Show when=move || theirs().is_some()>
            <details class="fold psources" data-participant=participant.to_string()>
                <summary><span>"Devices"</span><span class="small muted">{summary}</span></summary>
                <div class="fold-body">
                    <label class="small">"Microphone"
                        <select class="remote-mic" on:change=move |ev| send(SourceChange::Mic(event_target_value(&ev)))>
                            {move || theirs().map(|s| view! {
                                <option value="" selected=s.mic.is_empty()>"System default"</option>
                                {options(s.mics, s.mic)}
                            })}
                        </select>
                    </label>
                    <label class="small">"Camera"
                        <select class="remote-camera" on:change=move |ev| send(SourceChange::Camera(event_target_value(&ev)))>
                            {move || theirs().map(|s| view! {
                                <option value="" selected=s.camera.is_empty()>"System default"</option>
                                {options(s.cameras, s.camera)}
                            })}
                        </select>
                    </label>
                    <ul class="list remote-backups">
                        {move || theirs().map(|s| s.backups.into_iter().map(|b| {
                            let source = b.source.clone();
                            let state = match b.state {
                                BackupState::Opening => "opening",
                                BackupState::Ready => "ready",
                                BackupState::Starting => "starting",
                                BackupState::Recording => "recording",
                                BackupState::Unavailable => "unavailable",
                            };
                            let words = if b.why.is_empty() { state.to_string() } else { format!("{state}: {}", b.why) };
                            view! {
                                <li class="remote-backup" data-source=b.source.clone() data-state=state>
                                    <span>{b.label}</span>" "<span class="small muted">{words}</span>
                                    <button class="btn tiny ghost remove-remote-backup"
                                        on:click=move |_| send(SourceChange::RemoveBackup(source.clone()))>"Remove"</button>
                                </li>
                            }
                        }).collect_view())}
                    </ul>
                    <label class="small">"Backup microphone"
                        <select class="add-remote-backup" on:change=move |ev| {
                            let id = event_target_value(&ev);
                            if !id.is_empty() {
                                send(SourceChange::AddBackup(id));
                            }
                        }>
                            {move || theirs().map(|s| {
                                let taken: Vec<String> = s.backups.iter().map(|b| b.label.clone()).collect();
                                let free: Vec<DeviceName> = s.mics.into_iter()
                                    .filter(|m| m.id != s.mic && !taken.contains(&m.label))
                                    .collect();
                                view! {
                                    <option value="" selected=true>"Add a backup..."</option>
                                    {options(free, String::new())}
                                }
                            })}
                        </select>
                    </label>
                </div>
            </details>
        </Show>
    }
}

thread_local! {
    /// The sources last reported to the host since joining.
    static REPORTED: RefCell<Option<SourceList>> = const { RefCell::new(None) };
}

/// This device's sources as the host is told them; `tracked`: read the
/// signals so an effect follows them.
pub(super) fn sources(ui: Ui, tracked: bool) -> SourceList {
    let d = ui.devices;
    let read = |s: RwSignal<Vec<Device>>| if tracked { s.get() } else { s.get_untracked() };
    let text = |s: RwSignal<String>| if tracked { s.get() } else { s.get_untracked() };
    let names = |v: Vec<Device>| {
        v.into_iter()
            .map(|x| DeviceName {
                id: x.id,
                label: x.label,
            })
            .collect()
    };
    let rows = if tracked {
        d.backups.get()
    } else {
        d.backups.get_untracked()
    };
    SourceList {
        mics: names(read(d.mics)),
        cameras: names(read(d.cams)),
        mic: text(d.mic),
        live_mic: text(d.live_mic),
        camera: text(d.cam),
        camera_on: if tracked {
            ui.camera.get()
        } else {
            ui.camera.get_untracked()
        },
        backups: rows
            .into_iter()
            .map(|r| BackupSource {
                state: match r.state.as_str() {
                    "opening" => BackupState::Opening,
                    "starting" => BackupState::Starting,
                    "recording" => BackupState::Recording,
                    "unavailable" => BackupState::Unavailable,
                    _ => BackupState::Ready,
                },
                source: r.source,
                label: r.label,
                why: r.why,
            })
            .collect(),
    }
}

/// Remember `list` as reported (the join sends it itself, on an engine
/// already borrowed).
pub(super) fn reported(list: Option<SourceList>) {
    REPORTED.with(|r| *r.borrow_mut() = list);
}

/// Tell the host this device's sources if they changed since last told.
fn report_sources(list: SourceList) {
    if REPORTED.with(|r| r.borrow().as_ref() == Some(&list)) {
        return;
    }
    let sent = with_engine(|e| {
        if e.participant.is_none() {
            return false;
        }
        let Some(rpc) = e.rpc.as_mut() else {
            return false;
        };
        match rpc.send(Request::DeviceSources(list.clone())) {
            Ok(id) => {
                e.source_requests.push(id);
                true
            }
            Err(err) => {
                warn!(error = ?err, "sources not reported");
                false
            }
        }
    });
    if sent {
        reported(Some(list));
    }
}

/// A producer changed this device's sources (`Event::ChangeSource`): apply
/// it as if picked in the Devices dialog, and say so in a call note.
pub(super) fn remote_change(ui: Ui, by: &str, change: SourceChange) {
    let d = ui.devices;
    let by = format!("{by} (producer)");
    let label = |kind: Kind, id: &str| -> Option<String> {
        if id.is_empty() {
            return Some("the system default".into());
        }
        d.list(kind)
            .get_untracked()
            .into_iter()
            .find(|x| x.id == id)
            .map(|x| x.label)
    };
    let note = |kind: &str, what: String| {
        ui.notes
            .update(|v| crate::notes::source_changed(v, &by, kind, &what));
    };
    info!(by = %by, change = ?change, "a producer changes this device's sources");
    match change {
        SourceChange::Mic(ref id)
        | SourceChange::Camera(ref id)
        | SourceChange::AddBackup(ref id) => {
            let id = id.clone();
            let (kind, what) = match &change {
                SourceChange::Mic(_) => (Kind::Mic, "microphone"),
                SourceChange::Camera(_) => (Kind::Camera, "camera"),
                _ => (Kind::Mic, "backup"),
            };
            let Some(name) = label(kind, &id) else {
                warn!(device = %id, kind = kind.key(), "a producer picked a device this browser does not list");
                return;
            };
            if what == "backup" {
                note(what, format!("added {name} as your backup microphone"));
                spawn_local(add_backup(ui, id));
            } else {
                note(what, format!("switched your {what} to {name}"));
                pick(ui, kind, id);
            }
        }
        SourceChange::RemoveBackup(source) => {
            let name = d
                .backups
                .get_untracked()
                .into_iter()
                .find(|r| r.source == source)
                .map(|r| r.label);
            match name {
                Some(name) => {
                    note("backup", format!("removed your backup microphone {name}"));
                    remove_backup(ui, &source);
                }
                None => warn!(source = %source, "a producer removed a backup that is not here"),
            }
        }
    }
}
