//! Whether a recorded microphone is too loud for its input: samples at full
//! scale are cut off, which distorts, and nothing done to the track later
//! brings the lost part back. The waveforms are drawn against each voice's
//! own background, so a clipping microphone looks like any other.
//! Free of the browser, so it is unit tested.
//!
//! One shout or a knock on the table is not worth a word: it takes
//! [`HITS`] separate moments within [`WINDOW_MS`].

use std::collections::VecDeque;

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

/// The banner's two parts for the microphones `labels` that are too loud.
pub fn text(labels: &[String]) -> Option<(String, &'static str)> {
    if labels.is_empty() {
        return None;
    }
    let are = if labels.len() == 1 { "is" } else { "are" };
    Some((
        format!("{} {are} too loud.", capital(&labels.join(" and "))),
        " Loud moments are distorted, and editing cannot repair them. Turn down the microphone's input level, or move back from it a little.",
    ))
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pushes `peak` ten times a second for `secs`; the changes it told.
    fn run(c: &mut Clipping, now: &mut f64, peak: f64, secs: f64) -> Vec<bool> {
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
            told.extend(run(&mut c, &mut now, 1.0, 0.2));
            told.extend(run(&mut c, &mut now, 0.4, 2.0));
        }
        assert_eq!(told, [true]);
        assert!(c.is_loud());
        assert_eq!(
            run(&mut c, &mut now, 0.8, 15.0),
            Vec::<bool>::new(),
            "not yet"
        );
        assert_eq!(run(&mut c, &mut now, 0.8, 10.0), [false]);
    }

    #[test]
    fn one_shout_or_a_healthy_loud_voice_is_not() {
        let (mut c, mut now) = (Clipping::default(), 0.0);
        assert_eq!(run(&mut c, &mut now, 1.0, 1.0), Vec::<bool>::new());
        assert_eq!(run(&mut c, &mut now, 0.95, 60.0), Vec::<bool>::new());
        // A knock every half minute never adds up.
        for _ in 0..10 {
            assert_eq!(run(&mut c, &mut now, 1.0, 0.1), Vec::<bool>::new());
            assert_eq!(run(&mut c, &mut now, 0.2, 30.0), Vec::<bool>::new());
        }
    }

    #[test]
    fn the_words_name_the_microphone() {
        assert_eq!(text(&[]), None);
        let head = |l: &[&str]| {
            let l: Vec<String> = l.iter().map(|s| s.to_string()).collect();
            text(&l).unwrap().0
        };
        assert_eq!(head(&["your microphone"]), "Your microphone is too loud.");
        assert_eq!(head(&["Yeti", "Webcam"]), "Yeti and Webcam are too loud.");
    }
}
