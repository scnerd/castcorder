//! Someone who talks while muted (walkthrough, 2026-12-23): the others hear
//! nothing, and since the track goes on recording, nothing on the page looked
//! wrong. Pure, so native tests cover it.
//!
//! The recorded microphone has no echo cancelled, so from speakers it also
//! picks up the others: what it hears while they talk does not count.

use std::collections::VecDeque;

/// The peak (0 to 1) of someone talking near their microphone: -30 dBFS.
const TALKING: f64 = 0.0316;
/// The others are heard when what the page plays is louder than this.
const PLAYED: f64 = 0.01;
/// How long after the others were heard the microphone may still pick them up
/// (ms): the speakers' delay and the room.
const ECHO_MS: f64 = 400.0;
/// Talking takes this much of the last [`WINDOW_MS`], in readings a tenth of a
/// second apart: a cough, often why one is muted, is shorter.
const READINGS: usize = 8;
const WINDOW_MS: f64 = 3_000.0;
/// The note goes after this long without talking (ms).
const QUIET_MS: f64 = 6_000.0;

/// Whether to tell this participant that nobody hears them.
#[derive(Clone, Debug, Default)]
pub struct MutedTalk {
    loud: VecDeque<f64>,
    played: Option<f64>,
    last: f64,
    talking: bool,
}

impl MutedTalk {
    /// The loudest of what the page plays of the others now.
    pub fn played(&mut self, peak: f64, now_ms: f64) {
        if peak > PLAYED {
            self.played = Some(now_ms);
        }
    }

    /// A reading of the recorded microphone. Whether they talk while muted.
    pub fn heard(&mut self, peak: f64, muted: bool, now_ms: f64) -> bool {
        if !muted {
            self.loud.clear();
            self.talking = false;
            return false;
        }
        let others = self.played.is_some_and(|t| now_ms - t < ECHO_MS);
        if peak >= TALKING && !others {
            self.loud.push_back(now_ms);
            self.last = now_ms;
        }
        while self.loud.front().is_some_and(|t| now_ms - t > WINDOW_MS) {
            self.loud.pop_front();
        }
        self.talking = if self.talking {
            now_ms - self.last < QUIET_MS
        } else {
            self.loud.len() >= READINGS
        };
        self.talking
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `secs` of readings, ten a second; the last answer.
    fn run(m: &mut MutedTalk, t: &mut f64, secs: f64, peak: f64, muted: bool, others: f64) -> bool {
        let mut said = false;
        for _ in 0..(secs * 10.0) as usize {
            *t += 100.0;
            m.played(others, *t);
            said = m.heard(peak, muted, *t);
        }
        said
    }

    #[test]
    fn talking_while_muted_is_told_until_unmuted_or_quiet() {
        let (mut m, mut t) = (MutedTalk::default(), 0.0);
        assert!(!run(&mut m, &mut t, 10.0, 0.3, false, 0.0), "not muted");
        assert!(!run(&mut m, &mut t, 0.6, 0.5, true, 0.0), "a cough");
        assert!(!run(&mut m, &mut t, 3.0, 0.005, true, 0.0), "the room");
        assert!(run(&mut m, &mut t, 1.5, 0.2, true, 0.0), "talking");
        assert!(run(&mut m, &mut t, 3.0, 0.005, true, 0.0), "a pause");
        assert!(!run(&mut m, &mut t, 5.0, 0.005, true, 0.0), "done");
        assert!(run(&mut m, &mut t, 1.5, 0.2, true, 0.0));
        assert!(!run(&mut m, &mut t, 0.1, 0.2, false, 0.0), "unmuted");
        assert!(!run(&mut m, &mut t, 0.5, 0.2, true, 0.0), "starts over");
    }

    #[test]
    fn the_others_coming_from_the_speakers_are_not_this_person_talking() {
        let (mut m, mut t) = (MutedTalk::default(), 0.0);
        assert!(!run(&mut m, &mut t, 20.0, 0.2, true, 0.3));
        assert!(!run(&mut m, &mut t, 0.4, 0.2, true, 0.0), "the room's echo");
        assert!(run(&mut m, &mut t, 2.0, 0.2, true, 0.0));
    }
}
