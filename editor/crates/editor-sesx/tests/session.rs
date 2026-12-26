//! Sessions made up by [`Made`], in the structure Audition writes (docs/sesx.md), then read back
//! with a reader of the tests' own that shares nothing with the code under test but the parser.

use editor_core::{Cut, CutList, EdgeStyle, Edit, Own, Recording, Removal};
use editor_sesx::{Session, SesxError, write_beside};
use proptest::prelude::*;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

#[derive(Debug, Clone, Default)]
struct MadeClip {
    start: i64,
    length: i64,
    source: i64,
    fade_in: i64,
    fade_out: i64,
    head: Option<i64>,
    tail: Option<i64>,
    keyframes: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
struct Made {
    tracks: Vec<(&'static str, Vec<MadeClip>)>,
    /// Pairs of track index and clip id.
    group: Vec<(usize, i64)>,
    /// The marker list's frame rate, and each marker's start and length.
    markers: Option<(u32, Vec<(i64, i64)>)>,
    on_track: &'static str,
    on_clip: &'static str,
    on_file: &'static str,
}

const LENGTH: i64 = 1_000_000;

impl Made {
    fn text(&self) -> String {
        let mut guid = 0;
        let mut guid = move || {
            guid += 1;
            format!("00000000-0000-4000-8000-{guid:012}")
        };
        let mut t = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<!DOCTYPE sesx>\n\
             <sesx version=\"1.9\">\n\n  <session appVersion=\"27.0\" duration=\"{LENGTH}\" sampleRate=\"48000\">\n    <tracks>\n"
        );
        for (i, (name, clips)) in self.tracks.iter().enumerate() {
            write!(t, "      <audioTrack id=\"{}\" index=\"{i}\">\n        <trackParameters>\n          <name>{name}</name>\n        </trackParameters>\n        <trackAudioParameters>\n          <component componentGuid=\"{}\" id=\"trackFader\">{}</component>\n        </trackAudioParameters>\n", 10001 + i, guid(), self.on_track).unwrap();
            for (id, c) in clips.iter().enumerate() {
                let link = |l: Option<i64>| l.unwrap_or(-1);
                let effect = guid();
                writeln!(t, "        <audioClip crossFadeHeadClipID=\"{}\" crossFadeTailClipID=\"{}\" endPoint=\"{}\" fileID=\"{i}\" id=\"{id}\" lockedInTime=\"false\" looped=\"false\" name=\"a &amp; b\" sourceInPoint=\"{}\" sourceOutPoint=\"{}\" startPoint=\"{}\" zOrder=\"{id}\"{}>", link(c.head), link(c.tail), c.start + c.length, c.source, c.source + c.length, c.start, self.on_clip).unwrap();
                write!(t, "          <properties><property key=\"k\" value=\"{{&quot;fx&quot;:&quot;{effect}&quot;}}\"/></properties>\n          <component componentGuid=\"{effect}\" id=\"clipGain\">\n            <parameter index=\"0\">\n").unwrap();
                for at in &c.keyframes {
                    writeln!(
                        t,
                        "              <parameterKeyframe sampleOffset=\"{at}\" value=\"0.65\"/>"
                    )
                    .unwrap();
                }
                write!(t, "            </parameter>\n          </component>\n          <fadeIn endPoint=\"{}\" shape=\"7\" startPoint=\"0\" type=\"log\"/>\n          <fadeOut endPoint=\"{}\" shape=\"8\" startPoint=\"{}\" type=\"log\"/>\n        </audioClip>\n", c.fade_in, c.length, c.length - c.fade_out).unwrap();
            }
            t.push_str("      </audioTrack>\n");
        }
        t.push_str("      <masterTrack id=\"10000\"><trackParameters><name>Master</name></trackParameters></masterTrack>\n    </tracks>\n");
        if let Some((rate, markers)) = &self.markers {
            write!(t, "    <xmpMetadata><![CDATA[<?xpacket begin=\"\u{feff}\" id=\"W5M0\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:xmpDM=\"http://ns.adobe.com/xmp/1.0/DynamicMedia/\"><xmpDM:Tracks><rdf:Bag><rdf:li rdf:parseType=\"Resource\"><xmpDM:trackType>Cue</xmpDM:trackType><xmpDM:frameRate>f{rate}</xmpDM:frameRate>").unwrap();
            if !markers.is_empty() {
                t.push_str("<xmpDM:markers><rdf:Seq>");
                for (at, length) in markers {
                    write!(t, "<rdf:li rdf:parseType=\"Resource\"><xmpDM:startTime>{at}</xmpDM:startTime><xmpDM:duration>{length}</xmpDM:duration><xmpDM:name>mine</xmpDM:name></rdf:li>").unwrap();
                }
                t.push_str("</rdf:Seq></xmpDM:markers>");
            }
            t.push_str("</rdf:li></rdf:Bag></xmpDM:Tracks></rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>]]></xmpMetadata>\n");
        }
        t.push_str("    <clipGroups>\n      <clipGroup id=\"0\">\n        <name>Group 1</name>\n");
        for (track, clip) in &self.group {
            writeln!(
                t,
                "        <item clipID=\"{clip}\" trackID=\"{}\"/>",
                10001 + track
            )
            .unwrap();
        }
        t.push_str("      </clipGroup>\n    </clipGroups>\n  </session>\n\n  <files>\n");
        for i in 0..self.tracks.len() {
            writeln!(t, "    <file absolutePath=\"C:\\Example\\{i}.wav\" id=\"{i}\" importerPrivateSettings=\"Channels:0:1;SampleRate:0:48000;\" relativePath=\"{i}.wav\"{}/>", self.on_file).unwrap();
        }
        t.push_str("  </files>\n</sesx>\n");
        t
    }
}

fn clip(start: i64, length: i64, source: i64) -> MadeClip {
    MadeClip {
        start,
        length,
        source,
        ..MadeClip::default()
    }
}

fn cut(cut_out: i64, cut_in: i64, fade: i64) -> Cut {
    Cut {
        cut_out,
        cut_in,
        fade,
        longer: editor_core::Longer::default(),
    }
}

fn session(text: &str) -> Result<Session, SesxError> {
    Session::parse(text, |name| name == "Music")
}

fn cut_text(made: &Made, cuts: &[Cut]) -> Result<String, SesxError> {
    session(&made.text())?.cut(&CutList::new(cuts.iter().copied()).unwrap().into(), &[])
}

fn xml(text: &str) -> Document<'_> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap()
}

fn all<'a, 'i>(doc: &'a Document<'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    doc.descendants().filter(move |n| n.has_tag_name(name))
}

fn int(node: Node, name: &str) -> i64 {
    node.attribute(name).unwrap().parse().unwrap()
}

/// Every rule a written session must keep, whatever was cut.
fn check_consistent(text: &str) {
    let doc = xml(text);
    let mut guids = BTreeSet::new();
    for node in doc
        .descendants()
        .filter_map(|n| n.attribute("componentGuid"))
    {
        assert!(guids.insert(node), "component id {node} is used twice");
    }
    let mut every_clip = BTreeSet::new();
    for track in all(&doc, "audioTrack") {
        let clips: BTreeMap<i64, Node> = track
            .children()
            .filter(|n| n.has_tag_name("audioClip"))
            .map(|n| (int(n, "id"), n))
            .collect();
        let count = track
            .children()
            .filter(|n| n.has_tag_name("audioClip"))
            .count();
        assert_eq!(clips.len(), count, "clip ids are unique in a track");
        let layers: BTreeSet<_> = clips.values().map(|c| int(*c, "zOrder")).collect();
        assert_eq!(layers.len(), count, "layers are unique in a track");
        for (id, c) in &clips {
            every_clip.insert((int(track, "id"), *id));
            let length = int(*c, "endPoint") - int(*c, "startPoint");
            assert!(length > 0);
            assert_eq!(length, int(*c, "sourceOutPoint") - int(*c, "sourceInPoint"));
            let fade = |name| c.children().find(|n| n.has_tag_name(name)).unwrap();
            let (fade_in, fade_out) = (fade("fadeIn"), fade("fadeOut"));
            assert_eq!(int(fade_in, "startPoint"), 0);
            assert_eq!(int(fade_out, "endPoint"), length);
            assert!(int(fade_in, "endPoint") <= length && int(fade_out, "startPoint") >= 0);
            let effect = c
                .descendants()
                .find_map(|n| n.attribute("componentGuid"))
                .unwrap();
            let named = c
                .descendants()
                .find(|n| n.has_tag_name("property"))
                .unwrap();
            assert!(
                named.attribute("value").unwrap().contains(effect),
                "ducking names its own effect"
            );
            let tail = int(*c, "crossFadeTailClipID");
            if tail >= 0 {
                let next = clips[&tail];
                assert_eq!(int(next, "crossFadeHeadClipID"), *id, "links go both ways");
                let overlap = int(*c, "endPoint") - int(next, "startPoint");
                assert_eq!(length - int(fade_out, "startPoint"), overlap);
                assert!(int(next, "zOrder") > int(*c, "zOrder"));
            }
            let head = int(*c, "crossFadeHeadClipID");
            assert!(head < 0 || int(clips[&head], "crossFadeTailClipID") == *id);
        }
    }
    for item in all(&doc, "item") {
        assert!(every_clip.contains(&(int(item, "trackID"), int(item, "clipID"))));
    }
}

/// Which source sample of which file plays at each moment on a track, leaving out fades.
fn playing(text: &str, track: usize, every: i64) -> BTreeMap<i64, i64> {
    let doc = xml(text);
    let track = all(&doc, "audioTrack").nth(track).unwrap();
    let mut out = BTreeMap::new();
    for c in track.children().filter(|n| n.has_tag_name("audioClip")) {
        let fade = |name| c.children().find(|n| n.has_tag_name(name)).unwrap();
        let start = int(c, "startPoint");
        let from = int(fade("fadeIn"), "endPoint");
        let to = int(fade("fadeOut"), "startPoint");
        // Going by source sample picks the same ones before and after a cut.
        let source = int(c, "sourceInPoint");
        let first = (source + from + every - 1) / every * every;
        for sample in (first..source + to).step_by(every as usize) {
            out.insert(start + sample - source, sample);
        }
    }
    out
}

fn two_voices_and_music() -> Made {
    Made {
        tracks: vec![
            (
                "Ann",
                vec![clip(1000, 600_000, 5000), clip(650_000, 300_000, 700_000)],
            ),
            ("Bob", vec![clip(0, 950_000, 77)]),
            (
                "Music",
                vec![MadeClip {
                    keyframes: vec![100, 90_000],
                    fade_out: 5000,
                    ..clip(0, 200_000, 96_000)
                }],
            ),
        ],
        group: vec![(0, 0), (1, 0), (2, 0)],
        markers: Some((48_000, vec![(50_000, 0), (150_000, 200_000), (640_000, 0)])),
        ..Made::default()
    }
}

#[test]
fn i1_no_cuts_changes_nothing_at_all() {
    let text = two_voices_and_music().text();
    assert_eq!(
        session(&text).unwrap().cut(&Edit::default(), &[]).unwrap(),
        text
    );
}

#[test]
fn t2_t3_a_cut_moves_everything_together_and_leaves_music_whole() {
    let made = two_voices_and_music();
    let before = made.text();
    let after = cut_text(
        &made,
        &[cut(100_000, 120_000, 1001), cut(400_000, 450_000, 0)],
    )
    .unwrap();
    check_consistent(&after);
    let cuts = CutList::new([cut(100_000, 120_000, 1001), cut(400_000, 450_000, 0)]).unwrap();
    for track in 0..2 {
        let (was, is) = (playing(&before, track, 97), playing(&after, track, 97));
        for (at, source) in &was {
            if !cuts
                .as_slice()
                .iter()
                .any(|c| (c.reach().start..c.reach().end).contains(at))
            {
                assert_eq!(
                    is.get(&cuts.map(*at)),
                    Some(source),
                    "track {track}, sample {at}"
                );
            }
        }
        assert!(is.len() > 7000);
    }
    let doc = xml(&after);
    assert_eq!(
        int(all(&doc, "session").next().unwrap(), "duration"),
        LENGTH - 70_000
    );
    // The music clip is the same text, to the byte.
    let music = |text: &str| {
        let doc = xml(text);
        let track = all(&doc, "audioTrack").nth(2).unwrap();
        text[track.range()].to_owned()
    };
    assert_eq!(music(&after), music(&before));
}

#[test]
fn t6_t7_a_cut_falls_elsewhere_on_one_track_and_a_silence_stays_on_its_own() {
    let made = two_voices_and_music();
    let before = made.text();
    let apart = Removal {
        own: [(
            "Bob".to_owned(),
            Own {
                by: 30_000,
                fade: 4000,
                longer: editor_core::Longer::default(),
            },
        )]
        .into(),
        ..cut(100_000, 120_000, 1000).into()
    };
    let silence = Removal {
        quiet: vec!["Ann".into()],
        ..cut(300_000, 310_000, 500).into()
    };
    let edit = Edit::new(&[apart, silence]).unwrap();
    let after = session(&before).unwrap().cut(&edit, &[]).unwrap();
    check_consistent(&after);
    let pieces = |track: usize| -> Vec<(i64, i64)> {
        let doc = xml(&after);
        let track = all(&doc, "audioTrack").nth(track).unwrap();
        let clips = track.children().filter(|n| n.has_tag_name("audioClip"));
        clips
            .map(|c| (int(c, "startPoint"), int(c, "endPoint")))
            .collect()
    };
    assert_eq!(
        pieces(0),
        [
            (1000, 100_500),
            (99_500, 280_250),
            (289_750, 581_000),
            (630_000, 930_000)
        ]
    );
    assert_eq!(pieces(1), [(0, 132_000), (128_000, 930_000)]);
    // From the later of the two joins on, both are where the shared time says.
    for track in 0..2 {
        let (was, is) = (playing(&before, track, 97), playing(&after, track, 97));
        for (at, source) in was.iter().filter(|(at, _)| **at > 310_250) {
            assert_eq!(is.get(&(at - 20_000)), Some(source));
        }
    }
    let doc = xml(&after);
    let duration = int(all(&doc, "session").next().unwrap(), "duration");
    assert_eq!(duration, LENGTH - 20_000);
}

#[test]
fn t9_a_longer_fade_on_one_side_leaves_the_crossfade_linked() {
    let made = two_voices_and_music();
    let uneven = Cut {
        longer: editor_core::Longer { out: 0, into: 7000 },
        ..cut(100_000, 120_000, 1000)
    };
    let (even, uneven) = (
        cut_text(&made, &[cut(100_000, 120_000, 1000)]).unwrap(),
        cut_text(&made, &[uneven]).unwrap(),
    );
    check_consistent(&uneven);
    let fades = |text: &str| -> Vec<(i64, i64, i64)> {
        let doc = xml(text);
        let bob = all(&doc, "audioTrack").nth(1).unwrap();
        let clips = bob.children().filter(|n| n.has_tag_name("audioClip"));
        let long = |clip: roxmltree::Node, name: &str| {
            let fade = clip.children().find(|n| n.has_tag_name(name));
            fade.map_or(0, |fade| int(fade, "endPoint") - int(fade, "startPoint"))
        };
        clips
            .map(|c| (int(c, "startPoint"), long(c, "fadeIn"), long(c, "fadeOut")))
            .collect()
    };
    let (even, uneven) = (fades(&even), fades(&uneven));
    assert_eq!(even[0], uneven[0]);
    assert_eq!((even[1].0, even[1].1 + 7000), (uneven[1].0, uneven[1].1));
}

#[test]
fn split_pieces_link_join_the_group_and_keep_their_keyframes() {
    let mut made = two_voices_and_music();
    made.tracks[1].1[0].keyframes = vec![500, 600_000];
    let after = cut_text(&made, &[cut(100_000, 120_000, 1000)]).unwrap();
    let doc = xml(&after);
    let bob = all(&doc, "audioTrack").nth(1).unwrap();
    let pieces: Vec<_> = bob
        .children()
        .filter(|n| n.has_tag_name("audioClip"))
        .collect();
    assert_eq!(pieces.len(), 2);
    assert_eq!(
        int(pieces[0], "id"),
        0,
        "the first piece keeps the clip's id"
    );
    assert_eq!(int(pieces[0], "crossFadeTailClipID"), int(pieces[1], "id"));
    assert_eq!(
        int(pieces[0], "endPoint") - int(pieces[1], "startPoint"),
        1000
    );
    for piece in &pieces {
        // Keyframes count from the start of the file, so they stay as they are.
        let keys: Vec<_> = piece
            .descendants()
            .filter(|n| n.has_tag_name("parameterKeyframe"))
            .map(|n| int(n, "sampleOffset"))
            .collect();
        assert_eq!(keys, [500, 600_000]);
    }
    let grouped = all(&doc, "item")
        .filter(|n| int(*n, "trackID") == 10002)
        .count();
    assert_eq!(grouped, 2);
}

#[test]
fn an_existing_crossfade_survives_cuts_on_both_sides() {
    let made = Made {
        tracks: vec![(
            "Ann",
            vec![
                MadeClip {
                    fade_out: 2000,
                    tail: Some(1),
                    ..clip(0, 100_000, 0)
                },
                MadeClip {
                    fade_in: 2000,
                    head: Some(0),
                    ..clip(98_000, 100_000, 300_000)
                },
            ],
        )],
        ..Made::default()
    };
    let after = cut_text(
        &made,
        &[cut(50_000, 60_000, 500), cut(150_000, 160_000, 500)],
    )
    .unwrap();
    check_consistent(&after);
    let doc = xml(&after);
    let links = all(&doc, "audioClip")
        .filter(|c| int(*c, "crossFadeTailClipID") >= 0)
        .count();
    assert_eq!(links, 3, "two new joins and the old crossfade");
    let shapes: Vec<_> = all(&doc, "fadeOut").map(|f| int(f, "shape")).collect();
    assert_eq!(shapes, [19, 8, 19, 8], "the old fade keeps its own shape");

    // Cuts that leave from the middle of it, come back in the middle of it, or both.
    for through in [
        cut(98_500, 110_000, 800),
        cut(90_000, 99_000, 800),
        cut(98_600, 99_400, 400),
        cut(97_000, 99_000, 0),
    ] {
        check_consistent(&cut_text(&made, &[through]).unwrap());
    }
}

#[test]
fn a_cut_over_the_gap_between_clips_joins_the_two() {
    let made = Made {
        tracks: vec![(
            "Ann",
            vec![
                clip(0, 100_000, 0),
                clip(105_000, 100_000, 300_000),
                clip(101_000, 1000, 7),
            ],
        )],
        group: vec![(0, 0), (0, 2)],
        ..Made::default()
    };
    let after = cut_text(&made, &[cut(90_000, 110_000, 1000)]).unwrap();
    check_consistent(&after);
    let doc = xml(&after);
    let ids: Vec<_> = all(&doc, "audioClip")
        .map(|c| (int(c, "id"), int(c, "crossFadeTailClipID")))
        .collect();
    assert_eq!(
        ids,
        [(0, 1), (1, -1)],
        "the short clip inside the cut is gone"
    );
    assert_eq!(
        all(&doc, "item").count(),
        1,
        "and so is its place in the group"
    );
}

#[test]
fn a_link_to_a_clip_whose_end_was_cut_off_is_dropped() {
    let made = Made {
        tracks: vec![(
            "Ann",
            vec![
                MadeClip {
                    tail: Some(1),
                    ..clip(0, 100_000, 0)
                },
                MadeClip {
                    head: Some(0),
                    ..clip(105_000, 100_000, 300_000)
                },
            ],
        )],
        ..Made::default()
    };
    let after = cut_text(&made, &[cut(90_000, 102_000, 1000)]).unwrap();
    let doc = xml(&after);
    for clip in all(&doc, "audioClip") {
        assert_eq!(int(clip, "crossFadeHeadClipID"), -1);
        assert_eq!(int(clip, "crossFadeTailClipID"), -1);
    }
}

/// Marker start, length and name, in the list's own units.
fn markers(text: &str) -> (String, Vec<(i64, Option<i64>, String)>) {
    let doc = xml(text);
    let packet = all(&doc, "xmpMetadata").next().unwrap().text().unwrap();
    let xmp = xml(packet);
    let get = |n: Node, name: &str| {
        n.children()
            .find(|c| c.tag_name().name() == name)
            .and_then(|c| c.text())
            .map(str::to_owned)
    };
    let rate = xmp
        .descendants()
        .find(|n| n.tag_name().name() == "frameRate")
        .unwrap()
        .text()
        .unwrap()
        .to_owned();
    let found = xmp
        .descendants()
        .filter_map(|n| {
            Some((
                get(n, "startTime")?.parse().unwrap(),
                get(n, "duration").map(|d| d.parse().unwrap()),
                get(n, "name")?,
            ))
        })
        .collect();
    (rate, found)
}

#[test]
fn d3_markers_move_with_the_cuts_and_new_ones_are_added() {
    let made = two_voices_and_music();
    let cuts = CutList::new([cut(100_000, 120_000, 0), cut(300_000, 310_000, 0)]).unwrap();
    let text = session(&made.text())
        .unwrap()
        .cut(&cuts.clone().into(), &[(100_000, "x < y & ]]> z")])
        .unwrap();
    let mine = |at, length| (at, Some(length), "mine".to_owned());
    assert_eq!(
        markers(&text).1,
        [
            mine(50_000, 0),
            (100_000, None, "x < y & ]]> z".into()),
            mine(130_000, 190_000),
            mine(610_000, 0)
        ]
    );
}

#[test]
fn markers_follow_the_rate_their_list_declares() {
    let mut made = two_voices_and_music();
    made.markers = Some((44_100, vec![(441_000, 44_100)]));
    let cuts = CutList::new([cut(48_000, 96_000, 0)]).unwrap();
    let text = session(&made.text())
        .unwrap()
        .cut(&cuts.clone().into(), &[(480_000, "new")])
        .unwrap();
    assert_eq!(
        markers(&text),
        (
            "f44100".into(),
            vec![
                (396_900, Some(44_100), "mine".into()),
                (441_000, None, "new".into())
            ]
        )
    );

    // Nothing to keep in step with: the list takes the session's own rate.
    made.markers = Some((44_100, vec![]));
    let text = session(&made.text())
        .unwrap()
        .cut(&cuts.clone().into(), &[(480_000, "new")])
        .unwrap();
    assert_eq!(
        markers(&text),
        ("f48000".into(), vec![(480_000, None, "new".into())])
    );

    made.markers = None;
    let session = session(&made.text()).unwrap();
    assert!(session.cut(&cuts.clone().into(), &[]).is_ok());
    assert!(
        session.cut(&cuts.clone().into(), &[(1, "new")]).is_err(),
        "never dropped quietly"
    );
}

#[test]
fn new_markers_go_in_time_order_among_the_ones_already_there() {
    let made = two_voices_and_music();
    let new = [
        (700_000, "d"),
        (70_000, "b2"),
        (60_000, "b"),
        (200_000, "c"),
        (10_000, "a"),
    ];
    let text = session(&made.text())
        .unwrap()
        .cut(&Edit::default(), &new)
        .unwrap();
    let times: Vec<_> = markers(&text).1.into_iter().map(|(at, ..)| at).collect();
    assert!(times.len() > new.len(), "some were there before");
    assert!(times.is_sorted(), "{times:?}");
}

#[test]
fn a_clip_that_ends_inside_a_fade_is_linked_over_what_is_left() {
    let made = Made {
        tracks: vec![(
            "Ann",
            vec![clip(0, 100_500, 0), clip(105_000, 100_000, 300_000)],
        )],
        ..Made::default()
    };
    // Fades over 99,500..101,500, which the first clip leaves halfway.
    let after = cut_text(&made, &[cut(100_500, 120_000, 2000)]).unwrap();
    check_consistent(&after);
    let doc = xml(&after);
    let clips: Vec<_> = all(&doc, "audioClip").collect();
    assert_eq!(clips.len(), 2);
    assert_eq!(
        int(clips[0], "endPoint") - int(clips[1], "startPoint"),
        1000
    );
}

#[test]
fn a_clip_one_sample_off_is_rounding_not_stretching() {
    let made = Made {
        tracks: vec![("Ann", vec![clip(50_000, 100_000, 7)])],
        ..Made::default()
    };
    let text = made
        .text()
        .replace("sourceOutPoint=\"100007\"", "sourceOutPoint=\"100008\"");
    assert_ne!(text, made.text());
    let cuts = CutList::new([cut(10_000, 20_000, 0)]).unwrap();
    let moved = session(&text)
        .unwrap()
        .cut(&cuts.clone().into(), &[])
        .unwrap();
    assert!(
        moved.contains("sourceOutPoint=\"100008\""),
        "left as it was"
    );
}

#[test]
fn what_is_not_understood_is_refused() {
    let base = two_voices_and_music();
    let refused = |made: Made| {
        cut_text(&made, &[cut(100_000, 120_000, 0)])
            .unwrap_err()
            .to_string()
    };
    let on_track = "<parameterKeyframe sampleOffset=\"5\" value=\"1\"/>";
    assert!(
        refused(Made {
            on_track,
            ..base.clone()
        })
        .contains("automation")
    );

    for (from, to, says) in [
        ("looped=\"false\"", "looped=\"true\"", "looped"),
        ("lockedInTime=\"false\"", "lockedInTime=\"true\"", "locked"),
        ("sourceOutPoint=\"", "sourceOutPoint=\"1", "stretched"),
        ("SampleRate:0:48000", "SampleRate:0:44100", "sample rate"),
        ("zOrder", "zorder", "zOrder"),
    ] {
        let text = base.text().replace(from, to);
        assert_ne!(text, base.text());
        let cuts = CutList::new([cut(100_000, 120_000, 0)]).unwrap();
        let error = session(&text)
            .and_then(|s| s.cut(&cuts.clone().into(), &[]))
            .unwrap_err()
            .to_string();
        assert!(error.contains(says), "{error}");
    }
}

#[test]
fn i3_a_cut_copy_goes_beside_the_original_and_overwrites_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("show.sesx");
    std::fs::write(&original, "mine").unwrap();
    let new = dir.path().join("show - cut.sesx");
    write_beside(&original, &new, "cut").unwrap();
    assert!(write_beside(&original, &new, "again").is_err());
    assert!(write_beside(&original, &original, "again").is_err());
    let elsewhere = tempfile::tempdir().unwrap();
    let elsewhere = elsewhere.path().join("x.sesx");
    assert!(matches!(
        write_beside(&original, &elsewhere, "cut"),
        Err(SesxError::OtherFolder)
    ));
    assert_eq!(std::fs::read_to_string(&original).unwrap(), "mine");
    assert_eq!(std::fs::read_to_string(&new).unwrap(), "cut");
}

/// Clips laid end to end, with gaps between them or fading into each other as Audition has it, and
/// some that fade on their own.
fn a_track(name: &'static str) -> impl Strategy<Value = (&'static str, Vec<MadeClip>)> {
    let part = (-20_000..40_000i64, 1..200_000i64, 0..100_000i64, 0..9000i64);
    prop::collection::vec(part, 1..5).prop_map(move |parts| {
        let mut clips: Vec<MadeClip> = Vec::new();
        for (index, (gap, length, source, alone)) in parts.into_iter().enumerate() {
            let last = clips.last().map_or(0, |c| c.start + c.length);
            // What the one before has left to fade over, and at most half of this one.
            let room = clips.last().map_or(0, |c| c.length - c.fade_in);
            let overlap = (-gap).clamp(0, room.min(length / 2));
            let mut made = clip(last + gap.max(0) - overlap, length, source);
            if overlap > 0 {
                let before = clips.last_mut().unwrap();
                (before.fade_out, before.tail) = (overlap, Some(index as i64));
                (made.fade_in, made.head) = (overlap, Some(index as i64 - 1));
            } else {
                made.fade_in = alone.min(length / 2);
            }
            clips.push(made);
        }
        (name, clips)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn any_session_stays_consistent_under_any_cuts(
        ann in a_track("Ann"), bob in a_track("Bob"), music in a_track("Music"),
        parts in prop::collection::vec((0..60_000i64, 1..50_000i64, 0..5000i64), 1..8),
    ) {
        let group = vec![(0, 0), (1, 0), (2, 0)];
        let made = Made { tracks: vec![ann, bob, music], group, ..Made::default() };
        let mut at = 0;
        let cuts: Vec<Cut> = parts.into_iter().map(|(gap, removed, fade)| {
            let c = cut(at + gap + fade / 2, at + gap + fade / 2 + removed, fade);
            at = c.reach().end;
            c
        }).collect();
        let before = made.text();
        let after = cut_text(&made, &cuts).unwrap();
        check_consistent(&after);
        let cuts = CutList::new(cuts).unwrap();
        for track in 0..2 {
            let (was, is) = (playing(&before, track, 997), playing(&after, track, 997));
            for (at, source) in was {
                if !cuts.as_slice().iter().any(|c| (c.reach().start..c.reach().end).contains(&at)) {
                    prop_assert_eq!(is.get(&cuts.map(at)), Some(&source));
                }
            }
        }
    }
}

#[test]
fn stale_fade_points_past_the_end_of_a_clip_are_no_fade() {
    let made = Made {
        tracks: vec![("Ann", vec![clip(0, 100_000, 0)])],
        ..Made::default()
    };
    let text = made.text();
    let from = text.find("<fadeOut").unwrap();
    let to = from + text[from..].find('>').unwrap();
    let mut fade = text[from..to].to_owned();
    for (point, stale) in [("startPoint", "9000000"), ("endPoint", "9011025")] {
        let at = fade.find(point).unwrap() + point.len() + 2;
        let end = at + fade[at..].find('"').unwrap();
        fade.replace_range(at..end, stale);
    }
    let session = session(&format!("{}{fade}{}", &text[..from], &text[to..])).unwrap();
    // A cut close to the end would shorten the fade if the clip were fading there.
    let cuts = CutList::new([cut(97_000, 98_000, 1000)]).unwrap();
    check_consistent(&session.cut(&cuts.clone().into(), &[]).unwrap());
}

#[test]
fn j4_clips_reach_further_out_and_fade_in_the_shape_they_had() {
    let made = Made {
        tracks: vec![
            (
                "Ann",
                vec![
                    clip(100_000, 50_000, 60_000),
                    clip(200_000, 50_000, 160_000),
                ],
            ),
            ("Music", vec![clip(100_000, 50_000, 60_000)]),
        ],
        ..Made::default()
    };
    let text = made.text();
    let mut session = session(&text).unwrap();
    let style = EdgeStyle {
        extend: 0.5,
        fade: 0.25,
    };
    let cuts = CutList::new([cut(260_000, 300_000, 4_000)]).unwrap();
    let ann = Recording {
        length: 1_000_000,
        sounds: vec![],
    };
    let recordings = [(r"C:\Example\0.wav".to_owned(), ann)].into();
    session.soften(&style, &cuts.clone().into(), &recordings);
    let cut = session.cut(&cuts.clone().into(), &[]).unwrap();
    check_consistent(&cut);
    let doc = xml(&cut);
    let clips: Vec<Node> = all(&doc, "audioClip").collect();
    let place =
        |c: Node| ["startPoint", "endPoint", "sourceInPoint", "sourceOutPoint"].map(|n| int(c, n));
    assert_eq!(place(clips[0]), [76_000, 174_000, 36_000, 134_000]);
    // The cut is only 8000 samples past the second clip.
    assert_eq!(place(clips[1]), [176_000, 258_000, 136_000, 218_000]);
    assert_eq!(place(clips[2]), [100_000, 150_000, 60_000, 110_000]);
    let fade = |c: Node, which: &'static str| {
        let fade = c.children().find(|n| n.has_tag_name(which)).unwrap();
        ["startPoint", "endPoint", "shape"].map(|n| int(fade, n))
    };
    assert_eq!(fade(clips[0], "fadeIn"), [0, 12_000, 7]);
    assert_eq!(fade(clips[0], "fadeOut"), [86_000, 98_000, 8]);
    assert_eq!(fade(clips[1], "fadeOut"), [74_000, 82_000, 8]);
}
