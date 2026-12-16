//! The call's text chat: what participants type to everyone in the call
//! ([`castcorder_protocol::Request::Chat`]), filed in the call's folder as
//! `<call>/chat.jsonl` and sent to everyone ([`castcorder_protocol::Event::Chat`]).
//!
//! It rides the call's control channel, not the audio, so a participant
//! whose microphone, speakers or audio stream failed can still say so. A
//! device that lost its connection keeps what it typed and sends it again
//! when it rejoins; the message's nonce, per device, stops a resend of a
//! message that did arrive from being said twice.
//!
//! The text is plain: the host drops control characters other than line
//! breaks (tabs become spaces, bidirectional overrides go, at most one blank
//! line in a row), trims it and keeps at most [`CHAT_MAX_CHARS`] characters.
//! Pages never read it as HTML; they show the formatting people expect in a
//! chat (links, `**bold**`; castcorder-client `chatfmt`) as elements.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Write;
use std::path::Path;

use castcorder_protocol::{CHAT_MAX_CHARS, ChatLine, ParticipantId};

/// The chat's file in a call's folder.
pub const FILE: &str = "chat.jsonl";

/// At most this many messages from one device ...
const BURST: usize = 10;
/// ... in this long (host timeline, us).
const BURST_US: i64 = 10_000_000;

/// Why a message was not said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing left to say once cleaned.
    Empty,
    /// Too many messages too fast from this device.
    TooFast,
}

/// Who says a message.
#[derive(Clone, Copy, Debug)]
pub struct Sender<'a> {
    /// Their device (verified), which a nonce is unique for.
    pub device: &'a str,
    /// Their participant id in the call.
    pub participant: ParticipantId,
    /// Their display name.
    pub name: &'a str,
}

/// One call's chat on the host.
#[derive(Default)]
pub struct Chat {
    lines: Vec<ChatLine>,
    /// (device, nonce) of every message said, so a resend is not.
    said: BTreeSet<(String, u64)>,
    /// When each device's recent messages were said.
    recent: BTreeMap<String, VecDeque<i64>>,
}

impl Chat {
    /// The chat saved in the call folder `dir` (empty if none); lines that
    /// do not parse are skipped.
    pub fn load(dir: &Path) -> Self {
        let mut chat = Chat::default();
        let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
            return chat;
        };
        for (device, nonce, mut line) in text.lines().filter_map(from_json) {
            if chat.said.insert((device, nonce)) {
                line.seq = chat.next_seq();
                chat.lines.push(line);
            }
        }
        chat
    }

    /// Every message so far, in order.
    pub fn lines(&self) -> &[ChatLine] {
        &self.lines
    }

    fn next_seq(&self) -> u32 {
        u32::try_from(self.lines.len()).unwrap_or(u32::MAX)
    }

    /// `from` says `text` at `now_us`: the new
    /// line, or `None` when this device already said `nonce`. The line is
    /// appended to `dir`'s chat file when there is one.
    pub fn say(
        &mut self,
        dir: Option<&Path>,
        from: Sender<'_>,
        nonce: u64,
        text: &str,
        now_us: i64,
    ) -> Result<Option<ChatLine>, Refused> {
        let Sender {
            device,
            participant,
            name,
        } = from;
        if self.said.contains(&(device.to_string(), nonce)) {
            return Ok(None);
        }
        let text = clean(text);
        if text.is_empty() {
            return Err(Refused::Empty);
        }
        let recent = self.recent.entry(device.to_string()).or_default();
        while recent.front().is_some_and(|t| now_us - t >= BURST_US) {
            recent.pop_front();
        }
        if recent.len() >= BURST {
            return Err(Refused::TooFast);
        }
        recent.push_back(now_us);
        self.said.insert((device.to_string(), nonce));
        let line = ChatLine {
            seq: self.next_seq(),
            participant,
            name: name.to_string(),
            host_us: now_us,
            text,
        };
        if let Some(dir) = dir
            && let Err(e) = append(dir, device, nonce, &line)
        {
            tracing::warn!(error = %e, "chat message not saved");
        }
        self.lines.push(line.clone());
        Ok(Some(line))
    }
}

/// `raw` as a chat message: control characters dropped except line breaks
/// (tabs become spaces, `\r` goes, trailing spaces on a line go, at most
/// one blank line in a row), bidirectional overrides and isolates dropped,
/// runs of spaces kept as typed, trimmed, at most [`CHAT_MAX_CHARS`]
/// characters.
pub fn clean(raw: &str) -> String {
    let text: String = raw
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            // Bidi embeddings, overrides and isolates: they can make a line
            // read as if someone else wrote part of it.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => None,
            c => Some(c),
        })
        .collect();
    let mut lines: Vec<&str> = Vec::new();
    for l in text.split('\n').map(str::trim_end) {
        if l.is_empty() && lines.last().is_some_and(|p| p.is_empty()) {
            continue;
        }
        lines.push(l);
    }
    lines
        .join("\n")
        .trim()
        .chars()
        .take(CHAT_MAX_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The chat in pieces that each fit one control-channel message, for a
/// joiner.
pub fn chunks(lines: &[ChatLine], max_bytes: usize) -> Vec<Vec<ChatLine>> {
    let mut out: Vec<Vec<ChatLine>> = Vec::new();
    let mut size = 0;
    for l in lines {
        // The text and name, and room for the numbers and length prefixes.
        let n = l.name.len() + l.text.len() + 40;
        if out.is_empty() || size + n > max_bytes {
            out.push(Vec::new());
            size = 0;
        }
        size += n;
        if let Some(last) = out.last_mut() {
            last.push(l.clone());
        }
    }
    out
}

fn append(dir: &Path, device: &str, nonce: u64, line: &ChatLine) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(FILE))?;
    let mut text = to_json(device, nonce, line);
    text.push('\n');
    f.write_all(text.as_bytes())
}

fn to_json(device: &str, nonce: u64, l: &ChatLine) -> String {
    serde_json::json!({
        "participant": l.participant.0,
        "name": l.name,
        "device": device,
        // As text: a JSON reader may hold numbers as doubles.
        "nonce": nonce.to_string(),
        "host_us": l.host_us,
        "text": l.text,
    })
    .to_string()
}

fn from_json(text: &str) -> Option<(String, u64, ChatLine)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    Some((
        v["device"].as_str()?.to_string(),
        v["nonce"].as_str()?.parse().ok()?,
        ChatLine {
            seq: 0,
            participant: ParticipantId(v["participant"].as_u64()?),
            name: v["name"].as_str()?.to_string(),
            host_us: v["host_us"].as_i64()?,
            text: v["text"].as_str()?.to_string(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who<'a>(device: &'a str, participant: ParticipantId, name: &'a str) -> Sender<'a> {
        Sender {
            device,
            participant,
            name,
        }
    }

    #[test]
    fn text_is_cleaned_to_plain_lines() {
        assert_eq!(clean("  hi\r\nthere\t!  "), "hi\nthere !");
        assert_eq!(clean("a  \n\n\n\n  b\n"), "a\n\n  b");
        assert_eq!(clean("a\u{0}b\u{7}c\u{1b}[31m"), "abc[31m");
        assert_eq!(clean("x\u{202e}gnp.exe\u{2066}y\u{2069}"), "xgnp.exey");
        assert_eq!(
            clean("<script>alert(1)</script>"),
            "<script>alert(1)</script>"
        );
        assert_eq!(clean(" \n\t "), "");
        let long = "e\u{301}".repeat(CHAT_MAX_CHARS);
        assert_eq!(clean(&long).chars().count(), CHAT_MAX_CHARS);
    }

    #[test]
    fn a_resend_is_not_said_twice_and_bursts_are_capped() {
        let mut chat = Chat::default();
        let p = ParticipantId(3);
        let first = chat
            .say(None, who("dev-a", p, "Ann"), 7, "hello", 0)
            .unwrap()
            .unwrap();
        assert_eq!((first.seq, first.text.as_str()), (0, "hello"));
        assert_eq!(
            chat.say(None, who("dev-a", p, "Ann"), 7, "hello", 1)
                .unwrap(),
            None
        );
        // Another device may pick the same nonce.
        assert!(
            chat.say(None, who("dev-b", p, "Bo"), 7, "hi", 2)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            chat.say(None, who("dev-a", p, "Ann"), 8, " \n", 3),
            Err(Refused::Empty)
        );
        for n in 1..BURST as u64 {
            assert!(
                chat.say(None, who("dev-a", p, "Ann"), 100 + n, "x", 10 + n as i64)
                    .is_ok()
            );
        }
        assert_eq!(
            chat.say(None, who("dev-a", p, "Ann"), 200, "x", 20),
            Err(Refused::TooFast)
        );
        // Not another device's burst, and not once the window has passed.
        assert!(chat.say(None, who("dev-b", p, "Bo"), 201, "x", 21).is_ok());
        assert!(
            chat.say(None, who("dev-a", p, "Ann"), 202, "x", BURST_US)
                .is_ok()
        );
        let seqs: Vec<u32> = chat.lines().iter().map(|l| l.seq).collect();
        assert_eq!(seqs, (0..seqs.len() as u32).collect::<Vec<_>>());
    }

    #[test]
    fn the_saved_chat_loads_back_with_its_nonces() {
        let dir = std::env::temp_dir().join(format!("castcorder-chat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut chat = Chat::default();
        let p = ParticipantId(1);
        chat.say(
            Some(&dir),
            who("dev-a", p, "Ann"),
            u64::MAX,
            "one \"quoted\"",
            5,
        )
        .unwrap();
        chat.say(Some(&dir), who("dev-b", p, "Bo"), 2, "two", 6)
            .unwrap();
        let mut file = std::fs::read_to_string(dir.join(FILE)).unwrap();
        file.push_str("torn {\n");
        std::fs::write(dir.join(FILE), file).unwrap();
        let mut back = Chat::load(&dir);
        assert_eq!(back.lines(), chat.lines());
        assert_eq!(
            back.say(Some(&dir), who("dev-a", p, "Ann"), u64::MAX, "one", 7),
            Ok(None)
        );
        assert!(Chat::load(&dir.join("none")).lines().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_chat_goes_in_pieces_in_order() {
        let lines: Vec<ChatLine> = (0..100)
            .map(|i| ChatLine {
                seq: i,
                participant: ParticipantId(1),
                name: "Ann".into(),
                host_us: i64::from(i),
                text: "x".repeat(100),
            })
            .collect();
        let parts = chunks(&lines, 1000);
        assert!(parts.len() > 10);
        assert!(parts.iter().all(|p| !p.is_empty() && p.len() <= 7));
        assert_eq!(parts.concat(), lines);
        assert!(chunks(&[], 1000).is_empty());
    }
}
