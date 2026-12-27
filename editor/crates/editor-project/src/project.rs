use crate::{Episode, Input, Left, Library, Part, Result, Setting, Show, ShowStyle, TrackKind};
use editor_core::{
    Cut, Decision, Heard, Kind, Own, Review, Suggestion, SuggestionId, Taste, Traits, Trusted,
    trusted,
};
use editor_find::Found;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A track of the episode and what the person says it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTrack {
    /// As the session or the file has it.
    pub name: String,
    /// What it holds.
    pub kind: TrackKind,
}

/// A noise that scores less is most likely meant to stay, and is not proposed.
const WORTH_ASKING: f64 = 0.4;

/// One answer, in the order they were given.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// Which suggestion.
    pub id: SuggestionId,
    /// What was said.
    pub decision: Decision,
    /// The score it had when it was answered.
    pub score: f64,
    /// Whether it was answered along with others and not played, as an earlier version offered.
    /// Nothing is learned from those.
    pub unheard: bool,
}

/// A marker by itself, not on a cut.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub struct Flag {
    /// What it says, or nothing.
    pub text: String,
    /// The track that it is about, by name, if it is about one.
    pub on: Option<String>,
}

/// A marker as it may have been saved: at first it was only its text.
#[derive(Deserialize)]
#[serde(untagged)]
enum Saved {
    Text(String),
    Flag { text: String, on: Option<String> },
}

impl From<Saved> for Flag {
    fn from(saved: Saved) -> Self {
        match saved {
            Saved::Text(text) => Self { text, on: None },
            Saved::Flag { text, on } => Self { text, on },
        }
    }
}

/// Everything known about one episode, as it is saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// Made from what was opened, so opening it again finds this.
    pub id: String,
    /// The episode's name.
    pub name: String,
    /// What was opened.
    pub input: Input,
    /// Which show it belongs to.
    pub show: String,
    /// The show's style, as changed for this episode.
    pub style: ShowStyle,
    /// The tracks.
    pub tracks: Vec<ProjectTrack>,
    /// Samples a second.
    pub rate: u32,
    /// The suggestions and what was decided, once the episode has been listened to.
    pub review: Option<Review>,
    /// What was found and not proposed.
    pub left: Vec<Left>,
    /// Sounds that the session leaves out already. They are never asked about, and are no answers:
    /// they may be gone only because they were quiet (N6).
    #[serde(default)]
    pub left_out: Vec<Traits>,
    /// What the show had taught before this episode.
    before: Taste,
    answers: Vec<Answer>,
    /// From which score cuts of each kind are accepted unheard. No line, no such cuts.
    #[serde(default)]
    lines: BTreeMap<Kind, f64>,
    /// What scores went by when the first line was set, or when they were last brought up to date.
    #[serde(default)]
    scale: Option<Taste>,
    #[serde(default)]
    pub(crate) parts: Vec<Part>,
    #[serde(default)]
    pub(crate) next_part: u64,
    /// Markers the person put anywhere, by when they are, with what they say.
    #[serde(default)]
    pub notes: BTreeMap<i64, Flag>,
    /// Habits that became settings during this episode.
    #[serde(default)]
    pub adopted: Vec<Setting>,
    /// The last thing handed over.
    pub handed_over: Option<std::path::PathBuf>,
}

impl Project {
    /// Starts one for an episode that was just opened.
    pub fn new(name: String, input: Input, episode: &Episode, show: &Show) -> Self {
        let tracks = episode.reels.iter().map(|reel| ProjectTrack {
            name: reel.name.clone(),
            kind: show.tracks.get(&reel.name).copied().unwrap_or(reel.kind),
        });
        Self {
            id: Library::id_of(&input),
            name,
            input,
            show: show.name.clone(),
            style: show.style.clone(),
            tracks: tracks.collect(),
            rate: episode.rate,
            review: None,
            left: Vec::new(),
            left_out: Vec::new(),
            before: show.taste.carried_over(),
            answers: Vec::new(),
            lines: BTreeMap::new(),
            scale: None,
            parts: Vec::new(),
            next_part: 0,
            notes: BTreeMap::new(),
            adopted: Vec::new(),
            handed_over: None,
        }
    }

    /// Moves it to another show, with that show's style and what it has taught.
    pub fn belongs_to(&mut self, show: &Show) {
        self.show = show.name.clone();
        self.style = show.style.clone();
        self.before = show.taste.carried_over();
        for track in &mut self.tracks {
            if let Some(kind) = show.tracks.get(&track.name) {
                track.kind = *kind;
            }
        }
    }

    /// What a track holds.
    pub fn kind(&self, name: &str) -> TrackKind {
        let track = self.tracks.iter().find(|t| t.name == name);
        track.map_or(TrackKind::Speech, |t| t.kind)
    }

    /// Takes what was found, leaving every suggestion the person has touched as it is (D4).
    pub fn propose(&mut self, found: Found, length: i64) -> Result<()> {
        // A laugh is not worth asking about, unless this show taught otherwise (N3).
        let taste = self.scale();
        let mut proposals = found.proposals;
        proposals.retain(|p| p.kind != Kind::Noise || taste.score(p) >= WORTH_ASKING);
        let review = self.review.get_or_insert_with(|| Review::new(length));
        review.propose(proposals)?;
        let left = found.dropped.into_iter().map(|d| Left {
            kind: d.kind,
            speaker: d.speaker,
            at: d.at.start,
            end: d.at.end,
            reason: d.reason,
        });
        self.left = left.collect();
        Ok(())
    }

    /// Whether it was listened to before noises were looked for, or none was found (N1).
    pub fn wants_noises(&self) -> bool {
        let noise = |s: &Suggestion| s.proposal().kind == Kind::Noise;
        self.style.noises
            && (self.review.as_ref()).is_some_and(|r| !r.suggestions().iter().any(noise))
    }

    /// Takes only the noises of what was found, and leaves everything else as it is.
    pub fn propose_noises(&mut self, found: Found) -> Result<()> {
        let taste = self.scale();
        let noises = (found.proposals.into_iter())
            .filter(|p| p.kind == Kind::Noise && taste.score(p) >= WORTH_ASKING);
        let review = self.review_mut()?;
        let known = review.suggestions().iter().map(|s| s.proposal().clone());
        let all = known.chain(noises).collect();
        Ok(review.propose(all)?)
    }

    /// The suggestions, which are there once the episode has been listened to.
    pub fn review(&self) -> Result<&Review> {
        Ok(self.review.as_ref().ok_or("nothing has been found yet")?)
    }

    /// The same, to change.
    pub fn review_mut(&mut self) -> Result<&mut Review> {
        Ok(self.review.as_mut().ok_or("nothing has been found yet")?)
    }

    fn get(&self, id: SuggestionId) -> Result<&Suggestion> {
        Ok(self.review()?.get(id).ok_or("no such cut")?)
    }

    /// Answers a suggestion that was played.
    pub fn answer(&mut self, id: SuggestionId, decision: Decision) -> Result<()> {
        let score = self.taste().score(self.get(id)?.proposal());
        self.review_mut()?.decide(id, decision)?;
        self.answers.push(Answer {
            id,
            decision,
            score,
            unheard: false,
        });
        Ok(())
    }

    /// Moves a suggestion's edges.
    pub fn adjust(&mut self, id: SuggestionId, cut: Cut) -> Result<()> {
        Ok(self.review_mut()?.adjust(id, cut)?)
    }

    /// The same, and says on which tracks it falls elsewhere (T6), or that it only silences who
    /// says it (T7).
    pub fn reshape(
        &mut self,
        id: SuggestionId,
        cut: Cut,
        own: BTreeMap<String, Own>,
        quiet: bool,
    ) -> Result<()> {
        // Music is never sliced, so it can only go by the others (T3).
        if own.keys().any(|track| self.kind(track) == TrackKind::Music) {
            return Err("music goes along with the others".into());
        }
        Ok(self.review_mut()?.reshape(id, cut, own, quiet)?)
    }

    /// The last answer to each suggestion that still stands, oldest first.
    pub fn answers(&self) -> Vec<Answer> {
        let mut last: Vec<Answer> = Vec::new();
        for answer in &self.answers {
            last.retain(|a| a.id != answer.id);
            last.push(*answer);
        }
        last.retain(|a| a.decision != Decision::Open);
        last
    }

    /// What has been learned, from the show's earlier episodes and from this one.
    pub fn taste(&self) -> Taste {
        let mut taste = self.before.clone();
        for answer in self.answers().iter().filter(|a| !a.unheard) {
            if let Ok(suggestion) = self.get(answer.id)
                && suggestion.is_scored()
            {
                taste.learn(suggestion.proposal(), answer.decision == Decision::Accepted);
            }
        }
        taste
    }

    /// What the scores go by. Once a line is set they keep still, so that nothing crosses it unseen.
    pub fn scale(&self) -> Taste {
        self.scale.clone().unwrap_or_else(|| self.taste())
    }

    /// The score from which cuts of a kind are accepted without being heard, if there is one (F3).
    pub fn line(&self, kind: Kind) -> Option<f64> {
        self.lines.get(&kind).copied()
    }

    /// Moves that line, or with `None` takes it away.
    pub fn set_line(&mut self, kind: Kind, score: Option<f64>) -> Result<()> {
        match score {
            Some(score) if !score.is_finite() => return Err("a line needs a score".into()),
            Some(score) => {
                self.scale.get_or_insert(self.scale());
                self.lines.insert(kind, score);
            }
            None => {
                self.lines.remove(&kind);
            }
        }
        if self.lines.is_empty() {
            self.scale = None;
        }
        Ok(())
    }

    /// Has the scores go by every answer so far. Cuts may cross a line, see [`Self::crossing`].
    pub fn rescore(&mut self) {
        if self.scale.is_some() {
            self.scale = Some(self.taste());
        }
    }

    /// The cuts that are accepted because they score above their line. They are not answers: the
    /// person's own always win, nothing is learned from these, and another line changes them.
    pub fn auto(&self) -> BTreeSet<SuggestionId> {
        self.above(&self.scale())
    }

    fn above(&self, scale: &Taste) -> BTreeSet<SuggestionId> {
        let (Some(review), false) = (&self.review, self.lines.is_empty()) else {
            return BTreeSet::new();
        };
        review.above(|s| {
            // Whether someone can be silenced says little about a join, so those are always heard.
            if !s.is_scored() {
                return None;
            }
            let line = self.line(s.proposal().kind)?;
            let score = scale.score(s.proposal());
            (score >= line && !self.is_moot(s)).then_some(score)
        })
    }

    /// How many cuts would be accepted unheard after [`Self::rescore`] that are not now, and how
    /// many would no longer be.
    pub fn crossing(&self) -> (usize, usize) {
        if self.scale.is_none() {
            return (0, 0);
        }
        let (now, then) = (self.auto(), self.above(&self.taste()));
        (then.difference(&now).count(), now.difference(&then).count())
    }

    /// Where a line for cuts of a kind would let in at most a share `most` of ones the person would
    /// reject, or how many more they have to accept before that can be said.
    pub fn trusted(&self, kind: Kind, most: f64) -> std::result::Result<Trusted, usize> {
        let scale = self.scale();
        let heard = self.answers().into_iter().filter(|a| !a.unheard);
        let heard: Vec<Heard> = heard
            .filter_map(|a| Some((a, self.get(a.id).ok().filter(|s| s.is_scored())?.proposal())))
            .filter(|(_, proposal)| proposal.kind == kind)
            .map(|(a, proposal)| Heard {
                score: scale.score(proposal),
                accepted: a.decision == Decision::Accepted,
            })
            .collect();
        trusted(&heard, most)
    }

    /// Whether the person has decided or marked anything yet.
    pub fn is_started(&self) -> bool {
        let cuts = self.review.as_ref().map_or(&[][..], Review::suggestions);
        cuts.iter()
            .any(|s| s.decision() != Decision::Open || s.marker().is_some())
            || self.gone().next().is_some()
            || self.parts.iter().any(|p| p.marker.is_some())
            || !self.auto().is_empty()
            || !self.notes.is_empty()
    }

    /// How many cuts are proposed, and how many are answered. One in a part that goes needs none.
    pub fn progress(&self) -> (usize, usize) {
        let all = self.review.as_ref().map_or(&[][..], Review::suggestions);
        let all: Vec<_> = all.iter().filter(|s| !self.is_moot(s)).collect();
        let auto = self.auto();
        let answered =
            (all.iter()).filter(|s| s.decision() != Decision::Open || auto.contains(&s.id()));
        (all.len(), answered.count())
    }

    /// What the show should remember of this episode.
    pub fn teach(&self, show: &mut Show) {
        show.style = self.style.clone();
        show.taste = self.taste();
        for track in &self.tracks {
            show.tracks.insert(track.name.clone(), track.kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_saved_as_text_is_still_read() {
        let old: BTreeMap<i64, Flag> = serde_json::from_str(r#"{"5": "too long?"}"#).unwrap();
        assert_eq!(old[&5].text, "too long?");
        assert_eq!(old[&5].on, None);
        let cough = Flag {
            text: "cough".into(),
            on: Some("Ann".into()),
        };
        let new = BTreeMap::from([(7, cough)]);
        let again: BTreeMap<i64, Flag> =
            serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(new, again);
    }
}
