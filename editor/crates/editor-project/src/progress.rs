use std::collections::HashMap;

/// One of the things that have to be done while the person waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    /// Unpacking the recordings.
    Open,
    /// Getting Whisper ready.
    Load,
    /// Whisper is writing down what is said.
    Listen,
    /// Reading how loud every track is.
    Measure,
    /// Reading where the clips are quiet, for their softer edges.
    Edges,
    /// Copying the recordings, with their markers.
    Copy,
    /// Writing the edited tracks.
    Render,
    /// Writing the outtakes.
    Outtakes,
}

/// How far something long is.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    /// Everything that has to be done, in order, and how much of the time each is expected to
    /// take. Together they make 1.
    pub steps: Vec<(Step, f32)>,
    /// Which of them is being done.
    pub at: usize,
    /// The file or track at hand, or nothing if that says nothing.
    pub what: String,
    /// How much of all of it is done, 0 to 1. It never goes back.
    pub done: f32,
}

/// Turns the progress of each step into that of the whole.
pub(crate) struct Tracker<'a> {
    now: Progress,
    tell: &'a mut dyn FnMut(&Progress) -> bool,
}

impl<'a> Tracker<'a> {
    /// `plan` has the steps in order and about how long each takes, in any unit. Those that take
    /// no time are left out. `tell` answers whether to go on.
    pub fn new(plan: &[(Step, f64)], tell: &'a mut dyn FnMut(&Progress) -> bool) -> Self {
        let all: f64 = plan.iter().map(|(_, takes)| takes).sum();
        let steps = (plan.iter().filter(|(_, takes)| *takes > 0.0))
            .map(|(step, takes)| (*step, (takes / all) as f32))
            .collect();
        let now = Progress {
            steps,
            at: 0,
            what: String::new(),
            done: 0.0,
        };
        Self { now, tell }
    }

    /// Says that `step` is `within` done, 0 to 1, and answers whether to go on. A step that was
    /// not planned is not mentioned.
    pub fn tell(&mut self, step: Step, what: &str, within: f32) -> bool {
        if let Some(at) = self.now.steps.iter().position(|(s, _)| *s == step) {
            let before: f32 = self.now.steps[..at].iter().map(|(_, share)| share).sum();
            let done = before + self.now.steps[at].1 * within.clamp(0.0, 1.0);
            self.now.at = self.now.at.max(at);
            self.now.done = done.clamp(self.now.done, 1.0);
            what.clone_into(&mut self.now.what);
        }
        (self.tell)(&self.now)
    }
}

/// The progress of several things that go on at once or after each other, by how much each weighs.
pub(crate) struct Together<K> {
    parts: HashMap<K, (f64, f32)>,
}

impl<K: std::hash::Hash + Eq> Together<K> {
    pub fn new(parts: impl IntoIterator<Item = (K, f64)>) -> Self {
        let parts = parts.into_iter().map(|(k, weighs)| (k, (weighs, 0.0)));
        Self {
            parts: parts.collect(),
        }
    }

    /// Takes how far one of them is, and gives how far all of them are.
    pub fn at(&mut self, part: &K, done: f32) -> f32 {
        if let Some(part) = self.parts.get_mut(part) {
            part.1 = done;
        }
        let all: f64 = self.parts.values().map(|(weighs, _)| weighs).sum();
        let done = self.parts.values().map(|(w, done)| w * f64::from(*done));
        if all > 0.0 {
            (done.sum::<f64>() / all) as f32
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_only_goes_forward_and_steps_that_take_no_time_are_left_out() {
        let mut told = Vec::new();
        let mut tell = |p: &Progress| {
            told.push((p.at, p.what.clone(), p.done));
            p.done < 0.9
        };
        let plan = [(Step::Open, 1.0), (Step::Load, 0.0), (Step::Listen, 3.0)];
        let mut tracker = Tracker::new(&plan, &mut tell);
        assert!(tracker.tell(Step::Open, "a", 0.5));
        assert!(tracker.tell(Step::Load, "never planned", 1.0));
        assert!(tracker.tell(Step::Listen, "b", 0.5));
        assert!(tracker.tell(Step::Listen, "c", 0.25));
        assert!(!tracker.tell(Step::Listen, "c", 1.5));
        assert_eq!(
            tracker.now.steps,
            [(Step::Open, 0.25), (Step::Listen, 0.75)]
        );
        let seen: Vec<_> = told
            .iter()
            .map(|(at, w, d)| (*at, w.as_str(), *d))
            .collect();
        assert_eq!(
            seen,
            [
                (0, "a", 0.125),
                (0, "a", 0.125),
                (1, "b", 0.625),
                (1, "c", 0.625),
                (1, "c", 1.0)
            ]
        );
    }

    #[test]
    fn long_files_count_for_more_than_short_ones() {
        let mut together = Together::new([("long", 3.0), ("short", 1.0)]);
        assert_eq!(together.at(&"short", 1.0), 0.25);
        assert_eq!(together.at(&"long", 0.5), 0.625);
        assert_eq!(Together::new([]).at(&"none", 0.0), 1.0);
    }
}
