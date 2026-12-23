//! What tabs of one browser say to each other about the call they are in
//! (pure; `app/othertab.rs` carries it).

/// How long an answer counts. A tab that left or closed no longer answers, so
/// the lobby's notice goes this long after its last one.
pub const WAIT_MS: f64 = 5000.0;

/// A message between tabs, about one host's call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    /// A lobby asks whether another tab is in the call.
    WhoIsIn,
    /// A tab in the call answers.
    IAm,
}

/// The message as text, for the host with `scope` ([`crate::scope`]).
pub fn say(said: Said, scope: &str) -> String {
    let word = match said {
        Said::WhoIsIn => "who",
        Said::IAm => "in",
    };
    format!("{word} {scope}")
}

/// What `text` says about the host with `scope`: nothing if it is about
/// another host, or is no such message.
pub fn parse(text: &str, scope: &str) -> Option<Said> {
    let (word, about) = text.split_once(' ')?;
    if about != scope {
        return None;
    }
    match word {
        "who" => Some(Said::WhoIsIn),
        "in" => Some(Said::IAm),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_understand_each_other_about_one_host_only() {
        for said in [Said::WhoIsIn, Said::IAm] {
            assert_eq!(parse(&say(said, "link-abc"), "link-abc"), Some(said));
            assert_eq!(parse(&say(said, "link-abc"), "link-xyz"), None);
        }
        assert_eq!(parse("in", "link-abc"), None);
        assert_eq!(parse("hello link-abc", "link-abc"), None);
    }
}
