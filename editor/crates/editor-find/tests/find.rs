//! Made-up tracks: tones for voice, soft noise for breath, softer noise for the room.

use editor_core::{JoinStyle, Proposal, Span};
use editor_find::{Hearing, Levels, Speaker, Word, find_ums, is_um};

const RATE: u32 = 16_000;

const STYLE: JoinStyle = JoinStyle {
    fade_share: 0.6,
    min_fade: 0.15,
    max_fade: 1.0,
    before_next: 0.1,
    pause: 0.8,
};

fn at(seconds: f64) -> i64 {
    (seconds * f64::from(RATE)).round() as i64
}

/// A track of `(text, start, end)`. A `~` is a breath, which no transcript mentions.
fn speaker(name: &str, gain: f64, length: f64, sounds: &[(&str, f64, f64)]) -> Speaker {
    let mut state = name.len() as u32 + 1;
    let mut noise = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(state) / f64::from(u32::MAX) * 2.0 - 1.0
    };
    let mut samples: Vec<f64> = (0..at(length)).map(|_| 0.0005 * noise()).collect();
    for (text, start, end) in sounds {
        for i in at(*start)..at(*end) {
            samples[i as usize] += if *text == "~" {
                0.006 * noise()
            } else {
                0.3 * (i as f64 * 0.1).sin()
            };
        }
    }
    samples.iter_mut().for_each(|s| *s *= gain);
    let mut levels = Levels::new(RATE);
    // In uneven chunks, as a file reader would.
    samples.chunks(777).for_each(|chunk| levels.push(chunk));
    let words = sounds
        .iter()
        .filter(|(text, ..)| *text != "~")
        .map(|(text, start, end)| Word {
            text: (*text).into(),
            at: Span::new(at(*start), at(*end)),
            confidence: 0.9,
        })
        .collect();
    Speaker {
        name: name.into(),
        words,
        levels,
    }
}

fn find(speakers: &[Speaker]) -> Vec<Proposal> {
    find_ums(speakers, &STYLE, &Hearing::default(), RATE)
}

fn seconds(sample: i64) -> f64 {
    sample as f64 / f64::from(RATE)
}

#[test]
fn f2_an_um_with_quiet_around_it_is_proposed_in_the_style_asked_for() {
    for gain in [1.0, 0.05] {
        let ann = speaker(
            "Ann",
            gain,
            10.0,
            &[("so", 1.0, 2.0), ("Um,", 3.0, 3.4), ("yes", 4.4, 5.0)],
        );
        let found = find(&[ann]);
        assert_eq!(found.len(), 1, "gain {gain}");
        let cut = found[0].cut;
        assert!((seconds(cut.fade) - 0.6).abs() < 0.02);
        assert!(
            (seconds(cut.incoming().end) - 4.3).abs() < 0.02,
            "0.1 s before the next word"
        );
        assert!(
            (2.4 - seconds(cut.removed()) - 0.8).abs() < 0.02,
            "0.8 s of pause left"
        );
        assert_eq!(found[0].speaker, "Ann");
    }
}

#[test]
fn f2_the_cleanest_comes_first_and_pressed_ums_are_left_out() {
    let ann = speaker(
        "Ann",
        1.0,
        20.0,
        &[
            ("so", 1.0, 2.0),
            ("um", 2.4, 2.8),
            ("then", 3.2, 4.0), // tight
            ("um", 4.0, 4.4),
            ("we", 5.5, 6.0), // joined to "then"
            ("um", 7.0, 7.4),
            ("go", 8.4, 9.0), // roomy
            ("um", 9.05, 9.4),
            ("on", 10.5, 11.0), // all but touching "go"
        ],
    );
    let found: Vec<f64> = find(&[ann])
        .iter()
        .map(|p| seconds(p.cut.cut_in).round())
        .collect();
    assert_eq!(found, [8.0, 3.0]);
}

#[test]
fn an_um_is_not_joined_to_a_word_whose_time_merely_stretches_over_it() {
    let mut ann = speaker(
        "Ann",
        1.0,
        10.0,
        &[("so", 1.0, 2.0), ("um", 3.0, 3.4), ("yes", 4.4, 5.0)],
    );
    ann.words[0].at.end = at(3.2);
    ann.words[2].at.start = at(3.3);
    assert_eq!(find(&[ann]).len(), 1);
}

#[test]
fn j2_fades_stay_clear_of_a_breath_before_the_next_word() {
    let ann = speaker(
        "Ann",
        1.0,
        10.0,
        &[
            ("so", 1.0, 2.0),
            ("um", 3.0, 3.4),
            ("~", 3.9, 4.3),
            ("yes", 4.4, 5.0),
        ],
    );
    let found = find(&[ann]);
    assert_eq!(found.len(), 1);
    let (incoming, outgoing) = (found[0].cut.incoming(), found[0].cut.outgoing());
    let breath = Span::new(at(3.92), at(4.28));
    assert!(!incoming.overlaps(breath) && !outgoing.overlaps(breath));
}

#[test]
fn nothing_is_proposed_while_someone_else_makes_a_sound() {
    let ann = || {
        speaker(
            "Ann",
            1.0,
            10.0,
            &[("so", 1.0, 2.0), ("um", 3.0, 3.4), ("yes", 4.4, 5.0)],
        )
    };
    let over = speaker("Bob", 1.0, 10.0, &[("right", 3.1, 3.3), ("ok", 7.0, 8.0)]);
    let clear = speaker("Bob", 1.0, 10.0, &[("right", 1.2, 1.5), ("ok", 7.0, 8.0)]);
    let silent = speaker("Bob", 0.0, 10.0, &[]);
    assert_eq!(find(&[ann(), over]).len(), 0);
    assert_eq!(find(&[ann(), clear]).len(), 1);
    assert_eq!(find(&[ann(), silent]).len(), 1);
}

#[test]
fn ums_are_known_by_any_spelling() {
    for um in ["um", "Um,", "Ummm...", "uh", "Uhh", "uhm", "erm"] {
        assert!(is_um(um), "{um}");
    }
    for word in ["umbrella", "huh", "a", "", "...", "hmm", "hum", "uh-huh"] {
        assert!(!is_um(word), "{word}");
    }
}
