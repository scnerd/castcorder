//! Opening a web page in the system browser, never in the app's own
//! windows (which load only the host's pages and the rendezvous'): the
//! home's "Report a bug" link and the tray item (cast-0wr), and links people
//! put in a call's chat, which a page asks to open in a new window.

use std::process::Command;

/// Open `url` in the system browser; false if it is not the bug-report page
/// or no opener could be started.
pub fn open_bug_report(url: &str) -> bool {
    castcorder_core::bugreport::is_bug_report(url) && open(url)
}

/// Whether a page may have `url` opened in the system browser: a web page
/// (`http`, `https`) or a mail address (`mailto`), nothing that could run a
/// program or read a file (`file:`, `javascript:`, other apps' schemes).
pub fn may_open(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    match u.scheme() {
        "http" | "https" => u.host_str().is_some_and(|h| !h.is_empty()),
        "mailto" => !u.path().is_empty(),
        _ => false,
    }
}

/// A link a page asked to open in a new window (a chat link): opened in the
/// system browser when [`may_open`] allows it; whether it was.
pub fn open_link(url: &str) -> bool {
    may_open(url) && open(url)
}

fn open(url: &str) -> bool {
    #[cfg(windows)]
    let mut cmd = {
        // rundll32 takes the address as one argument; `start` would need `&` escaped.
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.spawn().is_ok()
}

/// The bug-report page for this app: its version and operating system filled in.
pub fn bug_report_url() -> String {
    castcorder_core::bugreport::url(env!("CARGO_PKG_VERSION"), std::env::consts::OS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_pages_and_mail_addresses_open_outside() {
        for ok in [
            "https://example.com/x?y=1#z",
            "http://example.com",
            "HTTPS://EXAMPLE.COM",
            "mailto:a@b.c",
        ] {
            assert!(may_open(ok), "{ok}");
        }
        for bad in [
            "javascript:alert(1)",
            "file:///C:/Windows/System32/calc.exe",
            "castcorder://join#x",
            "ms-settings:privacy",
            "data:text/html,hi",
            "https://",
            "mailto:",
            "not a url",
            "",
        ] {
            assert!(!may_open(bad), "{bad}");
        }
    }
}
