use crate::{Cut, CutError, CutList, Span};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

/// Identifies a suggestion for as long as the review exists. Never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SuggestionId(u64);

/// What the person has said about a suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Not decided. The audio stays in.
    Open,
    /// Cut, as the edit stands.
    Accepted,
    /// Leave the audio alone.
    Rejected,
}

/// What a suggestion takes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An um or an uh.
    Um,
    /// Part of a pause.
    Pause,
}

/// A cut that something thinks is worth making.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    /// The suggested edit.
    pub cut: Cut,
    /// What it takes out.
    pub kind: Kind,
    /// Who is speaking, or `None` if nobody is.
    pub speaker: Option<String>,
    /// Others whose ums it takes out as well.
    pub also: Vec<String>,
    /// From the end of what is said before it to the start of what is said after it, by anyone.
    /// Ums, breaths and silence say nothing (Q2).
    pub gap: Span,
    /// How sure it is that this is what `kind` says, 0 to 1.
    pub confidence: f32,
    /// Whether it takes out a sound that nobody can put a name to, which may be a word (Q3).
    pub takes_sound: bool,
    /// How likely the join is to be inaudible, 0 to 1.
    pub cleanliness: f32,
}

/// The most a cut can be sure of that takes out a sound which may have been a word (Q3).
pub const DOUBTFUL: f32 = 0.5;

impl Proposal {
    /// Whether the transcript may be wrong that this is an um (Q3).
    pub fn is_unsure(&self) -> bool {
        self.kind == Kind::Um && !self.takes_sound && self.confidence <= DOUBTFUL
    }
}

/// A proposal plus everything the person has done to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    id: SuggestionId,
    proposal: Proposal,
    cut: Cut,
    decision: Decision,
    marker: Option<String>,
}

impl Suggestion {
    /// Names it in every call on [`Review`].
    pub fn id(&self) -> SuggestionId {
        self.id
    }

    /// The suggestion as first made. Comparing it with [`Self::cut`] shows what the person changed.
    pub fn proposal(&self) -> &Proposal {
        &self.proposal
    }

    /// The edit as it stands now. Playback and accept both use this (D2).
    pub fn cut(&self) -> Cut {
        self.cut
    }

    /// What the person has said so far.
    pub fn decision(&self) -> Decision {
        self.decision
    }

    /// The marker's text, if it has one.
    pub fn marker(&self) -> Option<&str> {
        self.marker.as_deref()
    }

    fn is_touched(&self) -> bool {
        self.decision != Decision::Open || self.marker.is_some() || self.cut != self.proposal.cut
    }

    fn covers(&self, cut: Cut) -> bool {
        let removed = |c: Cut| Span::new(c.cut_out, c.cut_in);
        removed(self.cut).overlaps(removed(cut))
            || removed(self.proposal.cut).overlaps(removed(cut))
    }
}

/// Why a change to the review is refused. A refused change changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ReviewError {
    /// Nothing here has that id.
    #[error("no such suggestion")]
    Unknown,
    /// Longer than the episode.
    #[error("the cut reaches past the end of the episode")]
    PastEnd,
    /// It would collide with this accepted suggestion (D5).
    #[error("it runs into another accepted cut")]
    Collides(SuggestionId),
    /// The cut makes no sense by itself.
    #[error(transparent)]
    Cut(#[from] CutError),
}

/// Every suggestion for one episode and the decisions on them (D1). Recordings are not in here:
/// an edit is only ever this list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    length: i64,
    next_id: u64,
    suggestions: Vec<Suggestion>,
}

impl Review {
    /// `length` is the episode's length in samples before any cut.
    pub fn new(length: i64) -> Self {
        Self {
            length,
            next_id: 0,
            suggestions: Vec::new(),
        }
    }

    /// Replaces the suggestions nobody has touched, and leaves the rest exactly as they are (D4).
    /// A proposal for a spot the person has already dealt with is dropped, and one for the same gap
    /// as before keeps its id, so whoever looks at it still does.
    pub fn propose(&mut self, proposals: Vec<Proposal>) -> Result<(), ReviewError> {
        for proposal in &proposals {
            self.check(proposal.cut)?;
        }
        let (kept, mut before): (Vec<_>, Vec<_>) = std::mem::take(&mut self.suggestions)
            .into_iter()
            .partition(Suggestion::is_touched);
        self.suggestions = kept;
        let touched = self.suggestions.len();
        for proposal in proposals {
            if self.suggestions[..touched]
                .iter()
                .any(|s| s.covers(proposal.cut))
            {
                continue;
            }
            let same = |s: &Suggestion| {
                let was = &s.proposal;
                was.kind == proposal.kind
                    && was.speaker == proposal.speaker
                    && was.gap.overlaps(proposal.gap)
            };
            let id = match before.iter().position(same) {
                Some(i) => before.remove(i).id,
                None => {
                    self.next_id += 1;
                    SuggestionId(self.next_id - 1)
                }
            };
            self.suggestions.push(Suggestion {
                id,
                cut: proposal.cut,
                proposal,
                decision: Decision::Open,
                marker: None,
            });
        }
        self.suggestions.sort_by_key(|s| (s.cut.cut_out, s.id));
        Ok(())
    }

    /// The episode's length before any cut.
    pub fn length(&self) -> i64 {
        self.length
    }

    /// Suggestions in episode order.
    pub fn suggestions(&self) -> &[Suggestion] {
        &self.suggestions
    }

    /// One suggestion by id.
    pub fn get(&self, id: SuggestionId) -> Option<&Suggestion> {
        self.suggestions.iter().find(|s| s.id == id)
    }

    /// Moves the edges or changes the fade. Allowed at any time, also after a decision, which it
    /// leaves alone.
    pub fn adjust(&mut self, id: SuggestionId, cut: Cut) -> Result<(), ReviewError> {
        self.check(cut)?;
        if self.find(id)?.decision == Decision::Accepted {
            self.check_clear(id, cut)?;
        }
        self.find(id)?.cut = cut;
        self.suggestions.sort_by_key(|s| (s.cut.cut_out, s.id));
        Ok(())
    }

    /// Accepts, rejects or reopens. Accepting is refused if the cut would run into another
    /// accepted one, because quietly changing either would break D2 (D5).
    pub fn decide(&mut self, id: SuggestionId, decision: Decision) -> Result<(), ReviewError> {
        if decision == Decision::Accepted {
            let cut = self.find(id)?.cut;
            self.check_clear(id, cut)?;
        }
        self.find(id)?.decision = decision;
        Ok(())
    }

    /// Adds, changes or (with `None`) removes a marker, whatever the decision is (D3).
    pub fn mark(&mut self, id: SuggestionId, marker: Option<String>) -> Result<(), ReviewError> {
        self.find(id)?.marker = marker;
        Ok(())
    }

    /// The edit as it stands: every accepted cut.
    pub fn cuts(&self) -> Result<CutList, CutError> {
        CutList::new(self.accepted().map(|s| s.cut))
    }

    /// How long the gap around a suggestion is as recorded, and how long with this edit and every
    /// other accepted cut made (Q2), those in `auto` included. The edit itself counts whether it is
    /// accepted or not, so the second number follows the edges as they are dragged.
    pub fn gap(
        &self,
        id: SuggestionId,
        auto: &BTreeSet<SuggestionId>,
    ) -> Result<(i64, i64), ReviewError> {
        let this = self.get(id).ok_or(ReviewError::Unknown)?;
        let gap = this.proposal.gap;
        let others = (self.suggestions.iter())
            .filter(|s| s.decision == Decision::Accepted || auto.contains(&s.id))
            .filter(|s| s.id != id && !s.cut.reach().overlaps(this.cut.reach()))
            .map(|s| s.cut);
        let cuts = CutList::new(others.chain([this.cut]))?;
        Ok((gap.len(), cuts.length(gap)))
    }

    /// The open suggestions that are accepted without being heard, because they score at or above
    /// the line (F3). `score` gives how far above it one is, or `None` for one that is not. Nothing
    /// is decided by this: with another line they are open again. The highest go first, and one
    /// that would run into an accepted cut stays open (D5).
    pub fn above(&self, score: impl Fn(&Suggestion) -> Option<f64>) -> BTreeSet<SuggestionId> {
        let mut found: Vec<_> = (self.suggestions.iter())
            .filter(|s| s.decision == Decision::Open)
            .filter_map(|s| Some((score(s)?, s)))
            .collect();
        found.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        let mut taken: Vec<Span> = self.accepted().map(|s| s.cut.reach()).collect();
        let mut auto = BTreeSet::new();
        for (_, suggestion) in found {
            let reach = suggestion.cut.reach();
            if !taken.iter().any(|other| other.overlaps(reach)) {
                taken.push(reach);
                auto.insert(suggestion.id);
            }
        }
        auto
    }

    /// Markers with their place in the edited episode.
    pub fn markers(&self) -> Result<Vec<(i64, &str)>, CutError> {
        let cuts = self.cuts()?;
        Ok(self
            .suggestions
            .iter()
            .filter_map(|s| Some((cuts.map(s.cut.cut_out), s.marker()?)))
            .collect())
    }

    fn accepted(&self) -> impl Iterator<Item = &Suggestion> {
        self.suggestions
            .iter()
            .filter(|s| s.decision == Decision::Accepted)
    }

    fn find(&mut self, id: SuggestionId) -> Result<&mut Suggestion, ReviewError> {
        self.suggestions
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(ReviewError::Unknown)
    }

    fn check(&self, cut: Cut) -> Result<(), ReviewError> {
        if cut.check()?.reach().end > self.length {
            return Err(ReviewError::PastEnd);
        }
        Ok(())
    }

    fn check_clear(&self, id: SuggestionId, cut: Cut) -> Result<(), ReviewError> {
        match self
            .accepted()
            .find(|s| s.id != id && s.cut.reach().overlaps(cut.reach()))
        {
            Some(other) => Err(ReviewError::Collides(other.id)),
            None => Ok(()),
        }
    }
}
