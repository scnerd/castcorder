//! Marks a producer drops during a take, as the page words them. Pure, so
//! native tests cover it.

use castcorder_protocol::TakeMark;

/// The names offered for a new mark, in the order of their keys (1, 2, 3).
pub const NAMES: [&str; 3] = ["Retake", "Good bit", "Cut"];

/// How far into its take a mark is: `0:42`, `1:02:03`.
pub fn at(m: &TakeMark) -> String {
    crate::takes::clock(m.at_ms / 1000)
}

/// What a mark is called in the files too: its name, else its number.
pub fn label(m: &TakeMark) -> String {
    if m.name.is_empty() {
        format!("Mark {}", m.id)
    } else {
        m.name.clone()
    }
}

/// What a key pressed anywhere in the call does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Mark this moment.
    Mark,
    /// Name the mark just dropped as this one of [`NAMES`].
    Name(usize),
}

/// What `key` does while a producer's take records: `M`, as in audio and
/// video editors, marks; 1 to 3 name the mark just dropped (`fresh`).
pub fn key(key: &str, fresh: bool) -> Option<Key> {
    match key {
        "m" | "M" => Some(Key::Mark),
        k if fresh => {
            let n: usize = k.parse().ok()?;
            (1..=NAMES.len()).contains(&n).then(|| Key::Name(n - 1))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_reads_as_its_time_and_name() {
        let mut m = TakeMark {
            id: 4,
            at_ms: 42_900,
            by: "David".into(),
            name: String::new(),
        };
        assert_eq!((at(&m).as_str(), label(&m).as_str()), ("0:42", "Mark 4"));
        m.at_ms = 3_723_000;
        m.name = "Retake".into();
        assert_eq!((at(&m).as_str(), label(&m).as_str()), ("1:02:03", "Retake"));
    }

    #[test]
    fn numbers_name_only_a_mark_just_dropped() {
        assert_eq!(key("m", false), Some(Key::Mark));
        assert_eq!(key("1", false), None);
        assert_eq!(key("3", true), Some(Key::Name(2)));
        assert_eq!(key("4", true), None);
        assert_eq!(key("0", true), None);
        assert_eq!(key("Tab", true), None);
    }
}
