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
    /// Words that the person picked out.
    Picked,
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
    "see you again",
    "talk to you next",
    "until next time",
    "catch you next",
];
/// Nobody says these but about the recording.
const CUES: &[&str] = &[
    "start over",
    "start again",
    "start that over",
    "start that again",
    "restart that",
    "let me redo",
    "let me try that again",
    "try that again",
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
    "start that sentence",
    "say that sentence again",
    "good place to pause",
    "filling time",
    "lost my place",
    "lost my spot",
    "you're on mute",
    "you're muted",
    "you are muted",
    "i was muted",
];
/// These can be about anything, but not two of them close together.
const HINTS: &[&str] = &[
    "my notes",
    "your notes",
    "the notes",
    "my transcript",
    "my script",
    "where was i",
    "where i was",
    "where were we",
    "before i go on",
    "let me start",
    "say that again",
    "one more time",
    "do that again",
    "let me review",
    "not going to say that",
    "have we skipped",
    "did we skip",
    "did i skip",
    "skipping something",
    "where is it",
    "pause it",
    "pause here",
    "pause there",
    "pause for a",
    "take a break",
    "hold on",
    "hang on",
    "one second",
    "one sec",
    "give me a second",
    "one moment",
    "can you hear",
    "can't hear",
    "couldn't hear",
    "cutting out",
    "you froze",
    "you're frozen",
    "breaking up",
    "my mic",
    "your mic",
    "microphone",
    "my audio",
    "your audio",
    "headphones",
    "my internet",
    "your internet",
    "the recording",
    "cut out",
    "sorry about that",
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
            // Whisper lets a word go on into the silence after it, and that would hide the pause.
            let longest = 6 * i64::from(rate) / 5;
            let at = Span::new(word.at.start, word.at.end.min(word.at.start + longest));
            let pause = last.map_or(i64::MAX, |(end, _)| at.start - end);
            let ended = last.is_none_or(|(_, ended)| ended);
            let ends = word.text.trim_end().ends_with(['.', '?', '!']);
            all.push(Token {
                text,
                at,
                who,
                starts: ended || pause > i64::from(rate) / 4,
                ends,
                pause,
            });
            last = Some((at.end, ends));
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
        let phrase = phrase_in(&joined(&next[..next.len().min(6)]), CLOSINGS);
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
    const SAME: usize = 5;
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
            // A part goes from every track, and somebody else has the floor here.
            if others.filter(|t| t.at.overlaps(said)).count() > 3 {
                i += 1;
                continue;
            }
            let mut confidence = 0.2 + 0.35 * cover + 0.05 * (same - SAME) as f32;
            if own[j].pause > i64::from(rate) / 2 {
                confidence += 0.15;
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

/// Remarks about the recording, with what is said around them between two pauses. Where somebody
/// goes back afterwards to say again what they said before, it ends there.
fn talk(tokens: &[Token], rate: u32) -> Vec<FoundPart> {
    let rate = i64::from(rate);
    let mut hits: Vec<(usize, &str, usize)> = Vec::new();
    for i in 0..tokens.len() {
        let text = joined(&following(tokens, i, 6));
        let starts = |cue: &&&str| text == **cue || text.starts_with(&format!("{cue} "));
        let sure = CUES.iter().find(starts).map(|cue| (i, *cue, 2));
        hits.extend(sure.or_else(|| HINTS.iter().find(starts).map(|cue| (i, *cue, 1))));
    }
    // "Hold on, hold on" is one remark.
    let start = |hit: &(usize, &str, usize)| tokens[hit.0].at.start;
    hits.dedup_by(|b, a| a.1 == b.1 && start(b) - start(a) < 3 * rate);
    // Remarks near each other are about the same thing.
    let near = |a: &(usize, &str, usize), b: &(usize, &str, usize)| {
        tokens[b.0].at.start - tokens[a.0].at.start < 45 * rate
    };
    let mut found: Vec<FoundPart> = Vec::new();
    for group in hits.chunk_by(near) {
        let weight: usize = group.iter().map(|(_, _, weight)| weight).sum();
        if weight < 2 {
            continue;
        }
        let (first, last) = (group[0].0, group[group.len() - 1].0);
        let mut said = Span::new(tokens[first].at.start, tokens[last].at.end);
        let mut confidence = (0.25 + 0.05 * weight as f32).min(0.6);
        if let Some(taken_up) = taken_up_again(tokens, first, last, rate) {
            said = taken_up;
            confidence += 0.3;
        } else {
            said = Span::new(
                back_to(tokens, first, rate).min(said.start),
                on_to(tokens, last, rate).max(said.end),
            );
        }
        if (found.last()).is_some_and(|p| p.said.overlaps(said)) {
            continue;
        }
        let strongest = group
            .iter()
            .max_by_key(|(at, _, weight)| (*weight, tokens.len() - at));
        found.push(FoundPart {
            kind: PartKind::Talk,
            said,
            why: strongest.map_or("", |(_, cue, _)| *cue).into(),
            quoted: true,
            confidence,
        });
    }
    found
}

/// Where the talk around token `first` starts: after the last pause, if there was one lately, or
/// else with the sentence.
fn back_to(tokens: &[Token], first: usize, rate: i64) -> i64 {
    let mut start = tokens[first].at.start;
    for token in tokens[..first].iter().rev() {
        if start - token.at.end > 3 * rate / 2 {
            return start;
        }
        if tokens[first].at.start - token.at.start > 12 * rate {
            break;
        }
        start = start.min(token.at.start);
    }
    let own = tokens[..=first].iter().rev();
    let mut own = own.filter(|t| t.who == tokens[first].who);
    own.find(|t| t.starts).map_or(start, |t| t.at.start)
}

/// Where the talk around token `last` ends: at the next pause, if there is one soon, or else with
/// the sentence.
fn on_to(tokens: &[Token], last: usize, rate: i64) -> i64 {
    let mut end = tokens[last].at.end;
    for token in &tokens[last + 1..] {
        if token.at.start - end > 3 * rate / 2 {
            return end;
        }
        if token.at.start - tokens[last].at.start > 20 * rate {
            let mut own = tokens[last..].iter().filter(|t| t.who == tokens[last].who);
            return own.find(|t| t.ends).map_or(end, |t| t.at.end);
        }
        end = end.max(token.at.end);
    }
    end
}

/// Where somebody goes on after an interruption with words they said just before it: from the
/// first time they said them to the second.
fn taken_up_again(tokens: &[Token], first: usize, last: usize, rate: i64) -> Option<Span> {
    const SAME: usize = 5;
    let after = (last + 1..tokens.len())
        .take_while(|j| tokens[*j].at.start - tokens[last].at.end < 45 * rate)
        .filter(|j| tokens[*j].starts);
    for j in after {
        let second: Vec<_> = following(tokens, j, SAME).iter().map(|t| &t.text).collect();
        let before = (0..first)
            .rev()
            .take_while(|i| tokens[first].at.start - tokens[*i].at.start < 45 * rate)
            .filter(|i| tokens[*i].who == tokens[j].who);
        for i in before {
            let words = following(tokens, i, SAME);
            if second.len() == SAME && words.iter().map(|t| &t.text).eq(second.iter().copied()) {
                let own = tokens[..j]
                    .iter()
                    .rev()
                    .find(|t| t.at.end <= tokens[j].at.start);
                let end = own.map_or(tokens[j].at.start, |t| t.at.end);
                return Some(Span::new(tokens[i].at.start, end));
            }
        }
    }
    None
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
