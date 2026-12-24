use crate::{Speaker, is_um};
use editor_core::Span;
use serde::{Deserialize, Serialize};

/// What a longer part of the recording is that may not belong in the episode (L1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    /// Everything before the show starts.
    Before,
    /// Everything after it ends.
    After,
    /// Something that is said again right after.
    Retake,
    /// Talk about making the recording.
    Talk,
    /// A funny mishap.
    Outtake,
}

/// A part found in the transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundPart {
    /// What it seems to be.
    pub kind: PartKind,
    /// From the first word that would go to the end of the last.
    pub said: Span,
    /// What gave it away.
    pub why: String,
    /// Whether that is what was said, and not a description of it.
    pub quoted: bool,
    /// How sure it is, 0 to 1.
    pub confidence: f32,
}

/// How a show usually starts and ends, in plain words, as earlier episodes taught it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phrases {
    /// The first words of an episode.
    pub opening: Vec<String>,
    /// The last ones.
    pub closing: Vec<String>,
}

/// How many words of an opening or a closing are remembered.
const REMEMBERED: usize = 14;
/// How much of a remembered phrase has to be heard again.
const FAMILIAR: f32 = 0.55;
const OPENINGS: &[&str] = &[
    "welcome to",
    "welcome back",
    "welcome everyone",
    "welcome everybody",
    "you're listening to",
    "you are listening to",
];
const CLOSINGS: &[&str] = &[
    "thanks for listening",
    "thank you for listening",
    "thanks for joining",
    "thank you for joining",
    "thanks for watching",
    "see you next",
    "see you all next",
    "talk to you next",
    "until next time",
    "catch you next",
];
const CUES: &[&str] = &[
    "start over",
    "start again",
    "start that over",
    "start that again",
    "restart that",
    "let me redo",
    "let me try that again",
    "try that again",
    "do that again",
    "say that again for the",
    "take two",
    "cut that",
    "cut this",
    "cut all of that",
    "edit that out",
    "edit this out",
    "edit it out",
    "cut it out of",
    "take that out",
    "strike that",
    "are we recording",
    "is it recording",
    "is this recording",
    "still recording",
    "started recording",
    "start recording",
    "stop recording",
    "stop the recording",
    "off the record",
    "for the edit",
    "in the edit",
    "in post",
];

/// One word of anyone, spelled plainly.
struct Token {
    text: String,
    at: Span,
    who: usize,
    /// Whether something may start here: after a pause of theirs or the end of a sentence.
    starts: bool,
    /// Whether a sentence ends with it.
    ends: bool,
    /// How long they were quiet before it.
    pause: i64,
}

/// A word without capitals and punctuation, so two takes of it are the same.
fn plain(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric() || *c == '\'');
    letters.flat_map(char::to_lowercase).collect()
}

fn tokens(speakers: &[Speaker], rate: u32) -> Vec<Token> {
    let mut all = Vec::new();
    for (who, speaker) in speakers.iter().enumerate() {
        let mut last: Option<(i64, bool)> = None;
        for word in &speaker.words {
            let text = plain(&word.text);
            if text.is_empty() || is_um(&word.text) {
                continue;
            }
            let pause = last.map_or(i64::MAX, |(end, _)| word.at.start - end);
            let ended = last.is_none_or(|(_, ended)| ended);
            let ends = word.text.trim_end().ends_with(['.', '?', '!']);
            all.push(Token {
                text,
                at: word.at,
                who,
                starts: ended || pause > i64::from(rate) / 4,
                ends,
                pause,
            });
            last = Some((word.at.end, ends));
        }
    }
    all.sort_by_key(|t| t.at.start);
    all
}

/// The next words of whoever says token `from`.
fn following(tokens: &[Token], from: usize, count: usize) -> Vec<&Token> {
    let who = tokens[from].who;
    let own = tokens[from..].iter().filter(|t| t.who == who);
    own.take(count).collect()
}

/// How much of `known` is in `said`, in the same order.
fn familiar(known: &[String], said: &[&str]) -> f32 {
    if known.len() < 4 {
        return 0.0;
    }
    let mut best = vec![0_usize; said.len() + 1];
    for word in known {
        let mut before = 0;
        for (i, other) in said.iter().enumerate() {
            let here = best[i + 1];
            best[i + 1] = if word == other {
                before + 1
            } else {
                here.max(best[i])
            };
            before = here;
        }
    }
    best[said.len()] as f32 / known.len() as f32
}

fn joined(tokens: &[&Token]) -> String {
    let words: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    words.join(" ")
}

/// The start of a sentence, to show.
fn sentence(tokens: &[&Token]) -> String {
    let ends = (3..tokens.len()).find(|i| tokens[*i].starts);
    joined(&tokens[..ends.unwrap_or(tokens.len()).min(8)])
}

/// Whether `text` has `phrase` in it as whole words.
fn says(text: &str, phrase: &str) -> bool {
    format!(" {text} ").contains(&format!(" {phrase} "))
}

fn phrase_in<'a>(text: &str, phrases: &[&'a str]) -> Option<&'a str> {
    phrases.iter().find(|p| says(text, p)).copied()
}

/// Finds the parts of a recording that may not belong in the episode, going only by what is said
/// (L1). `length` is how long it is.
pub fn find_parts(speakers: &[Speaker], known: &Phrases, length: i64, rate: u32) -> Vec<FoundPart> {
    let tokens = tokens(speakers, rate);
    let mut found = Vec::new();
    let start = before(&tokens, known, length, rate);
    let end = after(&tokens, known, length, rate);
    let show = Span::new(
        start.as_ref().map_or(0, |p| p.said.end),
        end.as_ref().map_or(length, |p| p.said.start),
    );
    found.extend(retakes(speakers.len(), &tokens, rate));
    found.extend(talk(&tokens, rate));
    // What is outside the show goes anyway, and of two that overlap the surer one is shown.
    found.retain(|p| p.said.start >= show.start && p.said.end <= show.end);
    found.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<FoundPart> = start.into_iter().chain(end).collect();
    for part in found {
        if !kept.iter().any(|k| k.said.overlaps(part.said)) {
            kept.push(part);
        }
    }
    kept.sort_by_key(|p| p.said.start);
    kept
}

fn before(tokens: &[Token], known: &Phrases, length: i64, rate: u32) -> Option<FoundPart> {
    let mut best: Option<(usize, String, f32)> = None;
    for (i, token) in tokens.iter().enumerate() {
        if !token.starts || token.at.start > length / 2 {
            continue;
        }
        let next = following(tokens, i, REMEMBERED + 4);
        let words: Vec<&str> = next.iter().map(|t| t.text.as_str()).collect();
        let same = familiar(&known.opening, &words);
        let phrase = phrase_in(&joined(&next[..next.len().min(8)]), OPENINGS);
        let confidence = match phrase {
            _ if same >= FAMILIAR => 0.5 + same / 2.0,
            Some(_) => 0.6,
            None => continue,
        };
        // The same opening again within a few minutes is another take, and the last one counts.
        let better = best.as_ref().is_none_or(|(at, _, was)| {
            let again = token.at.start - tokens[*at].at.start < 180 * i64::from(rate);
            confidence > *was + 0.1 || (again && confidence >= *was - 0.05)
        });
        if better {
            best = Some((i, sentence(&next), confidence));
        }
    }
    let (at, why, confidence) = best?;
    let last = tokens[..at].iter().map(|t| t.at.end).max()?;
    (at >= 3).then(|| FoundPart {
        kind: PartKind::Before,
        said: Span::new(tokens[0].at.start, last.min(tokens[at].at.start)),
        why,
        quoted: true,
        confidence,
    })
}

fn after(tokens: &[Token], known: &Phrases, length: i64, rate: u32) -> Option<FoundPart> {
    let mut best: Option<(usize, String, f32)> = None;
    for (i, token) in tokens.iter().enumerate() {
        if token.at.start < length / 2 {
            continue;
        }
        let next = following(tokens, i, REMEMBERED + 4);
        let words: Vec<&str> = next.iter().map(|t| t.text.as_str()).collect();
        let same = familiar(&known.closing, &words);
        let phrase = phrase_in(&joined(&next[..next.len().min(4)]), CLOSINGS);
        let confidence = match phrase {
            _ if same >= FAMILIAR => 0.5 + same / 2.0,
            Some(_) => 0.6,
            None => continue,
        };
        if best.as_ref().is_none_or(|(_, _, was)| confidence >= *was) {
            best = Some((i, sentence(&next), confidence));
        }
    }
    let (at, why, confidence) = best?;
    // Goodbyes go on until nobody says anything for a moment.
    let mut end = tokens[at].at.end;
    let mut rest = tokens.len();
    for (i, token) in tokens.iter().enumerate().skip(at + 1) {
        if token.at.start - end > 3 * i64::from(rate) / 2 {
            rest = i;
            break;
        }
        end = end.max(token.at.end);
    }
    let first = tokens.get(rest)?;
    let last = tokens.iter().map(|t| t.at.end).max()?;
    (tokens.len() - rest >= 3).then(|| FoundPart {
        kind: PartKind::After,
        said: Span::new(first.at.start, last),
        why,
        quoted: true,
        confidence,
    })
}

/// How much of what `own` says from `i` to `j` is said again from `j` on, or nothing if that is no
/// better a take of it.
///
/// Two sentences that only start alike are a way of speaking, and stay. So does a whole sentence
/// that is followed by less of itself.
fn said_again(own: &[&Token], i: usize, j: usize) -> Option<f32> {
    // One that was finished needs a reason to be said again, so more of it has to be.
    let enough = if own[j - 1].ends { 0.8 } else { 0.6 };
    let first: Vec<String> = own[i..j].iter().map(|t| t.text.clone()).collect();
    let second = &own[j..own.len().min(j + first.len() * 3 / 2 + 4)];
    if own[j - 1].ends {
        let whole = second.iter().position(|t| t.ends);
        if whole.is_some_and(|last| last + 1 < first.len()) {
            return None;
        }
    }
    let second: Vec<&str> = second.iter().map(|t| t.text.as_str()).collect();
    Some(familiar(&first, &second)).filter(|cover| *cover >= enough)
}

/// Something that is said again right after, in the same words.
fn retakes(speakers: usize, tokens: &[Token], rate: u32) -> Vec<FoundPart> {
    const SAME: usize = 4;
    let mut found = Vec::new();
    for who in 0..speakers {
        let own: Vec<&Token> = tokens.iter().filter(|t| t.who == who).collect();
        let mut i = 0;
        while i < own.len() {
            let again = own[i].starts.then(|| {
                let soon = own[i].at.end + 25 * i64::from(rate);
                let later = (i + SAME..own.len()).take_while(|j| own[*j].at.start < soon);
                let same = |j: usize| {
                    let pairs = own[i..j].iter().zip(&own[j..]);
                    pairs.take_while(|(a, b)| a.text == b.text).count()
                };
                (later.filter(|j| own[*j].starts).map(|j| (same(j), j)))
                    .filter(|(same, _)| *same >= SAME)
                    .filter_map(|(same, j)| Some((same, j, said_again(&own, i, j)?)))
                    .max_by_key(|(same, j, _)| (*same, usize::MAX - j))
            });
            let Some((same, j, cover)) = again.flatten() else {
                i += 1;
                continue;
            };
            let said = Span::new(own[i].at.start, own[j - 1].at.end);
            let others = tokens.iter().filter(|t| t.who != who);
            let others = others.filter(|t| t.at.overlaps(said)).count();
            let mut confidence = 0.2 + 0.35 * cover + 0.05 * (same - SAME) as f32;
            if own[j].pause > i64::from(rate) / 2 {
                confidence += 0.15;
            }
            // Somebody answered, so it may well be two sentences that start alike.
            if others > 4 {
                confidence *= 0.6;
            }
            found.push(FoundPart {
                kind: PartKind::Retake,
                said,
                why: joined(&own[j..(j + same.min(8))]),
                quoted: true,
                confidence: confidence.min(0.95),
            });
            i = j;
        }
    }
    found
}

/// Around a remark about the recording, what is said between two pauses.
fn talk(tokens: &[Token], rate: u32) -> Vec<FoundPart> {
    let rate = i64::from(rate);
    let mut found: Vec<FoundPart> = Vec::new();
    for i in 0..tokens.len() {
        let next = following(tokens, i, 6);
        let text = joined(&next);
        let starts = |cue: &&&str| text == **cue || text.starts_with(&format!("{cue} "));
        let Some(cue) = CUES.iter().find(starts) else {
            continue;
        };
        if (found.last()).is_some_and(|p| p.said.end > tokens[i].at.start) {
            continue;
        }
        let near = |t: &Token| (t.at.start - tokens[i].at.start).abs() < 45 * rate;
        let mut said = tokens[i].at;
        for token in tokens[..i].iter().rev().take_while(|t| near(t)) {
            if said.start - token.at.end > 3 * rate / 2 {
                break;
            }
            said.start = said.start.min(token.at.start);
        }
        for token in tokens[i + 1..].iter().take_while(|t| near(t)) {
            if token.at.start - said.end > 3 * rate / 2 {
                break;
            }
            said.end = said.end.max(token.at.end);
        }
        found.push(FoundPart {
            kind: PartKind::Talk,
            said,
            why: (*cue).into(),
            quoted: true,
            confidence: 0.35,
        });
    }
    found
}

/// The first and last words of the episode, to know them again next time. `starts` and `ends` are
/// where it does.
pub fn phrases(speakers: &[Speaker], starts: i64, ends: i64) -> Phrases {
    let tokens = tokens(speakers, 1);
    let inside: Vec<&Token> = (tokens.iter())
        .filter(|t| t.at.start >= starts && t.at.end <= ends)
        .collect();
    let of = |who: Option<&&Token>, back: bool| -> Vec<String> {
        let Some(who) = who.map(|t| t.who) else {
            return Vec::new();
        };
        let own: Vec<String> = (inside.iter())
            .filter(|t| t.who == who)
            .map(|t| t.text.clone())
            .collect();
        let from = if back {
            own.len().saturating_sub(REMEMBERED)
        } else {
            0
        };
        own.into_iter().skip(from).take(REMEMBERED).collect()
    };
    Phrases {
        opening: of(inside.first(), false),
        closing: of(inside.last(), true),
    }
}
