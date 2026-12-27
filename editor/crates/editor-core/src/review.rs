use crate::{Cut, CutError, CutList, Edit, Own, Removal, Span};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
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
    /// A sound that someone makes while they say nothing (N1).
    Noise,
}

/// What a sound that is not speech is like (N3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Traits {
    /// How long it lasts.
    pub seconds: f64,
    /// How loud it gets, in decibels over how loud its speaker usually talks.
    pub loudness: f64,
    /// How much louder that is than most of it, in decibels.
    pub sudden: f64,
    /// Seconds between it and anything its speaker says.
    pub apart: f64,
    /// The share of it that has a pitch as a voice does, 0 to 1.
    pub voiced: f64,
    /// About how high it is, in Hz.
    pub bright: f64,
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
    /// Whether to silence who says it instead of cutting, as someone else is heard meanwhile (T7).
    #[serde(default)]
    pub quiet: bool,
    /// How it sounds, for a [`Kind::Noise`].
    #[serde(default)]
    pub traits: Option<Traits>,
}

/// The most a cut can be sure of that takes out a sound which may have been a word (Q3).
pub const DOUBTFUL: f32 = 0.5;

impl Proposal {
    /// Whether the transcript may be wrong that this is an um (Q3).
    pub fn is_unsure(&self) -> bool {
        self.kind == Kind::Um && !self.takes_sound && self.confidence <= DOUBTFUL
    }

    /// Whose sound it takes out.
    pub fn speakers(&self) -> impl Iterator<Item = &String> {
        self.speaker.iter().chain(&self.also)
    }

    fn removal(&self, cut: Cut, own: &BTreeMap<String, Own>, quiet: bool) -> Removal {
        let speakers = || self.speakers().cloned().collect();
        Removal {
            cut,
            own: own.clone(),
            quiet: if quiet { speakers() } else { Vec::new() },
        }
    }
}

/// A proposal plus everything the person has done to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    id: SuggestionId,
    proposal: Proposal,
    cut: Cut,
    #[serde(default)]
    own: BTreeMap<String, Own>,
    #[serde(default)]
    quiet: bool,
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

    /// The tracks on which the cut falls elsewhere (T6).
    pub fn own(&self) -> &BTreeMap<String, Own> {
        &self.own
    }

    /// Whether it silences who says it and leaves the time alone (T7).
    pub fn is_quiet(&self) -> bool {
        self.quiet
    }

    /// Everything it does, on every track.
    pub fn removal(&self) -> Removal {
        self.proposal.removal(self.cut, &self.own, self.quiet)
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
        self.decision != Decision::Open
            || self.marker.is_some()
            || self.cut != self.proposal.cut
            || self.quiet != self.proposal.quiet
            || !self.own.is_empty()
    }

    /// Whether what it scores says how the person would answer it. Whether someone can be silenced
    /// says little about how a cut would sound (T7), but for a noise that is all there is (N3).
    pub fn is_scored(&self) -> bool {
        !self.quiet || self.proposal.kind == Kind::Noise
    }

    /// Whether the person has dealt with what a new proposal is about. Taking out a noise is
    /// another matter than what the others lose at the time.
    fn covers(&self, other: &Proposal) -> bool {
        let noise = |p: &Proposal| p.kind == Kind::Noise;
        if noise(&self.proposal) || noise(other) {
            return self.proposal.kind == other.kind
                && self.proposal.speaker == other.speaker
                && self.proposal.gap.overlaps(other.gap);
        }
        let cut = other.cut;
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
    /// There is nobody to silence.
    #[error("nobody makes a sound there")]
    Nobody,
    /// The others would lose what they say then (N2).
    #[error("a sound only goes from its own track")]
    OwnTrack,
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
            let removal = proposal.removal(proposal.cut, &BTreeMap::new(), proposal.quiet);
            removal.check(self.length)?;
        }
        let (kept, mut before): (Vec<_>, Vec<_>) = std::mem::take(&mut self.suggestions)
            .into_iter()
            .partition(Suggestion::is_touched);
        self.suggestions = kept;
        let touched = self.suggestions.len();
        for proposal in proposals {
            if self.suggestions[..touched]
                .iter()
                .any(|s| s.covers(&proposal))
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
                own: BTreeMap::new(),
                quiet: proposal.quiet,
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
    /// leaves alone. What falls elsewhere on a track moves along, so all tracks still lose the
    /// same time (T6).
    pub fn adjust(&mut self, id: SuggestionId, cut: Cut) -> Result<(), ReviewError> {
        let now = self.get(id).ok_or(ReviewError::Unknown)?;
        let (own, quiet) = (now.own.clone(), now.quiet);
        self.reshape(id, cut, own, quiet)
    }

    /// The same, and says on which tracks it falls elsewhere (T6), or that it only silences who
    /// says it (T7), which leaves the other tracks alone altogether.
    pub fn reshape(
        &mut self,
        id: SuggestionId,
        cut: Cut,
        own: BTreeMap<String, Own>,
        quiet: bool,
    ) -> Result<(), ReviewError> {
        let now = self.get(id).ok_or(ReviewError::Unknown)?;
        if quiet && now.proposal.speaker.is_none() {
            return Err(ReviewError::Nobody);
        }
        if !quiet && now.proposal.kind == Kind::Noise {
            return Err(ReviewError::OwnTrack);
        }
        let own = if quiet { BTreeMap::new() } else { own };
        let removal = now.proposal.removal(cut, &own, quiet);
        removal.check(self.length)?;
        if now.decision == Decision::Accepted {
            self.check_clear(id, &removal)?;
        }
        let now = self.find(id)?;
        (now.cut, now.own, now.quiet) = (cut, own, quiet);
        self.suggestions.sort_by_key(|s| (s.cut.cut_out, s.id));
        Ok(())
    }

    /// Accepts, rejects or reopens. Accepting is refused if the cut would run into another
    /// accepted one, because quietly changing either would break D2 (D5).
    pub fn decide(&mut self, id: SuggestionId, decision: Decision) -> Result<(), ReviewError> {
        if decision == Decision::Accepted {
            let removal = self.find(id)?.removal();
            self.check_clear(id, &removal)?;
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
    pub fn edit(&self) -> Result<Edit, CutError> {
        Edit::new(&self.accepted().map(Suggestion::removal).collect::<Vec<_>>())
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
            .filter(|s| s.id != id && !s.quiet && !s.cut.reach().overlaps(this.cut.reach()))
            .map(|s| s.cut);
        let own = (!this.quiet).then_some(this.cut);
        let cuts = CutList::new(others.chain(own))?;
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
        let mut taken: Vec<Removal> = self.accepted().map(Suggestion::removal).collect();
        let mut auto = BTreeSet::new();
        for (_, suggestion) in found {
            let removal = suggestion.removal();
            if !taken.iter().any(|other| other.clashes(&removal)) {
                taken.push(removal);
                auto.insert(suggestion.id);
            }
        }
        auto
    }

    /// Markers with their place in the edited episode.
    pub fn markers(&self) -> Result<Vec<(i64, &str)>, CutError> {
        let edit = self.edit()?;
        let cuts = edit.time();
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

    fn check_clear(&self, id: SuggestionId, removal: &Removal) -> Result<(), ReviewError> {
        match self
            .accepted()
            .find(|s| s.id != id && s.removal().clashes(removal))
        {
            Some(other) => Err(ReviewError::Collides(other.id)),
            None => Ok(()),
        }
    }
}
