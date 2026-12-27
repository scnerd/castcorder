//! Made-up tracks: tones for voice, soft noise for breath, softer noise for the room.

use editor_core::{CutList, DOUBTFUL, JoinStyle, Kind, PauseCurve, Proposal, Span};
use editor_find::{Found, Hearing, Levels, Reason, Room, Sound, Speaker, Word, is_um};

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

fn listen(speakers: &[Speaker]) -> Room {
    Room::listen(speakers.to_vec(), &Hearing::default(), RATE)
}

fn find(speakers: &[Speaker]) -> Vec<Proposal> {
    listen(speakers).ums(&STYLE).proposals
}

fn dropped(speakers: &[Speaker]) -> Vec<Reason> {
    let found = listen(speakers).ums(&STYLE);
    found.dropped.iter().map(|d| d.reason).collect()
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
        assert_eq!(found[0].speaker.as_deref(), Some("Ann"));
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

const UM: [(&str, f64, f64); 3] = [("so", 1.0, 2.0), ("um", 3.0, 3.4), ("yes", 4.4, 5.0)];

#[test]
fn j2_a_breath_that_runs_into_a_word_is_kept_with_it() {
    let into = [UM[0], UM[1], ("~", 4.0, 4.4), UM[2]];
    let cut = find(&[speaker("Ann", 1.0, 10.0, &into)])[0].cut;
    assert!(cut.incoming().end <= at(4.0));
    let out_of = [UM[0], ("~", 2.0, 2.3), UM[1], UM[2]];
    let cut = find(&[speaker("Ann", 1.0, 10.0, &out_of)])[0].cut;
    assert!(cut.outgoing().start >= at(2.29));
}

#[test]
fn the_faint_end_of_a_word_limits_where_a_fade_goes_but_not_its_length() {
    let plain = find(&[speaker("Ann", 1.0, 10.0, &UM)])[0].clone();
    let faint = [UM[0], ("~", 2.0, 2.2), UM[1], ("~", 4.3, 4.4), UM[2]];
    let faint = find(&[speaker("Ann", 1.0, 10.0, &faint)])[0].clone();
    assert!((faint.cut.fade - plain.cut.fade).abs() <= at(0.02));
    assert!((faint.cleanliness - plain.cleanliness).abs() < 0.02);
    assert!(faint.cut.outgoing().start >= at(2.19));
    assert!(faint.cut.incoming().end <= at(4.31));
}

#[test]
fn j2_an_um_may_fade_under_the_join_but_a_breath_after_it_may_not() {
    // The um is over at 3.4 and the next word starts at 3.7. A fade of 0.15 s or more only fits
    // if it may cross the end of the um.
    let fading = [UM[0], UM[1], ("~", 3.4, 3.58), ("yes", 3.7, 5.0)];
    assert_eq!(find(&[speaker("Ann", 1.0, 10.0, &fading)]).len(), 1);
    // Longer than an um takes to fade, so it is a breath, removed whole.
    let breath = [UM[0], UM[1], ("~", 3.4, 3.8), UM[2]];
    let cut = find(&[speaker("Ann", 1.0, 10.0, &breath)])[0].cut;
    assert!(cut.incoming().start >= at(3.78));
    // Nor is it just the um fading if it runs on into the next word.
    let runs_on = [UM[0], UM[1], ("~", 3.4, 3.58), ("yes", 3.58, 5.0)];
    let runs_on = speaker("Ann", 1.0, 10.0, &runs_on);
    assert_eq!(dropped(&[runs_on]), [Reason::Breath]);
    let tight = [UM[0], UM[1], ("~", 3.4, 3.8), ("yes", 3.9, 5.0)];
    assert_eq!(
        dropped(&[speaker("Ann", 1.0, 10.0, &tight)]),
        [Reason::Breath]
    );
}

#[test]
fn t7_an_um_while_someone_else_talks_is_silenced_and_not_cut() {
    let ann = || speaker("Ann", 1.0, 10.0, &UM);
    let over = speaker("Bob", 1.0, 10.0, &[("right", 3.1, 3.3), ("ok", 7.0, 8.0)]);
    let silent = speaker("Bob", 0.0, 10.0, &[]);
    let um = &find(&[ann(), over.clone()])[0];
    assert!(um.quiet);
    // All of the um is silent, and nothing else that Ann says is touched.
    assert!(
        um.cut.outgoing().end <= at(3.0) + at(0.02)
            && um.cut.incoming().start >= at(3.4) - at(0.02)
    );
    assert!(um.cut.reach().start >= at(2.0) && um.cut.reach().end <= at(4.2));
    let found = listen(&[ann(), over]).ums(&STYLE).without_silencing();
    assert!(found.proposals.is_empty());
    assert_eq!(found.dropped[0].reason, Reason::SomeoneElse);
    assert_eq!(find(&[ann(), silent]).len(), 1);
}

#[test]
fn someone_else_in_the_pause_is_never_cut_into() {
    let bob = speaker("Bob", 1.0, 10.0, &[("right", 2.2, 2.5), ("ok", 4.0, 4.2)]);
    let cut = find(&[speaker("Ann", 1.0, 10.0, &UM), bob])[0].cut;
    assert!(cut.reach().start >= at(2.5) && cut.reach().end <= at(4.0));
    // Nor is the faint start of what they say.
    let bob = speaker("Bob", 1.0, 10.0, &[("~", 3.7, 4.0), ("ok", 4.0, 4.2)]);
    let cut = find(&[speaker("Ann", 1.0, 10.0, &UM), bob])[0].cut;
    assert!(cut.reach().end <= at(3.71));
}

#[test]
fn proposals_never_collide_and_the_cleaner_one_stays() {
    // Two ums in one pause, too close together for a cut each.
    let sounds = [
        ("so", 1.0, 2.0),
        ("um", 3.0, 3.3),
        ("uh", 3.55, 3.85),
        ("yes", 4.05, 5.0),
    ];
    let ann = [speaker("Ann", 1.0, 10.0, &sounds)];
    let found = listen(&ann).ums(&STYLE);
    assert_eq!(found.proposals.len(), 1);
    assert_eq!(found.dropped.len(), 1);
    assert_eq!(found.dropped[0].reason, Reason::Collides);
    assert_eq!(found.dropped[0].at.start, at(3.55));
}

#[test]
fn every_um_left_out_says_why() {
    let why = |sounds: &[(&str, f64, f64)]| dropped(&[speaker("Ann", 1.0, 10.0, sounds)]);
    let (so, yes) = (UM[0], UM[2]);
    assert_eq!(why(&[so, ("um", 2.0, 2.4), yes]), [Reason::JoinedToWord]);
    assert_eq!(why(&[so, ("um", 2.1, 2.4), yes]), [Reason::NoRoom]);
    assert_eq!(why(&[so, ("um", 3.0, 3.4)]), [Reason::LastSound]);
    assert_eq!(
        why(&[so, ("~", 2.1, 2.3), ("um", 2.4, 2.8), yes]),
        [Reason::Breath]
    );
    let mut ann = speaker("Ann", 1.0, 10.0, &UM);
    ann.words[1].at = Span::new(at(7.0), at(7.5));
    assert_eq!(dropped(&[ann]), [Reason::NotHeard]);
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

const CURVE: PauseCurve = PauseCurve {
    leave: 1.5,
    share: 0.0,
    longest: 1.0,
};

fn pauses(speakers: &[Speaker], music: &[Span]) -> Found {
    let room = listen(speakers);
    let ums = room.ums(&STYLE).proposals;
    room.pauses(&ums, music, &CURVE, &STYLE)
}

/// What is left of a proposal's gap, in seconds.
fn left(proposal: &Proposal) -> f64 {
    seconds(proposal.gap.len() - proposal.cut.removed())
}

#[test]
fn q1_a_pause_is_only_long_if_nobody_says_anything() {
    let ann = speaker("Ann", 1.0, 20.0, &[("so", 1.0, 2.0), ("yes", 10.0, 11.0)]);
    let alone = pauses(std::slice::from_ref(&ann), &[]).proposals;
    assert_eq!(alone.len(), 1);
    assert_eq!((alone[0].kind, &alone[0].speaker), (Kind::Pause, &None));
    assert!((seconds(alone[0].gap.len()) - 8.0).abs() < 0.02);
    assert!((left(&alone[0]) - 1.0).abs() < 0.02);

    // Ben's reply leaves a pause of 1.4 s, which is fine, and one of 5.6 s, which is not.
    let ben = speaker("Ben", 0.3, 20.0, &[("right", 3.4, 4.4)]);
    let both = pauses(&[ann, ben], &[]).proposals;
    assert_eq!(both.len(), 1);
    assert!((seconds(both[0].gap.start) - 4.4).abs() < 0.02);
    assert!((left(&both[0]) - 1.0).abs() < 0.02);
}

#[test]
fn q2_ums_and_breaths_are_part_of_the_gap() {
    // A worked example: 1 s of silence, an um, 1.5 s with a breath in it.
    let ann = speaker(
        "Ann",
        1.0,
        10.0,
        &[
            ("so", 1.0, 2.0),
            ("um", 3.0, 3.5),
            ("~", 4.0, 4.4),
            ("yes", 5.0, 6.0),
        ],
    );
    let ums = find(std::slice::from_ref(&ann));
    assert_eq!(ums.len(), 1);
    assert!((seconds(ums[0].gap.len()) - 3.0).abs() < 0.02);
    // The um's own cut sees to the pause, so there is no second cut in it.
    let rest = pauses(&[ann], &[]);
    assert!(rest.proposals.is_empty() && rest.dropped.is_empty());
}

#[test]
fn q1_a_pause_is_shortened_around_an_um_that_stays() {
    // Pressed against the word before it, so it cannot be cut, but it is not a word either.
    let ann = speaker(
        "Ann",
        1.0,
        10.0,
        &[("so", 1.0, 2.0), ("um", 2.1, 2.5), ("yes", 6.0, 7.0)],
    );
    let found = pauses(&[ann], &[]).proposals;
    assert_eq!(found.len(), 1);
    assert!((seconds(found[0].gap.len()) - 4.0).abs() < 0.02);
    assert!(seconds(found[0].cut.outgoing().start) >= 2.49);
    assert!((left(&found[0]) - 1.0).abs() < 0.02);
}

#[test]
fn q1_a_pause_with_music_under_it_is_left_alone() {
    let ann = speaker("Ann", 1.0, 20.0, &[("so", 1.0, 2.0), ("yes", 10.0, 11.0)]);
    let found = pauses(&[ann], &[Span::new(at(9.0), at(15.0))]);
    assert!(found.proposals.is_empty());
    assert_eq!(found.dropped[0].reason, Reason::Music);
}

/// Ann with a sound at 3.6 s, after an um, that no transcript mentions.
fn with_an_unknown_sound(level: f64) -> Speaker {
    let sounds = [
        ("so", 1.0, 2.0),
        ("um", 3.0, 3.4),
        ("?", 3.9, 4.3),
        ("yes", 4.8, 6.0),
    ];
    let mut samples = vec![0.0; at(10.0) as usize];
    for (i, sample) in samples.iter_mut().enumerate() {
        let time = seconds(i as i64);
        let loud = sounds
            .iter()
            .find(|(_, from, to)| (*from..*to).contains(&time));
        let gain = loud.map_or(0.0005, |(text, ..)| if *text == "?" { level } else { 0.3 });
        *sample = gain * (i as f64 * 0.1).sin();
    }
    let mut ann = speaker("Ann", 1.0, 10.0, &sounds);
    ann.words.remove(2);
    ann.levels = Levels::new(RATE);
    ann.levels.push(&samples);
    ann
}

#[test]
fn q2_a_loud_breath_is_not_something_said() {
    // 16 dB under her voice: a breath. The gap runs past it, and the cut takes it whole or leaves
    // it whole.
    let breath = find(&[with_an_unknown_sound(0.047)]);
    assert!((seconds(breath[0].gap.len()) - 2.8).abs() < 0.03);
    assert!(left(&breath[0]) < 1.05, "{}", left(&breath[0]));
    let sound = Span::new(at(3.9), at(4.3));
    let cut = breath[0].cut;
    assert!(!cut.outgoing().overlaps(sound) && !cut.incoming().overlaps(sound));
    // As loud as her voice: a laugh, or a word that was missed. It stays.
    let laugh = find(&[with_an_unknown_sound(0.25)]);
    assert!((seconds(laugh[0].gap.len()) - 1.9).abs() < 0.03);
    assert!(!laugh[0].cut.reach().overlaps(sound));
}

#[test]
fn q1_the_pause_around_a_rejected_um_is_still_shortened() {
    let sounds = [("so", 1.0, 2.0), ("um", 4.0, 4.4), ("yes", 6.0, 7.0)];
    let room = listen(&[speaker("Ann", 1.0, 10.0, &sounds)]);
    assert_eq!(room.ums(&STYLE).proposals.len(), 1);
    let found = room.pauses(&[], &[], &CURVE, &STYLE).proposals;
    assert_eq!(found.len(), 1);
    assert!(!found[0].cut.reach().overlaps(Span::new(at(4.0), at(4.4))));
}

#[test]
fn q2_a_word_said_softly_is_still_something_said() {
    let mut ann = with_an_unknown_sound(0.012);
    let gap = |ann: &Speaker| seconds(find(std::slice::from_ref(ann))[0].gap.len());
    assert!((gap(&ann) - 2.8).abs() < 0.03, "a breath");
    ann.words.insert(
        2,
        Word {
            text: "right".into(),
            at: Span::new(at(3.85), at(4.35)),
            confidence: 0.5,
        },
    );
    assert!((gap(&ann) - 1.9).abs() < 0.03, "a word");
}

#[test]
fn q1_an_um_in_a_long_pause_takes_the_pause_with_it() {
    let sound = |sounds: &[(&str, f64, f64)]| {
        let room = listen(&[speaker("Ann", 1.0, 20.0, sounds)]);
        room.everything(&[], &CURVE, &STYLE).proposals
    };
    // A breath right before the um and one well after it keep the um's own cut narrow.
    let one = [
        ("so", 1.0, 2.0),
        ("~", 4.3, 4.8),
        ("um", 5.0, 5.4),
        ("~", 5.7, 6.1),
        ("yes", 8.0, 9.0),
    ];
    let found = sound(&one);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, Kind::Um);
    assert!(found[0].cut.cut_out < at(5.0) && found[0].cut.cut_in > at(5.4));
    assert!(left(&found[0]) < 1.05, "{}", left(&found[0]));

    // Two ums far apart, each with its own cut: what is still long between them gets a third.
    let two = [
        ("so", 1.0, 2.0),
        ("um", 3.0, 3.4),
        ("um", 9.0, 9.4),
        ("yes", 10.4, 11.0),
    ];
    let found = sound(&two);
    let gap = found[0].gap;
    let removed: i64 = found.iter().map(|p| p.cut.removed()).sum();
    assert!(seconds(gap.len() - removed) <= 1.6, "{found:?}");
    assert!(CutList::new(found.iter().map(|p| p.cut)).is_ok());
}

#[test]
fn q3_a_cut_that_may_take_out_a_word_is_not_sure_of_itself() {
    let ann = with_an_unknown_sound(0.047);
    let room = listen(&[ann]);
    let found = room.everything(&[], &CURVE, &STYLE).proposals;
    let cut = found[0].cut;
    let takes_it = Span::new(cut.cut_out, cut.cut_in).overlaps(Span::new(at(3.9), at(4.3)));
    assert!(takes_it && found[0].takes_sound && found[0].confidence <= DOUBTFUL);
    let plain = find(&[speaker("Ann", 1.0, 10.0, &UM)]);
    assert!(plain[0].confidence > DOUBTFUL);
}

#[test]
fn l4_a_part_with_no_pause_around_it_is_still_faded() {
    // Four words with hardly a gap between them, and the middle two go.
    let ann = [
        ("one", 2.0, 3.0),
        ("two", 3.02, 4.0),
        ("three", 4.0, 5.0),
        ("four", 5.02, 6.0),
    ];
    let room = listen(&[speaker("Ann", 1.0, 10.0, &ann)]);
    let cut = room.take_out(Span::new(at(3.02), at(5.0)), &STYLE, at(10.0));
    assert!(cut.fade >= at(STYLE.min_fade), "{cut:?}");
}

#[test]
fn l1_a_lone_full_stop_is_nothing_said() {
    let ann = [
        (".", 1.0, 1.5),
        ("chatter", 3.0, 4.0),
        ("welcome", 6.0, 7.0),
    ];
    let room = listen(&[speaker("Ann", 0.5, 10.0, &ann)]);
    let cut = room.take_out(Span::new(at(3.0), at(4.0)), &STYLE, at(10.0));
    assert_eq!(
        cut.cut_out, 0,
        "nobody speaks before it, so it starts at the very start"
    );
}

#[test]
fn q1_ums_too_close_for_a_cut_each_go_together() {
    // One long pause with an um from each, and breaths that leave no room for two cuts.
    let ann = [
        ("so", 1.0, 2.0),
        ("~", 4.0, 4.6),
        ("um", 4.8, 5.2),
        ("yes", 8.0, 9.0),
    ];
    let ben = [("um", 5.4, 5.8), ("~", 6.0, 6.6), ("right", 10.0, 11.0)];
    let room = listen(&[
        speaker("Ann", 1.0, 20.0, &ann),
        speaker("Ben", 1.0, 20.0, &ben),
    ]);
    let found = room.everything(&[], &CURVE, &STYLE);
    let [only] = &found.proposals[..] else {
        panic!("{found:?}")
    };
    assert!(only.cut.cut_out < at(4.8) && only.cut.cut_in > at(5.8));
    assert_eq!(only.speaker.as_deref(), Some("Ann"));
    assert_eq!(only.also, ["Ben"]);
    assert!(left(only) < 1.55, "{}", left(only));
    assert!(found.dropped.iter().all(|d| d.kind != Kind::Um));
}

/// All of a track, and a sound that is not a voice.
fn silenced(speakers: &[Speaker], kept: Span) -> Vec<Proposal> {
    let room = listen(speakers);
    let noises = room.noises();
    let creak = Sound {
        voiced: 0.0,
        bright: 1500.0,
    };
    (noises.iter())
        .map(|n| room.take_noise(n, kept, creak))
        .collect()
}

#[test]
fn n1_a_sound_far_from_any_word_of_its_speaker_is_a_noise() {
    let ann = speaker(
        "Ann",
        1.0,
        20.0,
        &[
            ("so", 1.0, 2.0),
            ("~", 2.1, 2.5), // a breath
            ("~", 6.0, 6.5),
            ("~", 6.8, 7.0), // the same chair
            ("~", 13.7, 13.9),
            ("yes", 14.0, 15.0),
        ],
    );
    // What the others say has nothing to do with it.
    let ben = speaker("Ben", 1.0, 20.0, &[("well", 3.0, 12.0)]);
    let room = listen(&[ann, ben]);
    let noises = room.noises();
    assert_eq!(noises.len(), 1, "{noises:?}");
    assert_eq!(noises[0].speaker, 0);
    assert!((seconds(noises[0].at.start) - 6.0).abs() < 0.02);
    assert!((seconds(noises[0].at.end) - 7.0).abs() < 0.02);
}

#[test]
fn n1_someone_elses_voice_in_a_microphone_is_no_noise() {
    let said: Vec<(&str, f64, f64)> = (0..8)
        .map(|i| ("word", 3.0 + f64::from(i), 3.6 + f64::from(i)))
        .collect();
    let heard: Vec<(&str, f64, f64)> = said.iter().map(|(_, a, b)| ("~", *a, *b)).collect();
    let bleeds = [&[("so", 0.5, 1.0)], &heard[..]].concat();
    let ann = speaker("Ann", 1.0, 20.0, &bleeds);
    let ben = speaker("Ben", 1.0, 20.0, &said);
    assert_eq!(listen(&[ann.clone(), ben]).noises(), []);
    assert!(!listen(&[ann]).noises().is_empty());
}

#[test]
fn n2_the_quiet_around_a_noise_goes_with_it_and_no_word_does() {
    let ann = speaker(
        "Ann",
        1.0,
        20.0,
        &[
            ("so", 1.0, 2.0),
            ("~", 3.0, 3.5),
            ("yes", 5.0, 6.0),
            ("~", 12.0, 12.5),
            ("no", 18.0, 19.0),
        ],
    );
    let whole = Span::new(0, at(20.0));
    let [first, second] = &silenced(std::slice::from_ref(&ann), whole)[..] else {
        panic!("two noises");
    };
    assert!(first.quiet && second.quiet);
    let reach = first.cut.reach();
    assert!(seconds(reach.start) > 2.05 && seconds(reach.end) < 4.95);
    assert!(seconds(first.cut.cut_out) < 2.4 && seconds(first.cut.cut_in) > 4.6);
    // Not more than a moment of a long silence.
    assert!((seconds(second.cut.cut_out) - 10.1).abs() < 0.2);
    assert!((seconds(second.cut.cut_in) - 14.4).abs() < 0.2);
    assert!(second.cut.fade > 0);
    // What the session kept only for the noise goes altogether.
    let kept = Span::new(at(11.7), at(12.8));
    let cut = silenced(&[ann], kept)[1].cut;
    assert_eq!((cut.cut_out, cut.cut_in), (kept.start, kept.end));
}

#[test]
fn n3_a_voice_has_a_pitch_and_a_chair_has_not() {
    let turn = std::f64::consts::TAU / 48_000.0;
    let voice: Vec<f64> = (0..48_000)
        .map(|i| {
            let t = f64::from(i) * turn;
            (1..12)
                .map(|h| (150.0 * f64::from(h) * t).sin() / f64::from(h))
                .sum::<f64>()
                * 0.1
        })
        .collect();
    let voice = Sound::of(&voice, 48_000);
    assert!(voice.voiced > 0.9, "{voice:?}");
    let mut state = 1_u32;
    let rustle: Vec<f64> = (0..48_000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(state) / f64::from(u32::MAX) - 0.5
        })
        .collect();
    let rustle = Sound::of(&rustle, 48_000);
    assert!(rustle.voiced < 0.1, "{rustle:?}");
    assert!(rustle.bright > 3.0 * voice.bright);
    assert_eq!(Sound::of(&[0.0; 4800], 48_000).voiced, 0.0);
    assert_eq!(Sound::of(&[], 48_000).voiced, 0.0);
}
