use crate::ums::is_um;
use crate::{Hearing, Reason, Speaker, Word};
use editor_core::{Span, Surroundings};

/// A track split into voice, breath and quiet.
#[derive(Default)]
pub(crate) struct Heard {
    /// Words at the level of speech.
    pub(crate) voice: Vec<Span>,
    /// Softer sounds that run into or out of a word.
    pub(crate) edges: Vec<Span>,
    /// Softer sounds that stand apart.
    pub(crate) breaths: Vec<Span>,
    /// Those of `breaths` that are nearly loud enough to be a word.
    pub(crate) unsure: Vec<Span>,
    /// The speaker's usual level and the one from which anything is heard, in dB. None if nothing is.
    pub(crate) usual: Option<(f64, f64)>,
    /// The longest softer sound that can be the end of an um rather than a breath.
    longest_tail: i64,
}

impl Heard {
    /// Hears nothing on a track that says nothing.
    pub(crate) fn listen(speaker: &Speaker, hearing: &Hearing, rate: u32) -> Self {
        let levels = &speaker.levels;
        let samples = |seconds: f64| (seconds * f64::from(rate)) as i64;
        // Word times take in some quiet, so the usual level is taken well above the middle.
        let usual = levels.typical(speaker.words.iter().map(|w| w.at), 0.75);
        let background = levels.typical([levels.everything()].into_iter(), 0.1);
        let (Some(usual), Some(background)) = (usual, background) else {
            return Self::default();
        };
        let voice_level = usual - hearing.voice_below_usual;
        let breath_level = background + hearing.breath_above_background;
        let (mut breaths, voice): (Vec<Span>, Vec<Span>) = levels
            .above(
                voice_level,
                samples(hearing.bridge),
                samples(hearing.shortest_voice),
            )
            .into_iter()
            .partition(|sound| {
                let level = levels.typical([*sound].into_iter(), 0.5);
                sound.len() <= samples(hearing.longest_breath)
                    && level.is_some_and(|level| level <= usual - hearing.breath_below_usual)
                    && !speaker.words.iter().any(|word| word.at.overlaps(*sound))
            });
        let unsure = breaths.clone();
        let mut edges = Vec::new();
        if breath_level < voice_level {
            for sound in levels.above(breath_level, levels.step(), 0) {
                for soft in sound.without(&[&voice[..], &breaths[..]].concat()) {
                    if voice
                        .iter()
                        .any(|w| w.end == soft.start || w.start == soft.end)
                    {
                        edges.push(soft);
                    } else if soft.len() >= samples(hearing.shortest_breath) {
                        breaths.push(soft);
                    }
                }
            }
        }
        // A word said so softly that nothing reached the level of voice is still a word.
        let mumbled = |sound: &Span| {
            let mut words = speaker.words.iter().filter(|w| !is_um(&w.text));
            words.any(|w| w.at.overlaps(*sound) && !voice.iter().any(|v| v.overlaps(w.at)))
        };
        let (mumbled, breaths): (Vec<Span>, Vec<Span>) = breaths.into_iter().partition(mumbled);
        let mut voice = [voice, mumbled].concat();
        voice.sort_by_key(|v| v.start);
        Self {
            voice,
            edges,
            breaths,
            unsure,
            usual: Some((usual, breath_level)),
            longest_tail: samples(hearing.longest_tail),
        }
    }

    pub(crate) fn surroundings(&self, words: &[Word], um: usize) -> Result<Surroundings, Reason> {
        let own = self.sound_of(&words[um]).ok_or(Reason::NotHeard)?;
        let um_voice = self.voice[own];
        let shared = words.iter().enumerate().any(|(i, word)| {
            i != um && word.at.overlaps(um_voice) && self.sound_of(word) == Some(own)
        });
        if shared {
            return Err(Reason::JoinedToWord);
        }
        let next_word_start = self.voice.get(own + 1).ok_or(Reason::LastSound)?.start;
        let previous_word_end = own.checked_sub(1).map_or(0, |i| self.voice[i].end);
        // The faint ends of the words on either side are kept with them, like a breath, so no fade
        // may cross them. They do not make the pause any shorter: how long it sounds depends on
        // the words. What runs out of the um goes with it, so a fade may cross that, unless it
        // reaches a word or is long enough to be a breath.
        let is_tail = |e: &Span| {
            let runs_out = e.start == um_voice.end && e.end != next_word_start;
            let runs_in = e.end == um_voice.start && e.start != previous_word_end;
            (runs_out || runs_in) && e.len() <= self.longest_tail
        };
        let room = Span::new(previous_word_end, next_word_start);
        Ok(Surroundings {
            previous_word_end,
            um: um_voice,
            next_word_start,
            breaths: (self.breaths.iter())
                .chain(self.edges.iter().filter(|e| !is_tail(e)))
                .copied()
                .filter(|b| b.overlaps(room))
                .collect(),
        })
    }

    /// Everything said that is not an um. Laughs and the like count, as the transcript need not have them.
    pub(crate) fn content(&self, words: &[Word]) -> Vec<Span> {
        let mut only_ums = vec![None; self.voice.len()];
        for word in words {
            if let Some(voice) = self.sound_of(word) {
                let um = is_um(&word.text);
                only_ums[voice] = Some(only_ums[voice].unwrap_or(true) && um);
            }
        }
        let said = self.voice.iter().zip(only_ums);
        said.filter(|(_, um)| *um != Some(true))
            .map(|(voice, _)| *voice)
            .collect()
    }

    /// The voice that a word is: the stretch it shares the most time with.
    fn sound_of(&self, word: &Word) -> Option<usize> {
        let shared = |v: &Span| v.end.min(word.at.end) - v.start.max(word.at.start);
        self.voice
            .iter()
            .enumerate()
            .filter(|(_, v)| v.overlaps(word.at))
            .max_by_key(|(_, v)| shared(v))
            .map(|(i, _)| i)
    }
}
