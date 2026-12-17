//! The app's call window vouches for the install's own device key
//! (docs/transfers.md, slice SVC-KEY, cast-5udb.2): it records under this
//! profile's WebCrypto key, which the app process cannot use, so on every
//! load it signs a delegation for the install's key (`install_key`) and
//! hands it to the app (`delegation_save`). The app's delivery service then
//! connects sync-only as this device (slice 3). Signing again each load is
//! cheap and survives the app's data folder being reset.

use castcorder_link::wire::{to_json, unb64};

use super::contact_offer::{bridge, invoke};
use super::*;

/// In the app's call window on the project's pages, vouch for the install.
pub(super) fn vouch_for_install() {
    if bridge().is_none() || super::home::is_local_page() {
        return;
    }
    spawn_local(async move {
        if let Err(e) = vouch().await {
            warn!(error = %e, "the install's key was not vouched for; the app cannot deliver this device's recordings itself yet");
        }
    });
}

async fn vouch() -> Result<(), String> {
    let device = crate::identity::device().await.map_err(|e| describe(&e))?;
    let key = invoke("install_key", object())
        .await?
        .as_string()
        .ok_or("no install key")?;
    let key: [u8; 32] = unb64(&key)
        .and_then(|k| k.try_into().ok())
        .ok_or("the install key is not 32 bytes")?;
    let delegation = crate::identity::delegate(&device, &key)
        .await
        .map_err(|e| describe(&e))?;
    let args = object();
    let json = js_sys::JSON::parse(&to_json(&delegation)).map_err(|e| describe(&e))?;
    set(&args, "delegation", json);
    invoke("delegation_save", args).await?;
    info!(device = %device.id, "vouched for the install's key");
    Ok(())
}
