use crate::Levels;
use crate::heard::Heard;
use crate::room::Room;
use editor_core::{Cut, CutList, JoinStyle, Kind, Proposal, Span, Surroundings, propose_cut};
use serde::{Deserialize, Serialize};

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

/// Why an um or a long pause was not proposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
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
    /// No fade the style allows fits between the sounds around it (J3), or none that shortens a
    /// pause enough to matter.
    NoRoom,
    /// It would fit if there were no breath in the way (J2).
    Breath,
    /// It runs into a cut that comes out more cleanly.
    Collides,
    /// There is music under the pause.
    Music,
}

/// An um or a long pause that was not proposed.
#[derive(Debug, Clone, PartialEq)]
pub struct Dropped {
    /// Which of the two it is.
    pub kind: Kind,
    /// Who said it, if anyone did.
    pub speaker: Option<String>,
    /// Where the transcript puts the um, or the whole pause.
    pub at: Span,
    /// Why not.
    pub reason: Reason,
}

/// Everything looked at, proposed or not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The cleanest first (F2), and then ums to be silenced (T7). None of them collide.
    pub proposals: Vec<Proposal>,
    /// The rest, in no special order.
    pub dropped: Vec<Dropped>,
}

impl Found {
    /// Leaves ums that are said while someone else talks alone, instead of silencing them (T7).
    pub fn without_silencing(mut self) -> Self {
        let (silenced, cuts) = self.proposals.into_iter().partition(|p| p.quiet);
        let silenced: Vec<Proposal> = silenced;
        self.proposals = cuts;
        self.dropped.extend(silenced.into_iter().map(|p| Dropped {
            kind: p.kind,
            speaker: p.speaker,
            at: p.gap,
            reason: Reason::SomeoneElse,
        }));
        self
    }
}

impl Room {
    /// Looks at every um in the transcripts and proposes a cut where one can come out cleanly.
    pub fn ums(&self, style: &JoinStyle) -> Found {
        let mut found = Found::default();
        let mut candidates = Vec::new();
        for (who, (speaker, heard)) in self.speakers.iter().zip(&self.heard).enumerate() {
            let others: Vec<&Heard> = (self.heard.iter().enumerate())
                .filter(|(other, _)| *other != who)
                .map(|(_, heard)| heard)
                .collect();
            for (index, word) in speaker.words.iter().enumerate() {
                if !is_um(&word.text) {
                    continue;
                }
                let around = heard.surroundings(&speaker.words, index);
                let placed = (around.clone())
                    .and_then(|around| make_way(around, &others))
                    .and_then(|around| Ok((around.um, place(&around, style, self.rate)?)));
                let hushed = match (&placed, around) {
                    (Err(Reason::SomeoneElse), Ok(around)) => hush(&around, style, self.rate),
                    _ => None,
                };
                let silenced = hushed.is_some();
                match hushed.map_or(placed, Ok) {
                    Ok((um, (cut, quiet))) => candidates.push((
                        word.at,
                        Proposal {
                            quiet: silenced,
                            traits: None,
                            cut,
                            kind: Kind::Um,
                            speaker: Some(speaker.name.clone()),
                            // While someone else talks there is no gap.
                            gap: if silenced { um } else { self.gap_around(um) },
                            also: Vec::new(),
                            takes_sound: false,
                            confidence: word.confidence,
                            cleanliness: cleanliness(quiet as f64 / f64::from(self.rate)),
                        },
                    )),
                    Err(reason) => found.dropped.push(Dropped {
                        kind: Kind::Um,
                        speaker: Some(speaker.name.clone()),
                        at: word.at,
                        reason,
                    }),
                }
            }
        }
        for (_, proposal) in &mut candidates {
            self.doubt(proposal);
        }
        // A cut goes before silencing someone where only one of them fits.
        candidates.sort_by(|(_, a), (_, b)| {
            (a.quiet.cmp(&b.quiet)).then(b.cleanliness.total_cmp(&a.cleanliness))
        });
        for (at, proposal) in candidates {
            let mut kept: Vec<Cut> = found.proposals.iter().map(|p| p.cut).collect();
            kept.push(proposal.cut);
            if CutList::new(kept).is_ok() {
                found.proposals.push(proposal);
            } else {
                found.dropped.push(Dropped {
                    kind: Kind::Um,
                    speaker: proposal.speaker,
                    at,
                    reason: Reason::Collides,
                });
            }
        }
        found
    }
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

/// The um by itself, to be silenced while someone else goes on (T7), and the quiet on its tighter
/// side. Its fades lie in that quiet.
fn hush(around: &Surroundings, style: &JoinStyle, rate: u32) -> Option<(Span, (Cut, i64))> {
    let samples = |seconds: f64| (seconds * f64::from(rate)).round() as i64;
    let um = around.um;
    let before = um.start - around.previous_word_end;
    let quiet = before.min(around.next_word_start - um.end);
    let fade = samples(style.min_fade.max(0.05)).min(quiet).min(um.len());
    let cut = Cut {
        cut_out: um.start - (fade - fade / 2),
        cut_in: um.end + fade / 2,
        fade,
        longer: editor_core::Longer::default(),
    };
    (fade >= samples(0.02)).then_some((um, (cut, quiet)))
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
pub(crate) fn cleanliness(quiet: f64) -> f32 {
    (quiet / (quiet + 0.1)) as f32
}
