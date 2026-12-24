use crate::{Decision, Kind, Proposal, SuggestionId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a person's answers have taught so far (F3): how likely they are to accept a proposal.
///
/// It keeps one leaning for each kind of cut and speaker, plus one for each doubt a proposal can
/// come with. Every answer moves them by how surprising it was, so the newest answers count most,
/// and ten are enough to outweigh what earlier episodes taught.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taste {
    /// By [`key`], above 0 for more willing than the starting guess.
    leanings: BTreeMap<String, f64>,
    /// How much a sound that may be a word counts.
    takes_sound: f64,
    /// How much an um the transcript doubts counts.
    unsure: f64,
    /// How many answers it has learned from.
    pub answers: usize,
}

/// The cleanliness at which a new show is as likely to accept as not, and how sharply that turns.
const EVEN: f64 = 0.6;
const SHARPNESS: f64 = 10.0;
/// How much a doubt weighs before anything is learned.
const SOUND: f64 = -1.5;
const UNSURE: f64 = -0.7;
/// How much an answer about one kind of cut says about the others.
const SPILL: f64 = 0.35;
/// How much of a leaning a new episode of the same show starts with.
const CARRIED: f64 = 0.7;

fn key(proposal: &Proposal) -> String {
    let kind = format!("{:?}", proposal.kind).to_lowercase();
    match &proposal.speaker {
        Some(who) => format!("{kind}: {who}"),
        None => kind,
    }
}

impl Taste {
    /// How likely the person is to accept this, 0 to 1.
    pub fn score(&self, proposal: &Proposal) -> f64 {
        let own = self.leanings.get(&key(proposal)).copied();
        // Someone new starts from what is known about everyone else.
        let leaning = own.unwrap_or_else(|| {
            let known = self.leanings.values().sum::<f64>();
            SPILL * known / self.leanings.len().max(1) as f64
        });
        let mut x = SHARPNESS * (f64::from(proposal.cleanliness) - EVEN) + leaning;
        if proposal.takes_sound {
            x += SOUND + self.takes_sound;
        }
        if proposal.is_unsure() {
            x += UNSURE + self.unsure;
        }
        1.0 / (1.0 + (-x).exp())
    }

    /// Learns from one answer.
    pub fn learn(&mut self, proposal: &Proposal, accepted: bool) {
        let surprise = f64::from(u8::from(accepted)) - self.score(proposal);
        let own = key(proposal);
        self.leanings.entry(own.clone()).or_default();
        for (key, leaning) in &mut self.leanings {
            *leaning += surprise * if *key == own { 1.0 } else { SPILL };
        }
        if proposal.takes_sound {
            self.takes_sound += surprise / 2.0;
        }
        if proposal.is_unsure() {
            self.unsure += surprise / 2.0;
        }
        self.answers += 1;
    }

    /// What the next episode of the show starts from.
    pub fn carried_over(&self) -> Self {
        let mut next = self.clone();
        for leaning in next.leanings.values_mut() {
            *leaning *= CARRIED;
        }
        next
    }
}

/// One answer the person gave after hearing the cut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// What was thought of it before they answered, 0 to 1.
    pub score: f64,
    /// What they said.
    pub accepted: bool,
}

/// An offer to answer the rest of the clear cases without playing them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    /// Which kind of cut. Answers about ums say nothing about pauses.
    pub kind: Kind,
    /// What to do with them.
    pub decision: Decision,
    /// The open suggestions it is about.
    pub ids: Vec<SuggestionId>,
    /// The score that all of them reach, or for a rejection stay under.
    pub score: f64,
    /// How many answers it goes by. Every one of them was the same.
    pub answers: usize,
}

/// Fewer unanimous answers than this are no reason to offer anything.
const ENOUGH: usize = 5;

/// How many cuts one answer can stand for, so that trust grows with the answers: five of them do
/// not settle hundreds of cuts.
const EACH: usize = 5;

/// Offers to accept every open cut that scores as high as ones the person has always accepted, or
/// to reject those as low as ones always rejected. Trust is earned, so it only ever offers.
///
/// Both lists are of one `kind`, as are the `unheard` ones that earlier offers answered.
pub fn offer(
    kind: Kind,
    heard: &[Heard],
    unheard: usize,
    open: &[(SuggestionId, f64)],
) -> Option<Offer> {
    let of = |accepted| (heard.iter().filter(move |h| h.accepted == accepted)).map(|h| h.score);
    // The clearest ones, as many as the answers can stand for.
    let clearest = |mut fit: Vec<(SuggestionId, f64)>, answers: usize| {
        fit.truncate((answers * EACH).saturating_sub(unheard));
        fit.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
    };
    let mut by_score = open.to_vec();
    by_score.sort_by(|a, b| b.1.total_cmp(&a.1));
    let worst = of(false).fold(0.0, f64::max);
    let above: Vec<f64> = of(true).filter(|s| *s > worst).collect();
    let floor = above.iter().copied().fold(1.0, f64::min);
    let fit = by_score.iter().copied().filter(|(_, s)| *s >= floor);
    let ids = clearest(fit.collect(), above.len());
    let accept = Offer {
        kind,
        decision: Decision::Accepted,
        ids,
        score: floor,
        answers: above.len(),
    };
    let least = of(true).fold(1.0, f64::min);
    let below: Vec<f64> = of(false).filter(|s| *s < least).collect();
    let ceiling = below.iter().copied().fold(0.0, f64::max);
    let fit = (by_score.iter().rev().copied()).filter(|(_, s)| *s <= ceiling);
    let ids = clearest(fit.collect(), below.len());
    let reject = Offer {
        kind,
        decision: Decision::Rejected,
        ids,
        score: ceiling,
        answers: below.len(),
    };
    [accept, reject]
        .into_iter()
        .filter(|o| o.answers >= ENOUGH && !o.ids.is_empty())
        .max_by_key(|o| o.ids.len())
}
