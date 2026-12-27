use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A half-open stretch of samples, `start..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    /// First sample.
    pub start: i64,
    /// One past the last sample.
    pub end: i64,
}

impl Span {
    /// The span `start..end`.
    pub const fn new(start: i64, end: i64) -> Self {
        Self { start, end }
    }

    /// Length in samples.
    pub const fn len(self) -> i64 {
        self.end - self.start
    }

    /// Whether it holds no samples.
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }

    /// Whether the two share a sample.
    pub const fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }

    /// The parts that none of `others` cover, in time order.
    pub fn without(self, others: &[Self]) -> Vec<Self> {
        let mut others: Vec<Self> = others
            .iter()
            .copied()
            .filter(|o| o.overlaps(self))
            .collect();
        others.sort_by_key(|o| o.start);
        let mut parts = Vec::new();
        let mut from = self.start;
        for other in others {
            parts.push(Self::new(from, other.start));
            from = from.max(other.end);
        }
        parts.push(Self::new(from, self.end));
        parts.retain(|p| !p.is_empty());
        parts
    }
}

/// How much longer one side of a cut fades than the crossfade that joins the two, all of it in what
/// stays (T9). At most one of them is above zero, as the crossfade is as long as the shorter fade.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Longer {
    /// How much sooner the side before the cut begins to fade out.
    pub out: i64,
    /// How much later the side after the cut is faded in.
    pub into: i64,
}

impl Longer {
    const fn is_none(&self) -> bool {
        self.out == 0 && self.into == 0
    }
}

/// Removes `cut_out..cut_in` from the episode and joins the two sides with a crossfade (T1).
///
/// The fade is centred on both edges: the outgoing side fades across [`Cut::outgoing`] while the
/// incoming side fades across [`Cut::incoming`]. The time removed is `cut_in - cut_out` whatever
/// the fade length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cut {
    /// Where the recording is left.
    pub cut_out: i64,
    /// Where it is picked up again.
    pub cut_in: i64,
    /// Crossfade length.
    pub fade: i64,
    /// Where one of the sides fades longer than that.
    #[serde(default, skip_serializing_if = "Longer::is_none")]
    pub longer: Longer,
}

impl Cut {
    /// How much shorter the episode gets.
    pub const fn removed(self) -> i64 {
        self.cut_in - self.cut_out
    }

    /// How much of the fade comes before the edge.
    pub const fn lead(self) -> i64 {
        self.fade / 2
    }

    /// How much of the fade comes after the edge.
    pub const fn tail(self) -> i64 {
        self.fade - self.fade / 2
    }

    /// Where the audio before the cut fades out.
    pub const fn outgoing(self) -> Span {
        Span::new(self.cut_out - self.lead(), self.cut_out + self.tail())
    }

    /// Where the audio after the cut fades in.
    pub const fn incoming(self) -> Span {
        Span::new(self.cut_in - self.lead(), self.cut_in + self.tail())
    }

    /// Everything the cut changes: the removed time and both fades.
    pub const fn reach(self) -> Span {
        Span::new(
            self.cut_out - self.lead() - self.longer.out,
            self.cut_in + self.tail() + self.longer.into,
        )
    }

    /// Refuses a cut that makes no sense by itself.
    pub fn check(self) -> Result<Self, CutError> {
        if self.cut_in <= self.cut_out {
            Err(CutError::Empty)
        } else if self.fade < 0 || self.longer.out < 0 || self.longer.into < 0 {
            Err(CutError::NegativeFade)
        } else if self.reach().start < 0 {
            Err(CutError::BeforeStart)
        } else {
            Ok(self)
        }
    }
}

/// Why a cut, or a list of them, is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CutError {
    /// Removes nothing.
    #[error("the cut-in must come after the cut-out")]
    Empty,
    /// Below zero.
    #[error("the fade length cannot be negative")]
    NegativeFade,
    /// Fades from before sample 0.
    #[error("the fade reaches past the start of the episode")]
    BeforeStart,
    /// Fades past the last sample.
    #[error("the cut reaches past the end of the episode")]
    PastEnd,
    /// The fades of a silenced stretch would meet inside it.
    #[error("the fade is longer than what is silenced")]
    LongFade,
    /// Two cuts, or their fades, overlap.
    #[error("two cuts collide near sample {at}")]
    Collision {
        /// The later cut's cut-out.
        at: i64,
    },
}

/// Cuts in time order, none reaching into another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CutList(Vec<Cut>);

impl CutList {
    /// Sorts the cuts, and refuses them if any two collide (D5).
    pub fn new(cuts: impl IntoIterator<Item = Cut>) -> Result<Self, CutError> {
        let mut cuts: Vec<Cut> = cuts.into_iter().map(Cut::check).collect::<Result<_, _>>()?;
        cuts.sort_by_key(|c| (c.cut_out, c.cut_in));
        for pair in cuts.windows(2) {
            if pair[0].reach().end > pair[1].reach().start {
                return Err(CutError::Collision {
                    at: pair[1].cut_out,
                });
            }
        }
        Ok(Self(cuts))
    }

    /// The cuts in time order.
    pub fn as_slice(&self) -> &[Cut] {
        &self.0
    }

    /// Total time removed.
    pub fn removed(&self) -> i64 {
        self.0.iter().map(|c| c.removed()).sum()
    }

    /// How long a stretch of the recording lasts in the edited episode.
    pub fn length(&self, of: Span) -> i64 {
        self.map(of.end) - self.map(of.start)
    }

    /// Where a moment in the recording lands in the edited episode. A removed moment lands on the
    /// join.
    pub fn map(&self, at: i64) -> i64 {
        let mut removed = 0;
        for cut in &self.0 {
            if at >= cut.cut_in {
                removed += cut.removed();
            } else {
                return at.min(cut.cut_out) - removed;
            }
        }
        at - removed
    }
}
