use crate::{Hearing, Levels};
use editor_core::{Cut, CutList, JoinStyle, Proposal, Span, Surroundings, propose_cut};
use serde::Serialize;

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

/// Why an um was not proposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The transcript has it, but there is no sound there.
    NotHeard,
    /// It runs into a word.
    JoinedToWord,
    /// The speaker says nothing after it.
    LastSound,
    /// Someone else makes a sound during it.
    SomeoneElse,
    /// No fade the style allows fits between the sounds around it (J3).
    NoRoom,
    /// It would fit if there were no breath in the way (J2).
    Breath,
    /// It runs into a cut that comes out more cleanly.
    Collides,
}

/// An um that was not proposed.
#[derive(Debug, Clone, PartialEq)]
pub struct Dropped {
    /// Who said it.
    pub speaker: String,
    /// Where the transcript puts it.
    pub at: Span,
    /// Why not.
    pub reason: Reason,
}

/// Every um in the transcripts, proposed or not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The cleanest first (F2). None of them collide.
    pub proposals: Vec<Proposal>,
    /// The rest, in no special order.
    pub dropped: Vec<Dropped>,
}

/// Looks at every um in the transcripts and proposes a cut where one can come out cleanly.
pub fn find_ums(speakers: &[Speaker], style: &JoinStyle, hearing: &Hearing, rate: u32) -> Found {
    let heard: Vec<Heard> = speakers
        .iter()
        .map(|speaker| Heard::listen(speaker, hearing, rate))
        .collect();
    let mut found = Found::default();
    let mut candidates = Vec::new();
    for (who, speaker) in speakers.iter().enumerate() {
        let others: Vec<&Heard> = heard
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != who)
            .map(|(_, heard)| heard)
            .collect();
        for (index, word) in speaker.words.iter().enumerate() {
            if !is_um(&word.text) {
                continue;
            }
            let placed = heard[who]
                .surroundings(&speaker.words, index)
                .and_then(|around| make_way(around, &others))
                .and_then(|around| place(&around, style, rate));
            match placed {
                Ok((cut, quiet)) => candidates.push((
                    word.at,
                    Proposal {
                        cut,
                        speaker: speaker.name.clone(),
                        reason: "um".into(),
                        confidence: word.confidence,
                        cleanliness: cleanliness(quiet as f64 / f64::from(rate)),
                    },
                )),
                Err(reason) => found.dropped.push(Dropped {
                    speaker: speaker.name.clone(),
                    at: word.at,
                    reason,
                }),
            }
        }
    }
    candidates.sort_by(|(_, a), (_, b)| b.cleanliness.total_cmp(&a.cleanliness));
    for (at, proposal) in candidates {
        let mut kept: Vec<Cut> = found.proposals.iter().map(|p| p.cut).collect();
        kept.push(proposal.cut);
        if CutList::new(kept).is_ok() {
            found.proposals.push(proposal);
        } else {
            found.dropped.push(Dropped {
                speaker: proposal.speaker,
                at,
                reason: Reason::Collides,
            });
        }
    }
    found
}

/// A cut takes time from everyone, so what anyone else says bounds the pause like a word does.
fn make_way(mut around: Surroundings, others: &[&Heard]) -> Result<Surroundings, Reason> {
    for voice in others.iter().flat_map(|other| &other.voice) {
        if voice.overlaps(around.um) {
            return Err(Reason::SomeoneElse);
        }
        if voice.end <= around.um.start {
            around.previous_word_end = around.previous_word_end.max(voice.end);
        } else {
            around.next_word_start = around.next_word_start.min(voice.start);
        }
    }
    let edges = others.iter().flat_map(|other| &other.edges).copied();
    around.breaths.extend(edges);
    Ok(around)
}

/// The cut, and the quiet on the tighter side of the um.
fn place(around: &Surroundings, style: &JoinStyle, rate: u32) -> Result<(Cut, i64), Reason> {
    if let Some(cut) = propose_cut(around, style, rate) {
        let before = around.um.start - around.previous_word_end;
        let after = around.next_word_start - around.um.end;
        return Ok((cut, before.min(after)));
    }
    let without_breaths = Surroundings {
        breaths: Vec::new(),
        ..around.clone()
    };
    Err(match propose_cut(&without_breaths, style, rate) {
        Some(_) => Reason::Breath,
        None => Reason::NoRoom,
    })
}

/// From the quiet on the tighter side of the um, in seconds. A tenth of a second, about where
/// people start to find an um worth cutting, is a half.
fn cleanliness(quiet: f64) -> f32 {
    (quiet / (quiet + 0.1)) as f32
}

/// A track split into voice, breath and quiet.
#[derive(Default)]
struct Heard {
    /// Words at the level of speech.
    voice: Vec<Span>,
    /// Softer sounds that run into or out of a word.
    edges: Vec<Span>,
    /// Softer sounds that stand apart.
    breaths: Vec<Span>,
    /// The longest softer sound that can be the end of an um rather than a breath.
    longest_tail: i64,
}

impl Heard {
    /// Hears nothing on a track that says nothing.
    fn listen(speaker: &Speaker, hearing: &Hearing, rate: u32) -> Self {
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
        let voice = levels.above(
            voice_level,
            samples(hearing.bridge),
            samples(hearing.shortest_voice),
        );
        let mut edges = Vec::new();
        let mut breaths = Vec::new();
        if breath_level < voice_level {
            for sound in levels.above(breath_level, levels.step(), 0) {
                for soft in outside(sound, &voice) {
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
        Self {
            voice,
            edges,
            breaths,
            longest_tail: samples(hearing.longest_tail),
        }
    }

    fn surroundings(&self, words: &[Word], um: usize) -> Result<Surroundings, Reason> {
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
