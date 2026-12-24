//! A page that cannot run a call: the browser engine has no WebRTC. The case
//! that matters is the app's own windows on Linux, where the system's
//! WebKitGTK is built without it: joining there said "Reconnecting..." for
//! ever. The lobby offers the same page in the default browser instead (the
//! app sends every new-window link there); the host's native microphone, which
//! needs no WebRTC, stays usable.

use super::*;

/// Whether this browser engine can run a call at all.
pub(super) fn supported() -> bool {
    get(&window().into(), "RTCPeerConnection").is_function()
}

/// In place of Join: the call in the browser, or which browser to use.
#[component]
pub(super) fn NoCalls(ui: Ui) -> impl IntoView {
    if contact_offer::bridge().is_none() {
        return view! {
            <div class="notice warn" role="note" id="no-calls">
                <span class="info" aria-hidden="true">"!"</span>
                <span>"This browser can't run calls. Copy the call link and open it in Chrome, Edge or Firefox."</span>
            </div>
        }
        .into_any();
    }
    // Read when clicked, so the link is the one shown below it.
    let href = move || {
        let link = view::call_link(ui);
        if home::is_local_page() || link.is_empty() {
            window().location().href().unwrap_or_default()
        } else {
            link
        }
    };
    let after = if home::is_local_page() {
        "Castcorder keeps running here, and the recordings are saved here as always."
    } else {
        "Your browser records you. Keep it open after the call until it says everything is sent."
    };
    view! {
        <div class="notice" role="note" id="no-calls">
            <span class="info" aria-hidden="true">"i"</span>
            <span><b>"On this system, calls open in your browser, not in this window."</b>" "{after}</span>
        </div>
        <a class="btn primary big" id="open-in-browser" target="_blank" rel="noopener" href=href>"Open the call in your browser"</a>
    }
    .into_any()
}
