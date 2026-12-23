//! How the host machine's own microphone sounds, judged as a page judges its
//! own: no sound, too loud, or with the others in it because this machine
//! plays them through speakers (`castcorder-core` `micsound.rs`, `spill.rs`).

use castcorder_core::micsound::{Hearing, Sound};
use castcorder_core::spill::Spill;
use castcorder_protocol::SourceState;

/// How often the sound itself is judged (ms).
const SOUND_EVERY_MS: f64 = 100.0;

/// One open capture of the host's microphone.
#[derive(Debug)]
pub(crate) struct HostMic {
    sound: Sound,
    spill: Spill,
    /// The highest peak since the sound was last judged.
    top: Option<f64>,
    judged_ms: f64,
    told: SourceState,
}

impl Default for HostMic {
    fn default() -> Self {
        Self {
            sound: Sound::default(),
            spill: Spill::default(),
            top: None,
            judged_ms: 0.0,
            told: SourceState::Recording,
        }
    }
}

impl HostMic {
    /// The peaks (0 to 1) since the last call, at `now_ms`: what the
    /// microphone gave and what this machine played of the others (`None`:
    /// nothing came). To be called at least every 50 ms. Says how the
    /// microphone stands, if that changed: `Recording` is fine.
    pub(crate) fn hear(
        &mut self,
        recorded: Option<f64>,
        played: Option<f64>,
        now_ms: f64,
    ) -> Option<SourceState> {
        if let Some(p) = recorded {
            self.spill.recorded(p, now_ms);
            self.top = Some(self.top.map_or(p, |t| t.max(p)));
        }
        if let Some(p) = played {
            self.spill.played(p, now_ms);
        }
        if now_ms - self.judged_ms >= SOUND_EVERY_MS
            && let Some(p) = self.top.take()
        {
            self.judged_ms = now_ms;
            self.sound.push(p, now_ms);
        }
        let now = match self.sound.hearing() {
            Hearing::Silent => SourceState::Silent,
            Hearing::Loud => SourceState::Clipping,
            Hearing::Fine if self.spill.is_spilling() => SourceState::Spill,
            Hearing::Fine => SourceState::Recording,
        };
        (std::mem::replace(&mut self.told, now) != now).then_some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The loudness of someone talking at `ms`: uneven syllables, and a pause
    /// between phrases.
    fn talk(ms: u64) -> f64 {
        let (syllable, phrase) = (ms / 200, ms / 3000);
        if ms % 3000 > 1900 + (phrase * 7919 % 5) * 150 {
            return 0.0;
        }
        0.05 + (syllable * 2_654_435_761 % 97) as f64 / 97.0 * 0.4
    }

    /// Runs `secs` in 20 ms loops; `mic` gives the microphone's peak at a
    /// time. What was told, in order.
    fn run(mic: impl Fn(u64) -> f64, plays: bool, secs: u64) -> Vec<SourceState> {
        let mut h = HostMic::default();
        (0..secs * 50)
            .filter_map(|i| {
                let ms = i * 20;
                h.hear(Some(mic(ms)), plays.then(|| talk(ms)), ms as f64)
            })
            .collect()
    }

    #[test]
    fn a_host_on_speakers_is_told_and_one_with_headphones_is_not() {
        let room = 0.002;
        let speakers = |ms: u64| room + 0.3 * talk(ms.saturating_sub(180));
        assert_eq!(run(speakers, true, 60), [SourceState::Spill]);
        assert_eq!(run(|_| room, true, 60), []);
        // Nothing is played here (no output device): nothing to compare.
        assert_eq!(run(speakers, false, 60), []);
    }

    #[test]
    fn no_sound_and_too_much_are_still_told() {
        assert_eq!(run(|_| 0.0, true, 15), [SourceState::Silent]);
        let loud = |ms: u64| if ms % 1000 < 100 { 1.0 } else { 0.01 };
        assert_eq!(run(loud, false, 15), [SourceState::Clipping]);
    }
}
