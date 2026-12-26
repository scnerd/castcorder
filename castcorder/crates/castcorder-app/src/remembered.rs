//! The call link the app last opened, remembered across restarts: at start
//! (at login too) the app reopens it in a hidden call window, whose page
//! delivers whatever the outbox still holds for that host over a sync-only
//! connection (docs/design.md "Background sync"), without joining.
//!
//! Every host's latest call link is kept too ([`links`]): the install's
//! delivery service reaches each host it owes through it (cast-5vyz), not
//! only the last one opened.

use std::io;
use std::path::Path;

use crate::deeplink;

/// The file in the app's data folder.
pub const FILE: &str = "last-call-link";

/// The file of every host's latest call link, one `castcorder://` link a
/// line.
pub const LINKS: &str = "call-links";

/// Remember `link` (a `castcorder://` link) as the last one opened, and as
/// its host's latest.
pub fn remember(dir: &Path, link: &str) -> io::Result<()> {
    // A call it names is for this time only: reopened, it would start (or
    // continue) that call again.
    let link = &deeplink::without_call(link);
    let https =
        deeplink::call_link(link).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    std::fs::create_dir_all(dir)?;
    let host = host_of(&https);
    let mut before = read_links(dir);
    // The last link from before the list was kept.
    if let Ok(last) = std::fs::read_to_string(dir.join(FILE))
        && let Ok(last_https) = deeplink::call_link(last.trim())
        && !before.iter().any(|l| {
            deeplink::call_link(l)
                .ok()
                .is_some_and(|u| host_of(&u) == host_of(&last_https))
        })
    {
        before.push(last.trim().to_string());
    }
    let mut kept: Vec<String> = before
        .into_iter()
        .filter(|l| {
            deeplink::call_link(l)
                .ok()
                .is_some_and(|u| host_of(&u) != host)
        })
        .collect();
    kept.push(link.trim().to_string());
    write(dir, LINKS, &kept.join("\n"))?;
    write(dir, FILE, link.trim())
}

fn write(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, dir.join(name))
}

fn host_of(https: &str) -> Option<String> {
    castcorder_link::CallLink::parse(https)
        .ok()
        .map(|l| l.host.encode())
}

fn read_links(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join(LINKS))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// The https call link of every host a link was opened for, the latest of
/// each (the last one opened included, also when it was remembered before
/// [`LINKS`] was kept).
pub fn links(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = read_links(dir)
        .iter()
        .filter_map(|l| deeplink::call_link(l).ok())
        .collect();
    if let Some(last) = recall(dir)
        && !out.iter().any(|l| host_of(l) == host_of(&last))
    {
        out.push(last);
    }
    out
}

/// The https call link of the last `castcorder://` link opened, if one was
/// remembered and still parses.
pub fn recall(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
    deeplink::call_link(text.trim()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_link_is_recalled_as_its_https_link() {
        let dir =
            std::env::temp_dir().join(format!("castcorder-remembered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(recall(&dir), None);
        let fragment = castcorder_link::CallLink {
            host: castcorder_link::HostKey::from_secret([7; 32]).id(),
            secret: castcorder_link::CallSecret([5; 16]),
        }
        .fragment();
        let link = format!("castcorder://rv.example.org/v/1.2.3/#{fragment}");
        remember(&dir, &link).unwrap();
        assert_eq!(recall(&dir), deeplink::call_link(&link).ok());
        assert!(
            recall(&dir)
                .unwrap()
                .starts_with("https://rv.example.org/v/1.2.3/#")
        );
        // The call a link names is not remembered with it.
        remember(&dir, &link.replace("/#", "/?call=new#")).unwrap();
        assert_eq!(recall(&dir), deeplink::call_link(&link).ok());
        assert_eq!(links(&dir), vec![recall(&dir).unwrap()]);
        // Not a call link: refused, the last one stays.
        assert!(remember(&dir, "castcorder://rv.example.org/").is_err());
        assert_eq!(recall(&dir), deeplink::call_link(&link).ok());
        assert_eq!(links(&dir), vec![recall(&dir).unwrap()]);
        // A damaged file recalls nothing.
        std::fs::write(dir.join(FILE), "garbage").unwrap();
        assert_eq!(recall(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every host keeps its latest link: a second host's link adds to the
    /// list, a new link of the first replaces its old one.
    #[test]
    fn every_hosts_latest_link_is_kept() {
        let dir = std::env::temp_dir().join(format!("castcorder-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let link = |host: u8, secret: u8| {
            let f = castcorder_link::CallLink {
                host: castcorder_link::HostKey::from_secret([host; 32]).id(),
                secret: castcorder_link::CallSecret([secret; 16]),
            }
            .fragment();
            format!("castcorder://rv.example.org/v/1.2.3/#{f}")
        };
        let https = |l: &str| deeplink::call_link(l).unwrap();
        // Remembered before the list was kept: the last link alone.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), link(1, 1)).unwrap();
        assert_eq!(links(&dir), vec![https(&link(1, 1))]);
        remember(&dir, &link(2, 1)).unwrap();
        let mut got = links(&dir);
        got.sort();
        let mut want = vec![https(&link(1, 1)), https(&link(2, 1))];
        want.sort();
        assert_eq!(got, want, "the older host's link from before stays");
        remember(&dir, &link(1, 2)).unwrap();
        remember(&dir, &link(1, 3)).unwrap();
        let mut got = links(&dir);
        got.sort();
        let mut want = vec![https(&link(1, 3)), https(&link(2, 1))];
        want.sort();
        assert_eq!(got, want, "one link per host, the latest");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
