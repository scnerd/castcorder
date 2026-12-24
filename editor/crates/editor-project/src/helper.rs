//! Has a language model of the person's own choice read what is said, for longer parts that no
//! list of phrases would find (L6). It is asked only when the person says so, and gets words, never
//! sound.

use crate::{Audio, Result};
use editor_core::Span;
use editor_find::{FoundPart, PartKind, Speaker, Word, is_um};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// Which model to ask. Anything that speaks OpenAI's chat API will do, on this machine or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Helper {
    /// Where it is, up to and including `/v1`.
    pub url: String,
    /// What the server calls the model.
    pub model: String,
    /// For servers that want a key.
    pub key: String,
}

impl Default for Helper {
    /// Ollama on this machine, with a model that fits a graphics card with 8 GB.
    fn default() -> Self {
        Self {
            url: "http://localhost:11434/v1".into(),
            model: "qwen3.5:9b".into(),
            key: String::new(),
        }
    }
}

/// Something someone says without a long pause.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    at: Span,
    who: String,
    text: String,
}

/// Words asked about at a time. Local servers often leave room for only 4096 tokens, question and
/// answer included.
const WORDS: usize = 1500;
/// Words of the last window that the next one starts with, so nothing falls between two.
const AGAIN: usize = 250;
/// A local model may have to be loaded first, and may run on a slow machine.
const PATIENCE: Duration = Duration::from_secs(600);

/// More than the longest answer that makes sense, so a model that will not stop is stopped.
const ANSWER: usize = 2000;
/// Longer passages than this are the show itself, whatever the model makes of them.
const LINES: usize = 40;

/// Tried against what an editor really cut: small models take any stumbling for a reason to cut
/// unless they are told what to leave alone.
const QUESTION: &str = "You are the editor of a conversation podcast and decide what to take out \
of the recording. Below is part of a transcript, one numbered line for each time someone speaks. \
A machine wrote it down: words can be wrong, and lines are broken off where someone else makes a \
sound. None of that is a reason to take anything out.
Find only the places where the hosts stop making the show and deal with making it:
- they look for their notes or have lost their place
- they ask each other or the editor what to do next, whether to stop, or what was already said
- they have trouble with the sound, a device, or someone who walks in
- they say that they will say something again, and do
Such a place starts with the first line that is not for the listener and ends with the last line \
before the show goes on. If they then say again what they had said before it, it starts where they \
said it first.
Give the narrowest place: rarely more than 20 lines, and never lines in which the subject is \
discussed.
Never report stumbling, repeated words, people talking over each other, jokes, tangents, reading \
aloud, or questions about the subject. Those are the show.
Most transcripts have no such place. Then give an empty list.
Answer with JSON only, in this form, where \"sure\" is 0 to 100:
{\"parts\": [{\"first\": 12, \"last\": 14, \"kind\": \"talk\", \"why\": \"a few words\", \"sure\": 80}]}";

fn lines(speakers: &[Speaker], rate: u32) -> Vec<Line> {
    let rate = i64::from(rate);
    let mut words: Vec<_> = (speakers.iter())
        .flat_map(|s| s.words.iter().map(move |w| (s.name.as_str(), w)))
        .filter(|(_, w)| !is_um(&w.text) && w.text.contains(char::is_alphanumeric))
        .collect();
    words.sort_by_key(|(_, w)| w.at.start);
    // Whisper thanks people when a track is quiet and someone else is heard on it.
    let all = together(&words, rate);
    let thanks = |l: &&Line| matches!(l.text.trim_end_matches(['.', '!']), "Thank you" | "Thanks");
    let talked_over = |line: &&Line| {
        let over = |o: &Line| {
            o.who != line.who && o.at.start <= line.at.start && o.at.end + rate > line.at.end
        };
        all.iter().any(over)
    };
    let made_up: Vec<&Line> = all.iter().filter(thanks).filter(talked_over).collect();
    words.retain(|(who, w)| {
        !(made_up.iter())
            .any(|l| l.who == *who && l.at.start <= w.at.start && w.at.start < l.at.end)
    });
    together(&words, rate)
}

/// Words in the order they start, put together to what each person says at a time.
fn together(words: &[(&str, &Word)], rate: i64) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for (who, word) in words {
        let text = word.text.trim();
        // Whisper lets a word go on into the silence after it.
        let at = Span::new(word.at.start, word.at.end.min(word.at.start + 6 * rate / 5));
        // A "yes" from someone else does not end what is being said.
        let mut aside = 0;
        let own = lines.iter_mut().rev().take(3).find(|line| {
            let own = line.who == *who;
            aside += if own { 0 } else { line.text.split(' ').count() };
            own
        });
        match own.filter(|_| aside <= 2) {
            Some(line)
                if at.start - line.at.end < rate
                    && !(line.text.len() > 160 && line.text.ends_with(['.', '?', '!'])) =>
            {
                line.text.push(' ');
                line.text.push_str(text);
                line.at.end = line.at.end.max(at.end);
            }
            _ => lines.push(Line {
                at,
                who: (*who).into(),
                text: text.into(),
            }),
        }
    }
    lines
}

/// Which lines go into each question.
fn windows(lines: &[Line]) -> Vec<std::ops::Range<usize>> {
    let count = |line: &Line| line.text.split(' ').count() + 2;
    let mut windows = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        let mut words = 0;
        let fits = lines[start..].iter().take_while(|line| {
            words += count(line);
            words <= WORDS
        });
        let end = start + fits.count().max(1);
        windows.push(start..end);
        if end == lines.len() {
            break;
        }
        let mut words = 0;
        let again = lines[start + 1..end].iter().rev().take_while(|line| {
            words += count(line);
            words <= AGAIN
        });
        start = end - again.count();
    }
    windows
}

#[derive(Deserialize)]
struct Answer {
    parts: Vec<Passage>,
}

#[derive(Deserialize)]
struct Passage {
    first: usize,
    last: usize,
    kind: String,
    #[serde(default)]
    why: String,
    /// Out of 100. Not every model says.
    #[serde(default = "Passage::fairly")]
    sure: f32,
}

impl Passage {
    fn fairly() -> f32 {
        50.0
    }
}

/// Reads the model's answer. Models like to wrap JSON in words, and now and then name lines that
/// are not there.
fn understand(
    answer: &str,
    lines: &[Line],
    window: &std::ops::Range<usize>,
) -> Result<Vec<FoundPart>> {
    let json = (answer.find('{').zip(answer.rfind('}'))).filter(|(from, to)| from < to);
    let (from, to) =
        json.ok_or("the language model did not answer in the form it was asked for")?;
    let answer: Answer = serde_json::from_str(&answer[from..=to])
        .map_err(|_| "the language model did not answer in the form it was asked for")?;
    let there =
        |p: &Passage| p.first <= p.last && window.contains(&p.first) && window.contains(&p.last);
    let likely = |p: &Passage| p.sure >= 50.0 && p.last - p.first < LINES;
    let part = |p: Passage| {
        let kind = match p.kind.as_str() {
            "before" => PartKind::Before,
            "after" => PartKind::After,
            "retake" => PartKind::Retake,
            "outtake" => PartKind::Outtake,
            // Models have their own names for it, and this is all they are asked for.
            _ => PartKind::Talk,
        };
        let end = lines[p.first..=p.last].iter().map(|l| l.at.end).max()?;
        Some(FoundPart {
            kind,
            said: Span::new(lines[p.first].at.start, end),
            why: p.why,
            quoted: false,
            confidence: 0.5,
        })
    };
    Ok((answer.parts.into_iter())
        .filter(|p| there(p) && likely(p))
        .filter_map(part)
        .collect())
}

impl Helper {
    fn ask(&self, agent: &ureq::Agent, text: &str) -> Result<String> {
        let mut body = json!({
            "model": self.model,
            "messages": [
                { "role": "system", "content": QUESTION },
                { "role": "user", "content": text },
            ],
            "temperature": 0,
            "max_tokens": ANSWER,
            "stream": false,
            "response_format": { "type": "json_object" },
            // It is a simple question, and thinking about it takes a small model minutes.
            "reasoning_effort": "none",
        });
        let url = format!("{}/chat/completions", self.url.trim().trim_end_matches('/'));
        let send = |body: &Value| -> Result<(u16, String)> {
            let mut request = agent.post(&url).header("Content-Type", "application/json");
            if !self.key.trim().is_empty() {
                request = request.header("Authorization", format!("Bearer {}", self.key.trim()));
            }
            let mut answer = request
                .send(body.to_string())
                .map_err(|e| format!("the language model at {url} cannot be reached: {e}"))?;
            let text = answer.body_mut().read_to_string();
            Ok((answer.status().as_u16(), text.map_err(|e| e.to_string())?))
        };
        let (mut status, mut answer) = send(&body)?;
        if status == 400 {
            // Not every server knows every field.
            for field in [
                "reasoning_effort",
                "response_format",
                "temperature",
                "max_tokens",
            ] {
                body.as_object_mut().expect("it is one").remove(field);
            }
            (status, answer) = send(&body)?;
        }
        let answer: Value = serde_json::from_str(&answer).unwrap_or(Value::String(answer));
        if !(200..300).contains(&status) {
            let why = (answer["error"]["message"].as_str())
                .or(answer["error"].as_str())
                .or(answer.as_str())
                .unwrap_or_default();
            let why: String = why.chars().take(200).collect();
            return Err(format!("{} answered {status}: {why}", self.model).into());
        }
        let text = answer["choices"][0]["message"]["content"].as_str();
        Ok(text.ok_or("the language model gave no answer")?.into())
    }

    /// Asks about the whole episode, window by window. `progress` is told how far it is, 0 to 1,
    /// and says whether to go on.
    pub fn read(
        &self,
        audio: &Transcript,
        mut progress: impl FnMut(f32) -> bool,
    ) -> Result<Vec<FoundPart>> {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(PATIENCE))
            .http_status_as_error(false)
            .build();
        let agent = config.new_agent();
        let lines = &audio.0;
        let windows = windows(lines);
        let mut found: Vec<FoundPart> = Vec::new();
        for (i, window) in windows.iter().enumerate() {
            if !progress(i as f32 / windows.len() as f32) {
                break;
            }
            let numbered = (window.clone()).map(|n| {
                let line = &lines[n];
                format!("{n} {}: {}", line.who, line.text)
            });
            let text = numbered.collect::<Vec<_>>().join("\n");
            let answer = self.ask(&agent, &text);
            let parts = match answer.and_then(|answer| understand(&answer, lines, window)) {
                Ok(parts) => parts,
                // One bad answer does not spoil the rest, but the first says it will not work.
                Err(e) if i == 0 => return Err(e),
                Err(_) => continue,
            };
            for part in parts {
                if !found.iter().any(|f| f.said.overlaps(part.said)) {
                    found.push(part);
                }
            }
        }
        Ok(found)
    }
}

/// What is said in an episode, line by line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript(Vec<Line>);

impl Audio {
    /// What is said, for a [`Helper`] to read without holding on to the recordings.
    pub fn transcript(&self) -> Transcript {
        Transcript(lines(self.speakers(), self.episode().rate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(lines: usize) -> Vec<Line> {
        let line = |i: usize| Line {
            at: Span::new(i as i64 * 100, i as i64 * 100 + 90),
            who: "Ann".into(),
            text: ["word"; 20].join(" "),
        };
        (0..lines).map(line).collect()
    }

    #[test]
    fn every_line_is_asked_about_and_windows_overlap() {
        let lines = talk(500);
        let windows = windows(&lines);
        assert!(windows.len() > 5);
        assert_eq!((windows[0].start, windows.last().unwrap().end), (0, 500));
        for pair in windows.windows(2) {
            assert!(pair[1].start < pair[0].end && pair[1].start > pair[0].start);
        }
    }

    #[test]
    fn what_whisper_makes_up_is_not_read_out() {
        let word = |text: &str, start: i64, end: i64| editor_find::Word {
            text: text.into(),
            at: Span::new(start, end),
            confidence: 0.9,
        };
        let speaker = |name: &str, words| Speaker {
            name: name.into(),
            words,
            levels: editor_find::Levels::new(1000),
        };
        let ann = speaker(
            "Ann",
            vec![
                word("I", 0, 200),
                word("knead", 200, 700),
                word("um", 800, 900),
                word("the", 1000, 1200),
                word("dough", 1200, 1900),
            ],
        );
        let ben = speaker(
            "Ben",
            vec![word("Yes.", 400, 600), word("Good.", 5000, 9000)],
        );
        let eve = speaker(
            "Eve",
            vec![
                word("Thank", 300, 500),
                word("you.", 500, 800),
                word(".", 3000, 3100),
            ],
        );
        let lines = lines(&[ann, ben, eve], 1000);
        let said: Vec<_> = lines
            .iter()
            .map(|l| (l.who.as_str(), l.text.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("Ann", "I knead the dough"),
                ("Ben", "Yes."),
                ("Ben", "Good.")
            ]
        );
        assert_eq!(lines[2].at.end, 6200);
    }

    #[test]
    fn an_answer_is_read_through_its_wrapping_and_nonsense_is_left_out() {
        let lines = talk(20);
        let answer = r#"Sure! ```json
            {"parts": [{"first": 3, "last": 4, "kind": "talk", "why": "the microphone"},
                       {"first": 9, "last": 99, "kind": "talk"},
                       {"first": 5, "last": 5, "kind": "meta", "sure": 20}]} ```"#;
        let found = understand(answer, &lines, &(0..20)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].kind, found[0].said),
            (PartKind::Talk, Span::new(300, 490))
        );
        assert!(understand("I found nothing.", &lines, &(0..20)).is_err());
        assert_eq!(
            understand(r#"{"parts": []}"#, &lines, &(0..20)).unwrap(),
            []
        );
    }
}
