//! Tests are named after the rule in `docs/spec.md` they hold the code to.

use editor_core::*;
use proptest::prelude::*;
use std::collections::BTreeSet;

const LENGTH: i64 = 100_000;

fn cut(cut_out: i64, cut_in: i64, fade: i64) -> Cut {
    Cut {
        cut_out,
        cut_in,
        fade,
        longer: editor_core::Longer::default(),
    }
}

fn proposal(cut: Cut) -> Proposal {
    Proposal {
        takes_sound: false,
        traits: None,
        quiet: false,
        also: vec![],
        cut,
        kind: Kind::Um,
        speaker: Some("A".into()),
        gap: Span::new(cut.cut_out - 100, cut.cut_in + 100),
        confidence: 0.9,
        cleanliness: 0.8,
    }
}

fn review(cuts: &[Cut]) -> (Review, Vec<SuggestionId>) {
    let mut review = Review::new(LENGTH);
    review
        .propose(cuts.iter().copied().map(proposal).collect())
        .unwrap();
    let ids = review.suggestions().iter().map(Suggestion::id).collect();
    (review, ids)
}

/// Well-formed cut lists: gaps and lengths first, so none collide.
fn cut_lists() -> impl Strategy<Value = CutList> {
    prop::collection::vec((0..3000i64, 1..3000i64, 0..800i64), 0..12).prop_map(|parts| {
        let mut at = 0;
        let cuts = parts.into_iter().map(|(gap, removed, fade)| {
            let cut_out = at + gap + fade / 2;
            let c = cut(cut_out, cut_out + removed, fade);
            at = c.reach().end;
            c
        });
        CutList::new(cuts.collect::<Vec<_>>()).unwrap()
    })
}

fn clips() -> impl Strategy<Value = Vec<Clip>> {
    let clip = (0..60_000i64, 1..40_000i64, 0..5000i64, any::<bool>()).prop_map(
        |(start, len, source_start, music)| Clip {
            at: Span::new(start, start + len),
            source_start,
            kind: if music {
                ClipKind::Music
            } else {
                ClipKind::Speech
            },
            fades: Fades::default(),
        },
    );
    prop::collection::vec(clip, 1..8)
}

/// The moment of the recording a piece plays at `at` in the edited episode.
fn recorded_at(clip: &Clip, piece: &Piece, at: i64) -> i64 {
    clip.at.start + (piece.source_start - clip.source_start) + (at - piece.at.start)
}

proptest! {
    #[test]
    fn t1_fade_length_never_changes_the_time_removed(out in 1000..5000i64, len in 1..5000i64, fade in 0..2000i64) {
        let faded = CutList::new([cut(out, out + len, fade)]).unwrap();
        prop_assert_eq!(faded.removed(), len);
        prop_assert_eq!(faded.map(LENGTH), LENGTH - len);
    }

    #[test]
    fn t2_speech_kept_on_any_track_lands_where_the_cuts_say(clips in clips(), cuts in cut_lists()) {
        for piece in arrange(&clips, &TrackCuts::from(&cuts)) {
            let clip = &clips[piece.clip];
            if clip.kind == ClipKind::Music { continue; }
            // Outside its fades, every sample of a piece sits exactly where the shared map puts it.
            let trim = |e: Edge| if let Edge::Join { fade } = e { fade } else { 0 };
            for at in [piece.at.start + trim(piece.start), piece.at.end - trim(piece.end) - 1] {
                if at < piece.at.start + trim(piece.start) || at >= piece.at.end - trim(piece.end) { continue; }
                let recorded = recorded_at(clip, &piece, at);
                let in_a_cut = cuts.as_slice().iter().any(|c| (c.reach().start..c.reach().end).contains(&recorded));
                if !in_a_cut { prop_assert_eq!(cuts.map(recorded), at); }
            }
        }
    }

    #[test]
    fn t2_no_kept_sample_is_lost_or_doubled(cuts in cut_lists()) {
        let clip = Clip { at: Span::new(0, LENGTH), source_start: 0, kind: ClipKind::Speech, fades: Fades::default() };
        let pieces = arrange(&[clip], &TrackCuts::from(&cuts));
        prop_assert_eq!(pieces.len(), cuts.as_slice().len() + 1);
        prop_assert_eq!(pieces.last().unwrap().at.end, LENGTH - cuts.removed());
        for (pair, c) in pieces.windows(2).zip(cuts.as_slice()) {
            // Neighbours overlap by exactly the fade, and both sides agree on its length.
            prop_assert_eq!(pair[0].at.end - pair[1].at.start, c.fade);
        }
    }

    #[test]
    fn t3_music_is_never_sliced(clips in clips(), cuts in cut_lists()) {
        let pieces = arrange(&clips, &TrackCuts::from(&cuts));
        for (i, clip) in clips.iter().enumerate().filter(|(_, c)| c.kind == ClipKind::Music) {
            let own: Vec<_> = pieces.iter().filter(|p| p.clip == i).collect();
            prop_assert_eq!(own.len(), 1);
            prop_assert_eq!(own[0].at.len(), clip.at.len());
            prop_assert_eq!(own[0].source_start, clip.source_start);
            prop_assert_eq!(own[0].at.start, cuts.map(clip.at.start));
        }
    }

    #[test]
    fn j2_j3_a_proposed_fade_touches_no_word_um_or_breath(
        quiet_before in 0..60_000i64, um in 1..30_000i64, quiet_after in 0..60_000i64,
        breaths in prop::collection::vec((0..150_000i64, 1..20_000i64), 0..3),
    ) {
        let um = Span::new(quiet_before, quiet_before + um);
        let around = Surroundings {
            previous_word_end: 0, um, next_word_start: um.end + quiet_after,
            breaths: breaths.into_iter().map(|(s, l)| Span::new(s, s + l)).collect(),
        };
        if let Some(c) = propose_cut(&around, &STYLE, 48_000) {
            prop_assert!(c.fade >= 4800);
            prop_assert!(c.outgoing().start >= 0 && c.outgoing().end <= um.start);
            prop_assert!(c.incoming().start >= um.end && c.incoming().end <= around.next_word_start);
            for b in &around.breaths {
                prop_assert!(!b.overlaps(c.outgoing()) && !b.overlaps(c.incoming()));
            }
        }
    }
}

const STYLE: JoinStyle = JoinStyle {
    fade_share: 0.6,
    min_fade: 0.1,
    max_fade: 1.0,
    before_next: 0.1,
    pause: 0.8,
};

#[test]
fn j1_a_roomy_um_gets_the_style_it_asked_for() {
    // One second of quiet, half a second of um, one second of quiet, at 1000 samples a second.
    let around = Surroundings {
        previous_word_end: 0,
        um: Span::new(1000, 1500),
        next_word_start: 2500,
        breaths: vec![],
    };
    let c = propose_cut(&around, &STYLE, 1000).unwrap();
    assert_eq!(c.fade, 600);
    assert_eq!(c.incoming().end, 2400, "ends 0.1 s before the next word");
    assert_eq!(2500 - c.removed(), 800, "leaves 0.8 s of pause");
}

#[test]
fn j1_a_tight_um_gets_the_shortest_fade_the_style_allows() {
    // 0.6 of the 0.12 s before it would be too short a fade, but 0.1 s does fit.
    let around = Surroundings {
        previous_word_end: 0,
        um: Span::new(120, 600),
        next_word_start: 1500,
        breaths: vec![],
    };
    assert_eq!(propose_cut(&around, &STYLE, 1000).unwrap().fade, 100);
}

fn speech(start: i64, end: i64) -> Clip {
    Clip {
        at: Span::new(start, end),
        source_start: 0,
        kind: ClipKind::Speech,
        fades: Fades::default(),
    }
}

#[test]
fn a_clip_ending_or_starting_inside_a_fade_gets_a_shorter_one() {
    // Fades over 900..1100 and 1900..2100.
    let cuts = CutList::new([cut(1000, 2000, 200)]).unwrap();
    let joined = |clips: &[Clip]| -> Vec<(Span, Edge, Edge)> {
        let pieces = arrange(clips, &TrackCuts::from(&cuts));
        pieces.iter().map(|p| (p.at, p.start, p.end)).collect()
    };
    let plain = Edge::Original;
    let join = |fade| Edge::Join { fade };

    // The first clip ends 50 samples early, so both sides fade over 150.
    assert_eq!(
        joined(&[speech(0, 1050), speech(1500, 3000)]),
        [
            (Span::new(0, 1050), plain, join(150)),
            (Span::new(900, 2000), join(150), plain)
        ]
    );
    // The second starts 40 late, so both sides fade over the last 160.
    assert_eq!(
        joined(&[speech(0, 1500), speech(1940, 3000)]),
        [
            (Span::new(0, 1100), plain, join(160)),
            (Span::new(940, 2000), join(160), plain)
        ]
    );
    // They never meet: each keeps the edge it had.
    assert_eq!(
        joined(&[speech(0, 950), speech(1980, 3000)]),
        [
            (Span::new(0, 950), plain, plain),
            (Span::new(980, 2000), plain, plain)
        ]
    );
    // One that ends before the fade does is not what the first clip fades into.
    assert_eq!(
        joined(&[speech(0, 1500), speech(1950, 2050)]),
        [(Span::new(0, 1100), plain, join(200))]
    );
    // A clip that only plays during a fade is not left behind as a sliver.
    assert_eq!(joined(&[speech(950, 1500), speech(1600, 2050)]), []);
}

#[test]
fn j3_no_room_means_no_proposal() {
    let around = Surroundings {
        previous_word_end: 0,
        um: Span::new(90, 590),
        next_word_start: 1590,
        breaths: vec![],
    };
    assert_eq!(propose_cut(&around, &STYLE, 1000), None);
}

#[test]
fn t9_one_side_of_a_cut_can_fade_longer_than_the_other() {
    let clips = [speech(0, 10_000)];
    let longer = |out, into| Cut {
        longer: Longer { out, into },
        ..cut(4000, 6000, 200)
    };
    let pieces = |cut: Cut| -> Vec<(Span, i64, i64)> {
        let cuts = CutList::new([cut]).unwrap();
        let pieces = arrange(&clips, &TrackCuts::from(&cuts));
        let fades = |p: &Piece| (p.at, p.fades.fade_in, p.fades.fade_out);
        pieces.iter().map(fades).collect()
    };
    // They cross over for as long as before, and nothing moves.
    let span = Span::new;
    assert_eq!(
        pieces(longer(0, 0)),
        [(span(0, 4100), 0, 200), (span(3900, 8000), 200, 0)]
    );
    assert_eq!(
        pieces(longer(700, 0)),
        [(span(0, 4100), 0, 900), (span(3900, 8000), 200, 0)]
    );
    assert_eq!(
        pieces(longer(0, 1500)),
        [(span(0, 4100), 0, 200), (span(3900, 8000), 1700, 0)]
    );
    // It is part of what the cut changes, so another cut has to stay clear of it.
    assert_eq!(longer(700, 1500).reach(), span(3200, 7600));
    assert!(CutList::new([longer(700, 0), cut(3000, 3300, 0)]).is_err());
    assert!(CutList::new([longer(0, 0), cut(3000, 3300, 0)]).is_ok());
    assert!(longer(-1, 0).check().is_err());
    // A cut that was saved before there was such a thing has none.
    let old: Cut = serde_json::from_str(r#"{"cut_out":4000,"cut_in":6000,"fade":200}"#).unwrap();
    assert_eq!(old, longer(0, 0));
}

#[test]
fn t8_a_cut_near_a_clips_own_fade_leaves_what_fits_of_it() {
    let faded = |start, end, fade_in, fade_out| Clip {
        fades: Fades { fade_in, fade_out },
        ..speech(start, end)
    };
    let left = |clips: &[Clip], cuts: &[Cut]| -> Vec<(usize, Span, i64, i64)> {
        let cuts = CutList::new(cuts.iter().copied()).unwrap();
        arrange(clips, &TrackCuts::from(&cuts))
            .iter()
            .map(|p| (p.clip, p.at, p.fades.fade_in, p.fades.fade_out))
            .collect()
    };
    let span = Span::new;

    // Alone, the fade gets shorter to make room for the cut's, or becomes one with it.
    assert_eq!(
        left(&[faded(0, 1000, 100, 0)], &[cut(80, 200, 20)]),
        [(0, span(0, 90), 70, 20), (0, span(70, 880), 20, 0)]
    );
    assert_eq!(
        left(&[faded(0, 1000, 0, 300)], &[cut(800, 1500, 100)]),
        [(0, span(0, 850), 0, 150)]
    );

    // Two clips that fade into each other over 900..1100.
    let pair = [faded(0, 1100, 0, 200), faded(900, 3000, 200, 0)];
    // A cut that leaves from the middle of it: it is over before the cut's fade begins.
    assert_eq!(
        left(&pair, &[cut(1050, 2000, 60)]),
        [
            (0, span(0, 1020), 0, 120),
            (1, span(900, 1080), 120, 60),
            (1, span(1020, 2050), 60, 0)
        ]
    );
    // One that comes back in the middle of it: it begins once the cut's fade is over.
    assert_eq!(
        left(&pair, &[cut(500, 950, 60)]),
        [
            (0, span(0, 530), 0, 60),
            (0, span(470, 650), 60, 120),
            (1, span(530, 2550), 120, 0)
        ]
    );
    // One that takes all of it out needs nothing of it.
    assert_eq!(
        left(&pair, &[cut(800, 1200, 60)]),
        [(0, span(0, 830), 0, 60), (1, span(770, 2600), 60, 0)]
    );
}

#[test]
fn d2_accept_takes_the_edit_as_it_stands() {
    let (mut r, ids) = review(&[cut(1000, 2000, 100)]);
    r.adjust(ids[0], cut(1100, 1900, 300)).unwrap();
    r.decide(ids[0], Decision::Accepted).unwrap();
    assert_eq!(r.edit().unwrap().time().as_slice(), [cut(1100, 1900, 300)]);
    assert_eq!(r.suggestions()[0].proposal().cut, cut(1000, 2000, 100));
}

#[test]
fn d3_a_marker_goes_with_any_decision() {
    let (mut r, ids) = review(&[cut(1000, 2000, 0), cut(3000, 4000, 0), cut(5000, 6000, 0)]);
    for id in &ids {
        r.mark(*id, Some("look here".into())).unwrap();
    }
    r.decide(ids[0], Decision::Accepted).unwrap();
    r.decide(ids[1], Decision::Rejected).unwrap();
    assert!(
        r.suggestions()
            .iter()
            .all(|s| s.marker() == Some("look here"))
    );
    let places: Vec<_> = r.markers().unwrap().into_iter().map(|(at, _)| at).collect();
    assert_eq!(places, [1000, 2000, 4000], "in the edited episode's time");
}

#[test]
fn d4_finding_again_respects_everything_touched() {
    let cuts: Vec<_> = (0..5)
        .map(|i| cut(1000 + i * 5000, 2000 + i * 5000, 100))
        .collect();
    let (mut r, ids) = review(&cuts);
    r.decide(ids[0], Decision::Accepted).unwrap();
    r.decide(ids[1], Decision::Rejected).unwrap();
    r.mark(ids[2], Some("later".into())).unwrap();
    r.adjust(ids[3], cut(16_100, 16_900, 50)).unwrap();
    let touched = r.suggestions()[..4].to_vec();

    // The same spots, found slightly differently, plus one new spot. Number 4 is not found again.
    let mut again: Vec<_> = cuts[..4]
        .iter()
        .map(|c| proposal(cut(c.cut_out + 7, c.cut_in + 7, 90)))
        .collect();
    again.push(proposal(cut(40_000, 41_000, 100)));
    r.propose(again).unwrap();

    assert_eq!(r.suggestions()[..4], touched);
    assert_eq!(r.suggestions().len(), 5);
    assert_eq!(r.suggestions()[4].cut().cut_out, 40_000);
    assert!(
        !ids.contains(&r.suggestions()[4].id()),
        "ids are never reused"
    );
}

#[test]
fn finding_again_keeps_the_id_of_the_same_gap() {
    let (mut r, ids) = review(&[cut(1000, 2000, 100), cut(6000, 7000, 100)]);
    r.propose(vec![proposal(cut(6050, 6900, 80))]).unwrap();
    let left: Vec<_> = r.suggestions().iter().map(|s| (s.id(), s.cut())).collect();
    assert_eq!(left, [(ids[1], cut(6050, 6900, 80))]);
}

#[test]
fn d5_accepted_cuts_never_collide() {
    // The fades meet although the removed spans do not.
    let (mut r, ids) = review(&[cut(1000, 2000, 400), cut(2300, 3000, 400)]);
    r.decide(ids[0], Decision::Accepted).unwrap();
    assert_eq!(
        r.decide(ids[1], Decision::Accepted),
        Err(ReviewError::Collides(ids[0]))
    );
    r.adjust(ids[1], cut(2300, 3000, 100)).unwrap();
    r.decide(ids[1], Decision::Accepted).unwrap();
    // Dragging an accepted cut is held to the same rule, and a refusal changes nothing.
    assert_eq!(
        r.adjust(ids[1], cut(2100, 3000, 100)),
        Err(ReviewError::Collides(ids[0]))
    );
    assert_eq!(r.get(ids[1]).unwrap().cut(), cut(2300, 3000, 100));
    assert_eq!(r.edit().unwrap().time().as_slice().len(), 2);
}

#[test]
fn a_review_survives_being_saved() {
    let (mut r, ids) = review(&[cut(1000, 2000, 100), cut(3000, 4000, 100)]);
    r.decide(ids[0], Decision::Accepted).unwrap();
    r.mark(ids[1], Some("hm".into())).unwrap();
    let saved = serde_json::to_string(&r).unwrap();
    assert_eq!(serde_json::from_str::<Review>(&saved).unwrap(), r);
}

#[test]
fn malformed_cuts_are_refused() {
    let (mut r, ids) = review(&[cut(1000, 2000, 100)]);
    for bad in [
        cut(2000, 2000, 0),
        cut(2000, 1000, 0),
        cut(10, 500, 100),
        cut(500, LENGTH, 100),
        cut(500, 600, -2),
    ] {
        assert!(r.adjust(ids[0], bad).is_err(), "{bad:?}");
        assert!(
            Review::new(LENGTH).propose(vec![proposal(bad)]).is_err(),
            "{bad:?}"
        );
    }
}

const JOIN: JoinStyle = JoinStyle {
    fade_share: 0.6,
    min_fade: 0.15,
    max_fade: 1.0,
    before_next: 0.1,
    pause: 0.8,
};

#[test]
fn q1_the_curve_leaves_short_pauses_and_holds_long_ones_down() {
    let curve = PauseCurve {
        leave: 1.0,
        share: 0.5,
        longest: 1.6,
    };
    for (length, target) in [(0.4, 0.4), (1.0, 1.0), (2.0, 1.5), (9.0, 1.6)] {
        assert_eq!(curve.target(length), target);
    }
}

#[test]
fn q1_a_generous_fade_comes_before_keeping_a_breath() {
    let curve = PauseCurve {
        leave: 1.0,
        share: 0.0,
        longest: 1.0,
    };
    // At 1000 samples a second. With one breath in the middle, 2 s have to go.
    let pause = |breath| Pause {
        at: Span::new(0, 3000),
        breaths: vec![breath],
        kept: vec![],
        gone: None,
        removed: 0,
    };
    let roomy = propose_pause(&pause(Span::new(2700, 2900)), &curve, &JOIN, 1000).unwrap();
    assert_eq!((roomy.removed(), roomy.fade), (2000, 600));
    assert!(roomy.reach().end <= 2700, "the breath stays");

    let split = propose_pause(&pause(Span::new(1400, 1600)), &curve, &JOIN, 1000).unwrap();
    assert_eq!((split.removed(), split.fade), (2000, 600));
    assert!(split.outgoing().end <= 1400 && split.incoming().start >= 1600);

    // The same sound, but one that has to stay: now the cut fits on one side of it only, and
    // cannot get there.
    let mut fixed = pause(Span::new(1400, 1600));
    fixed.kept = std::mem::take(&mut fixed.breaths);
    let cut = propose_pause(&fixed, &curve, &JOIN, 1000).unwrap();
    assert!(cut.removed() < 2000 && !cut.reach().overlaps(Span::new(1400, 1600)));
}

proptest! {
    #[test]
    fn q1_a_shortened_pause_is_never_too_short_and_no_sound_is_split(
        length in 1..8000i64,
        sounds in prop::collection::vec((0..8000i64, 1..600i64, any::<bool>()), 0..5),
        leave in 0.3..2.0f64,
        share in 0.0..1.0f64,
        longest in 0.3..2.0f64,
    ) {
        let curve = PauseCurve { leave, share, longest };
        let spans = |keep: bool| -> Vec<Span> {
            let own = sounds.iter().filter(|s| s.2 == keep);
            own.map(|(at, long, _)| Span::new(*at, at + long)).collect()
        };
        let pause = Pause { at: Span::new(0, length), breaths: spans(false), kept: spans(true), gone: None, removed: 0 };
        if let Some(cut) = propose_pause(&pause, &curve, &JOIN, 1000) {
            prop_assert!(cut.check().is_ok());
            prop_assert!(cut.reach().start >= 0 && cut.reach().end <= length);
            let target = curve.target(length as f64 / 1000.0) * 1000.0;
            prop_assert!((length - cut.removed()) as f64 >= target - 1.0);
            for sound in pause.breaths.iter().chain(&pause.kept) {
                prop_assert!(!sound.overlaps(cut.outgoing()) && !sound.overlaps(cut.incoming()));
            }
            for sound in &pause.kept {
                prop_assert!(!sound.overlaps(cut.reach()));
            }
        }
    }

    #[test]
    fn j4_softer_edges_add_only_what_was_never_cut(
        clips in clips(),
        cuts in cut_lists(),
        extend in 0..900i64,
        spare in 0..900i64,
        sounds in prop::collection::vec((0..60_000i64, 1..2000i64), 0..30),
    ) {
        let sounds: Vec<Span> = sounds.iter().map(|(at, long)| Span::new(*at, at + long)).collect();
        let style = EdgeStyle { extend: extend as f64 / 1000.0, fade: extend as f64 / 2000.0 };
        let lengths: Vec<i64> =
            clips.iter().map(|c| c.source_start + c.at.len() + spare).collect();
        let files: Vec<Recording> = (lengths.iter())
            .map(|length| Recording { length: *length, sounds: sounds.clone() })
            .collect();
        let files: Vec<&Recording> = files.iter().collect();
        let soft = soften(&clips, &files, &TrackCuts::from(&cuts), &style, 1000);
        for ((was, now), length) in clips.iter().zip(&soft).zip(&lengths) {
            if was.kind == ClipKind::Music {
                prop_assert_eq!(was, now);
                continue;
            }
            let (head, tail) = (was.at.start - now.at.start, now.at.end - was.at.end);
            prop_assert!((0..=2 * extend).contains(&head) && (0..=2 * extend).contains(&tail));
            prop_assert_eq!(was.source_start - now.source_start, head);
            prop_assert!(now.at.start >= 0 && now.source_start >= 0);
            prop_assert!(now.source_start + now.at.len() <= *length);
            prop_assert!(now.fades.fade_in <= was.fades.fade_in + head);
            for added in [Span::new(now.at.start, was.at.start), Span::new(was.at.end, now.at.end)] {
                let clear = |other: Span| added.is_empty() || !added.overlaps(other);
                prop_assert!(cuts.as_slice().iter().all(|c| clear(c.reach())));
                for (other, wide) in clips.iter().zip(&soft).filter(|(o, _)| o.at != was.at) {
                    let inside = other.at.start >= was.at.start && other.at.end <= was.at.end;
                    prop_assert!(inside || clear(other.at));
                    prop_assert!(inside || clear(wide.at) || other.at.overlaps(was.at));
                }
            }
        }
    }
}

#[test]
fn j4_a_clip_alone_gets_all_of_it() {
    let clips = [speech(5000, 6000)];
    let style = EdgeStyle {
        extend: 0.5,
        fade: 0.25,
    };
    let start = clips[0].source_start;
    let quiet = Recording {
        length: 1_000_000,
        sounds: vec![],
    };
    let soft = soften(&clips, &[&quiet], &TrackCuts::default(), &style, 1000)[0];
    assert_eq!(soft.at, Span::new(5000 - 500.min(start), 6500));
    assert_eq!(soft.fades.fade_out, 250);
}

#[test]
fn q2_the_gap_follows_the_edit_on_screen() {
    let (mut review, ids) = review(&[cut(1000, 1500, 0)]);
    assert_eq!(review.gap(ids[0], &BTreeSet::new()), Ok((700, 200)));
    review.adjust(ids[0], cut(1000, 1300, 0)).unwrap();
    assert_eq!(review.gap(ids[0], &BTreeSet::new()), Ok((700, 400)));
}

#[test]
fn q1_a_smaller_cut_is_made_where_the_whole_one_does_not_fit() {
    let curve = PauseCurve {
        leave: 1.0,
        share: 0.0,
        longest: 1.0,
    };
    // 5 s, of which only 1.5 s in the middle is clear of sounds that have to stay.
    let pause = |clear: i64| Pause {
        at: Span::new(0, 5000),
        breaths: vec![],
        kept: vec![Span::new(50, 1500), Span::new(1500 + clear, 4950)],
        gone: None,
        removed: 0,
    };
    let cut = propose_pause(&pause(1500), &curve, &JOIN, 1000).unwrap();
    assert!((1300..1500).contains(&cut.removed()));
    assert_eq!(propose_pause(&pause(600), &curve, &JOIN, 1000), None);
}

#[test]
fn j4_an_edge_fades_in_silence_and_not_in_a_breath() {
    // Everything below counts from the end of the clip, at 1000 samples a second.
    let clip = speech(5000, 6000);
    let after = clip.source_start + 1000;
    let style = EdgeStyle {
        extend: 0.5,
        fade: 0.25,
    };
    let edge = |sounds: &[(i64, i64)]| {
        let recording = Recording {
            length: 1_000_000,
            sounds: (sounds.iter())
                .map(|(from, to)| Span::new(after + from, after + to))
                .collect(),
        };
        let soft = soften(&[clip], &[&recording], &TrackCuts::default(), &style, 1000);
        (soft[0].at.end - 6000, soft[0].fades.fade_out)
    };
    let tail = |sounds: &[(i64, i64)]| edge(sounds).0;
    assert_eq!(tail(&[]), 500);
    assert_eq!(tail(&[(50, 200)]), 500, "over before the fade");
    assert_eq!(tail(&[(400, 700)]), 400, "stops short of it");
    assert_eq!(tail(&[(50, 600)]), 850, "waits for it to end");
    assert_eq!(tail(&[(0, 5000)]), 500, "there is no silence");
    // Silence, but nowhere enough for the whole fade.
    let short = [(0, 200), (350, 700), (750, 5000)];
    assert_eq!(
        edge(&short),
        (350, 150),
        "a shorter fade in the longest one"
    );
    let shorter = [(0, 400), (440, 5000)];
    assert_eq!(edge(&shorter), (500, 250), "too short to be of use");
}

fn scored(cleanliness: f32, who: &str) -> Proposal {
    Proposal {
        cleanliness,
        speaker: Some(who.into()),
        ..proposal(cut(1000, 1500, 0))
    }
}

#[test]
fn f3_answers_change_what_is_expected() {
    let mut taste = Taste::default();
    let (clean, messy) = (scored(0.8, "Ann"), scored(0.4, "Ann"));
    assert!(taste.score(&clean) > 0.8 && taste.score(&messy) < 0.2);
    let doubtful = Proposal {
        takes_sound: true,
        ..clean.clone()
    };
    assert!(taste.score(&doubtful) < taste.score(&clean));

    // Someone who accepts even messy ones is soon expected to.
    for _ in 0..10 {
        taste.learn(&messy, true);
    }
    assert!(taste.score(&messy) > 0.6);
    // Most of that is about Ann, some of it about anyone.
    let other = taste.score(&scored(0.4, "Ben"));
    assert!(other > 0.2 && other < taste.score(&messy));
    // The next episode starts from a part of it, and ten answers can turn it round.
    let mut next = taste.carried_over();
    assert!(next.score(&messy) < taste.score(&messy) && next.score(&messy) > 0.2);
    for _ in 0..10 {
        next.learn(&messy, false);
    }
    assert!(next.score(&messy) < 0.3);
}

#[test]
fn f3_what_scores_above_the_line_is_accepted_and_nothing_is_decided() {
    let (mut review, ids) = review(&[
        cut(1000, 1500, 0),
        cut(3000, 3500, 0),
        cut(3400, 3900, 0),
        cut(5000, 5500, 0),
    ]);
    let scores = [0.9, 0.7, 0.8, 0.95];
    let above = |review: &Review, line: f64| -> Vec<_> {
        let score = |s: &Suggestion| scores[ids.iter().position(|id| *id == s.id()).unwrap()];
        let auto = review.above(|s| Some(score(s)).filter(|score| *score >= line));
        auto.into_iter().collect()
    };
    assert_eq!(above(&review, 0.85), [ids[0], ids[3]]);
    assert_eq!(above(&review, 0.99), []);
    // Two that run into each other cannot both go. The one that scores less waits for an answer.
    assert_eq!(above(&review, 0.1), [ids[0], ids[2], ids[3]]);
    assert!((review.suggestions().iter()).all(|s| s.decision() == Decision::Open));
    // The person's own answers win, on either side of the line.
    review.decide(ids[3], Decision::Rejected).unwrap();
    review.decide(ids[1], Decision::Accepted).unwrap();
    assert_eq!(above(&review, 0.1), [ids[0]]);
}

/// Answers with falling scores, 0.99 and down. `no` are the places of the rejections.
fn heard(n: usize, no: &[usize]) -> Vec<Heard> {
    let one = |i| Heard {
        score: 0.99 - i as f64 / 1000.0,
        accepted: !no.contains(&i),
    };
    (0..n).map(one).collect()
}

#[test]
fn f3_a_line_is_suggested_once_the_answers_vouch_for_it() {
    // By the exact bound, 59 answers without a wrong one leave less than 5% possible.
    assert_eq!(trusted(&[], 0.05), Err(59));
    assert_eq!(trusted(&heard(40, &[]), 0.05), Err(19));
    let made = trusted(&heard(59, &[]), 0.05).unwrap();
    assert_eq!(
        (made.score, made.heard, made.rejected),
        (0.99 - 0.058, 59, 0)
    );
    assert!(made.wrong > 0.049 && made.wrong <= 0.05);
    assert_eq!(trusted(&heard(100, &[]), 0.01), Err(199));
    // Rejections further down keep the line above them.
    let made = trusted(&heard(200, &[80, 81, 90, 95, 100, 105]), 0.05).unwrap();
    assert_eq!((made.heard, made.rejected), (80, 0));
    // One near the top takes more answers to outweigh, 93 in all.
    assert_eq!(trusted(&heard(60, &[3]), 0.05), Err(33));
    assert_eq!(trusted(&heard(93, &[3]), 0.05).unwrap().rejected, 1);
    // Cuts that score the same are on the same side of the line.
    let mut same = heard(60, &[59]);
    same[58].score = same[59].score;
    assert_eq!(trusted(&same, 0.05).map(|t| t.heard), Err(1));
}

#[test]
fn f3_a_suggested_line_is_as_sure_as_it_says() {
    // People whose taste gets surer with the score, simulated with a small generator of numbers.
    let mut seed = 7_u64;
    let mut random = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as f64 / (1_u64 << 31) as f64
    };
    let wrong = |score: f64| 1.0 / (1.0 + (12.0 * (score - 0.35)).exp());
    let (mut made, mut broken) = (0, 0);
    for _ in 0..1000 {
        let answers: Vec<Heard> = (0..150)
            .map(|_| {
                let score = random();
                let accepted = random() >= wrong(score);
                Heard { score, accepted }
            })
            .collect();
        if let Ok(line) = trusted(&answers, 0.05) {
            made += 1;
            let above = (0..100).map(|i| line.score + (1.0 - line.score) * f64::from(i) / 100.0);
            broken += usize::from(above.map(wrong).sum::<f64>() / 100.0 > 0.05);
        }
    }
    assert!(made > 200, "{made} lines were suggested");
    assert!(broken as f64 <= 1000.0 * DOUBT, "{broken} let in too many");
}

/// What a track of a single recording plays, and at which level, between its fades: for each moment
/// of the edited episode, the moment of the recording.
fn plays(track: &str, edit: &Edit) -> Vec<(Span, i64)> {
    let clip = Clip {
        at: Span::new(0, LENGTH),
        source_start: 0,
        kind: ClipKind::Speech,
        fades: Fades::default(),
    };
    let pieces = arrange(&[clip], &edit.on(track));
    pieces.iter().map(|p| (p.at, p.source_start)).collect()
}

fn own(by: i64, fade: i64) -> Own {
    Own {
        by,
        fade,
        longer: editor_core::Longer::default(),
    }
}

proptest! {
    #[test]
    fn t6_tracks_stay_in_step_wherever_a_cut_falls_on_each(
        cuts in cut_lists(), moves in prop::collection::vec((-2000..2000i64, 0..900i64, any::<bool>()), 12),
    ) {
        let mut removals: Vec<Removal> = Vec::new();
        for (cut, (by, fade, unlocked)) in cuts.as_slice().iter().zip(moves) {
            let mut removal = Removal::from(*cut);
            if unlocked { removal.own.insert("Ben".into(), own(by, fade)); }
            if removal.check(LENGTH).is_ok() && !removals.iter().any(|r| r.clashes(&removal)) {
                removals.push(removal);
            }
        }
        // What clashes with nothing is always an edit.
        let edit = Edit::new(&removals).unwrap();
        let (ann, ben) = (plays("Ann", &edit), plays("Ben", &edit));
        prop_assert_eq!(ann.last().unwrap().0.end, ben.last().unwrap().0.end);
        prop_assert_eq!(ann.len(), ben.len());
        // Wherever both are past the same cuts, they play the same moment of the recording.
        for at in (0..LENGTH - edit.time().removed()).step_by(97) {
            let moment = |plays: &[(Span, i64)]| {
                let now: Vec<_> = plays.iter().filter(|(s, _)| (s.start..s.end).contains(&at)).collect();
                (now.len() == 1).then(|| now[0].1 + at - now[0].0.start)
            };
            let (Some(a), Some(b)) = (moment(&ann), moment(&ben)) else { continue };
            let past = |track: &str, t: i64| {
                removals.iter().map(|r| r.on(track).unwrap()).map(|c| c.reach().end <= t).collect::<Vec<_>>()
            };
            if past("Ann", a) == past("Ben", b) { prop_assert_eq!(a, b); }
        }
    }
}

#[test]
fn t6_a_cut_can_fall_elsewhere_on_one_track() {
    let (mut r, ids) = review(&[cut(1000, 1400, 100)]);
    let apart = [("Ben".to_owned(), own(600, 200))].into();
    r.reshape(ids[0], cut(1000, 1400, 100), apart, false)
        .unwrap();
    r.decide(ids[0], Decision::Accepted).unwrap();
    let edit = r.edit().unwrap();
    // Ben is heard on until 1700, and comes in again at 1900.
    let part = |start, end, source| (Span::new(start, end), source);
    assert_eq!(
        plays("Ben", &edit),
        [part(0, 1700, 0), part(1500, LENGTH - 400, 1900)]
    );
    assert_eq!(
        plays("Ann", &edit),
        [part(0, 1050, 0), part(950, LENGTH - 400, 1350)]
    );
    // Longer or shorter, it is so for everyone.
    r.adjust(ids[0], cut(900, 1400, 100)).unwrap();
    let edit = r.edit().unwrap();
    for track in ["Ann", "Ben"] {
        assert_eq!(plays(track, &edit).last().unwrap().0.end, LENGTH - 500);
    }
}

#[test]
fn t6_d5_cuts_collide_on_the_track_where_they_meet() {
    let (mut r, ids) = review(&[cut(1000, 1400, 100), cut(3000, 3400, 100)]);
    r.decide(ids[1], Decision::Accepted).unwrap();
    let apart = |by| [("Ben".to_owned(), own(by, 100))].into();
    r.reshape(ids[0], cut(1000, 1400, 100), apart(1700), false)
        .unwrap();
    assert_eq!(
        r.decide(ids[0], Decision::Accepted),
        Err(ReviewError::Collides(ids[1]))
    );
    r.reshape(ids[0], cut(1000, 1400, 100), apart(1500), false)
        .unwrap();
    r.decide(ids[0], Decision::Accepted).unwrap();
    // Neither may it leave the episode.
    let far = r.reshape(ids[0], cut(1000, 1400, 100), apart(-990), false);
    assert_eq!(far, Err(ReviewError::Cut(CutError::BeforeStart)));
}

#[test]
fn t7_silencing_someone_leaves_everyone_else_and_the_time_alone() {
    let (mut r, ids) = review(&[cut(1000, 1400, 100), cut(3000, 3400, 100)]);
    r.reshape(ids[0], cut(1000, 1400, 100), [].into(), true)
        .unwrap();
    r.decide(ids[0], Decision::Accepted).unwrap();
    let edit = r.edit().unwrap();
    let part = |start, end, source| (Span::new(start, end), source);
    assert_eq!(edit.time().removed(), 0);
    assert_eq!(plays("B", &edit), [part(0, LENGTH, 0)]);
    assert_eq!(
        plays("A", &edit),
        [part(0, 1050, 0), part(1350, LENGTH, 1350)]
    );
    r.decide(ids[1], Decision::Accepted).unwrap();
    let edit = r.edit().unwrap();
    for track in ["A", "B"] {
        assert_eq!(plays(track, &edit).last().unwrap().0.end, LENGTH - 400);
    }
    // Both sides would be heard at once.
    let long = r.reshape(ids[0], cut(1000, 1400, 401), [].into(), true);
    assert_eq!(long, Err(ReviewError::Cut(CutError::LongFade)));
}

#[test]
fn t7_a_pause_has_nobody_to_silence() {
    let mut r = Review::new(LENGTH);
    let pause = Proposal {
        kind: Kind::Pause,
        speaker: None,
        ..proposal(cut(1000, 1400, 100))
    };
    r.propose(vec![pause]).unwrap();
    let id = r.suggestions()[0].id();
    let silent = r.reshape(id, cut(1000, 1400, 100), [].into(), true);
    assert_eq!(silent, Err(ReviewError::Nobody));
}

fn noise(cut: Cut, traits: Traits) -> Proposal {
    Proposal {
        kind: Kind::Noise,
        quiet: true,
        gap: Span::new(cut.cut_out, cut.cut_in),
        traits: Some(traits),
        ..proposal(cut)
    }
}

const CREAK: Traits = Traits {
    seconds: 0.5,
    loudness: -15.0,
    sudden: 12.0,
    apart: 4.0,
    voiced: 0.1,
    bright: 1500.0,
};

const LAUGH: Traits = Traits {
    seconds: 1.2,
    loudness: -8.0,
    sudden: 8.0,
    apart: 1.5,
    voiced: 0.8,
    bright: 900.0,
};

proptest! {
    #[test]
    fn n4_a_silence_may_meet_any_cut_and_everyone_stays_in_step(
        cuts in cut_lists(), silences in prop::collection::vec((100..90_000i64, 1..6000i64, 0..600i64), 0..6),
    ) {
        let mut removals: Vec<Removal> = cuts.as_slice().iter().map(|c| Removal::from(*c)).collect();
        for (from, length, fade) in &silences {
            let silence = cut(*from + fade, from + fade + length.max(fade), *fade);
            let mut removal = Removal::from(silence);
            removal.quiet = vec!["Ann".into()];
            removal.check(LENGTH).unwrap();
            prop_assert!(!removals.iter().any(|r| r.clashes(&removal) || removal.clashes(r)));
            removals.push(removal);
        }
        let edit = Edit::new(&removals).unwrap();
        prop_assert_eq!(edit.time(), &cuts);
        let (ann, ben) = (plays("Ann", &edit), plays("Ben", &edit));
        // Whatever Ann still plays, Ben plays at that same moment.
        for (at, source) in &ann {
            for t in [at.start, at.start + at.len() / 2, at.end - 1] {
                let moment = source + t - at.start;
                let there = ben.iter().any(|(b, s)| (b.start..b.end).contains(&t) && s + t - b.start == moment);
                // A fade may start a little before Ben's does.
                let near = ben.iter().any(|(b, s)| s - b.start == source - at.start);
                prop_assert!(there || near, "{moment} at {t}: {ann:?} {ben:?}");
            }
            // And none of what is silenced.
            let kept = Span::new(*source, source + at.len());
            for r in removals.iter().filter(|r| !r.quiet.is_empty()) {
                let inner = Span::new(r.cut.incoming().start.min(r.cut.outgoing().end), r.cut.incoming().start.max(r.cut.outgoing().end));
                prop_assert!(inner.is_empty() || !kept.overlaps(inner), "{kept:?} {inner:?}");
            }
        }
    }
}

#[test]
fn n4_a_silence_and_a_cut_become_one() {
    let shorter = Removal::from(cut(1000, 1400, 100));
    let mut silence = Removal::from(cut(1200, 2000, 100));
    silence.quiet = vec!["Ann".into()];
    let edit = Edit::new(&[silence, shorter]).unwrap();
    let part = |start, end, source| (Span::new(start, end), source);
    assert_eq!(
        plays("Ann", &edit),
        [part(0, 1050, 0), part(1550, LENGTH - 400, 1950)]
    );
    assert_eq!(
        plays("Ben", &edit),
        [part(0, 1050, 0), part(950, LENGTH - 400, 1350)]
    );
}

#[test]
fn n2_a_noise_only_goes_from_its_own_track() {
    let mut r = Review::new(LENGTH);
    let place = cut(1000, 1400, 100);
    r.propose(vec![noise(place, CREAK), proposal(place)])
        .unwrap();
    let ids: Vec<_> = r.suggestions().iter().map(Suggestion::id).collect();
    assert_eq!(
        r.reshape(ids[0], place, [].into(), false),
        Err(ReviewError::OwnTrack)
    );
    // An answer about one says nothing about the other.
    r.decide(ids[1], Decision::Rejected).unwrap();
    r.propose(vec![noise(place, CREAK), proposal(place)])
        .unwrap();
    let kinds: Vec<_> = r
        .suggestions()
        .iter()
        .map(|s| (s.proposal().kind, s.decision()))
        .collect();
    assert_eq!(kinds.len(), 2);
    assert!(kinds.contains(&(Kind::Noise, Decision::Open)));
}

#[test]
fn n3_noises_are_learned_apart_from_cuts() {
    let place = cut(1000, 1400, 100);
    let (creak, laugh, um) = (noise(place, CREAK), noise(place, LAUGH), proposal(place));
    let mut taste = Taste::default();
    assert!(taste.score(&creak) > 0.6, "{}", taste.score(&creak));
    assert!(taste.score(&laugh) < 0.4, "{}", taste.score(&laugh));
    let before = taste.score(&um);
    for _ in 0..10 {
        taste.learn(&creak, false);
    }
    assert!(taste.score(&creak) < 0.35, "{}", taste.score(&creak));
    assert_eq!(taste.score(&um), before);
    // And someone who wants no laughs either gets there too.
    let mut taste = Taste::default();
    for _ in 0..10 {
        taste.learn(&laugh, true);
    }
    assert!(taste.score(&laugh) > 0.7, "{}", taste.score(&laugh));
    let next = taste.carried_over();
    assert!(next.score(&laugh) > 0.5);
}
