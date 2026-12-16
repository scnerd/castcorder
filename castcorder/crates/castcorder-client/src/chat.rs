//! The Chat panel's model: the call's chat as the host sends it
//! (`Event::Chat`), and what this page typed that the host has not yet
//! said (sent again after a rejoin, under the same nonce, so it is never
//! said twice).

use castcorder_protocol::ChatLine;

/// Add `new` lines to `lines` in `seq` order; a line already there (the
/// host sends the chat so far again on a rejoin) is not added twice.
/// Returns how many of the added lines someone other than `me` said: what
/// counts as unread.
pub fn merge(lines: &mut Vec<ChatLine>, new: Vec<ChatLine>, me: Option<u64>) -> usize {
    let mut others = 0;
    for l in new {
        if lines.iter().any(|o| o.seq == l.seq) {
            continue;
        }
        if Some(l.participant.0) != me {
            others += 1;
        }
        lines.push(l);
    }
    lines.sort_by_key(|l| l.seq);
    others
}

/// How long the banner for a new message stays, unless the pointer rests
/// on it (the Chat button's badge keeps counting until the panel opens).
pub const TOAST_MS: u64 = 8_000;

/// How soon after joining the chat so far arrives (the host sends it right
/// after the join): lines heard by then were said before this page joined.
pub const BACKLOG_MS: f64 = 3_000.0;

/// Whether the chat so far, arriving as this page joins, opens the Chat
/// panel by itself: when someone else said something, the person has not
/// picked a panel and none opens by itself for them (producers get People),
/// and there is room beside the stage (not a phone, and the Transcript panel
/// does not take the only place there is).
pub fn open_on_join(from_others: usize, unpicked: bool, producer: bool, room_beside: bool) -> bool {
    from_others > 0 && unpicked && !producer && room_beside
}

/// A message typed here, until the host answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    /// Picked here, sent with every try.
    pub nonce: u64,
    /// As typed.
    pub text: String,
}

/// What a message box should do with what was typed: `None` when there is
/// nothing to send.
pub fn typed(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// "3:07 PM"-style label for a host time (us since the Unix epoch) given
/// the local offset from UTC in minutes (as `Date.getTimezoneOffset`, so
/// positive west of UTC).
pub fn clock_label(host_us: i64, tz_offset_min: i64) -> String {
    let mins = (host_us / 60_000_000 - tz_offset_min).rem_euclid(24 * 60);
    let (h, m) = (mins / 60, mins % 60);
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    format!("{h12}:{m:02} {}", if h < 12 { "AM" } else { "PM" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_protocol::ParticipantId;

    fn line(seq: u32, who: u64) -> ChatLine {
        ChatLine {
            seq,
            participant: ParticipantId(who),
            name: format!("P{who}"),
            host_us: i64::from(seq),
            text: format!("m{seq}"),
        }
    }

    #[test]
    fn merging_keeps_order_skips_repeats_and_counts_others() {
        let mut lines = Vec::new();
        assert_eq!(merge(&mut lines, vec![line(0, 1), line(1, 2)], Some(1)), 1);
        // A rejoin: the chat so far again, and one new line.
        assert_eq!(
            merge(
                &mut lines,
                vec![line(0, 1), line(1, 2), line(3, 2), line(2, 1)],
                Some(1)
            ),
            1
        );
        let seqs: Vec<u32> = lines.iter().map(|l| l.seq).collect();
        assert_eq!(seqs, vec![0, 1, 2, 3]);
        // Not joined yet: everything is someone else's.
        assert_eq!(merge(&mut Vec::new(), vec![line(0, 1)], None), 1);
    }

    #[test]
    fn the_chat_so_far_opens_the_panel_only_when_nothing_else_is_there() {
        assert!(open_on_join(2, true, false, true));
        // Nothing from anyone else, a panel picked, People open for a
        // producer, or no room beside the stage: the badge and banner do.
        assert!(!open_on_join(0, true, false, true));
        assert!(!open_on_join(2, false, false, true));
        assert!(!open_on_join(2, true, true, true));
        assert!(!open_on_join(2, true, false, false));
    }

    #[test]
    fn only_something_to_say_is_sent() {
        assert_eq!(typed("  hi \n"), Some("hi".into()));
        assert_eq!(typed(" \n\t"), None);
    }

    #[test]
    fn times_read_as_a_clock() {
        let us = |h: i64, m: i64| (h * 60 + m) * 60_000_000;
        assert_eq!(clock_label(us(0, 5), 0), "12:05 AM");
        assert_eq!(clock_label(us(13, 7), 0), "1:07 PM");
        assert_eq!(clock_label(us(12, 0), 0), "12:00 PM");
        // UTC-8 (offset +480): 03:00 UTC is 7 PM the day before.
        assert_eq!(clock_label(us(3, 0), 480), "7:00 PM");
    }
}
