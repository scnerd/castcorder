use crate::heard::Heard;
use crate::room::Room;
use editor_core::{Cut, Kind, Longer, Proposal, Span, Traits};

/// How far from anything its speaker says a sound has to be, in seconds. Closer ones are breaths
/// and the ends of words.
const APART: f64 = 0.4;
/// Sounds closer together than this, in seconds, are one.
const BRIDGE: f64 = 0.5;
/// Shorter than this, in seconds, is nothing anyone hears.
const SHORTEST: f64 = 0.03;
/// Softer than this many decibels under the speaker's usual level is nothing either.
const FAINTEST: f64 = 40.0;
/// How much of the quiet on either side goes with a sound at most, in seconds.
const AROUND: f64 = 2.0;
/// The longest fade, and what is left between it and a word, in seconds.
const FADE: f64 = 0.25;
const MARGIN: f64 = 0.1;
/// From here on a sound follows someone else's voice so closely that it is that voice.
const BLEED: f64 = 0.7;
/// The lowest and the highest voice, in Hz.
const VOICE: (f64, f64) = (70.0, 400.0);

/// A sound that someone makes while they say nothing (N1).
#[derive(Debug, Clone, PartialEq)]
pub struct Noise {
    /// Which of the speakers makes it.
    pub speaker: usize,
    /// From its start to its end.
    pub at: Span,
    /// The quiet around it, as far as it may go too.
    free: Span,
    /// How far it is from anything that speaker says, in seconds.
    apart: f64,
    /// How loud it gets, in decibels over the speaker's usual level.
    loudness: f64,
    /// How much louder that is than most of it, in decibels.
    sudden: f64,
}

impl Heard {
    /// What is said, with the soft ends of it.
    fn speech(&self, words: &[crate::Word]) -> Vec<Span> {
        let said = |v: &&Span| words.iter().any(|w| w.at.overlaps(**v));
        let mut speech: Vec<Span> = self.voice.iter().filter(said).copied().collect();
        let ends = (self.edges.iter())
            .filter(|e| (speech.iter()).any(|v| v.end == e.start || e.end == v.start));
        let ends: Vec<Span> = ends.copied().collect();
        speech.extend(ends);
        speech.sort_by_key(|s| s.start);
        speech
    }
}

impl Room {
    /// Every sound that someone makes while they say nothing and that is not someone else's voice
    /// in their microphone (N1).
    pub fn noises(&self) -> Vec<Noise> {
        let samples = |seconds: f64| (seconds * f64::from(self.rate)) as i64;
        let seconds = |samples: i64| samples as f64 / f64::from(self.rate);
        let mut found = Vec::new();
        for (who, (speaker, heard)) in self.speakers.iter().zip(&self.heard).enumerate() {
            let Some((usual, audible)) = heard.usual else {
                continue;
            };
            let levels = &speaker.levels;
            let speech = heard.speech(&speaker.words);
            // How far it is from the last thing said before it and the first one after it.
            let around = |at: Span| {
                let next = speech.partition_point(|s| s.start < at.start);
                let before = next.checked_sub(1).map(|i| speech[i].end);
                (before, speech.get(next).map(|s| s.start))
            };
            let distance = |at: Span| {
                let (before, after) = around(at);
                let before = before.map_or(i64::MAX, |end| at.start - end);
                before.min(after.map_or(i64::MAX, |start| start - at.end))
            };
            let mut own: Vec<Noise> = Vec::new();
            for at in levels.above(audible, levels.step(), 0) {
                if distance(at) < samples(APART) {
                    continue;
                }
                match own.last_mut() {
                    Some(last) if at.start - last.at.end < samples(BRIDGE) => last.at.end = at.end,
                    _ => own.push(Noise {
                        speaker: who,
                        at,
                        free: at,
                        apart: 0.0,
                        loudness: 0.0,
                        sudden: 0.0,
                    }),
                }
            }
            for noise in &mut own {
                let level = |share| levels.typical([noise.at].into_iter(), share);
                let loudest = level(1.0).unwrap_or(f64::MIN);
                noise.loudness = loudest - usual;
                noise.sudden = loudest - level(0.5).unwrap_or(loudest);
                noise.apart = seconds(distance(noise.at));
            }
            own.retain(|n| n.at.len() >= samples(SHORTEST) && n.loudness > -FAINTEST);
            let others = || self.speakers.iter().enumerate().filter(|(i, _)| *i != who);
            own.retain(|n| others().all(|(_, other)| levels.follows(&other.levels, n.at) < BLEED));
            let places: Vec<Span> = own.iter().map(|n| n.at).collect();
            for (i, noise) in own.iter_mut().enumerate() {
                let (before, after) = around(noise.at);
                let margin = samples(MARGIN);
                let before = before.map_or(0, |end| end + margin);
                let after = after.map_or(i64::MAX, |start| start - margin);
                let last = i.checked_sub(1).map_or(0, |i| places[i].end);
                let next = places.get(i + 1).map_or(i64::MAX, |n| n.start);
                noise.free = Span::new(before.max(last), after.min(next));
            }
            found.extend(own);
        }
        found.sort_by_key(|n| n.at.start);
        found
    }

    /// What to do about a noise: silence it on its own track, with the quiet around it (N2).
    /// `kept` is what the track plays around it without a break, and `sound` how the noise sounds.
    pub fn take_noise(&self, noise: &Noise, kept: Span, sound: Sound) -> Proposal {
        let samples = |seconds: f64| (seconds * f64::from(self.rate)) as i64;
        let (at, free) = (noise.at, noise.free);
        // Up to where the track falls silent anyway there is nothing to fade.
        let from_edge = kept.start >= free.start && at.start - kept.start <= samples(AROUND);
        let to_edge = kept.end <= free.end && kept.end - at.end <= samples(AROUND);
        let before = at.start - free.start.max(kept.start);
        let after = free.end.min(kept.end) - at.end;
        let mut room = samples(FADE);
        for (edge, quiet) in [(from_edge, before), (to_edge, after)] {
            room = if edge { room } else { room.min(quiet) };
        }
        let fade = if from_edge && to_edge { 0 } else { room.max(0) };
        let (lead, tail) = (fade - fade / 2, fade / 2);
        let cut_out = if from_edge {
            kept.start.min(at.start).max(lead)
        } else {
            (at.start - samples(AROUND)).max(free.start.max(kept.start)) + lead
        };
        let cut_in = if to_edge {
            kept.end.max(at.end)
        } else {
            (at.end + samples(AROUND)).min(free.end.min(kept.end)) - tail
        };
        let speaker = &self.speakers[noise.speaker];
        Proposal {
            cut: Cut {
                cut_out,
                cut_in: cut_in.max(cut_out + 1),
                fade,
                longer: Longer::default(),
            },
            kind: Kind::Noise,
            speaker: Some(speaker.name.clone()),
            also: Vec::new(),
            gap: at,
            confidence: 1.0,
            takes_sound: false,
            cleanliness: 1.0,
            quiet: true,
            traits: Some(Traits {
                seconds: at.len() as f64 / f64::from(self.rate),
                loudness: noise.loudness,
                sudden: noise.sudden,
                apart: noise.apart.min(60.0),
                voiced: sound.voiced,
                bright: sound.bright,
            }),
        }
    }
}

/// What a sound is like, apart from how loud and how long it is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sound {
    /// The share of it that has a pitch as a voice does, 0 to 1.
    pub voiced: f64,
    /// About how high it is, in Hz.
    pub bright: f64,
}

impl Sound {
    /// Listens to samples of one channel, `rate` a second.
    pub fn of(samples: &[f64], rate: u32) -> Self {
        // A voice's pitch is still there with a few thousand samples a second.
        let every = (rate / 8000).max(1) as usize;
        let thin: Vec<f64> = (samples.chunks_exact(every))
            .map(|c| c.iter().sum::<f64>() / every as f64)
            .collect();
        let rate_thin = f64::from(rate) / every as f64;
        let size = (rate_thin * 0.04) as usize;
        let lags = (rate_thin / VOICE.1) as usize..=(rate_thin / VOICE.0) as usize;
        let power = |s: &[f64]| s.iter().map(|x| x * x).sum::<f64>();
        let looks: Vec<&[f64]> = (thin.windows(size + lags.end()))
            .step_by((size / 2).max(1))
            .collect();
        let top = looks.iter().map(|w| power(w)).fold(0.0, f64::max);
        // What is nearly silent has no say.
        let loud = (looks.iter()).filter(|w| top > 0.0 && power(w) > top / 300.0);
        let (mut all, mut pitched) = (0, 0);
        for look in loud {
            let first = &look[..size];
            let alike = |lag: usize| {
                let later = &look[lag..lag + size];
                let both: f64 = first.iter().zip(later).map(|(a, b)| a * b).sum();
                both / (power(first) * power(later)).sqrt().max(1e-12)
            };
            // Low rumble is alike at every short lag, so there has to be a dip before the peak.
            let mut dipped = false;
            let has_pitch = (1..=*lags.end()).any(|lag| {
                let alike = alike(lag);
                dipped |= alike < 0.3;
                dipped && lag >= *lags.start() && alike > 0.7
            });
            all += 1;
            pitched += usize::from(has_pitch);
        }
        // How steep a sound is says how high it is.
        let steps: f64 = samples.windows(2).map(|p| (p[1] - p[0]).powi(2)).sum();
        let turn = std::f64::consts::TAU / f64::from(rate);
        Self {
            voiced: f64::from(pitched as u32) / f64::from(all.max(1)),
            bright: (steps / power(samples).max(1e-12)).sqrt() / turn,
        }
    }
}
