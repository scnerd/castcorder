//! Longer parts are found by what is said, so these are words alone.

use editor_core::Span;
use editor_find::{FoundPart, Levels, PartKind, Phrases, Speaker, Word, find_parts, phrases};

const RATE: u32 = 1000;

/// Each line starts at a second, and goes on at four words a second.
fn speaker(name: &str, lines: &[(f64, &str)]) -> Speaker {
    let words = lines.iter().flat_map(|(start, line)| {
        line.split(' ').enumerate().map(move |(i, text)| {
            let at = ((start + i as f64 * 0.25) * 1000.0) as i64;
            Word {
                text: text.into(),
                at: Span::new(at, at + 220),
                confidence: 0.9,
            }
        })
    });
    Speaker {
        name: name.into(),
        words: words.collect(),
        levels: Levels::new(RATE),
    }
}

fn find(speakers: &[Speaker], known: &Phrases, seconds: i64) -> Vec<FoundPart> {
    find_parts(speakers, known, seconds * 1000, RATE)
}

fn seconds(part: &FoundPart) -> (PartKind, i64, i64) {
    let whole = |at: i64| (at + 500) / 1000;
    (part.kind, whole(part.said.start), whole(part.said.end))
}

#[test]
fn l1_the_show_is_told_from_the_chatter_around_it() {
    let ann = speaker(
        "ann",
        &[
            (2.0, "Is my mic any better now?"),
            (30.0, "Hello and welcome to the bread show."),
            (200.0, "Thanks for listening, and see you next week."),
            (203.0, "Bye!"),
            (215.0, "Okay, that went well I think."),
        ],
    );
    let ben = speaker("ben", &[(8.0, "Much better, yes."), (50.0, "Hi all.")]);
    let found = find(&[ann, ben], &Phrases::default(), 220);
    let found: Vec<_> = found.iter().map(seconds).collect();
    assert_eq!(
        found,
        [(PartKind::Before, 2, 9), (PartKind::After, 215, 216)]
    );
}

#[test]
fn l1_a_show_is_known_by_how_its_last_episode_went() {
    let last = [speaker(
        "ann",
        &[
            (
                1.0,
                "Good evening bakers, this is Ann with your weekly loaf.",
            ),
            (90.0, "Keep your starters warm and your ovens hot, friends."),
        ],
    )];
    let known = phrases(&last, 0, 100_000);
    let next = [speaker(
        "ann",
        &[
            (1.0, "Can you hear me all right?"),
            (
                20.0,
                "Good evening bakers, um this is Ann with a weekly loaf.",
            ),
            (
                90.0,
                "So keep your starters warm and your ovens hot, friends.",
            ),
            (110.0, "Did you get all of that?"),
        ],
    )];
    assert_eq!(find(&next, &Phrases::default(), 120), []);
    let found: Vec<_> = find(&next, &known, 120).iter().map(seconds).collect();
    assert_eq!(
        found,
        [(PartKind::Before, 1, 2), (PartKind::After, 110, 111)]
    );
}

#[test]
fn l2_a_sentence_that_is_started_again_is_a_retake() {
    let ann = speaker(
        "ann",
        &[
            (5.0, "The thing about sourdough is that it never"),
            (9.0, "The thing about sourdough is that it takes time."),
            // Alike, and too far apart to be a retake.
            (60.0, "The thing about sourdough is that it keeps."),
            // Too short to say so.
            (80.0, "I think. I think so."),
        ],
    );
    let found = find(&[ann], &Phrases::default(), 100);
    let found: Vec<_> = found.iter().map(seconds).collect();
    assert_eq!(found, [(PartKind::Retake, 5, 7)]);
}

#[test]
fn l2_sentences_that_only_start_alike_are_no_retake() {
    let ann = speaker(
        "ann",
        &[
            (5.0, "We don't get to pick the flour."),
            (8.0, "We don't get to skip the salt either."),
            // The same words, with a story between them.
            (
                20.0,
                "This is how it works: you feed it every day and wait a week.",
            ),
            (26.0, "This is how it works in a cold kitchen."),
            // A whole sentence, and then less of it.
            (50.0, "I would never put sugar in the starter."),
            (54.0, "I would never put. Well."),
        ],
    );
    assert_eq!(find(&[ann], &Phrases::default(), 70), []);
}

#[test]
fn l3_talk_about_the_recording_is_found_between_two_pauses() {
    let ann = speaker(
        "ann",
        &[
            (5.0, "And then you knead it."),
            (10.0, "Hang on, the cat. Can we cut that? Thanks."),
            (20.0, "So, kneading."),
        ],
    );
    let ben = speaker("ben", &[(12.5, "Sure, no problem.")]);
    let found = find(&[ann, ben], &Phrases::default(), 30);
    assert_eq!(
        found.iter().map(seconds).collect::<Vec<_>>(),
        [(PartKind::Talk, 10, 13)]
    );
    assert!(found[0].confidence < 0.5, "a remark proves little");
}

#[test]
fn l2_a_repeat_while_somebody_else_talks_stays() {
    let ann = speaker(
        "ann",
        &[
            (10.0, "I had never heard of that one"),
            (13.0, "I had never heard of that one before."),
        ],
    );
    let ben = speaker(
        "ben",
        &[(
            9.0,
            "So you take the dough and fold it over itself three times.",
        )],
    );
    assert_eq!(find(&[ann, ben], &Phrases::default(), 30), []);
}

#[test]
fn l3_one_hint_is_not_enough_and_two_are() {
    let one = speaker("ann", &[(5.0, "Hold on, is that rye?")]);
    assert_eq!(find(&[one], &Phrases::default(), 30), []);
    let two = [
        speaker("ann", &[(5.0, "Hold on, I can't find it.")]),
        speaker("ben", &[(9.0, "Is it in your notes?")]),
    ];
    let found = find(&two, &Phrases::default(), 30);
    assert_eq!(
        found.iter().map(seconds).collect::<Vec<_>>(),
        [(PartKind::Talk, 5, 10)]
    );
}

#[test]
fn l3_what_is_taken_up_again_after_an_interruption_goes_once() {
    let ann = speaker(
        "ann",
        &[
            (5.0, "Bread is old."),
            (10.0, "The first ovens were built by the"),
            (14.0, "Sorry, I lost my place."),
            (30.0, "Here it is."),
            (35.0, "The first ovens were built by the river."),
        ],
    );
    let ben = speaker("ben", &[(20.0, "Take your time.")]);
    let found = find(&[ann, ben], &Phrases::default(), 60);
    assert_eq!(
        found.iter().map(seconds).collect::<Vec<_>>(),
        [(PartKind::Talk, 10, 31)]
    );
    assert!(found[0].confidence > 0.6);
}

#[test]
fn l3_a_remark_in_the_middle_of_talk_takes_only_its_sentence_along() {
    let long = "and then you fold the dough once more and leave it";
    let mut lines: Vec<_> = (0..5).map(|i| (f64::from(i) * 3.1, long)).collect();
    lines.push((15.6, "Wait. Can we edit that out? Thanks."));
    lines.push((40.0, "So, folding."));
    let found = find(&[speaker("ann", &lines)], &Phrases::default(), 60);
    let talk: Vec<_> = found.iter().filter(|p| p.kind == PartKind::Talk).collect();
    assert_eq!(talk.len(), 1);
    assert!(talk[0].said.start >= 15_000, "{talk:?}");
}
