//! Who was in the call during this take and is no longer (pure, so native
//! tests cover it). A tile that goes away is easy to miss while everyone
//! looks at the one talking, and the roll-up counts only those still here:
//! it said "2 of 2 recording" after the third person dropped (walkthrough,
//! 2026-12-23).

/// The people a producer has seen in the call since the take started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dropouts {
    /// Every device seen during the take, with its latest name.
    seen: Vec<(String, String)>,
    /// Of those, the devices not in the call now.
    gone: Vec<String>,
}

impl Dropouts {
    /// The call's people (device, name) as the host last listed them, and
    /// whether a take records. Between takes nobody is missed: people come
    /// and go.
    pub fn update(&mut self, recording: bool, present: &[(String, String)]) {
        if !recording {
            *self = Self::default();
            return;
        }
        for (device, name) in present {
            match self.seen.iter_mut().find(|(d, _)| d == device) {
                Some((_, n)) => n.clone_from(name),
                None => self.seen.push((device.clone(), name.clone())),
            }
        }
        self.gone = self
            .seen
            .iter()
            .map(|(d, _)| d)
            .filter(|d| !present.iter().any(|(p, _)| p == *d))
            .cloned()
            .collect();
    }

    /// The names of those missing, in the order they were first seen.
    pub fn names(&self) -> Vec<String> {
        self.seen
            .iter()
            .filter(|(d, _)| self.gone.contains(d))
            .map(|(_, n)| n.clone())
            .collect()
    }
}

/// Names as said in a sentence: "Greg", "Greg and Rachel", "Greg, Bo and
/// Rachel".
pub fn list(names: &[&str]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// The banner's two parts for the people missing; `None` when nobody is.
pub fn text(names: &[String]) -> Option<(String, &'static str)> {
    let who = list(&names.iter().map(String::as_str).collect::<Vec<_>>());
    if names.is_empty() {
        return None;
    }
    if names.len() == 1 {
        return Some((
            format!("{who} is no longer in the call"),
            "If only their connection dropped, their device keeps recording and rejoins by itself.",
        ));
    }
    Some((
        format!("{who} are no longer in the call"),
        "If only their connections dropped, their devices keep recording and rejoin by themselves.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people(names: &[&str]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|n| (format!("dev-{n}"), n.to_string()))
            .collect()
    }

    #[test]
    fn someone_who_drops_mid_take_is_missed_until_they_return() {
        let mut d = Dropouts::default();
        d.update(true, &people(&["David", "Rachel"]));
        assert!(d.names().is_empty());
        // Greg joins late, then both guests drop.
        d.update(true, &people(&["David", "Rachel", "Greg"]));
        d.update(true, &people(&["David"]));
        assert_eq!(d.names(), ["Rachel", "Greg"]);
        d.update(true, &people(&["David", "Rachel"]));
        assert_eq!(d.names(), ["Greg"]);
    }

    #[test]
    fn nobody_is_missed_between_takes() {
        let mut d = Dropouts::default();
        d.update(false, &people(&["David", "Rachel"]));
        d.update(true, &people(&["David"]));
        assert!(d.names().is_empty(), "left before the take");
        d.update(true, &people(&["David", "Greg"]));
        d.update(true, &people(&["David"]));
        d.update(false, &people(&["David"]));
        assert!(d.names().is_empty(), "the take is over");
    }

    #[test]
    fn the_banner_names_them() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(text(&[]), None);
        assert_eq!(
            text(&names(&["Rachel"])).unwrap().0,
            "Rachel is no longer in the call"
        );
        assert_eq!(
            text(&names(&["A", "B", "C"])).unwrap().0,
            "A, B and C are no longer in the call"
        );
    }
}
