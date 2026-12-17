//! Every host's call link the app has opened, remembered across restarts
//! (cast-5vyz): one link per host, newest first. At start (at login too)
//! the newest one reopens in the hidden call window and every other one in
//! a hidden sync window of its own ([`crate::sync_windows`]), so each page
//! delivers whatever the outbox still holds for its host over a sync-only
//! connection (docs/design.md "Background sync"), without joining. A guest
//! owing files to two hosts no longer holds the first host's files until it
//! opens that host's link again: only whether both apps run matters.

use std::io;
use std::path::Path;

use castcorder_link::CallLink;

use crate::deeplink;

/// The file in the app's data folder: one `castcorder://` link per line,
/// newest first, at most one per host.
pub const FILE: &str = "call-links";

/// The file before cast-5vyz: the last link alone. Still read, so an
/// upgraded app keeps it.
pub const LEGACY_FILE: &str = "last-call-link";

/// How many hosts are remembered; the oldest beyond this is forgotten.
pub const MAX_HOSTS: usize = 32;

/// A remembered call link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remembered {
    /// The host's id (base64url), which the link names.
    pub host: String,
    /// The https call link to open.
    pub url: String,
}

/// The host a call link (`castcorder://` or https, the page's own URL with
/// any query) names, and the link as `castcorder://` without the query, if
/// it is one.
fn parse(link: &str) -> Option<(String, String)> {
    let link = link.trim();
    let (scheme, rest) = link.split_once("://")?;
    let (before, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let before = before.split_once('?').map_or(before, |(b, _)| b);
    let deep = if scheme.eq_ignore_ascii_case("https") {
        if fragment.is_empty() {
            return None;
        }
        format!("{}://{before}#{fragment}", deeplink::SCHEME)
    } else if scheme.eq_ignore_ascii_case(deeplink::SCHEME) {
        link.to_string()
    } else {
        return None;
    };
    let url = deeplink::call_link(&deep).ok()?;
    let (_, fragment) = url.split_once('#')?;
    let host = CallLink::parse_fragment(fragment).ok()?.host.encode();
    Some((host, deep))
}

/// The host a call link (`castcorder://`, or a page's https URL) names.
pub fn host_of(link: &str) -> Option<String> {
    parse(link).map(|(host, _)| host)
}

/// The https call link a page's URL stands for, without the page's query
/// (`?call=` would rejoin a call): what a sync window opens.
pub fn sync_url(link: &str) -> Option<String> {
    parse(link).and_then(|(_, deep)| deeplink::call_link(&deep).ok())
}

/// Remember `link` (a `castcorder://` link, or a call page's https URL) as
/// the newest; it replaces any older link of the same host.
pub fn remember(dir: &Path, link: &str) -> io::Result<()> {
    let (host, deep) = parse(link).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "not a call link".to_string())
    })?;
    let mut lines = vec![deep];
    lines.extend(
        stored(dir)
            .into_iter()
            .filter(|l| parse(l).is_some_and(|(h, _)| h != host)),
    );
    lines.truncate(MAX_HOSTS);
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, lines.join("\n") + "\n")?;
    std::fs::rename(tmp, dir.join(FILE))
}

/// The links as stored, newest first: the file, else the legacy one.
fn stored(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(FILE))
        .or_else(|_| std::fs::read_to_string(dir.join(LEGACY_FILE)))
        .unwrap_or_default();
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Every remembered host's https call link, newest first; lines that no
/// longer parse are skipped, and only a host's newest link counts.
pub fn recall_all(dir: &Path) -> Vec<Remembered> {
    let mut out: Vec<Remembered> = Vec::new();
    for line in stored(dir) {
        let Some((host, deep)) = parse(&line) else {
            continue;
        };
        if out.iter().any(|r| r.host == host) {
            continue;
        }
        if let Ok(url) = deeplink::call_link(&deep) {
            out.push(Remembered { host, url });
        }
    }
    out
}

/// The https call link of the newest remembered link, if any.
pub fn recall(dir: &Path) -> Option<String> {
    recall_all(dir).into_iter().next().map(|r| r.url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(host: u8, secret: u8) -> String {
        let fragment = CallLink {
            host: castcorder_link::HostKey::from_secret([host; 32]).id(),
            secret: castcorder_link::CallSecret([secret; 16]),
        }
        .fragment();
        format!("castcorder://rv.example.org/v/1.2.3/#{fragment}")
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "castcorder-remembered-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_last_link_is_recalled_as_its_https_link() {
        let dir = scratch("last");
        assert_eq!(recall(&dir), None);
        let link = link(7, 5);
        remember(&dir, &link).unwrap();
        assert_eq!(recall(&dir), deeplink::call_link(&link).ok());
        assert!(
            recall(&dir)
                .unwrap()
                .starts_with("https://rv.example.org/v/1.2.3/#")
        );
        // Not a call link: refused, the last one stays.
        assert!(remember(&dir, "castcorder://rv.example.org/").is_err());
        assert_eq!(recall(&dir), deeplink::call_link(&link).ok());
        // A damaged file recalls nothing.
        std::fs::write(dir.join(FILE), "garbage").unwrap();
        assert_eq!(recall(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// cast-5vyz: a guest that joined host A, then host B, still has A's
    /// link after a restart, so A's files are not held until A's link is
    /// opened again.
    #[test]
    fn every_host_s_link_is_remembered_not_only_the_last() {
        let dir = scratch("every");
        let (a, b) = (link(1, 1), link(2, 1));
        remember(&dir, &a).unwrap();
        remember(&dir, &b).unwrap();
        let all = recall_all(&dir);
        assert_eq!(
            all.iter().map(|r| r.url.clone()).collect::<Vec<_>>(),
            vec![
                deeplink::call_link(&b).unwrap(),
                deeplink::call_link(&a).unwrap()
            ],
            "newest first, both hosts kept"
        );
        assert_eq!(all[0].host, host_of(&b).unwrap());
        assert_eq!(all[1].host, host_of(&a).unwrap());
        assert_ne!(all[0].host, all[1].host);
        // A's regenerated link replaces A's old one and becomes the newest.
        let a2 = link(1, 9);
        remember(&dir, &a2).unwrap();
        let all = recall_all(&dir);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].url, deeplink::call_link(&a2).unwrap());
        assert_eq!(all[1].url, deeplink::call_link(&b).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_legacy_last_link_is_kept_by_an_upgraded_app() {
        let dir = scratch("legacy");
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (link(1, 1), link(2, 1));
        std::fs::write(dir.join(LEGACY_FILE), &a).unwrap();
        assert_eq!(recall(&dir), deeplink::call_link(&a).ok());
        remember(&dir, &b).unwrap();
        assert_eq!(recall_all(&dir).len(), 2, "the legacy link carried over");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_s_https_url_is_remembered_without_its_query() {
        let dir = scratch("https");
        let deep = link(3, 4);
        let page = deeplink::call_link(&deep).unwrap();
        let (before, fragment) = page.split_once('#').unwrap();
        let with_query = format!("{before}?call=c1#{fragment}");
        assert_eq!(host_of(&with_query), host_of(&deep));
        assert_eq!(sync_url(&with_query).as_deref(), Some(page.as_str()));
        remember(&dir, &with_query).unwrap();
        assert_eq!(recall(&dir).as_deref(), Some(page.as_str()));
        assert_eq!(host_of("https://rv.example.org/v/1.2.3/"), None);
        assert_eq!(host_of("http://127.0.0.1:27801/?room=x"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn at_most_max_hosts_are_kept_newest_first() {
        let dir = scratch("cap");
        for i in 0..(MAX_HOSTS as u8 + 3) {
            remember(&dir, &link(i + 1, 1)).unwrap();
        }
        let all = recall_all(&dir);
        assert_eq!(all.len(), MAX_HOSTS);
        assert_eq!(all[0].host, host_of(&link(MAX_HOSTS as u8 + 3, 1)).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
