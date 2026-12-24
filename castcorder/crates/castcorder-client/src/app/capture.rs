//! See the parent module.

use super::*;

/// How long a capture attempt may take to deliver its first audio.
pub(super) const SOURCE_TIMEOUT_MS: i32 = 4000;

/// How long the join's capture waits for the storage worker to listen.
const WORKER_READY_WAIT_MS: i32 = 15_000;

/// Where a capture attempt delivers its audio: the storage worker (the main
/// microphone, source `mic`) or a backup microphone's own worker (its source
/// id, see [`super::devices`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum To {
    Main,
    Backup(String),
}

impl To {
    fn worker(&self) -> Option<Worker> {
        match self {
            To::Main => with_engine(|e| e.worker.clone()),
            To::Backup(source) => super::devices::backup_worker(source),
        }
    }

    fn post(&self, msg: &JsValue) {
        if let Err(err) = self.send(msg, None) {
            warn!(error = %describe(&err), "post to worker failed");
        }
    }

    /// Post `msg` to the target's worker: the storage worker's commands wait
    /// for it to listen (see [`post_main_worker`]); a backup's worker is
    /// used only once ready (see [`super::devices`]).
    fn send(&self, msg: &JsValue, transfer: Option<&Array>) -> Result<(), JsValue> {
        match self {
            To::Main => post_main_worker(msg, transfer),
            To::Backup(_) => {
                let w = self
                    .worker()
                    .ok_or_else(|| JsValue::from_str("no worker"))?;
                match transfer {
                    Some(t) => w.post_message_with_transfer(msg, t),
                    None => w.post_message(msg),
                }
            }
        }
    }

    /// A JS clone() of `track` (see [`clone_track`]), kept for this target so
    /// leave (or removing the backup) stops it.
    fn clone_track(
        &self,
        track: &MediaStreamTrack,
        epoch: u32,
    ) -> Result<MediaStreamTrack, String> {
        if stale(epoch) {
            return Err("left the call".into());
        }
        let clone: MediaStreamTrack = call(track, "clone", &[])
            .map_err(|e| describe(&e))?
            .unchecked_into();
        match self {
            To::Main => with_engine(|e| e.sources.push(handle(&clone))),
            To::Backup(source) => super::devices::keep_clone(source, &clone),
        }
        Ok(clone)
    }
}

/// A worker answered a capture attempt (`source-ok` or `source-failed`).
pub(super) fn resolve_source(d: &JsValue) {
    let id = num(d, "id");
    let pending = SOURCE_ACK.with(|a| {
        let mut a = a.borrow_mut();
        let i = a.iter().position(|(i, _)| *i == id)?;
        Some(a.remove(i))
    });
    if let Some((_, resolve)) = pending {
        let _ = resolve.call1(&JsValue::NULL, d);
    }
}

/// Every capture attempt still waiting gives up (leave).
pub(super) fn fail_pending_sources(why: &str) {
    for (_, resolve) in SOURCE_ACK.with(|a| std::mem::take(&mut *a.borrow_mut())) {
        let o = object();
        set(&o, "type", "source-failed");
        set(&o, "message", why);
        let _ = resolve.call1(&JsValue::NULL, &o);
    }
}

/// Post a source command to the target's worker and wait for its `source-ok`
/// (Ok) or `source-failed`/timeout (Err).
pub(super) async fn try_source(
    to: &To,
    msg: JsValue,
    transfer: Option<&Array>,
    timeout_ms: i32,
) -> Result<(), String> {
    let id = SOURCE_ATTEMPT.get() + 1.0;
    SOURCE_ATTEMPT.set(id);
    set(&msg, "id", id);
    let wait = Promise::new(&mut |resolve, _| {
        SOURCE_ACK.with(|a| a.borrow_mut().push((id, resolve.clone())));
        let timeout = Closure::once_into_js(move || {
            let o = object();
            set(&o, "type", "source-failed");
            set(&o, "id", id);
            set(&o, "message", "no audio within the timeout");
            resolve_source(&o);
        });
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
            timeout.unchecked_ref(),
            timeout_ms,
        );
    });
    let posted = to.send(&msg, transfer).map_err(|err| describe(&err));
    if let Err(err) = posted {
        SOURCE_ACK.with(|a| a.borrow_mut().retain(|(i, _)| *i != id));
        return Err(err);
    }
    let r = JsFuture::from(wait).await.unwrap_or(JsValue::UNDEFINED);
    if string(&r, "type") == "source-ok" {
        Ok(())
    } else {
        to.post(&worker_cmd("close-source"));
        Err(string(&r, "message"))
    }
}

/// Path (a): MediaStreamTrackProcessor on the page; its readable goes to the
/// worker (Chromium cannot transfer the track itself).
pub(super) async fn capture_mstp_window(
    to: &To,
    track: &MediaStreamTrack,
    epoch: u32,
) -> Result<(), String> {
    let ctor: js_sys::Function = get(&window(), "MediaStreamTrackProcessor")
        .dyn_into()
        .map_err(|_| "MediaStreamTrackProcessor is not exposed on the page".to_string())?;
    let clone = to.clone_track(track, epoch)?;
    let init = crate::worker::mstp_init(&clone);
    let processor = Reflect::construct(&ctor, &Array::of1(&init)).map_err(|e| describe(&e))?;
    let readable = get(&processor, "readable");
    let msg = worker_cmd("source");
    set(&msg, "readable", &readable);
    // What it queued before the worker reads it is stamped with this page's
    // clock (see `session::HandoverClock`).
    if let Some(p) = window().performance() {
        set(&msg, "pageOrigin", p.time_origin());
    }
    try_source(to, msg, Some(&Array::of1(&readable)), SOURCE_TIMEOUT_MS).await
}

/// Path (b): MediaStreamTrackProcessor in the worker, the track transferred.
pub(super) async fn capture_mstp_worker(
    to: &To,
    track: &MediaStreamTrack,
    epoch: u32,
) -> Result<(), String> {
    match MSTP_IN_WORKER.get() {
        Some(true) => {}
        Some(false) => {
            return Err("MediaStreamTrackProcessor is not exposed in workers".into());
        }
        None => return Err("the storage worker has not reported its features".into()),
    }
    let clone = to.clone_track(track, epoch)?;
    let msg = worker_cmd("source-track");
    set(&msg, "track", &clone);
    // Throws DataCloneError where MediaStreamTrack is not transferable.
    try_source(to, msg, Some(&Array::of1(&clone)), SOURCE_TIMEOUT_MS).await
}

/// The capture worklet module (copied into dist/ by trunk).
pub(super) const WORKLET_URL: &str = "./capture-worklet.js";

/// Path (c): an AudioWorklet tap (js/capture-worklet.js) posting planar
/// batches to the worker over a MessagePort. The AudioContext runs at the
/// track's sample rate where the browser says it, and its output is kept
/// non-silent (-80 dBFS DC): Chrome renders a silent output slower than real
/// time (spike FINDINGS.md).
pub(super) async fn capture_worklet(
    to: &To,
    track: &MediaStreamTrack,
    ui: Ui,
    epoch: u32,
) -> Result<(), String> {
    let settings = track.get_settings();
    let track_rate = num(&settings, "sampleRate");
    let channels = (num(&settings, "channelCount") as u32).clamp(1, 2);
    let clone = to.clone_track(track, epoch)?;
    let stream = MediaStream::new_with_tracks(&Array::of1(&clone)).map_err(|e| describe(&e))?;
    let new_ctx = |rate: Option<f64>| -> Result<AudioContext, JsValue> {
        let opts = AudioContextOptions::new();
        if let Some(r) = rate {
            opts.set_sample_rate(r as f32);
        }
        AudioContext::new_with_context_options(&opts)
    };
    let mut rate = (track_rate > 0.0).then_some(track_rate);
    let (ctx, src) = loop {
        let ctx = new_ctx(rate).map_err(|e| describe(&e))?;
        match ctx.create_media_stream_source(&stream) {
            Ok(src) => break (ctx, src),
            // Firefox refuses a source whose rate differs from the context's.
            Err(e) if rate.is_some() => {
                warn!(error = %describe(&e), track_rate, "AudioContext at the track rate refused the source; using the default rate");
                quiet(ctx.close(), "AudioContext close");
                rate = None;
            }
            Err(e) => {
                quiet(ctx.close(), "AudioContext close");
                return Err(describe(&e));
            }
        }
    };
    // A fresh context per join (and per microphone restart or backup);
    // leave closes it.
    match to {
        To::Main => with_engine(|e| e.audio = Some(ctx.clone())),
        To::Backup(source) => super::devices::keep_audio(source, &ctx, None),
    }
    let build = async {
        // Not awaited: a context that autoplay keeps suspended would hang here.
        quiet(ctx.resume(), "AudioContext resume");
        JsFuture::from(ctx.audio_worklet()?.add_module(WORKLET_URL)?).await?;
        let popts = object();
        set(&popts, "channels", channels);
        let nopts = AudioWorkletNodeOptions::new();
        nopts.set_number_of_inputs(1);
        nopts.set_number_of_outputs(1);
        nopts.set_output_channel_count(&Array::of1(&JsValue::from(1)));
        nopts.set_channel_count(channels);
        nopts.set_channel_count_mode(ChannelCountMode::Explicit);
        nopts.set_channel_interpretation(ChannelInterpretation::Discrete);
        nopts.set_processor_options(Some(popts.unchecked_ref()));
        let node = AudioWorkletNode::new_with_options(&ctx, "castcorder-capture", &nopts)?;
        let sink = ctx.create_gain()?;
        sink.gain().set_value(0.0);
        src.connect_with_audio_node(&node)?;
        node.connect_with_audio_node(&sink)?;
        sink.connect_with_audio_node(&ctx.destination())?;
        let keepalive = ctx.create_constant_source()?;
        keepalive.offset().set_value(1e-4);
        keepalive.connect_with_audio_node(&ctx.destination())?;
        keepalive.start()?;
        let ch = web_sys::MessageChannel::new()?;
        let to_worklet = worker_cmd("port");
        set(&to_worklet, "port", ch.port1());
        node.port()?
            .post_message_with_transferable(&to_worklet, &Array::of1(&ch.port1()))?;
        Ok::<_, JsValue>((node, ch.port2()))
    };
    let built = build.await;
    if stale(epoch) {
        close_audio(Some(ctx), built.ok().map(|(n, _)| n));
        return Err("left the call".into());
    }
    let (node, port) = built.map_err(|e| describe(&e))?;
    match to {
        To::Main => with_engine(|e| e.worklet = Some(node)),
        To::Backup(source) => super::devices::keep_audio(source, &ctx, Some(node)),
    }
    let ctx_rate = f64::from(ctx.sample_rate());
    info!(track_rate, context_rate = ctx_rate, channels, state = ?ctx.state(), target = ?to, "capture worklet built");
    let suspended = ctx.state() == AudioContextState::Suspended;
    if suspended {
        // Autoplay policy: the next click on the page resumes it (the one
        // page-wide listener, resume_audio, which never touches a closed context).
        warn!("AudioContext suspended by the autoplay policy; waiting for a click");
        ui.warning
            .set("Recording needs one more click: click anywhere on this page.".into());
    }
    let msg = worker_cmd("source-port");
    set(&msg, "port", &port);
    set(&msg, "channels", channels);
    set(&msg, "sampleRate", ctx_rate);
    let timeout = if suspended {
        120_000
    } else {
        SOURCE_TIMEOUT_MS
    };
    try_source(to, msg, Some(&Array::of1(&port)), timeout).await
}

/// Try each capture path in turn for `track`, delivering to `to`: the path
/// that delivers audio, or why none did.
pub(super) async fn capture_paths(
    ui: Ui,
    to: &To,
    track: &MediaStreamTrack,
    epoch: u32,
) -> Result<&'static str, String> {
    let ctx = with_engine(|e| e.ctx.clone());
    let mut failures = Vec::new();
    for path in ["mstp-window", "mstp-worker", "worklet"] {
        if stale(epoch) {
            return Err("left the call".into());
        }
        let r = match path {
            "mstp-window" => capture_mstp_window(to, track, epoch).await,
            "mstp-worker" => capture_mstp_worker(to, track, epoch).await,
            _ => capture_worklet(to, track, ui, epoch).await,
        };
        if stale(epoch) {
            return Err("left the call".into());
        }
        match r {
            Ok(()) => return Ok(path),
            Err(e) => {
                info!(call = %ctx.call, device = %ctx.device, capture_path = path, target = ?to, reason = %e, "capture path unavailable");
                failures.push(format!("{path}: {e}"));
            }
        }
    }
    Err(failures.join("; "))
}

/// Choose and start the recording capture path, logging the choice with the
/// browser and the raw track's settings. Never fails the join: without raw
/// capture the call goes on, with a warning on the page and in the log.
pub(super) async fn start_capture(ui: Ui, raw: MediaStream, epoch: u32) {
    let ctx = with_engine(|e| e.ctx.clone());
    let user_agent = window().navigator().user_agent().unwrap_or_default();
    let track = first_audio(&raw);
    let raw_settings = track
        .as_ref()
        .map(|t| stringify(&t.get_settings()))
        .unwrap_or_default();
    let mut failures = Vec::new();
    let mut chosen = "none";
    // A page just loaded may join before its storage worker listens: each
    // path's timeout must measure the source, not the worker's start, and
    // the worker's features (MediaStreamTrackProcessor there) must be known.
    let mut waited = 0;
    while !worker_ready() && waited < WORKER_READY_WAIT_MS {
        crate::mailbox::sleep_ms(50).await;
        waited += 50;
        if stale(epoch) {
            return;
        }
    }
    if waited > 0 {
        info!(
            waited_ms = waited,
            ready = worker_ready(),
            "capture waited for the storage worker"
        );
    }
    if let Some(track) = track.as_ref() {
        match capture_paths(ui, &To::Main, track, epoch).await {
            Ok(path) => chosen = path,
            Err(_) if stale(epoch) => return,
            Err(e) => failures.push(e),
        }
    } else {
        failures.push("the raw stream has no audio track".into());
    }
    with_engine(|e| e.capture = Some(chosen.to_string()));
    if chosen == "none" {
        let reason = failures.join("; ");
        warn!(call = %ctx.call, device = %ctx.device, user_agent = %user_agent, capture_path = chosen, raw_settings = %raw_settings, reason = %reason, "RECORDING UNAVAILABLE: raw capture could not start; this guest stays in the call but records no local track");
        ui.warning.set(format!(
            "This browser cannot record your local track, so the host will not get a high-quality recording of you. You are still in the call. ({reason})"
        ));
    } else {
        info!(call = %ctx.call, device = %ctx.device, user_agent = %user_agent, capture_path = chosen, raw_settings = %raw_settings, "recording capture path chosen");
        keep_storage(&user_agent);
        if !ui.warning.get_untracked().is_empty() {
            ui.warning.set(String::new());
        }
    }
}

/// Ask the browser to keep this site's storage, where the recordings wait
/// until the host has them: without that it may clear them by itself when the
/// disk runs low. Chromium decides silently. Firefox would ask the guest with
/// a prompt of its own in the middle of joining, so it is not asked there.
fn keep_storage(user_agent: &str) {
    if user_agent.contains("Firefox/") {
        return;
    }
    let ask = window().navigator().storage().persist();
    spawn_local(async move {
        match ask {
            Ok(p) => match JsFuture::from(p).await {
                Ok(kept) => info!(kept = kept.as_bool() == Some(true), "browser storage kept"),
                Err(e) => warn!(error = %describe(&e), "browser storage not asked to be kept"),
            },
            Err(e) => warn!(error = %describe(&e), "browser storage not asked to be kept"),
        }
    });
}
