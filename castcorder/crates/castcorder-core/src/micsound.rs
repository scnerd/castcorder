//! Whether a recorded microphone gives usable sound, from its peak levels:
//! none at all, or so much that it is cut off. Used by the page for its own
//! microphones and by the host for a native one.
//!
//! None: one that is muted on its own switch, unplugged behind an interface,
//! or turned all the way down records perfect silence, and nothing else in
//! the call says so. A real microphone always has some noise. Peaks under
//! [`FLOOR`] mean nothing arrives. A noise gate can also give true silence
//! between sentences, so a microphone that was heard gets longer than one
//! never heard since it was opened.
//!
//! Too much: samples at full scale are cut off, which distorts, and nothing
//! done to the track later brings the lost part back. The waveforms are drawn
//! against each voice's own background, so a clipping microphone looks like
//! any other. One shout or a knock on the table is not worth a word: it takes
//! [`HITS`] separate moments within [`WINDOW_MS`].

use std::collections::VecDeque;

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

/// The peak (0 to 1) from which a sample counts as cut off: -0.03 dBFS.
pub const FULL: f64 = 0.997;
/// How far back moments at full scale count (ms).
pub const WINDOW_MS: f64 = 20_000.0;
/// Peaks closer together than this are one moment (ms).
pub const APART_MS: f64 = 500.0;
/// How many moments make a microphone too loud.
pub const HITS: usize = 4;

/// One microphone's moments at full scale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clipping {
    hits: VecDeque<f64>,
    loud: bool,
}

impl Clipping {
    /// A peak level at `now_ms`; whether it is too loud, if that changed. It
    /// stops being so once [`WINDOW_MS`] pass without a moment at full scale.
    pub fn push(&mut self, peak: f64, now_ms: f64) -> Option<bool> {
        if peak >= FULL && self.hits.back().is_none_or(|t| now_ms - t >= APART_MS) {
            self.hits.push_back(now_ms);
        }
        while self.hits.front().is_some_and(|t| now_ms - t > WINDOW_MS) {
            self.hits.pop_front();
        }
        let loud = if self.loud {
            !self.hits.is_empty()
        } else {
            self.hits.len() >= HITS
        };
        (std::mem::replace(&mut self.loud, loud) != loud).then_some(loud)
    }

    /// Whether it is too loud now.
    pub fn is_loud(&self) -> bool {
        self.loud
    }
}

/// How a microphone stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hearing {
    /// It gives sound, and not too much.
    #[default]
    Fine,
    /// It gives no sound at all.
    Silent,
    /// It is too loud and distorts.
    Loud,
}

/// One open microphone's sound.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    silence: Silence,
    clipping: Clipping,
    told: Hearing,
}

impl Sound {
    /// A peak level at `now_ms`; how it stands, if that changed.
    pub fn push(&mut self, peak: f64, now_ms: f64) -> Option<Hearing> {
        self.silence.push(peak, now_ms);
        self.clipping.push(peak, now_ms);
        let now = if self.silence.is_silent() {
            Hearing::Silent
        } else if self.clipping.is_loud() {
            Hearing::Loud
        } else {
            Hearing::Fine
        };
        (std::mem::replace(&mut self.told, now) != now).then_some(now)
    }

    /// How it stands now.
    pub fn hearing(&self) -> Hearing {
        self.told
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pushes `peak` ten times a second for `secs`; the changes it told.
    fn quiet(s: &mut Silence, now: &mut f64, peak: f64, secs: f64) -> Vec<bool> {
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
        assert!(quiet(&mut s, &mut now, 0.0, 7.0).is_empty());
        assert_eq!(quiet(&mut s, &mut now, 0.0, 60.0), vec![true]);
        assert!(s.is_silent());
        assert_eq!(quiet(&mut s, &mut now, 0.01, 1.0), vec![false]);
        assert!(!s.is_silent());
    }

    #[test]
    fn a_noise_gate_between_sentences_is_not_silence() {
        let (mut s, mut now) = (Silence::default(), 0.0);
        quiet(&mut s, &mut now, 0.2, 1.0);
        for _ in 0..5 {
            assert!(quiet(&mut s, &mut now, 0.0, 50.0).is_empty());
            assert!(quiet(&mut s, &mut now, 0.2, 2.0).is_empty());
        }
        assert_eq!(quiet(&mut s, &mut now, 0.0, 61.0), vec![true]);
    }

    #[test]
    fn room_noise_alone_counts_as_sound() {
        let (mut s, mut now) = (Silence::default(), 0.0);
        // About -70 dBFS: a quiet room through a low gain.
        assert!(quiet(&mut s, &mut now, 0.0003, 120.0).is_empty());
    }

    /// Pushes `peak` ten times a second for `secs`; the changes it told.
    fn loud(c: &mut Clipping, now: &mut f64, peak: f64, secs: f64) -> Vec<bool> {
        (0..(secs * 10.0) as usize)
            .filter_map(|_| {
                *now += 100.0;
                c.push(peak, *now)
            })
            .collect()
    }

    #[test]
    fn speech_cut_off_again_and_again_is_too_loud_until_it_stops() {
        let (mut c, mut now) = (Clipping::default(), 0.0);
        let mut told = Vec::new();
        for _ in 0..5 {
            told.extend(loud(&mut c, &mut now, 1.0, 0.2));
            told.extend(loud(&mut c, &mut now, 0.4, 2.0));
        }
        assert_eq!(told, [true]);
        assert!(c.is_loud());
        assert_eq!(
            loud(&mut c, &mut now, 0.8, 15.0),
            Vec::<bool>::new(),
            "not yet"
        );
        assert_eq!(loud(&mut c, &mut now, 0.8, 10.0), [false]);
    }

    #[test]
    fn one_shout_or_a_healthy_loud_voice_is_not() {
        let (mut c, mut now) = (Clipping::default(), 0.0);
        assert_eq!(loud(&mut c, &mut now, 1.0, 1.0), Vec::<bool>::new());
        assert_eq!(loud(&mut c, &mut now, 0.95, 60.0), Vec::<bool>::new());
        // A knock every half minute never adds up.
        for _ in 0..10 {
            assert_eq!(loud(&mut c, &mut now, 1.0, 0.1), Vec::<bool>::new());
            assert_eq!(loud(&mut c, &mut now, 0.2, 30.0), Vec::<bool>::new());
        }
    }

    #[test]
    fn a_microphone_is_one_thing_at_a_time() {
        let (mut s, mut now) = (Sound::default(), 0.0);
        let mut run = |peak: f64, secs: f64| -> Vec<Hearing> {
            (0..(secs * 10.0) as usize)
                .filter_map(|_| {
                    now += 100.0;
                    s.push(peak, now)
                })
                .collect()
        };
        assert_eq!(run(0.0, 10.0), [Hearing::Silent]);
        assert_eq!(run(1.0, 5.0), [Hearing::Fine, Hearing::Loud]);
        // Unplugged while it was too loud: calm, then silent.
        assert_eq!(run(0.0, 70.0), [Hearing::Fine, Hearing::Silent]);
    }
}
