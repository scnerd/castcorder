//! The rooms the app's call window joined on other hosts, kept for the
//! home (cast-n56.9). The call window's browser profile holds the list and
//! the device key (another origin than the home, which cannot read either),
//! so the window hands the list to the app, which saves it here as
//! `<library>/joined-rooms.json`; the host machine's own page reads it back
//! through `GET /joined-rooms`. It is what the window last said.
//!
//! How those rooms are now (`GET /joined-rooms/status`, asked by the home
//! while it is looked at) comes from their hosts ([`Asks`]): the same sealed
//! status query the call window's lobby makes (castcorder-host
//! `call::status`), one per host, signed with the install's key and the call
//! window's delegation, so the host answers what that window would be there. A
//! host from before it took a delegation says nothing about the room; it is
//! asked again as this install, whose person it may trust.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use castcorder_link::identity::{self, Delegation, device_id};
use castcorder_link::person::DeviceCert;
use castcorder_link::wire::{AnswerPlain, HostStatus, OfferPlain, RoomStatus, from_json, to_json};
use castcorder_link::{CallLink, GuestSeal};
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::person::Exchange;

/// The file in the library.
pub const FILE: &str = "joined-rooms.json";

/// The most the file may hold.
const MAX_BYTES: usize = 512 * 1024;

/// Save `json`, a JSON array, replacing the last list.
pub fn save(library: &Path, json: &str) -> Result<(), String> {
    if json.len() > MAX_BYTES {
        return Err("the list of joined rooms is too large".into());
    }
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(serde_json::Value::Array(_)) => {}
        _ => return Err("the list of joined rooms is not a JSON array".into()),
    }
    write(library, json).map_err(|e| e.to_string())
}

fn write(library: &Path, json: &str) -> io::Result<()> {
    std::fs::create_dir_all(library)?;
    let tmp = library.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, library.join(FILE))
}

/// The saved list as JSON; `[]` when there is none (or it is damaged).
pub fn read(library: &Path) -> String {
    std::fs::read_to_string(library.join(FILE))
        .ok()
        .filter(|t| matches!(serde_json::from_str(t), Ok(serde_json::Value::Array(_))))
        .unwrap_or_else(|| "[]".into())
}

/// The most hosts asked at once: the rooms last joined come first.
const MAX_HOSTS: usize = 16;

/// How long one host may take to answer.
const WAIT: Duration = Duration::from_secs(8);

/// A joined room, as far as asking about it needs (the client's
/// `rejoin::Room`).
#[derive(Clone, Debug, Default, Deserialize)]
struct Saved {
    #[serde(default)]
    url: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    room: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    removed: bool,
}

impl Saved {
    /// Its call link, if it has one that leads to its host.
    fn link(&self) -> Option<CallLink> {
        CallLink::parse(&self.url)
            .ok()
            .filter(|l| l.host.encode() == self.host)
    }
}

fn saved(library: &Path) -> Vec<Saved> {
    serde_json::from_str::<Vec<serde_json::Value>>(&read(library))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect()
}

/// How a joined room's host is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostIs {
    /// It answered.
    Online,
    /// It is not online.
    Offline,
    /// It answered that the room's link is no longer its link, and did not
    /// give this install the new one.
    LinkChanged,
    /// Nothing is known (no way to reach it now, or it refused).
    Unknown,
}

/// A joined room as its host tells it now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Said {
    /// The host's id.
    pub host: String,
    /// The room.
    pub room: String,
    /// How its host is.
    pub state: HostIs,
    /// What the host said of the room, if it knows this install there.
    pub status: Option<RoomStatus>,
}

/// Who asks: the key that signs, and what vouches for it.
struct Asker {
    key: [u8; 32],
    delegation: Option<Delegation>,
    cert: Option<DeviceCert>,
}

/// Asks the hosts of the joined rooms, and keeps their last answers.
#[derive(Default)]
pub struct Asks {
    /// The rendezvous the hosts are reached through.
    base: Option<String>,
    /// The app's own key and its call window's delegations.
    delivery: Option<crate::delivery::Delivery>,
    last: Mutex<HashMap<(String, String), Said>>,
}

impl Asks {
    /// Ask through the rendezvous at `base`, as the app of `delivery`.
    pub fn new(base: Option<String>, delivery: Option<crate::delivery::Delivery>) -> Self {
        Self {
            base,
            delivery,
            ..Self::default()
        }
    }

    /// Ask every joined room's host how the room is.
    pub fn ask(&self, library: &Path, contacts: &crate::contact::Contacts) -> Vec<Said> {
        let rooms: Vec<Saved> = saved(library).into_iter().filter(|r| !r.removed).collect();
        let me = contacts.me();
        let mut askers = Vec::new();
        if let Some(d) = &self.delivery {
            let key = castcorder_link::wire::b64(&identity::public_key(&d.key));
            // The call window's device now: the one that vouched last.
            let delegation = d
                .owed
                .delegations()
                .into_iter()
                .filter(|d| identity::verify_delegation(d, &key).is_ok())
                .max_by_key(|d| d.ts);
            if delegation.is_some() {
                askers.push(Asker {
                    key: d.key,
                    delegation,
                    cert: None,
                });
            }
        }
        askers.push(Asker {
            key: me.key.secret(),
            delegation: None,
            cert: Some(me.cert),
        });
        let mut hosts: Vec<(&Saved, CallLink)> = Vec::new();
        for r in &rooms {
            if let Some(l) = r.link()
                && hosts.len() < MAX_HOSTS
                && !hosts.iter().any(|(_, h)| h.host == l.host)
            {
                hosts.push((r, l));
            }
        }
        let lan = contacts.lan();
        let base = self.base.as_deref();
        let answers: HashMap<String, (String, Result<HostStatus, String>)> =
            std::thread::scope(|s| {
                let asked: Vec<_> = hosts
                    .iter()
                    .map(|(r, link)| {
                        let askers = &askers;
                        s.spawn(move || {
                            let mut exchange = |sealed: &[u8]| {
                                crate::lan::exchange(lan, base, &link.host, sealed, WAIT)
                            };
                            let a = ask_host(askers, link, &r.room, &mut exchange);
                            (r.host.clone(), (r.room.clone(), a))
                        })
                    })
                    .collect();
                asked.into_iter().filter_map(|t| t.join().ok()).collect()
            });
        let out: Vec<Said> = rooms
            .iter()
            .filter_map(|r| {
                let (via, answer) = answers.get(&r.host)?;
                Some(said(r, via, answer))
            })
            .collect();
        if let Ok(mut last) = self.last.lock() {
            *last = out
                .iter()
                .map(|s| ((s.host.clone(), s.room.clone()), s.clone()))
                .collect();
        }
        out
    }

    /// The invite to a joined room: only a producer there invites from the
    /// home (as only a producer sees the People panel in the call), with the
    /// link its host last gave.
    pub fn invite(
        &self,
        library: &Path,
        host: &str,
        room: &str,
    ) -> Result<castcorder_protocol::RoomInvite, String> {
        let r = saved(library)
            .into_iter()
            .find(|r| r.host == host && r.room == room && !r.removed)
            .ok_or("this app has not joined that room")?;
        let last = self.last.lock().ok().and_then(|l| {
            l.get(&(host.to_string(), room.to_string()))
                .and_then(|s| s.status.clone())
        });
        let status = last
            .filter(|s| s.producer)
            .ok_or("only a producer of that room can invite people to it")?;
        let link = match status.link {
            Some(l) => l,
            None => r
                .link()
                .map(|_| r.url)
                .ok_or("this room has no call link")?,
        };
        Ok(castcorder_protocol::RoomInvite {
            room: r.room,
            link,
            in_call: status.in_call,
            title: status
                .title
                .filter(|t| !t.is_empty())
                .or(Some(r.title).filter(|t| !t.is_empty())),
        })
    }
}

/// What `answer`, asked through the link of room `via`, says of `r`.
fn said(r: &Saved, via: &str, answer: &Result<HostStatus, String>) -> Said {
    let (state, status) = match answer {
        Ok(st) => {
            let status = st.rooms.iter().find(|s| s.room == r.room).cloned();
            let given = status
                .as_ref()
                .is_some_and(|s| s.link.is_some() || s.removed);
            if st.link_changed && via == r.room && !given {
                (HostIs::LinkChanged, None)
            } else {
                (HostIs::Online, status)
            }
        }
        Err(e) if e.starts_with("host_offline") => (HostIs::Offline, None),
        Err(e) => {
            debug!(host = %r.host, error = %e, "joined room: status unknown");
            (HostIs::Unknown, None)
        }
    };
    Said {
        host: r.host.clone(),
        room: r.room.clone(),
        state,
        status,
    }
}

/// Ask `link`'s host as each of `askers` in turn until it knows `room`; its
/// last answer.
fn ask_host(
    askers: &[Asker],
    link: &CallLink,
    room: &str,
    exchange: &mut Exchange<'_>,
) -> Result<HostStatus, String> {
    let mut last = Err("nobody to ask as".to_string());
    for a in askers {
        last = query(a, link, exchange);
        match &last {
            Ok(st) if !st.rooms.iter().any(|r| r.room == room) => {}
            _ => break,
        }
    }
    last
}

/// One sealed status query to `link`'s host.
fn query(a: &Asker, link: &CallLink, exchange: &mut Exchange<'_>) -> Result<HostStatus, String> {
    let random: [u8; 32] = crate::rendezvous::random().map_err(|e| e.to_string())?;
    let nonce = castcorder_link::wire::b64(&random);
    let to = &link.host;
    let mut proof = identity::sign_offer(&a.key, &to.encode(), None, crate::wall_ms(), &nonce);
    proof.delegation = a.delegation.clone();
    let plain = OfferPlain {
        secret: link.secret.encode(),
        name: "status".into(),
        sdp: nonce,
        device: device_id(&identity::public_key(&a.key)),
        password: None,
        proof: Some(proof),
        sync_only: false,
        status: true,
        call: None,
        cert: a.cert.clone(),
        link: None,
        contact: None,
        contact_link: false,
        presence: None,
    };
    let eph = crate::rendezvous::random().map_err(|e| e.to_string())?;
    let (sealed, guest) =
        GuestSeal::seal(to, eph, to_json(&plain).as_bytes()).map_err(|e| e.to_string())?;
    let reply = exchange(&sealed)?;
    let opened = guest
        .open_reply(&reply)
        .map_err(|e| format!("answer could not be opened: {e}"))?;
    match from_json::<AnswerPlain>(&String::from_utf8_lossy(&opened)) {
        Some(AnswerPlain::Status(st)) => Ok(st),
        Some(AnswerPlain::Rejected(why)) => Err(why),
        _ => Err("not an answer to a status query".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(room: &str) -> Saved {
        Saved {
            host: "h".into(),
            room: room.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_replaced_link_counts_only_for_the_room_asked_through_it() {
        let known = |room: &str, link: Option<&str>| RoomStatus {
            room: room.into(),
            link: link.map(String::from),
            live: true,
            ..Default::default()
        };
        let answer = |rooms| {
            Ok(HostStatus {
                rooms,
                link_changed: true,
                ..Default::default()
            })
        };
        // A guest without the new link is told to ask for it.
        let a = answer(vec![known("a", None), known("b", None)]);
        assert_eq!(said(&joined("a"), "a", &a).state, HostIs::LinkChanged);
        let b = said(&joined("b"), "a", &a);
        assert_eq!(b.state, HostIs::Online);
        assert!(b.status.unwrap().live);
        // A trusted device was given it.
        let a = answer(vec![known("a", Some("https://x/#new"))]);
        let a = said(&joined("a"), "a", &a);
        assert_eq!(a.state, HostIs::Online);
        assert_eq!(a.status.unwrap().link.as_deref(), Some("https://x/#new"));
    }

    #[test]
    fn only_a_host_said_to_be_offline_is_offline() {
        let state = |e: &str| said(&joined("a"), "a", &Err(e.to_string())).state;
        assert_eq!(
            state("host_offline: that host is not online"),
            HostIs::Offline
        );
        assert_eq!(state("rendezvous unreachable: x"), HostIs::Unknown);
    }

    #[test]
    fn the_last_saved_list_is_read_back_and_junk_is_refused() {
        let dir = std::env::temp_dir().join(format!("castcorder-joined-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read(&dir), "[]");
        save(&dir, r#"[{"room":"a"}]"#).unwrap();
        assert_eq!(read(&dir), r#"[{"room":"a"}]"#);
        save(&dir, "[]").unwrap();
        assert_eq!(read(&dir), "[]");
        save(&dir, r#"[{"room":"b"}]"#).unwrap();
        for bad in ["", "{}", "\"x\"", "[1,", "null"] {
            assert!(save(&dir, bad).is_err(), "{bad}");
        }
        assert!(save(&dir, &format!("[\"{}\"]", "x".repeat(MAX_BYTES))).is_err());
        assert_eq!(
            read(&dir),
            r#"[{"room":"b"}]"#,
            "refusals keep the last list"
        );
        std::fs::write(dir.join(FILE), "garbage").unwrap();
        assert_eq!(read(&dir), "[]");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
