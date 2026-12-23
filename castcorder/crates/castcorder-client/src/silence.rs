//! Whether a recorded microphone gives any sound at all: one that is muted
//! on its own switch, unplugged behind an interface, or turned all the way
//! down records perfect silence, and nothing else in the call says so.
//! Free of the browser, so it is unit tested.
//!
//! A real microphone always has some noise. Peaks under [`FLOOR`] mean
//! nothing arrives. A noise gate can also give true silence between
//! sentences, so a microphone that was heard gets longer than one never
//! heard since it was opened.

/// The peak (0 to 1) below which a microphone gives nothing: -80 dBFS.
pub const FLOOR: f64 = 1e-4;
/// How long a microphone never heard since it was opened may be silent (ms).
pub const NEVER_HEARD_MS: f64 = 8_000.0;
/// How long one that was heard before may be silent (ms).
pub const HEARD_MS: f64 = 60_000.0;

/// One microphone's silence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Silence {
    since: Option<f64>,
    heard: bool,
    silent: bool,
}

impl Silence {
    /// A peak level at `now_ms`; whether it is silent, if that changed.
    pub fn push(&mut self, peak: f64, now_ms: f64) -> Option<bool> {
        if peak >= FLOOR {
            self.since = None;
            self.heard = true;
            return std::mem::take(&mut self.silent).then_some(false);
        }
        let since = *self.since.get_or_insert(now_ms);
        let allowed = if self.heard { HEARD_MS } else { NEVER_HEARD_MS };
        if self.silent || now_ms - since < allowed {
            return None;
        }
        self.silent = true;
        Some(true)
    }

    /// Whether it is silent now.
    pub fn is_silent(&self) -> bool {
        self.silent
    }
}

/// The banner's two parts for the silent microphones `labels`.
pub fn text(labels: &[String], recording: bool) -> Option<(String, &'static str)> {
    if labels.is_empty() {
        return None;
    }
    let head = format!("No sound from {}.", labels.join(" or "));
    Some((
        head,
        if recording {
            " Your track is recording silence. Check that the microphone is on and not muted, or pick another one."
        } else {
            " Check that the microphone is on and not muted, or pick another one."
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pushes `peak` ten times a second for `secs`; the changes it told.
    fn run(s: &mut Silence, now: &mut f64, peak: f64, secs: f64) -> Vec<bool> {
        (0..(secs * 10.0) as u32)
            .filter_map(|_| {
                *now += 100.0;
                s.push(peak, *now)
            })
            .collect()
    }

    #[test]
    fn a_microphone_never_heard_is_told_soon_and_only_once() {
        let (mut s, mut now) = (Silence::default(), 0.0);
        assert!(run(&mut s, &mut now, 0.0, 7.0).is_empty());
        assert_eq!(run(&mut s, &mut now, 0.0, 60.0), vec![true]);
        assert!(s.is_silent());
        assert_eq!(run(&mut s, &mut now, 0.01, 1.0), vec![false]);
        assert!(!s.is_silent());
    }

    #[test]
    fn a_noise_gate_between_sentences_is_not_silence() {
        let (mut s, mut now) = (Silence::default(), 0.0);
        run(&mut s, &mut now, 0.2, 1.0);
        for _ in 0..5 {
            assert!(run(&mut s, &mut now, 0.0, 50.0).is_empty());
            assert!(run(&mut s, &mut now, 0.2, 2.0).is_empty());
        }
        assert_eq!(run(&mut s, &mut now, 0.0, 61.0), vec![true]);
    }

    #[test]
    fn room_noise_alone_counts_as_sound() {
        let (mut s, mut now) = (Silence::default(), 0.0);
        // About -70 dBFS: a quiet room through a low gain.
        assert!(run(&mut s, &mut now, 0.0003, 120.0).is_empty());
    }

    #[test]
    fn the_words_name_the_microphone() {
        assert_eq!(text(&[], true), None);
        let (head, more) = text(&["Blue Yeti".into()], true).unwrap();
        assert_eq!(head, "No sound from Blue Yeti.");
        assert!(more.contains("recording silence"));
        let two = ["Blue Yeti".to_string(), "Built-in".to_string()];
        assert_eq!(
            text(&two, false).unwrap().0,
            "No sound from Blue Yeti or Built-in."
        );
    }
}
