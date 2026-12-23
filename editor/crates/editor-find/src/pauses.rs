use crate::room::Room;
use crate::ums::cleanliness;
use crate::{Dropped, Found, Reason};
use editor_core::{JoinStyle, Kind, Pause, PauseCurve, Proposal, Span, propose_pause};

impl Room {
    /// Proposes a cut in every pause that lasts longer than the show likes (Q1).
    ///
    /// A pause that one of `ums` is cut from is left to that cut, which already shortens it. Give
    /// only ums that may still be cut: the pause around a rejected one is worth shortening.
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
            let seconds = gap.len() as f64 / f64::from(self.rate);
            if curve.target(seconds) >= seconds || ums.iter().any(|um| um.gap == gap) {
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
            let inside = |spans: Vec<Span>| -> Vec<Span> {
                spans.into_iter().filter(|s| s.overlaps(gap)).collect()
            };
            let soft = self
                .heard
                .iter()
                .flat_map(|h| h.breaths.iter().chain(&h.edges));
            let pause = Pause {
                at: gap,
                breaths: inside(soft.copied().collect()),
                // Only ums are voice inside a gap.
                kept: inside(self.heard.iter().flat_map(|h| h.voice.clone()).collect()),
            };
            match propose_pause(&pause, curve, style, self.rate) {
                Some(cut) => {
                    let sounds: Vec<Span> =
                        pause.breaths.iter().chain(&pause.kept).copied().collect();
                    let quiet = gap.without(&sounds);
                    let around = |fade: Span| {
                        let part = quiet.iter().find(|q| q.overlaps(fade));
                        part.map_or(0, |q| q.len())
                    };
                    let tighter = around(cut.outgoing()).min(around(cut.incoming()));
                    found.proposals.push(Proposal {
                        cut,
                        kind: Kind::Pause,
                        speaker: None,
                        gap,
                        confidence: 1.0,
                        // An um has quiet on either side; here one stretch is both.
                        cleanliness: cleanliness(tighter as f64 / 2.0 / f64::from(self.rate)),
                    });
                }
                None => found.dropped.push(dropped(Reason::NoRoom)),
            }
        }
        found
            .proposals
            .sort_by(|a, b| b.cleanliness.total_cmp(&a.cleanliness));
        found
    }
}
