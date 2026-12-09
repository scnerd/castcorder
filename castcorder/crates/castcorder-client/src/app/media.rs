//! See the parent module.

use super::*;

pub(super) async fn get_user_media(
    constraints: &JsValue,
    video: Option<&JsValue>,
) -> Result<MediaStream, JsValue> {
    let md = window().navigator().media_devices()?;
    let c = MediaStreamConstraints::new();
    c.set_audio(constraints);
    if let Some(v) = video {
        c.set_video(v);
    }
    Ok(JsFuture::from(md.get_user_media_with_constraints(&c)?)
        .await?
        .unchecked_into())
}

pub(super) fn first_audio(s: &MediaStream) -> Option<MediaStreamTrack> {
    s.get_audio_tracks().get(0).dyn_into().ok()
}

/// Open the camera for the live stream (its own request, so a refused or
/// missing camera never costs the microphone): the picked camera
/// ([`devices`]), else the default one; a picked camera that is gone falls
/// back to the default.
pub(super) async fn open_camera() -> Result<MediaStream, JsValue> {
    let md = window().navigator().media_devices()?;
    let open = |device: Option<&str>| -> Result<Promise, JsValue> {
        let c = MediaStreamConstraints::new();
        c.set_audio(&JsValue::FALSE);
        let video = object();
        set(&video, "width", 640);
        set(&video, "height", 360);
        set(&video, "frameRate", 30);
        if let Some(id) = device {
            set(&video, "deviceId", devices::exact(id));
        }
        c.set_video(&video);
        md.get_user_media_with_constraints(&c)
    };
    let picked = devices::picked(devices::Kind::Camera);
    if let Some(id) = picked.as_deref() {
        match JsFuture::from(with_timeout(open(Some(id))?, CAMERA_OPEN_MS)).await {
            Ok(s) => return Ok(s.unchecked_into()),
            Err(e) if devices::device_gone(&e) => {
                warn!(error = %describe(&e), "the picked camera is gone; opening the default camera");
            }
            Err(e) => return Err(e),
        }
    }
    Ok(JsFuture::from(with_timeout(open(None)?, CAMERA_OPEN_MS))
        .await?
        .unchecked_into())
}

/// How long to wait for a camera before joining without it. A camera another
/// program holds can leave getUserMedia pending for good on some systems
/// (Windows), which would hold up the whole join.
const CAMERA_OPEN_MS: i32 = 8000;

/// `p`, rejected with a `TimeoutError` if it is still pending after `ms`. A
/// stream that arrives after that is stopped, so a late camera is not left
/// open and unused.
fn with_timeout(p: Promise, ms: i32) -> Promise {
    let timed_out = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = timed_out.clone();
    let late = Closure::<dyn FnMut(JsValue)>::new(move |s: JsValue| {
        if flag.get() {
            stop_tracks(&[Some(s.unchecked_into())], &[]);
        }
    });
    let _ = p.then(&late);
    late.forget();
    let timeout = Promise::new(&mut |_, reject| {
        let flag = timed_out.clone();
        let cb = Closure::once_into_js(move || {
            flag.set(true);
            let e = js_sys::Error::new("the camera did not open in time");
            e.set_name("TimeoutError");
            let _ = reject.call1(&JsValue::NULL, &e);
        });
        let _ =
            window().set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), ms);
    });
    Promise::race(&js_sys::Array::of2(&p, &timeout))
}

pub(super) fn first_video(s: &MediaStream) -> Option<MediaStreamTrack> {
    s.get_video_tracks().get(0).dyn_into().ok()
}

/// The raw microphone's constraints: no echo cancellation, noise suppression
/// or gain, stereo if offered; on `device` if given (with none, exactly what
/// it always was: the browser's default microphone).
pub(super) fn raw_constraints(device: Option<&str>) -> JsValue {
    let raw_c = object();
    set(&raw_c, "echoCancellation", false);
    set(&raw_c, "noiseSuppression", false);
    set(&raw_c, "autoGainControl", false);
    let ideal2 = object();
    set(&ideal2, "ideal", 2);
    set(&raw_c, "channelCount", ideal2);
    if let Some(id) = device {
        set(&raw_c, "deviceId", devices::exact(id));
    }
    raw_c
}

/// Open the raw and the processed microphone: the picked microphone
/// ([`devices`]), else the default one; a picked microphone that is gone
/// falls back to the default.
pub(super) async fn open_media() -> Result<(MediaStream, MediaStream), JsValue> {
    let picked = devices::picked(devices::Kind::Mic);
    let raw = match picked.as_deref() {
        Some(id) => match get_user_media(&raw_constraints(Some(id)), None).await {
            Ok(s) => s,
            Err(e) if devices::device_gone(&e) => {
                warn!(error = %describe(&e), "the picked microphone is gone; opening the default microphone");
                get_user_media(&raw_constraints(None), None).await?
            }
            Err(e) => return Err(e),
        },
        None => get_user_media(&raw_constraints(None), None).await?,
    };
    let raw_track = first_audio(&raw).ok_or("raw stream has no audio track")?;
    let device_id = get(&raw_track.get_settings(), "deviceId");

    // The same device again, processed, for the live stream.
    let live_c = object();
    let exact = object();
    set(&exact, "exact", device_id);
    set(&live_c, "deviceId", exact);
    set(&live_c, "echoCancellation", true);
    set(&live_c, "noiseSuppression", true);
    set(&live_c, "autoGainControl", true);
    let live = match get_user_media(&live_c, None).await {
        Ok(s) => s,
        Err(e) => {
            // Some browsers refuse a second, differently processed
            // capture of one device: send a clone of the raw track.
            warn!(error = %describe(&e), "processed microphone refused; the live stream uses the raw microphone");
            let t = call(&raw_track, "clone", &[])?;
            MediaStream::new_with_tracks(&Array::of1(&t))?
        }
    };
    Ok((raw, live))
}

/// Show (or clear) this guest's own camera in the preview tile.
pub(super) fn show_preview(stream: Option<&MediaStream>) {
    let Some(el) = window()
        .document()
        .and_then(|d| d.get_element_by_id("self-video"))
    else {
        return;
    };
    let el: web_sys::HtmlMediaElement = el.unchecked_into();
    el.set_src_object(stream);
}

/// Turn the camera on: open it, preview it, and put it on the video sender
/// (if connected; a later connection picks it up from the engine).
pub(super) async fn camera_on(ui: Ui, epoch: u32) {
    if with_engine(|e| std::mem::replace(&mut e.camera_busy, true)) {
        return;
    }
    ui.camera_state.set("starting".into());
    let r = open_camera().await;
    with_engine(|e| e.camera_busy = false);
    let ctx = with_engine(|e| e.ctx.clone());
    match r {
        Ok(s) if stale(epoch) || !ui.camera.get_untracked() => stop_tracks(&[Some(s)], &[]),
        Ok(s) => {
            let old = with_engine(|e| e.camera.replace(handle(&s)));
            stop_tracks(&[old], &[]);
            show_preview(Some(&s));
            put_camera_on_sender();
            let settings = first_video(&s)
                .map(|t| stringify(&t.get_settings()))
                .unwrap_or_default();
            info!(call = %ctx.call, device = %ctx.device, settings = %settings, "camera on");
            ui.camera_state.set("on".into());
            report_camera();
            // Mid-take, with video recorded this take: a new video track.
            if let Some(take) = with_engine(|e| e.video_take) {
                start_video(ui, take);
            }
        }
        Err(e) => {
            warn!(call = %ctx.call, device = %ctx.device, error = %describe(&e), "camera unavailable; audio only");
            ui.camera.set(false);
            // Say so beside the call, not just in a log: the guest chose
            // camera on and is now audio only.
            let help = super::join::camera_help(&e);
            ui.notes.update(|v| {
                if !v.contains(&help) {
                    v.push(help)
                }
            });
            ui.camera_state
                .set(format!("unavailable ({})", describe(&e)));
            report_camera();
        }
    }
}

/// Turn the camera off: the sender sends nothing, the device is released.
pub(super) fn camera_off(ui: Ui) {
    // The video track being recorded (if any) ends with the camera.
    stop_video();
    let (cam, sender, ctx) =
        with_engine(|e| (e.camera.take(), e.video_sender.clone(), e.ctx.clone()));
    if let Some(s) = sender {
        quiet(call(&s, "replaceTrack", &[&JsValue::NULL]), "replaceTrack");
    }
    stop_tracks(&[cam], &[]);
    show_preview(None);
    info!(call = %ctx.call, device = %ctx.device, "camera off");
    ui.camera_state.set("off".into());
    report_camera();
}

/// Tell the others whether this participant's camera is on
/// ([`Request::CameraState`]): sent when it turns on or off, and after every
/// join (from `rpc`), so their tile never keeps a frozen last frame.
pub(super) fn report_camera() {
    with_engine(send_camera);
}

/// [`report_camera`] on an engine already borrowed. Nothing before joining:
/// the join sends it.
pub(super) fn send_camera(e: &mut super::Engine) {
    if e.participant.is_none() {
        return;
    }
    let on = e.camera.is_some();
    let Some(rpc) = e.rpc.as_mut() else {
        return;
    };
    match rpc.send(Request::CameraState { on }) {
        Ok(id) => e.camera_requests.push(id),
        Err(err) => warn!(error = ?err, "camera report not sent"),
    }
}

/// Put the current camera track (or nothing) on the connection's video sender.
pub(super) fn put_camera_on_sender() {
    let (cam, sender) = with_engine(|e| (e.camera.clone(), e.video_sender.clone()));
    if let Some(s) = sender {
        let track: JsValue = cam
            .as_ref()
            .and_then(first_video)
            .map(JsValue::from)
            .unwrap_or(JsValue::NULL);
        quiet(call(&s, "replaceTrack", &[&track]), "replaceTrack");
    }
}

/// The camera button.
pub(super) fn toggle_camera(ui: Ui) {
    let on = !ui.camera.get_untracked();
    ui.camera.set(on);
    if !ui.joined.get_untracked() {
        ui.camera_state
            .set(if on { "on at join" } else { "off" }.into());
        super::lobby::restart(ui);
        return;
    }
    if on {
        spawn_local(camera_on(ui, join_epoch()));
    } else {
        camera_off(ui);
    }
}

/// Mute or unmute this participant in the call: only the live stream's
/// microphone track is switched (it then sends silence). The raw microphone,
/// which the recording reads, is a separate track and is never touched, so a
/// muted participant's track keeps recording.
pub(super) fn apply_mute(ui: Ui) {
    let on = !ui.muted.get_untracked();
    if let Some(live) = with_engine(|e| e.live.as_ref().map(handle)) {
        for t in live.get_audio_tracks().iter() {
            t.unchecked_into::<MediaStreamTrack>().set_enabled(on);
        }
    }
}

/// The mute button: the first mute explains what it does.
pub(super) fn toggle_mute(ui: Ui) {
    let muted = !ui.muted.get_untracked();
    ui.muted.set(muted);
    apply_mute(ui);
    let ctx = with_engine(|e| e.ctx.clone());
    info!(call = %ctx.call, device = %ctx.device, muted, "mute in the call toggled (the track keeps recording)");
    report_mic(ui);
    if muted && !mute_tip_seen() {
        ui.mute_tip.set(true);
    } else if !muted {
        // It explains being muted: unmuted, it would contradict the button
        // (cast-5tm).
        ui.mute_tip.set(false);
    }
}

/// Any other action closes the first-mute explanation (cast-5tm): it covered
/// a tile, and on a phone the track chip, until "Got it". Only hidden: the
/// next mute explains again until it is acknowledged.
pub(super) fn close_mute_tip_on(ui: Ui, ev: &web_sys::Event) {
    if !ui.mute_tip.get_untracked() {
        return;
    }
    let inside = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.closest(".tip, #mute").ok().flatten())
        .is_some();
    if !inside {
        ui.mute_tip.set(false);
    }
}

/// How long a muted participant may go without reporting before it reports
/// again (its raw level readings normally come ten times a second).
const MIC_REPORT_EVERY_MS: f64 = 500.0;

/// Tell the others this participant's microphone state
/// ([`Request::MicState`]): muted or not, and its raw microphone's level
/// (never audio). Sent when mute toggles, and while muted with every raw level
/// reading, or from the tick if those stop.
pub(super) fn report_mic(ui: Ui) {
    let muted = ui.muted.get_untracked();
    let level = crate::levels::level_to_byte(ui.level.get_untracked());
    with_engine(|e| {
        if e.participant.is_none() {
            return;
        }
        let Some(rpc) = e.rpc.as_mut() else {
            return;
        };
        match rpc.send(Request::MicState { muted, level }) {
            Ok(id) => {
                e.mic_requests.push(id);
                e.mic_sent_at = js_sys::Date::now();
            }
            Err(err) => warn!(error = ?err, "microphone report not sent"),
        }
    });
}

/// From the tick: a muted participant whose level readings stopped (no
/// local capture) still says it is muted.
pub(super) fn report_mic_if_due(ui: Ui) {
    if ui.muted.get_untracked()
        && js_sys::Date::now() - with_engine(|e| e.mic_sent_at) >= MIC_REPORT_EVERY_MS
    {
        report_mic(ui);
    }
}

const MUTE_TIP_KEY: &str = "castcorder.muteTipSeen";

fn mute_tip_seen() -> bool {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|s| s.get_item(MUTE_TIP_KEY).ok().flatten())
        .is_some()
}

/// Close the first-mute explanation for good (on this browser profile).
pub(super) fn dismiss_mute_tip(ui: Ui) {
    ui.mute_tip.set(false);
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item(MUTE_TIP_KEY, "1");
    }
}

/// The two simulcast encodings of the live video: full size up to 800 kbit/s
/// and half size up to 150 kbit/s (`?simulcast=0`: one encoding).
pub(super) fn send_encodings() -> Option<Array> {
    if query_param("simulcast").as_deref() == Some("0") {
        return None;
    }
    let h = object();
    set(&h, "rid", "h");
    set(&h, "maxBitrate", 800_000);
    set(&h, "scaleResolutionDownBy", 1);
    let l = object();
    set(&l, "rid", "l");
    set(&l, "maxBitrate", 150_000);
    set(&l, "scaleResolutionDownBy", 2);
    Some(Array::of2(&h, &l))
}
