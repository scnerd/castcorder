//! One deployment passing its rendezvous connections to another (cast-lxt.5).
//!
//! The project's rendezvous has two addresses in two Cloudflare accounts, and
//! a host and its guests may each use either, so both must reach the same
//! mailbox. One deployment holds the mailboxes; the other passes every `/ws`
//! on to it. The rate limits count client addresses, which the receiving
//! deployment can only learn from the passing one, so the passing one names
//! the client in [`IP_HEADER`] and proves it may do so with the key the two
//! share, in [`KEY_HEADER`].

use std::net::IpAddr;

/// The header naming the client's address on a passed-on connection.
pub const IP_HEADER: &str = "X-Castcorder-Client-IP";
/// The header carrying the key the two deployments share.
pub const KEY_HEADER: &str = "X-Castcorder-Forward-Key";

/// The client address of a passed-on connection, or `None` when the
/// connection was not passed on by a deployment that knows `key` (anyone may
/// send these headers, so without the right key they mean nothing).
pub fn client_ip(ip: Option<&str>, sent: Option<&str>, key: Option<&str>) -> Option<IpAddr> {
    let key = key.filter(|k| !k.is_empty())?;
    if !same(sent?.as_bytes(), key.as_bytes()) {
        return None;
    }
    ip?.trim().parse().ok()
}

/// Equality that takes as long whatever differs.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::client_ip;

    #[test]
    fn only_a_deployment_with_the_key_names_the_client() {
        let ip = Some("203.0.113.9");
        let want = Some("203.0.113.9".parse().unwrap());
        assert_eq!(client_ip(ip, Some("k3y"), Some("k3y")), want);
        for (sent, key) in [
            (Some("wrong"), Some("k3y")),
            (Some("k3x"), Some("k3y")),
            (None, Some("k3y")),
            (Some("k3y"), None),
            (Some(""), Some("")),
            (None, None),
        ] {
            assert_eq!(client_ip(ip, sent, key), None, "{sent:?} {key:?}");
        }
        assert_eq!(client_ip(None, Some("k3y"), Some("k3y")), None);
        assert_eq!(client_ip(Some("nonsense"), Some("k3y"), Some("k3y")), None);
    }
}
