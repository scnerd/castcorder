use crate::{Proposal, Traits};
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
    /// How much each thing about a noise counts, over the starting guess (N3).
    noise: [f64; SIDES],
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

/// How many things about a noise count.
const SIDES: usize = 6;
/// How much each of them weighs before anything is learned: what is loud or sounds like a voice may
/// be a laugh or a "mm-hm", and what is far from any word is more likely a chair.
const NOISE: [f64; SIDES] = [0.0, -0.8, 0.3, 1.3, -1.1, 0.6];
/// What a noise starts from: most of them stay in a finished episode.
const STAYS: f64 = -1.5;
/// How fast those weights follow the answers. Faster than this, they chase single answers.
const PACE: f64 = 0.1;

/// What counts about a noise, each about -1 to 1: length, loudness, how sudden it is, how far from
/// a word, how much like a voice, and how high.
fn sides(noise: &Traits) -> [f64; SIDES] {
    let scaled = |x: f64| x.clamp(-1.5, 1.5);
    [
        scaled((noise.seconds.max(0.01) / 0.5).ln()),
        scaled((noise.loudness + 15.0) / 10.0),
        scaled((noise.sudden - 10.0) / 10.0),
        scaled((noise.apart.max(0.01) / 2.0).ln()),
        2.0 * noise.voiced - 1.0,
        scaled((noise.bright.max(1.0) / 1500.0).ln()),
    ]
}

/// Whether what is learned about one says something about the other, by their keys.
fn alike(a: &str, b: &str) -> bool {
    let noise = |key: &str| key.starts_with("noise");
    noise(a) == noise(b)
}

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
        let key = key(proposal);
        let own = self.leanings.get(&key).copied();
        // Someone new starts from what is known about everyone else.
        let leaning = own.unwrap_or_else(|| {
            let known = self.leanings.iter().filter(|(k, _)| alike(k, &key));
            let known: Vec<f64> = known.map(|(_, leaning)| *leaning).collect();
            SPILL * known.iter().sum::<f64>() / known.len().max(1) as f64
        });
        if let Some(noise) = &proposal.traits {
            let weights = NOISE.iter().zip(&self.noise).map(|(a, b)| a + b);
            let x: f64 = sides(noise).iter().zip(weights).map(|(s, w)| s * w).sum();
            return 1.0 / (1.0 + (-x - leaning - STAYS).exp());
        }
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
            if !alike(key, &own) {
                continue;
            }
            *leaning += surprise * if *key == own { 1.0 } else { SPILL };
        }
        if let Some(noise) = &proposal.traits {
            for (weight, side) in self.noise.iter_mut().zip(sides(noise)) {
                *weight += PACE * surprise * side;
            }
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
    /// What is thought of it, 0 to 1.
    pub score: f64,
    /// What they said.
    pub accepted: bool,
}

/// A line above which few cuts are ones the person would not accept, going by what they heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trusted {
    /// The line.
    pub score: f64,
    /// How many above it they heard.
    pub heard: usize,
    /// How many of those they rejected.
    pub rejected: usize,
    /// The largest share above it that they would reject, as sure as [`DOUBT`] allows.
    pub wrong: f64,
}

/// How likely the share of wrong ones may be to be larger than is said: one in twenty.
pub const DOUBT: f64 = 0.05;

/// The chance of `most` or fewer wrong ones among `n`, if a share `p` of all are wrong.
fn chance(most: usize, n: usize, p: f64) -> f64 {
    let mut term = (1.0 - p).powi(n as i32);
    let mut sum = term;
    for i in 0..most {
        term *= (n - i) as f64 / (i + 1) as f64 * p / (1.0 - p);
        sum += term;
    }
    sum
}

/// The largest share of wrong ones that hearing `wrong` among `n` leaves possible, by Clopper and
/// Pearson's exact bound.
fn bound(wrong: usize, n: usize) -> f64 {
    let (mut low, mut high) = (0.0, 1.0);
    if wrong >= n {
        return high;
    }
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if chance(wrong, n, middle) > DOUBT {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

/// The lowest line above which at most a share `most` of the cuts are ones the person would reject
/// (F3), or if they have not heard enough for that, how many more they would have to accept.
///
/// This is about whether they accept a cut, which is not quite whether it is an um. It takes for
/// granted that a higher score is no worse: then picking the line by the same answers that vouch
/// for it does not make it less sure than it says.
pub fn trusted(heard: &[Heard], most: f64) -> Result<Trusted, usize> {
    // Whether so many answers vouch for a line, which is much quicker to say than the bound itself.
    let enough = |rejected, n| rejected < n && chance(rejected, n, most) <= DOUBT;
    let mut heard = heard.to_vec();
    heard.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut found = None;
    let mut rejected = 0;
    // How many are above the lowest line with none, one, ... of them rejected.
    let mut above = vec![0];
    for (i, one) in heard.iter().enumerate() {
        rejected += usize::from(!one.accepted);
        // A line takes in everything with the same score.
        if heard.get(i + 1).is_some_and(|next| next.score == one.score) {
            continue;
        }
        above.resize(rejected + 1, 0);
        above[rejected] = i + 1;
        if enough(rejected, i + 1) {
            found = Some((one.score, i + 1, rejected));
        }
    }
    let Some((score, heard, rejected)) = found else {
        let missing =
            |(rejected, n): (usize, &usize)| (0..).find(|more| enough(rejected, n + more));
        // Beyond a few rejections it always takes fewer to do without them.
        let fewest = above.iter().enumerate().take(20).filter_map(missing).min();
        return Err(fewest.unwrap_or(0));
    };
    Ok(Trusted {
        score,
        heard,
        rejected,
        wrong: bound(rejected, heard),
    })
}
