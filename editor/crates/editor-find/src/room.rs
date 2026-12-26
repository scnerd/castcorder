use crate::heard::Heard;
use crate::{Hearing, Speaker};
use editor_core::{Cut, JoinStyle, Span};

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
    pub fn listen(mut speakers: Vec<Speaker>, hearing: &Hearing, rate: u32) -> Self {
        // Whisper writes a lone "." for some noises. That is a sound, and nothing said.
        for speaker in &mut speakers {
            (speaker.words).retain(|w| w.text.contains(char::is_alphanumeric));
        }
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

    /// The cut that takes out what is said in `said`, from an episode of `length`. Its edges lie in
    /// the pauses around it, and leave `style.pause` between them at most. What nobody speaks
    /// before or after goes to the very end. Its fade is never shorter than `style.min_fade`, even
    /// where there is no pause: the end of a word may be faded, and a hard join would click.
    pub fn take_out(&self, said: Span, style: &JoinStyle, length: i64) -> Cut {
        let samples = |seconds: f64| (seconds * f64::from(self.rate)).round() as i64;
        // Word times are loose, so the pause that is meant may lie a little to the side.
        let near = samples(0.6);
        let pause = |at: i64| {
            let away = |gap: &Span| (gap.start - at).max(at - gap.end).max(0);
            let best = self.gaps().min_by_key(|gap| (away(gap), -gap.len()));
            best.filter(|gap| away(gap) <= near)
                .unwrap_or(Span::new(at, at))
        };
        // Noises before the first word and after the last one are no reason to stop short.
        let words = || self.speakers.iter().flat_map(|s| &s.words);
        let first = words().map(|w| w.at.start).min().unwrap_or(0);
        let last = words().map(|w| w.at.end).max().unwrap_or(length);
        let half = samples(style.pause / 2.0);
        let from_start = said.start <= first + near;
        let to_end = said.end >= last - near;
        let (before, after) = (pause(said.start), pause(said.end));
        let lead = half.min(before.len() / 2);
        let tail = half.min(after.len() / 2);
        let cut_out = if from_start { 0 } else { before.start + lead };
        let cut_in = if to_end { length } else { after.end - tail };
        let fade = if from_start || to_end {
            0
        } else {
            let room = 2 * lead.min(tail);
            let fade = (room as f64 * style.fade_share) as i64;
            fade.max(samples(style.min_fade))
                .min(samples(style.max_fade))
                .min(cut_in - cut_out)
                .max(0)
        };
        Cut {
            cut_out,
            cut_in: cut_in.max(cut_out + 1),
            fade,
            longer: editor_core::Longer::default(),
        }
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
