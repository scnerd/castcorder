use crate::heard::Heard;
use crate::{Hearing, Speaker};
use editor_core::Span;

/// Everyone in the episode, listened to together.
pub struct Room {
    pub(crate) speakers: Vec<Speaker>,
    pub(crate) heard: Vec<Heard>,
    /// What anyone says, ums aside, in time order with nothing overlapping.
    content: Vec<Span>,
    pub(crate) rate: u32,
}

impl Room {
    /// Tells voice, breath and quiet apart on every track.
    pub fn listen(speakers: Vec<Speaker>, hearing: &Hearing, rate: u32) -> Self {
        let heard: Vec<Heard> = speakers
            .iter()
            .map(|speaker| Heard::listen(speaker, hearing, rate))
            .collect();
        let said = heard.iter().zip(&speakers);
        let mut said: Vec<Span> = said.flat_map(|(h, s)| h.content(&s.words)).collect();
        said.sort_by_key(|s| s.start);
        let mut content: Vec<Span> = Vec::new();
        for span in said {
            match content.last_mut() {
                Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
                _ => content.push(span),
            }
        }
        Self {
            speakers,
            heard,
            content,
            rate,
        }
    }

    /// Everyone who was listened to.
    pub fn speakers(&self) -> &[Speaker] {
        &self.speakers
    }

    /// Audible breaths, by speaker, in time order.
    pub fn breaths(&self) -> Vec<Vec<Span>> {
        let sorted = |mut spans: Vec<Span>| {
            spans.sort_by_key(|s| s.start);
            spans
        };
        (self.heard.iter())
            .map(|h| sorted(h.breaths.clone()))
            .collect()
    }

    /// Every stretch between two things said, whoever says them (Q2).
    pub(crate) fn gaps(&self) -> impl Iterator<Item = Span> {
        let pairs = self.content.windows(2);
        pairs.map(|pair| Span::new(pair[0].end, pair[1].start))
    }

    /// The gap that a sound without content is in. It may be before the first word.
    pub(crate) fn gap_around(&self, sound: Span) -> Span {
        let next = self.content.partition_point(|c| c.end <= sound.start);
        let start = next.checked_sub(1).map_or(0, |i| self.content[i].end);
        let end = self.content.get(next).map_or(sound.end, |c| c.start);
        Span::new(start, end.max(sound.end))
    }
}
