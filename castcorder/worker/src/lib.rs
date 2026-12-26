//! Castcorder's public services as one Cloudflare Worker (ADR 0004). Licensed
//! AGPL-3.0-or-later.
//!
//! - Static assets (`wrangler.jsonc` `assets`) serve the client bundles at
//!   `/v/<version>/` (ADR 0002); the platform answers those before this code
//!   runs.
//! - `/ws` is the rendezvous: the Worker reads the host the connection is for
//!   from the URL (`?mailbox=HOST_ID`, else `?host=`; see
//!   [`castcorder_mailbox::mailbox_of`]), applies the per-IP connection limit
//!   at the edge, and hands the upgrade to that host key's Durable Object
//!   ([`mailbox::HostMailbox`]), which runs the shared mailbox state machine
//!   with hibernatable WebSockets.
//! - With `FORWARD_TO` set, `/ws` is passed on to the rendezvous at that
//!   address instead ([`forward`]): the project's old address stays usable
//!   while the mailboxes live in one place.
//! - Relay (TURN) credentials ([`relay`]): Cloudflare Realtime TURN, or a
//!   coturn with a shared secret, minted for a host and its guests under a
//!   per-host-key daily cap kept in the Durable Object's storage.

use castcorder_link::wire::to_json;
use castcorder_mailbox::forward::{IP_HEADER, KEY_HEADER};
use worker::{
    Context, Env, Fetch, Headers, Request, RequestInit, Response, Result, WebSocketPair, event,
};

mod log;
// `#[durable_object]` generates undocumented JS-facing methods.
#[allow(missing_docs)]
pub mod mailbox;
pub mod relay;

/// The Durable Object namespace binding (`wrangler.jsonc`).
const MAILBOX_BINDING: &str = "MAILBOX";
/// The per-IP connection rate limit binding (`wrangler.jsonc` `ratelimits`).
const CONNECTIONS_BINDING: &str = "CONNECTIONS";

#[event(start)]
fn start() {
    log::init();
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let url = req.url()?;
    let path = url.path();
    match path {
        "/" => Response::ok("Castcorder rendezvous. Open a call link to join a call.\n"),
        "/healthz" => Response::ok("ok"),
        "/ws" => ws(req, env).await,
        // `/v/<version>` (no slash) to the client's index; files under it are
        // static assets, answered before the Worker runs.
        p if p.starts_with("/v/") && p.len() > 3 && !p[3..].contains('/') => {
            let mut to = url.clone();
            to.set_path(&format!("{p}/"));
            Response::redirect_with_status(to, 301)
        }
        _ => Response::error(
            "This page does not exist. Open the call link the host sent you, or ask them for a new one.",
            404,
        ),
    }
}

/// A WebSocket that only says why it is refused (`refusal`'s error frame,
/// then its close), as the mailbox refuses; the mailbox clients read the
/// error frame where they expect the hello.
pub(crate) fn refuse(refusal: castcorder_mailbox::Refusal) -> Result<Response> {
    let pair = WebSocketPair::new()?;
    pair.server.accept()?;
    pair.server.send_with_str(to_json(&refusal.frame))?;
    pair.server
        .close(Some(refusal.close.code), Some(refusal.close.reason))?;
    Response::from_websocket(pair.client)
}

/// The client's address: as the deployment that passed the connection on
/// names it, if one that knows `FORWARD_KEY` did, else as Cloudflare saw it.
pub(crate) fn client_ip(req: &Request, env: &Env) -> std::net::IpAddr {
    let header = |name: &str| req.headers().get(name).ok().flatten();
    castcorder_mailbox::forward::client_ip(
        header(IP_HEADER).as_deref(),
        header(KEY_HEADER).as_deref(),
        relay::var(env, "FORWARD_KEY").as_deref(),
    )
    .or_else(|| header("CF-Connecting-IP")?.parse().ok())
    .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
}

/// Pass a `/ws` connection from `ip` on to the rendezvous at `to`, whose
/// mailbox answers it. The upgrade response carries the WebSocket, so the two
/// ends then speak to each other. Never served from a mailbox here if `to`
/// fails: a host registered here would be out of reach of guests there.
async fn forward(to: &str, query: &str, ip: std::net::IpAddr, env: &Env) -> Result<Response> {
    let headers = Headers::new();
    headers.set("Upgrade", "websocket")?;
    headers.set("User-Agent", "Castcorder rendezvous")?;
    headers.set(IP_HEADER, &ip.to_string())?;
    if let Some(key) = relay::var(env, "FORWARD_KEY") {
        headers.set(KEY_HEADER, &key)?;
    }
    let url = format!("{}/ws?{query}", to.trim_end_matches('/'));
    let req = Request::new_with_init(&url, RequestInit::new().with_headers(headers))?;
    match Fetch::Request(req).send().await {
        Ok(r) if r.status_code() == 101 => Ok(r),
        Ok(r) => {
            tracing::error!(status = r.status_code(), "connection not passed on");
            Response::error("the rendezvous is unavailable", 502)
        }
        Err(e) => {
            tracing::error!(error = %e, "connection not passed on");
            Response::error("the rendezvous is unavailable", 502)
        }
    }
}

async fn ws(req: Request, env: Env) -> Result<Response> {
    if req.headers().get("Upgrade")?.as_deref() != Some("websocket") {
        return Response::error("expected a WebSocket upgrade", 426);
    }
    let query = req.url()?.query().unwrap_or_default().to_string();
    // Only a valid host id names a Durable Object, so a client cannot create
    // one per made-up id.
    let Some(host) = castcorder_mailbox::mailbox_of(&query) else {
        // No Durable Object to hand it to: refuse here, as the mailbox would.
        tracing::warn!("connection refused: names no host's mailbox");
        return refuse(castcorder_mailbox::no_mailbox());
    };
    let ip = client_ip(&req, &env);
    // Per IP at the edge, across every host's mailbox; each Durable Object
    // also limits per IP and per host key within that mailbox.
    if let Ok(limiter) = env.rate_limiter(CONNECTIONS_BINDING)
        && !limiter.limit(ip.to_string()).await?.success
    {
        tracing::warn!(ip = %ip, "connection refused: rate limited at the edge");
        return refuse(castcorder_mailbox::rate_limited());
    }
    if let Some(to) = relay::var(&env, "FORWARD_TO") {
        return forward(&to, &query, ip, &env).await;
    }
    let stub = env
        .durable_object(MAILBOX_BINDING)?
        .id_from_name(&host.encode())?
        .get_stub()?;
    stub.fetch_with_request(req).await
}
