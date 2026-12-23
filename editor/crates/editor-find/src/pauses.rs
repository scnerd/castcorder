use crate::room::Room;
use crate::ums::cleanliness;
use crate::{Dropped, Found, Reason};
use editor_core::{Cut, JoinStyle, Kind, Pause, PauseCurve, Proposal, Span, propose_pause};

/// The most a cut can be sure of that takes out a sound which may have been a word (Q3).
pub const DOUBTFUL: f32 = 0.5;

impl Room {
    /// Looks for ums and then for long pauses, and lets the two work together (Q1): where cutting
    /// an um would still leave a long pause, its cut is made wider, or a second one is added if a
    /// wider one does not fit. `music` is as for [`Self::pauses`].
    pub fn everything(&self, music: &[Span], curve: &PauseCurve, style: &JoinStyle) -> Found {
        let mut found = self.ums(style);
        for i in 0..found.proposals.len() {
            let um = &found.proposals[i];
            let gap = um.gap;
            let alone = found.proposals.iter().filter(|p| p.gap == gap).count() == 1;
            let left = self.seconds(gap.len() - um.cut.removed());
            if !alone || curve.target(left) >= left || music.iter().any(|m| m.overlaps(gap)) {
                continue;
            }
            let removed = Span::new(um.cut.outgoing().end, um.cut.incoming().start);
            let mut pause = self.pause(gap);
            let Some(own) = pause.kept.iter().position(|k| k.overlaps(removed)) else {
                continue;
            };
            pause.gone = Some(pause.kept.remove(own));
            let wider = propose_pause(&pause, curve, style, self.rate);
            if let Some(cut) = wider.filter(|wider| wider.removed() > um.cut.removed()) {
                found.proposals[i].cut = cut;
                self.doubt(&mut found.proposals[i]);
            }
        }
        let pauses = self.pauses(&found.proposals, music, curve, style);
        found.proposals.extend(pauses.proposals);
        found.dropped.extend(pauses.dropped);
        found
            .proposals
            .sort_by(|a, b| b.cleanliness.total_cmp(&a.cleanliness));
        found
    }

    /// Proposes a cut in every pause that lasts longer than the show likes (Q1), counting what the
    /// cuts in `ums` take out of it.
    ///
    /// Give only ums that may still be cut: the pause around a rejected one is worth shortening.
    /// `music` is where there is any: a pause with music under it is there for a reason.
    pub fn pauses(
        &self,
        ums: &[Proposal],
        music: &[Span],
        curve: &PauseCurve,
        style: &JoinStyle,
    ) -> Found {
        let mut found = Found::default();
        for gap in self.gaps() {
            let cuts: Vec<Cut> = (ums.iter().filter(|um| um.gap == gap))
                .map(|um| um.cut)
                .collect();
            let removed: i64 = cuts.iter().map(|cut| cut.removed()).sum();
            let left = self.seconds(gap.len() - removed);
            if curve.target(left) >= left {
                continue;
            }
            let dropped = |reason| Dropped {
                kind: Kind::Pause,
                speaker: None,
                at: gap,
                reason,
            };
            if music.iter().any(|m| m.overlaps(gap)) {
                found.dropped.push(dropped(Reason::Music));
                continue;
            }
            let mut pause = self.pause(gap);
            pause.removed = removed;
            pause.kept.extend(cuts.iter().map(|cut| cut.reach()));
            let Some(cut) = propose_pause(&pause, curve, style, self.rate) else {
                found.dropped.push(dropped(Reason::NoRoom));
                continue;
            };
            let sounds: Vec<Span> = [&pause.breaths[..], &pause.kept[..]].concat();
            let quiet = gap.without(&sounds);
            let around = |fade: Span| {
                let part = quiet.iter().find(|q| q.overlaps(fade));
                part.map_or(0, |q| q.len())
            };
            let tighter = around(cut.outgoing()).min(around(cut.incoming()));
            let mut proposal = Proposal {
                cut,
                kind: Kind::Pause,
                speaker: None,
                gap,
                confidence: 1.0,
                // An um has quiet on either side; here one stretch is both.
                cleanliness: cleanliness(self.seconds(tighter) / 2.0),
            };
            self.doubt(&mut proposal);
            found.proposals.push(proposal);
        }
        found
            .proposals
            .sort_by(|a, b| b.cleanliness.total_cmp(&a.cleanliness));
        found
    }

    fn pause(&self, gap: Span) -> Pause {
        let inside = |spans: Vec<Span>| -> Vec<Span> {
            spans.into_iter().filter(|s| s.overlaps(gap)).collect()
        };
        let soft = (self.heard.iter()).flat_map(|h| h.breaths.iter().chain(&h.edges));
        Pause {
            at: gap,
            breaths: inside(soft.copied().collect()),
            // Only ums are voice inside a gap.
            kept: inside(self.heard.iter().flat_map(|h| h.voice.clone()).collect()),
            gone: None,
            removed: 0,
        }
    }

    /// Lowers the confidence of a cut that takes out a sound nobody can put a name to (Q3).
    pub(crate) fn doubt(&self, proposal: &mut Proposal) {
        let removed = Span::new(proposal.cut.cut_out, proposal.cut.cut_in);
        let mut unsure = self.heard.iter().flat_map(|h| &h.unsure);
        if unsure.any(|sound| sound.overlaps(removed)) {
            proposal.confidence = proposal.confidence.min(DOUBTFUL);
        }
    }

    fn seconds(&self, samples: i64) -> f64 {
        samples as f64 / f64::from(self.rate)
    }
}
