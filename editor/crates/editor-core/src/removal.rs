use crate::{Cut, CutError, CutList, Longer, Span};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Where a cut falls on one track that does not go along with the others (T6). It has no length:
/// that is the cut's, so there is no way for the tracks to come out of step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Own {
    /// How much later than on the other tracks, or earlier if below zero.
    pub by: i64,
    /// Crossfade length on this track.
    pub fade: i64,
    /// Where one of the sides fades longer than that here.
    #[serde(default)]
    pub longer: Longer,
}

/// What one decision takes out, on every track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    /// The cut, or the stretch that is silenced.
    pub cut: Cut,
    /// The tracks it falls elsewhere on.
    pub own: BTreeMap<String, Own>,
    /// If any, only these tracks fall silent, and no time is taken out (T7).
    pub quiet: Vec<String>,
}

impl From<Cut> for Removal {
    fn from(cut: Cut) -> Self {
        Self {
            cut,
            own: BTreeMap::new(),
            quiet: Vec::new(),
        }
    }
}

impl Removal {
    /// Whether it takes out time, rather than silencing someone.
    pub fn takes_time(&self) -> bool {
        self.quiet.is_empty()
    }

    /// What happens on a track, or `None` if it is left alone.
    pub fn on(&self, track: &str) -> Option<Cut> {
        if !self.takes_time() {
            return self.quiet.iter().any(|t| t == track).then_some(self.cut);
        }
        Some(match self.own.get(track) {
            Some(own) => Cut {
                cut_out: self.cut.cut_out + own.by,
                cut_in: self.cut.cut_in + own.by,
                fade: own.fade,
                longer: own.longer,
            },
            None => self.cut,
        })
    }

    /// The tracks that are not like all the others.
    fn named(&self) -> impl Iterator<Item = &String> {
        self.own.keys().chain(&self.quiet)
    }

    /// Everything it changes, on any track.
    pub fn reaches(&self) -> impl Iterator<Item = Span> {
        let own = self.own.keys().filter_map(|track| self.on(track));
        std::iter::once(self.cut).chain(own).map(Cut::reach)
    }

    /// Refuses one that makes no sense by itself, or that reaches past `length`.
    pub fn check(&self, length: i64) -> Result<(), CutError> {
        let own = self.own.keys().filter_map(|track| self.on(track));
        for cut in std::iter::once(self.cut).chain(own) {
            if cut.check()?.reach().end > length {
                return Err(CutError::PastEnd);
            }
        }
        // The two sides would overlap, and what is to be silenced be heard in both.
        if !self.takes_time() && self.cut.fade > self.cut.removed() {
            return Err(CutError::LongFade);
        }
        Ok(())
    }

    /// Whether the two run into each other on any track, and cannot both be made. A stretch that
    /// falls silent never does: it becomes one with what it meets there (N4).
    pub fn clashes(&self, other: &Self) -> bool {
        let meet = |a: Cut, b: Cut| a.reach().overlaps(b.reach());
        // On the tracks that neither names, which there may always be.
        (self.takes_time() && other.takes_time() && meet(self.cut, other.cut))
            || (self.takes_time() && other.takes_time())
                && self.named().chain(other.named()).any(|track| {
                    matches!((self.on(track), other.on(track)), (Some(a), Some(b)) if meet(a, b))
                })
    }
}

/// Something done to one track: a cut, a stretch that falls silent, or both at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) cut: Cut,
    /// How much earlier everything after it comes. What the cut takes out beyond that is silence.
    pub(crate) removed: i64,
}

impl Step {
    /// The two as one, and as much shorter as before: what either takes away from this track is
    /// not heard.
    fn with(self, other: Self) -> Self {
        let (a, b) = (self.cut, other.cut);
        let first = if b.outgoing().end < a.outgoing().end {
            b
        } else {
            a
        };
        let last = if b.incoming().start > a.incoming().start {
            b
        } else {
            a
        };
        let (goes, comes) = (first.outgoing().end, last.incoming().start);
        let removed = self.removed + other.removed;
        // Where both sides are still heard at once they cross over, and otherwise there is
        // silence between them.
        let silence = comes - goes - removed;
        let fade = match silence {
            ..0 => -silence,
            _ => first.fade.min(last.fade),
        };
        let mut cut = Cut {
            cut_out: 0,
            cut_in: 0,
            fade,
            longer: Longer::default(),
        };
        (cut.cut_out, cut.cut_in) = (goes - cut.tail(), comes + cut.lead());
        // What stays begins to fade where it did.
        cut.longer = Longer {
            out: (cut.cut_out - cut.lead() - first.reach().start).max(0),
            into: (last.reach().end - cut.cut_in - cut.tail()).max(0),
        };
        Self { cut, removed }
    }
}

/// Everything done to one track.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackCuts {
    pub(crate) steps: Vec<Step>,
    /// Where the episode gets shorter, which is what music goes by.
    pub(crate) time: CutList,
}

impl TrackCuts {
    /// Everything that is changed on it, in time order.
    pub fn reaches(&self) -> impl Iterator<Item = Span> {
        self.steps.iter().map(|step| step.cut.reach())
    }
}

/// A track that every cut falls on alike.
impl From<&CutList> for TrackCuts {
    fn from(cuts: &CutList) -> Self {
        let step = |cut: &Cut| Step {
            cut: *cut,
            removed: cut.removed(),
        };
        Self {
            steps: cuts.as_slice().iter().map(step).collect(),
            time: cuts.clone(),
        }
    }
}

/// The whole edit: what is done to each track, with all of them as long as each other (T2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edit {
    time: CutList,
    /// The tracks on which something falls elsewhere.
    own: BTreeMap<String, TrackCuts>,
    count: usize,
}

impl Edit {
    /// Refuses them if any two cuts collide on any track (D5).
    pub fn new(removals: &[Removal]) -> Result<Self, CutError> {
        let shared = removals.iter().filter(|r| r.takes_time());
        let time = CutList::new(shared.map(|r| r.cut))?;
        let mut own = BTreeMap::new();
        for track in removals
            .iter()
            .flat_map(Removal::named)
            .collect::<BTreeSet<_>>()
        {
            let step = |r: &Removal| {
                let cut = r.on(track)?.check().ok()?;
                let removed = if r.takes_time() { cut.removed() } else { 0 };
                Some(Step { cut, removed })
            };
            let (cuts, silent): (Vec<_>, Vec<_>) =
                removals.iter().partition(|r| Removal::takes_time(r));
            let mut steps: Vec<Step> = cuts.into_iter().filter_map(step).collect();
            steps.sort_by_key(|s| (s.cut.cut_out, s.cut.cut_in));
            for pair in steps.windows(2) {
                if pair[0].cut.reach().overlaps(pair[1].cut.reach()) {
                    return Err(CutError::Collision {
                        at: pair[1].cut.cut_out,
                    });
                }
            }
            for mut silence in silent.into_iter().filter_map(step) {
                // It may take in several, and reach further with each.
                while let Some(i) =
                    (steps.iter()).position(|s| s.cut.reach().overlaps(silence.cut.reach()))
                {
                    silence = silence.with(steps.remove(i));
                }
                steps.push(silence);
            }
            steps.sort_by_key(|s| (s.cut.cut_out, s.cut.cut_in));
            let time = time.clone();
            own.insert(track.clone(), TrackCuts { steps, time });
        }
        Ok(Self {
            time,
            own,
            count: removals.len(),
        })
    }

    /// Where the episode gets shorter. Markers and everything else that is not on a track go by
    /// this.
    pub fn time(&self) -> &CutList {
        &self.time
    }

    /// What is done to a track.
    pub fn on(&self, track: &str) -> TrackCuts {
        let own = self.own.get(track).cloned();
        own.unwrap_or_else(|| TrackCuts::from(&self.time))
    }

    /// How many decisions it is made of.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether it changes nothing.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

impl From<CutList> for Edit {
    fn from(time: CutList) -> Self {
        Self {
            count: time.as_slice().len(),
            time,
            own: BTreeMap::new(),
        }
    }
}
