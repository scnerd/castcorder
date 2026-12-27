use editor_core::Span;
use serde::{Deserialize, Serialize};

/// Loudness over time, in steps of 10 ms.
#[derive(Debug, Clone, PartialEq)]
pub struct Levels {
    step: i64,
    /// Decibels below full scale, one per step.
    db: Vec<f64>,
    sum: f64,
    count: i64,
}

/// The quietest level told apart, so digital silence is a number too.
const SILENCE: f64 = -120.0;

impl Levels {
    /// Starts at the beginning of the episode.
    pub fn new(rate: u32) -> Self {
        Self {
            step: i64::from(rate / 100).max(1),
            db: Vec::new(),
            sum: 0.0,
            count: 0,
        }
    }

    /// Takes the next samples of one speaker, one channel, -1 to 1. A track that starts late or
    /// has gaps needs zeros there.
    pub fn push(&mut self, samples: &[f64]) {
        for sample in samples {
            self.sum += sample * sample;
            self.count += 1;
            if self.count == self.step {
                let level = 10.0 * (self.sum / self.count as f64).log10();
                self.db.push(level.max(SILENCE));
                (self.sum, self.count) = (0.0, 0);
            }
        }
    }

    pub(crate) fn step(&self) -> i64 {
        self.step
    }

    /// The level that `share` of the steps inside `spans` stay under, or `None` without any sound.
    pub(crate) fn typical(&self, spans: impl Iterator<Item = Span>, share: f64) -> Option<f64> {
        let mut inside: Vec<f64> = spans
            .flat_map(|span| {
                let from = (span.start / self.step).clamp(0, self.db.len() as i64) as usize;
                let to = (span.end / self.step).clamp(from as i64, self.db.len() as i64) as usize;
                self.db[from..to].iter().copied()
            })
            .filter(|db| *db > SILENCE)
            .collect();
        inside.sort_by(f64::total_cmp);
        inside
            .get(((inside.len() as f64 - 1.0) * share).round().max(0.0) as usize)
            .copied()
    }

    pub(crate) fn everything(&self) -> Span {
        Span::new(0, self.db.len() as i64 * self.step)
    }

    /// How loud a stretch is, drawn in `steps` steps: 0 for silence, 1 for the loudest of this
    /// track.
    pub fn peaks(&self, of: Span, steps: usize) -> Vec<f32> {
        let gain = |db: f64| 10f64.powf(db / 20.0);
        let top = gain(self.db.iter().copied().fold(SILENCE, f64::max)).max(1e-4);
        let at = |i: usize| {
            let step = (of.start + (of.len() as f64 * i as f64 / steps as f64) as i64) / self.step;
            step.clamp(0, self.db.len() as i64) as usize
        };
        let loudest = |i: usize| {
            self.db[at(i)..at(i + 1).max(at(i) + 1).min(self.db.len())]
                .iter()
                .copied()
        };
        (0..steps)
            .map(|i| (gain(loudest(i).fold(SILENCE, f64::max)) / top) as f32)
            .collect()
    }

    /// Everything that stands out from the background: speech, breaths and bumps.
    pub fn sounds(&self, hearing: &Hearing) -> Vec<Span> {
        match self.typical([self.everything()].into_iter(), 0.1) {
            Some(background) => {
                self.above(background + hearing.breath_above_background, self.step, 0)
            }
            None => Vec::new(),
        }
    }

    /// How closely this track gets louder and softer along with another during `at`, -1 to 1. A
    /// quarter of a second or less is too short to say, and counts as not at all.
    pub(crate) fn follows(&self, other: &Self, at: Span) -> f64 {
        let part = |levels: &Self| {
            let step = |t: i64| (t / self.step).clamp(0, levels.db.len() as i64) as usize;
            // Digital silence is so much softer than anything else that nothing else would count.
            let heard = levels.db[step(at.start)..step(at.end)].iter();
            heard.map(|db| db.max(-90.0)).collect::<Vec<_>>()
        };
        let (a, b) = (part(self), part(other));
        let n = a.len().min(b.len());
        if n <= 25 {
            return 0.0;
        }
        let mean = |s: &[f64]| s[..n].iter().sum::<f64>() / n as f64;
        let (ma, mb) = (mean(&a), mean(&b));
        let (mut both, mut va, mut vb) = (0.0, 0.0, 0.0);
        for (x, y) in a.iter().zip(&b) {
            both += (x - ma) * (y - mb);
            va += (x - ma).powi(2);
            vb += (y - mb).powi(2);
        }
        both / (va * vb).sqrt().max(1e-9)
    }

    /// Stretches louder than `threshold`, bridging gaps shorter than `bridge` samples and then
    /// dropping what is shorter than `shortest`.
    pub(crate) fn above(&self, threshold: f64, bridge: i64, shortest: i64) -> Vec<Span> {
        let mut found: Vec<Span> = Vec::new();
        for (i, _) in self
            .db
            .iter()
            .enumerate()
            .filter(|(_, db)| **db > threshold)
        {
            let at = i as i64 * self.step;
            match found.last_mut() {
                Some(last) if at - last.end < bridge.max(1) => last.end = at + self.step,
                _ => found.push(Span::new(at, at + self.step)),
            }
        }
        found.retain(|span| span.len() >= shortest);
        found
    }
}

/// How sound is told from quiet. Levels are relative to the speaker, so a quiet microphone needs
/// no setup. Lengths are in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Hearing {
    /// Voice is anything less than this many decibels under the speaker's usual level.
    pub voice_below_usual: f64,
    /// Voice shorter than this is a click.
    pub shortest_voice: f64,
    /// A sound that no transcribed word touches is a loud breath, not voice, if it is at least this
    /// many decibels under the speaker's usual level and no longer than `longest_breath`.
    pub breath_below_usual: f64,
    /// See `breath_below_usual`.
    pub longest_breath: f64,
    /// Quiet shorter than this, inside voice, is part of a word.
    pub bridge: f64,
    /// A breath is quieter than voice, but at least this many decibels over the background.
    pub breath_above_background: f64,
    /// Anything shorter than this is no breath.
    pub shortest_breath: f64,
    /// A soft sound running into or out of an um is the um itself fading if it is no longer than
    /// this, in seconds, and a breath if it is.
    pub longest_tail: f64,
}

impl Default for Hearing {
    fn default() -> Self {
        Self {
            voice_below_usual: 18.0,
            shortest_voice: 0.05,
            breath_below_usual: 12.0,
            longest_breath: 0.8,
            bridge: 0.08,
            breath_above_background: 10.0,
            shortest_breath: 0.08,
            longest_tail: 0.2,
        }
    }
}
