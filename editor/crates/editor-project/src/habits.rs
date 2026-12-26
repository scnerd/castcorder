use crate::{Project, Result, ShowStyle};
use editor_core::{Decision, Kind, Suggestion};
use serde::{Deserialize, Serialize};

/// A change the person kept making to the cuts they accepted, as the setting that would have made
/// it for them (F4). It is only ever offered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Habit {
    /// Which setting.
    pub setting: Setting,
    /// What it is now.
    pub from: f64,
    /// What it would have to be.
    pub to: f64,
    /// How many cuts they changed that way.
    pub changed: usize,
    /// How many cuts of that kind they accepted.
    pub accepted: usize,
}

/// A setting that a habit can move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    /// How much of the quiet around a cut the fade takes.
    FadeShare,
    /// The longest fade.
    MaxFade,
    /// The pause left where an um was.
    UmPause,
    /// The longest a shortened pause stays.
    LongestPause,
}

impl Setting {
    fn of(self, style: &mut ShowStyle) -> &mut f64 {
        match self {
            Self::FadeShare => &mut style.joins.fade_share,
            Self::MaxFade => &mut style.joins.max_fade,
            Self::UmPause => &mut style.joins.pause,
            Self::LongestPause => &mut style.pauses.longest,
        }
    }
}

/// Fewer changes than this are no habit.
const ENOUGH: usize = 5;
/// Less than this, in seconds, is a slip of the mouse.
const NOTICEABLE: f64 = 0.03;

/// The middle one of `changes`, if there are enough of them and nearly all go the same way.
/// Each is above zero for more and below for less.
fn habit(changes: &mut [f64], accepted: usize) -> Option<f64> {
    let more = changes.iter().filter(|c| **c > 0.0).count();
    let same = more.max(changes.len() - more);
    if changes.len() < ENOUGH || changes.len() * 3 < accepted || same * 5 < changes.len() * 4 {
        return None;
    }
    changes.sort_by(f64::total_cmp);
    Some(changes[changes.len() / 2])
}

impl Project {
    /// What the edges the person dragged say about the show's settings.
    pub fn habits(&self) -> Vec<Habit> {
        let Some(review) = &self.review else {
            return Vec::new();
        };
        let answers = self.answers();
        let heard: Vec<_> = answers.iter().filter(|a| !a.unheard).collect();
        let accepted: Vec<&Suggestion> = (review.suggestions().iter())
            .filter(|s| s.decision() == Decision::Accepted && !s.is_quiet())
            .filter(|s| heard.iter().any(|a| a.id == s.id()))
            .collect();
        // Those were made with the setting as it was, so they say nothing about the new one.
        let taken = |setting| self.adopted.contains(&setting);
        let seconds = |samples: i64| samples as f64 / f64::from(self.rate);
        let mut style = self.style.clone();
        let mut habits = Vec::new();
        let mut found = |setting: Setting, changed, accepted, to: &dyn Fn(f64) -> f64| {
            let from = *setting.of(&mut style);
            let to = (to(from) * 100.0).round() / 100.0;
            if (to - from).abs() >= 0.01 && !taken(setting) {
                habits.push(Habit {
                    setting,
                    from,
                    to,
                    changed,
                    accepted,
                });
            }
        };

        // A fade grows with the quiet around it, so what carries over is how many times longer.
        let fades: Vec<(f64, f64)> = (accepted.iter())
            .map(|s| (seconds(s.proposal().cut.fade), seconds(s.cut().fade)))
            .filter(|(was, now)| *was > 0.0 && *now > 0.0 && (now - was).abs() > NOTICEABLE)
            .collect();
        let mut times: Vec<f64> = fades.iter().map(|(was, now)| (now / was).ln()).collect();
        if let Some(times) = habit(&mut times, accepted.len()) {
            let longest = self.style.joins.max_fade;
            let capped = fades.iter().filter(|(was, _)| *was > 0.95 * longest);
            if capped.count() * 2 > fades.len() {
                found(Setting::MaxFade, fades.len(), accepted.len(), &|from| {
                    (from * times.exp()).min(10.0)
                });
            } else {
                found(Setting::FadeShare, fades.len(), accepted.len(), &|from| {
                    (from * times.exp()).clamp(0.05, 1.0)
                });
            }
        }

        for (kind, setting) in [
            (Kind::Um, Setting::UmPause),
            (Kind::Pause, Setting::LongestPause),
        ] {
            // Only where the setting decided how much was left, not the room there was.
            let now = *setting.of(&mut self.style.clone());
            let of_kind = accepted.iter().filter(|s| {
                let p = s.proposal();
                let left = seconds(p.gap.len() - p.cut.removed());
                p.kind == kind && (left - now).abs() < 0.1 * now
            });
            let mut left: Vec<f64> = (of_kind.clone())
                .map(|s| seconds(s.proposal().cut.removed() - s.cut().removed()))
                .filter(|more| more.abs() > NOTICEABLE)
                .collect();
            let (changed, accepted) = (left.len(), of_kind.count());
            if let Some(more) = habit(&mut left, accepted) {
                found(setting, changed, accepted, &|from| {
                    (from + more).clamp(0.1, 10.0)
                });
            }
        }
        habits
    }

    /// Takes a habit on as the setting. The cuts that were already found stay as they are.
    pub fn adopt(&mut self, setting: Setting) -> Result<()> {
        let habit = self.habits().into_iter().find(|h| h.setting == setting);
        let habit = habit.ok_or("there is no such habit")?;
        let mut style = self.style.clone();
        *setting.of(&mut style) = habit.to;
        style.check()?;
        self.style = style;
        self.adopted.push(setting);
        Ok(())
    }
}
