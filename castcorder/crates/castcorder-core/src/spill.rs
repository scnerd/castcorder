//! Whether a recorded microphone picks up the other people in the call from
//! the speakers.
//!
//! The live call cancels echo, so nobody hears it; the recorded track is raw
//! and keeps it, and an editor finds everybody else inside that person's
//! track (walkthrough, 2026-12-23). People used to video meetings wear no
//! headphones, because there it does not matter.
//!
//! Two loudness curves are compared, in steps of [`STEP_MS`]: what the page
//! plays and what the microphone records. Through the air the second follows
//! the first a moment later, for as long as somebody else talks. People
//! taking turns do the opposite, and a microphone cannot run ahead of the
//! speakers: a likeness that holds as well at such a wrong shift (a beep
//! every second, two laptops in one room) is not spill.
//!
//! A step in which one side gave no reading is unknown, not silent. The page
//! hears of its microphone about once a step, so readings a few ms early or
//! late leave steps empty; taken for silence, those hid the likeness for as
//! long as the readings fell near the edge of a step.

use std::collections::VecDeque;

/// One step of the curves (ms).
pub const STEP_MS: f64 = 100.0;
/// How many steps are compared at once: 20 s.
const WINDOW: usize = 200;
/// The sound from the speakers reaches the recording within this many steps.
const LATEST: isize = 5;
/// Shifts that spill cannot have: the microphone first.
const WRONG: std::ops::RangeInclusive<isize> = -12..=-3;
/// How alike (0 to 1) the curves must be at the best possible shift.
const ALIKE: f64 = 0.7;
/// And how much less alike at every wrong one.
const CLEARLY: f64 = 0.25;
/// With fewer steps than this where both sides are known, nothing is judged.
const KNOWN: usize = WINDOW / 2;
/// Steps between two looks, and how many in a row must agree.
const LOOK_EVERY: usize = 25;
const LOOKS: u32 = 3;
/// Below this it is no longer spill, once so many looks in a row say so.
const UNLIKE: f64 = 0.4;
const LOOKS_GONE: u32 = 6;
/// The others count as talking from here (dBFS), and must both talk and
/// pause for this many steps in the window.
const TALKING_DB: f64 = -40.0;
const ENOUGH: usize = 40;
/// A hole of up to this many steps is bridged: a busy page is late by some
/// tenths of a second now and then, and starting over each time would need
/// [`WINDOW`] steps without one, which a slow computer may never see.
const HOLE: u64 = 10;
/// Everything quieter than this is the same silence (dBFS).
const FLOOR_DB: f64 = -65.0;

/// (played, recorded), dBFS; `None` without a reading.
type Step = (Option<f64>, Option<f64>);

/// One microphone against what the page plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spill {
    /// Oldest first.
    steps: VecDeque<Step>,
    /// The step being filled: its number and the loudest of each so far.
    now: Option<(u64, Step)>,
    since_look: usize,
    /// Looks in a row that speak for changing `told`.
    agreed: u32,
    told: bool,
}

fn db(level: f64) -> f64 {
    if level > 0.0 {
        (20.0 * level.log10()).clamp(FLOOR_DB, 0.0)
    } else {
        FLOOR_DB
    }
}

impl Spill {
    /// The peak (0 to 1) the page plays of everyone else, at `now_ms`.
    pub fn played(&mut self, peak: f64, now_ms: f64) -> Option<bool> {
        self.step((Some(db(peak)), None), now_ms)
    }

    /// The microphone's own peak. Both say whether it picks up the others, if
    /// that changed: it stops once they talked for a while without a trace of
    /// them (headphones on).
    pub fn recorded(&mut self, peak: f64, now_ms: f64) -> Option<bool> {
        self.step((None, Some(db(peak))), now_ms)
    }

    /// Whether it was found to.
    pub fn is_spilling(&self) -> bool {
        self.told
    }

    fn step(&mut self, new: Step, now_ms: f64) -> Option<bool> {
        let n = (now_ms / STEP_MS) as u64;
        match &mut self.now {
            Some((at, (p, r))) if *at == n => {
                // `None` is less than any level.
                *p = if new.0 > *p { new.0 } else { *p };
                *r = if new.1 > *r { new.1 } else { *r };
                None
            }
            Some((at, done)) if n > *at && n - *at <= HOLE => {
                let (done, missed) = (*done, n - *at);
                self.now = Some((n, new));
                let mut told = None;
                // Nothing is known of what the hole took.
                for i in 0..missed {
                    self.steps
                        .push_back(if i == 0 { done } else { (None, None) });
                    if self.steps.len() > WINDOW {
                        self.steps.pop_front();
                    }
                    self.since_look += 1;
                    told = self.look().or(told);
                }
                told
            }
            // The first, or the page was asleep: the curves have a hole.
            _ => {
                self.steps.clear();
                self.agreed = 0;
                self.now = Some((n, new));
                None
            }
        }
    }

    fn look(&mut self) -> Option<bool> {
        if self.steps.len() < WINDOW || self.since_look < LOOK_EVERY {
            return None;
        }
        self.since_look = 0;
        let known = self
            .steps
            .iter()
            .filter(|(p, r)| p.is_some() && r.is_some());
        if known.count() < KNOWN {
            return None;
        }
        let played = || self.steps.iter().filter_map(|(p, _)| *p);
        let talking = played().filter(|p| *p >= TALKING_DB).count();
        if talking < ENOUGH || played().count() - talking < ENOUGH / 2 {
            // Nobody else talks, or without a pause: nothing to go by.
            return None;
        }
        let best = |shifts: std::ops::RangeInclusive<isize>| {
            shifts.map(|s| self.alike(s)).fold(0.0, f64::max)
        };
        let right = best(0..=LATEST);
        let (against, needed) = if self.told {
            (right < UNLIKE, LOOKS_GONE)
        } else {
            (right >= ALIKE && right - best(WRONG) >= CLEARLY, LOOKS)
        };
        self.agreed = if against { self.agreed + 1 } else { 0 };
        if self.agreed < needed {
            return None;
        }
        self.agreed = 0;
        self.told = !self.told;
        Some(self.told)
    }

    /// The correlation of what was played with what was recorded `shift`
    /// steps later.
    fn alike(&self, shift: isize) -> f64 {
        let n = self.steps.len() as isize;
        let pairs = (0..n).filter_map(|i| {
            let j = i + shift;
            if !(0..n).contains(&j) {
                return None;
            }
            self.steps[i as usize].0.zip(self.steps[j as usize].1)
        });
        let (mut k, mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for (x, y) in pairs {
            k += 1.0;
            sx += x;
            sy += y;
            sxx += x * x;
            syy += y * y;
            sxy += x * y;
        }
        let (vx, vy) = (k * sxx - sx * sx, k * syy - sy * sy);
        // A few steps, or a curve that hardly moves (under 3 dB), say nothing.
        if k < ENOUGH as f64 || vx < 9.0 * k * k || vy < 9.0 * k * k {
            return 0.0;
        }
        (k * sxy - sx * sy) / (vx * vy).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic random source.
    struct Rng(u64);
    impl Rng {
        fn unit(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn between(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * self.unit()
        }
    }

    const TICK_MS: f64 = 50.0;

    /// The loudness of someone talking, a value per tick: syllables of
    /// different strength in phrases with pauses between them.
    fn talk(seed: u64, ticks: usize) -> Vec<f64> {
        let mut r = Rng(seed);
        let mut out = Vec::new();
        while out.len() < ticks {
            for _ in 0..r.between(4.0, 16.0) as usize {
                let level = r.between(0.05, 0.6);
                for _ in 0..r.between(2.0, 5.0) as usize {
                    out.push(level * r.between(0.7, 1.0));
                }
                out.resize(out.len() + r.between(0.0, 2.5) as usize, 0.004);
            }
            out.resize(out.len() + r.between(6.0, 30.0) as usize, 0.0005);
        }
        out.truncate(ticks);
        out
    }

    /// `voice` as a microphone gets it from the speakers: later, quieter,
    /// with the room's ring and the microphone's own noise.
    fn through_the_air(voice: &[f64], late: usize, gain: f64, noise: f64) -> Vec<f64> {
        let mut ring = 0.0f64;
        (0..voice.len())
            .map(|i| {
                let direct = if i >= late {
                    voice[i - late] * gain
                } else {
                    0.0
                };
                ring = direct.max(ring * 0.6);
                ring.max(noise)
            })
            .collect()
    }

    /// When (s) it was found, if at all.
    fn found(played: &[f64], recorded: &[f64]) -> Option<f64> {
        let mut s = Spill::default();
        for (i, (p, r)) in played.iter().zip(recorded).enumerate() {
            let t = 1e9 + i as f64 * TICK_MS;
            if s.played(*p, t).or(s.recorded(*r, t + 20.0)) == Some(true) {
                return Some(i as f64 * TICK_MS / 1000.0);
            }
        }
        None
    }

    const MINUTE: usize = 1200;

    #[test]
    fn the_others_from_the_speakers_are_found_within_a_minute() {
        for seed in 1..=40 {
            let them = talk(seed * 7919, MINUTE);
            for (late, gain, noise) in [(1, 0.3, 0.003), (4, 0.1, 0.002), (6, 0.05, 0.001)] {
                let mic = through_the_air(&them, late, gain, noise);
                let at = found(&them, &mic);
                assert!(
                    at.is_some_and(|s| s < 60.0),
                    "seed {seed}, {late} late, gain {gain}: {at:?}"
                );
            }
        }
    }

    #[test]
    fn a_word_in_between_does_not_hide_it_and_headphones_end_it() {
        for seed in 1..=30 {
            let them = talk(seed * 6_151, 6 * MINUTE);
            let mut mic = through_the_air(&them, 3, 0.15, 0.002);
            // Half a second of my own every ten.
            for (i, x) in mic.iter_mut().enumerate() {
                if i % 200 < 10 {
                    *x = 0.4;
                }
            }
            assert!(
                found(&them[..3 * MINUTE], &mic[..3 * MINUTE]).is_some(),
                "seed {seed}"
            );
            // Headphones on after two minutes.
            mic[2 * MINUTE..].fill(0.002);
            let mut s = Spill::default();
            let mut said = Vec::new();
            for (i, (p, r)) in them.iter().zip(&mic).enumerate() {
                let t = 1e9 + i as f64 * TICK_MS;
                said.extend(s.played(*p, t));
                said.extend(s.recorded(*r, t + 20.0));
            }
            assert_eq!(said, [true, false], "seed {seed}");
            assert!(!s.is_spilling());
        }
    }

    #[test]
    fn people_with_headphones_are_left_alone() {
        for seed in 1..=60 {
            let them = talk(seed * 104_729, 10 * MINUTE);
            let me = talk(seed * 1_299_709 + 5, 10 * MINUTE);
            // Talking over each other, and taking turns of a few seconds.
            assert_eq!(found(&them, &me), None, "seed {seed}, at once");
            let turn = |i: usize| (i / (100 + 20 * (seed as usize % 5))).is_multiple_of(2);
            let part = |v: &[f64], mine: bool| -> Vec<f64> {
                v.iter()
                    .enumerate()
                    .map(|(i, x)| if turn(i) == mine { *x } else { 0.0005 })
                    .collect()
            };
            assert_eq!(
                found(&part(&them, false), &part(&me, true)),
                None,
                "seed {seed}, in turn"
            );
            // Listening quietly.
            assert_eq!(found(&them, &vec![0.002; them.len()]), None);
        }
    }

    #[test]
    fn a_likeness_that_holds_at_wrong_shifts_too_is_not_spill() {
        // Two beeps a second apart, as test devices make.
        let beep = |phase: usize| -> Vec<f64> {
            (0..5 * MINUTE)
                .map(|i| if (i + phase) % 20 < 4 { 0.5 } else { 0.0 })
                .collect()
        };
        for phase in 0..20 {
            assert_eq!(found(&beep(0), &beep(phase)), None, "phase {phase}");
        }
        // Two laptops in one room: the microphone hears the person first.
        let them = talk(99, 5 * MINUTE);
        let ahead: Vec<f64> = them[8..].iter().map(|x| x * 0.3).collect();
        assert_eq!(found(&them, &ahead), None);
    }

    /// Walkthrough, 2026-12-24: a page that hung for 0.4 s every 12 s never
    /// got its 20 s together, and nobody was told.
    #[test]
    fn a_page_that_is_late_now_and_then_still_finds_it() {
        for seed in 1..=40 {
            let them = talk(seed * 7919, 2 * MINUTE);
            let me = talk(seed * 1_299_709 + 5, 2 * MINUTE);
            let mic = through_the_air(&them, 3, 0.15, 0.002);
            let told = |mic: &[f64]| {
                let mut s = Spill::default();
                for (i, (p, r)) in them.iter().zip(mic).enumerate() {
                    let t = 1e9 + i as f64 * TICK_MS;
                    if i % 240 >= 8 && s.played(*p, t).or(s.recorded(*r, t + 20.0)) == Some(true) {
                        return true;
                    }
                }
                false
            };
            assert!(told(&mic), "seed {seed}");
            assert!(!told(&me), "seed {seed}, with headphones");
        }
    }

    /// CI, 2026-12: the page hears of its microphone once a step, so readings
    /// near the edge of a step left many steps without one. Taken for
    /// silence, they hid the likeness and nobody was told.
    #[test]
    fn readings_that_miss_a_step_are_not_silence() {
        for seed in 1..=40 {
            let them = talk(seed * 7919, 2 * MINUTE);
            let me = talk(seed * 1_299_709 + 5, 2 * MINUTE);
            let speakers = through_the_air(&them, 3, 0.15, 0.002);
            let told = |mic: &[f64]| {
                let (mut s, mut late) = (Spill::default(), Rng(seed));
                (0..them.len() / 2).find_map(|step| {
                    let (i, t) = (step * 2, 1e9 + step as f64 * STEP_MS);
                    // Every other reading or so comes in the next step.
                    let at = t + late.between(80.0, 120.0);
                    let said = [
                        s.played(them[i], t + 25.0),
                        s.played(them[i + 1], t + 75.0),
                        s.recorded(mic[i].max(mic[i + 1]), at),
                    ];
                    said.contains(&Some(true)).then_some(step / 10)
                })
            };
            let at = told(&speakers);
            assert!(at.is_some_and(|s| s < 60), "seed {seed}: {at:?}");
            assert_eq!(told(&me), None, "seed {seed}, with headphones");
        }
    }

    #[test]
    fn a_page_that_slept_starts_over() {
        let mut s = Spill::default();
        s.played(0.5, 0.0);
        s.played(0.5, 100.0);
        assert_eq!(s.steps.len(), 1);
        s.played(0.5, 60_000.0);
        assert!(s.steps.is_empty());
    }
}
