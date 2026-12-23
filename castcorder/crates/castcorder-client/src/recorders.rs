//! The track chip on each tile and the top bar's roll-up, from the host's
//! `Event::Recorders` (each participant's recording, from their devices'
//! source acks), kept free of the browser so it is unit tested.
//!
//! Every state has a word. "Recording" is the track's REC (red); "Mic lost",
//! "No sound" (it records, but only silence), "Too loud" (it distorts),
//! "Hears the others" (from the speakers), "Cannot record video" and "Cannot record" are amber (things to check, the
//! take goes on); "Ready" and "Starting" are quiet.

use castcorder_protocol::{Recorder, RecorderState};

/// The chip for one participant: its words and its `data-state` (the style
/// and the tests key on it).
pub fn chip(r: &Recorder) -> (&'static str, &'static str) {
    match r.state {
        RecorderState::Ready => ("Ready", "ready"),
        RecorderState::Starting => ("Starting", "starting"),
        RecorderState::Recording if r.video_unmet => ("Cannot record video", "no-video"),
        RecorderState::Recording => ("Recording", "recording"),
        RecorderState::MicLost => ("Mic lost", "mic-lost"),
        RecorderState::Unavailable => ("Cannot record", "unavailable"),
        RecorderState::NotSaved => ("Not saved: storage full", "not-saved"),
        RecorderState::Silent => ("No sound", "silent"),
        RecorderState::Clipping => ("Too loud", "clipping"),
        RecorderState::Spill => ("Hears the others", "spill"),
    }
}

/// How many participants' microphones are recording, of how many: the top
/// bar's "N of M recording". A participant that cannot record video still
/// records its microphone, so it counts.
pub fn rollup(list: &[Recorder]) -> (usize, usize) {
    let n = list
        .iter()
        .filter(|r| {
            matches!(
                r.state,
                RecorderState::Recording
                    | RecorderState::Silent
                    | RecorderState::Clipping
                    | RecorderState::Spill
            )
        })
        .count();
    (n, list.len())
}

/// The roll-up's words; `gone`: how many dropped out of the call during the
/// take, whom the list no longer holds.
pub fn rollup_text(list: &[Recorder], gone: usize) -> String {
    let (n, m) = rollup(list);
    let mut text = format!("{n} of {m} recording");
    for (state, word) in [
        (RecorderState::NotSaved, "out of storage"),
        (RecorderState::Silent, "silent"),
        (RecorderState::Clipping, "too loud"),
        (RecorderState::Spill, "without headphones"),
    ] {
        match list.iter().filter(|r| r.state == state).count() {
            0 => {}
            n => text.push_str(&format!(", {n} {word}")),
        }
    }
    match gone {
        0 => {}
        g => text.push_str(&format!(", {g} gone")),
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_protocol::ParticipantId;

    fn r(id: u64, state: RecorderState, video_unmet: bool) -> Recorder {
        Recorder {
            participant: ParticipantId(id),
            name: format!("p{id}"),
            state,
            video_unmet,
        }
    }

    #[test]
    fn every_state_has_a_word() {
        let cases = [
            (RecorderState::Ready, false, "Ready"),
            (RecorderState::Starting, false, "Starting"),
            (RecorderState::Recording, false, "Recording"),
            (RecorderState::Recording, true, "Cannot record video"),
            (RecorderState::MicLost, true, "Mic lost"),
            (RecorderState::Unavailable, false, "Cannot record"),
            (RecorderState::NotSaved, false, "Not saved: storage full"),
            (RecorderState::Silent, false, "No sound"),
            (RecorderState::Clipping, false, "Too loud"),
            (RecorderState::Spill, false, "Hears the others"),
        ];
        for (state, video, words) in cases {
            assert_eq!(chip(&r(1, state, video)).0, words);
        }
    }

    #[test]
    fn the_rollup_counts_microphones_recording() {
        let list = [
            r(1, RecorderState::Recording, false),
            r(2, RecorderState::MicLost, false),
            r(3, RecorderState::Recording, true),
            r(4, RecorderState::Starting, false),
        ];
        assert_eq!(rollup(&list), (2, 4));
        assert_eq!(rollup_text(&list[..1], 0), "1 of 1 recording");
        assert_eq!(rollup_text(&list[..1], 1), "1 of 1 recording, 1 gone");
        let quiet = [
            r(1, RecorderState::Recording, false),
            r(2, RecorderState::Silent, false),
        ];
        assert_eq!(rollup_text(&quiet, 0), "2 of 2 recording, 1 silent");
        let full = [
            r(1, RecorderState::Recording, false),
            r(2, RecorderState::NotSaved, false),
        ];
        assert_eq!(rollup_text(&full, 0), "1 of 2 recording, 1 out of storage");
        assert_eq!(rollup(&[]), (0, 0));
    }
}
