use crate::{Episode, Input, Left, Library, Part, Result, Setting, Show, ShowStyle, TrackKind};
use editor_core::{
    Cut, Decision, Heard, Kind, Offer, Review, Suggestion, SuggestionId, Taste, offer,
};
use editor_find::Found;
use serde::{Deserialize, Serialize};

/// A track of the episode and what the person says it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTrack {
    /// As the session or the file has it.
    pub name: String,
    /// What it holds.
    pub kind: TrackKind,
}

/// One answer, in the order they were given.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// Which suggestion.
    pub id: SuggestionId,
    /// What was said.
    pub decision: Decision,
    /// The score it had when it was answered.
    pub score: f64,
    /// Whether it was answered along with others and not played. Nothing is learned from those.
    pub unheard: bool,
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
    /// What the show had taught before this episode.
    before: Taste,
    answers: Vec<Answer>,
    #[serde(default)]
    pub(crate) parts: Vec<Part>,
    #[serde(default)]
    pub(crate) next_part: u64,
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
            before: show.taste.carried_over(),
            answers: Vec::new(),
            parts: Vec::new(),
            next_part: 0,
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
        let review = self.review.get_or_insert_with(|| Review::new(length));
        review.propose(found.proposals)?;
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

    /// Answers one suggestion that was played, or several that were not. Either all of them are
    /// answered or none.
    pub fn answer(
        &mut self,
        ids: &[SuggestionId],
        decision: Decision,
        unheard: bool,
    ) -> Result<()> {
        let taste = self.taste();
        let mut review = self.review()?.clone();
        let mut answers = self.answers.clone();
        for id in ids {
            let score = taste.score(self.get(*id)?.proposal());
            review.decide(*id, decision)?;
            answers.push(Answer {
                id: *id,
                decision,
                score,
                unheard,
            });
        }
        self.review = Some(review);
        self.answers = answers;
        Ok(())
    }

    /// Moves a suggestion's edges.
    pub fn adjust(&mut self, id: SuggestionId, cut: Cut) -> Result<()> {
        Ok(self.review_mut()?.adjust(id, cut)?)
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
            if let Ok(suggestion) = self.get(answer.id) {
                taste.learn(suggestion.proposal(), answer.decision == Decision::Accepted);
            }
        }
        taste
    }

    /// An offer to answer clear cases unheard, if the answers so far allow one.
    pub fn offer(&self) -> Option<Offer> {
        let all = self.review.as_ref()?.suggestions();
        let taste = self.taste();
        let of_kind = |kind| {
            let is = |id| self.get(id).is_ok_and(|s| s.proposal().kind == kind);
            let heard: Vec<Heard> = (self.answers().iter())
                .filter(|a| !a.unheard && is(a.id))
                .map(|a| Heard {
                    score: a.score,
                    accepted: a.decision == Decision::Accepted,
                })
                .collect();
            let open: Vec<_> = (all.iter())
                .filter(|s| {
                    s.decision() == Decision::Open && !self.is_moot(s) && s.proposal().kind == kind
                })
                .map(|s| (s.id(), taste.score(s.proposal())))
                .collect();
            let unheard = self.answers();
            let unheard = unheard.iter().filter(|a| a.unheard && is(a.id)).count();
            offer(kind, &heard, unheard, &open)
        };
        [Kind::Um, Kind::Pause]
            .into_iter()
            .filter_map(of_kind)
            .max_by_key(|o| o.ids.len())
    }

    /// How many cuts are proposed, and how many are answered. One in a part that goes needs none.
    pub fn progress(&self) -> (usize, usize) {
        let all = self.review.as_ref().map_or(&[][..], Review::suggestions);
        let all: Vec<_> = all.iter().filter(|s| !self.is_moot(s)).collect();
        let answered = all.iter().filter(|s| s.decision() != Decision::Open);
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
