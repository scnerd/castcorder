use crate::{Hearing, Levels};
use editor_core::{JoinStyle, Proposal, Span, Surroundings, propose_cut};

/// A word from a transcript, with its place in the episode.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    /// As written, punctuation and all.
    pub text: String,
    /// Roughly where it is. Transcribers often stretch this over the quiet next to a word.
    pub at: Span,
    /// How sure the transcriber is, 0 to 1.
    pub confidence: f32,
}

/// One person's track: what they said and how loud it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Speaker {
    /// Their name.
    pub name: String,
    /// In time order.
    pub words: Vec<Word>,
    /// Loudness of the same track.
    pub levels: Levels,
}

/// Whether a transcribed word is an um or an uh, however it is spelt. "Hmm" is not: it says
/// something.
pub fn is_um(text: &str) -> bool {
    let mut letters: Vec<char> = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    letters.dedup();
    let word: String = letters.into_iter().collect();
    matches!(word.as_str(), "um" | "uh" | "uhm" | "erm")
}

/// Proposes a cut for every um that can come out cleanly, the cleanest first (F2).
///
/// Left out are ums joined to a word, ums without room for the fade the style asks for (J3), and
/// ums during which anyone else makes a sound.
pub fn find_ums(
    speakers: &[Speaker],
    style: &JoinStyle,
    hearing: &Hearing,
    rate: u32,
) -> Vec<Proposal> {
    let heard: Vec<Option<Heard>> = speakers
        .iter()
        .map(|speaker| Heard::listen(speaker, hearing, rate))
        .collect();
    let mut proposals = Vec::new();
    for (who, speaker) in speakers.iter().enumerate() {
        let Some(own) = &heard[who] else { continue };
        for (index, word) in speaker.words.iter().enumerate() {
            if !is_um(&word.text) {
                continue;
            }
            let Some(around) = own.surroundings(&speaker.words, index) else {
                continue;
            };
            let Some(cut) = propose_cut(&around, style, rate) else {
                continue;
            };
            let someone_else = heard
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != who)
                .filter_map(|(_, heard)| heard.as_ref())
                .any(|other| other.voice.iter().any(|v| v.overlaps(cut.reach())));
            if someone_else {
                continue;
            }
            let quiet = (around.um.start - around.previous_word_end)
                .min(around.next_word_start - around.um.end);
            proposals.push(Proposal {
                cut,
                speaker: speaker.name.clone(),
                reason: "um".into(),
                confidence: word.confidence,
                cleanliness: cleanliness(quiet as f64 / f64::from(rate)),
            });
        }
    }
    proposals.sort_by(|a, b| b.cleanliness.total_cmp(&a.cleanliness));
    proposals
}

/// From the quiet on the tighter side of the um, in seconds. A tenth of a second, about where
/// people start to find an um worth cutting, is a half.
fn cleanliness(quiet: f64) -> f32 {
    (quiet / (quiet + 0.1)) as f32
}

/// A track split into voice, breath and quiet.
struct Heard {
    voice: Vec<Span>,
    breaths: Vec<Span>,
}

impl Heard {
    /// `None` for a track that says nothing.
    fn listen(speaker: &Speaker, hearing: &Hearing, rate: u32) -> Option<Self> {
        let levels = &speaker.levels;
        let samples = |seconds: f64| (seconds * f64::from(rate)) as i64;
        // Word times take in some quiet, so the usual level is taken well above the middle.
        let usual = levels.typical(speaker.words.iter().map(|w| w.at), 0.75)?;
        let background = levels.typical([levels.everything()].into_iter(), 0.1)?;
        let voice_level = usual - hearing.voice_below_usual;
        let voice = levels.above(
            voice_level,
            samples(hearing.bridge),
            samples(hearing.shortest_voice),
        );
        let breath_level = background + hearing.breath_above_background;
        let breaths = if breath_level < voice_level {
            levels
                .above(
                    breath_level,
                    levels.step(),
                    samples(hearing.shortest_breath),
                )
                .iter()
                .flat_map(|sound| outside(*sound, &voice))
                .filter(|breath| breath.len() >= samples(hearing.shortest_breath))
                .collect()
        } else {
            Vec::new()
        };
        Some(Self { voice, breaths })
    }

    /// `None` if the um is not a sound of its own.
    fn surroundings(&self, words: &[Word], um: usize) -> Option<Surroundings> {
        let own = self.sound_of(&words[um])?;
        let shared = words.iter().enumerate().any(|(i, word)| {
            i != um && word.at.overlaps(self.voice[own]) && self.sound_of(word) == Some(own)
        });
        if shared {
            return None;
        }
        let previous_word_end = own.checked_sub(1).map_or(0, |i| self.voice[i].end);
        let next_word_start = self.voice.get(own + 1)?.start;
        let room = Span::new(previous_word_end, next_word_start);
        Some(Surroundings {
            previous_word_end,
            um: self.voice[own],
            next_word_start,
            breaths: self
                .breaths
                .iter()
                .copied()
                .filter(|b| b.overlaps(room))
                .collect(),
        })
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

/// The parts of `span` that none of `others` cover. `others` are in time order.
fn outside(span: Span, others: &[Span]) -> Vec<Span> {
    let mut parts = Vec::new();
    let mut from = span.start;
    for other in others.iter().filter(|o| o.overlaps(span)) {
        parts.push(Span::new(from, other.start));
        from = other.end;
    }
    parts.push(Span::new(from, span.end));
    parts.retain(|p| !p.is_empty());
    parts
}
