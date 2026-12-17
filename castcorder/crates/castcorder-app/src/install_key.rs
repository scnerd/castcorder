//! The install's own device key and the delegations that let it deliver
//! its call window's recordings (docs/transfers.md, slice SVC-KEY,
//! cast-5udb.2).
//!
//! The call window records under its browser profile's WebCrypto key, which
//! the app process cannot use. The app keeps a device key of its own
//! ([`FILE`] in its data folder, made on first use) for the sync-only
//! connections its delivery service makes (slice 3, cast-5vyz). The call
//! window signs, once, a [`Delegation`] for that key; the app keeps it
//! ([`DELEGATIONS`]) and sends it with each such offer, so the host treats
//! the connection as the window's device: admitted, authorized and filed
//! exactly as the window itself would be (castcorder-host `call::sync`).

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use castcorder_link::identity::{self, Delegation};

/// The install's device secret: 64 hex digits.
pub const FILE: &str = "install-device-key";

/// The delegations the call window signed for that key: JSON, device id to
/// delegation.
pub const DELEGATIONS: &str = "delegations.json";

/// The install's device secret, made (from the OS's randomness) and saved
/// on first use.
pub fn secret(dir: &Path) -> io::Result<[u8; 32]> {
    let path = dir.join(FILE);
    if let Ok(text) = std::fs::read_to_string(&path) {
        return parse(text.trim()).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, format!("{FILE} is damaged"))
        });
    }
    let mut s = [0u8; 32];
    getrandom::fill(&mut s).map_err(|e| io::Error::other(e.to_string()))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, hex(&s))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(tmp, &path)?;
    Ok(s)
}

/// The install's device public key, base64url, as the call window signs it.
pub fn public(dir: &Path) -> io::Result<String> {
    Ok(castcorder_link::wire::b64(&identity::public_key(&secret(
        dir,
    )?)))
}

/// Keep a delegation the call window signed, if it is for this install's
/// key; the device it speaks for.
pub fn save(dir: &Path, delegation: &Delegation) -> Result<String, String> {
    let key = public(dir).map_err(|e| e.to_string())?;
    let device =
        identity::verify_delegation(delegation, &key).map_err(|e| e.reason().to_string())?;
    let mut all = load(dir);
    all.insert(device.clone(), delegation.clone());
    let json = serde_json::to_string(&all).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{DELEGATIONS}.tmp"));
    std::fs::write(&tmp, json)
        .and_then(|()| std::fs::rename(&tmp, dir.join(DELEGATIONS)))
        .map_err(|e| e.to_string())?;
    Ok(device)
}

/// Every delegation kept, by the device it speaks for; ones not for this
/// install's key (a copied data folder with a new key) are left out.
pub fn load(dir: &Path) -> BTreeMap<String, Delegation> {
    let Ok(key) = public(dir) else {
        return BTreeMap::new();
    };
    let all: BTreeMap<String, Delegation> = std::fs::read_to_string(dir.join(DELEGATIONS))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    all.into_iter()
        .filter(|(id, d)| identity::verify_delegation(d, &key).ok().as_ref() == Some(id))
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn parse(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let v: Option<Vec<u8>> = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect();
    v?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "castcorder-installkey-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_install_key_is_made_once_and_kept() {
        let dir = scratch("once");
        let a = public(&dir).unwrap();
        assert_eq!(public(&dir).unwrap(), a, "the same key after a restart");
        std::fs::write(dir.join(FILE), "nonsense").unwrap();
        assert!(
            public(&dir).is_err(),
            "a damaged key is never silently replaced"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The call window's delegation is kept only for this install's key.
    // transfers: T1
    #[test]
    fn only_a_delegation_for_this_install_s_key_is_kept() {
        let dir = scratch("deleg");
        let key: [u8; 32] = castcorder_link::wire::unb64(&public(&dir).unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let window = identity::device_id(&identity::public_key(&[3; 32]));
        let d = identity::sign_delegation(&[3; 32], &key, 5);
        assert_eq!(save(&dir, &d), Ok(window.clone()));
        assert_eq!(load(&dir).get(&window), Some(&d));
        let other = identity::sign_delegation(&[4; 32], &identity::public_key(&[9; 32]), 5);
        assert!(save(&dir, &other).is_err());
        assert_eq!(load(&dir).len(), 1);
        // A new install key (the folder copied elsewhere and its key
        // remade): the old delegations no longer count.
        std::fs::remove_file(dir.join(FILE)).unwrap();
        assert!(load(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
