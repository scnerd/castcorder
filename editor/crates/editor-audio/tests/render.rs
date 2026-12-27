//! Real files in a temporary folder. The audio is made up.

use editor_audio::{AudioError, Placed, Source, Track, copy_with_markers, render};
use editor_core::{ClipKind, Cut, CutList, Edit, Span};
use hound::{SampleFormat, WavSpec, WavWriter};
use std::path::{Path, PathBuf};

const RATE: u32 = 8000;
const FRAMES: i64 = 200_000;

fn spec(bits: u16, channels: u16) -> WavSpec {
    WavSpec {
        channels,
        sample_rate: RATE,
        bits_per_sample: bits,
        sample_format: if bits == 32 {
            SampleFormat::Float
        } else {
            SampleFormat::Int
        },
    }
}

/// Noise that fills the whole range, so any lost bit shows.
fn noise(seed: u64) -> impl FnMut() -> i32 {
    let mut state = seed | 1;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as i32
    }
}

fn wav(path: &Path, spec: WavSpec, frames: i64, seed: u64) -> PathBuf {
    let mut writer = WavWriter::create(path, spec).unwrap();
    let mut next = noise(seed);
    for _ in 0..frames * i64::from(spec.channels) {
        match spec.sample_format {
            SampleFormat::Int => writer.write_sample(next() >> (32 - spec.bits_per_sample)),
            SampleFormat::Float => writer.write_sample(next() as f32 / i32::MAX as f32),
        }
        .unwrap();
    }
    writer.finalize().unwrap();
    path.into()
}

fn track(name: &str, kind: ClipKind, files: &[(PathBuf, i64)]) -> Track {
    Track {
        name: name.into(),
        kind,
        files: files
            .iter()
            .map(|(path, at)| Placed {
                path: path.clone(),
                at: *at,
            })
            .collect(),
    }
}

fn read(path: &Path) -> Vec<f64> {
    let mut source = Source::open(path).unwrap();
    let mut samples = Vec::new();
    source
        .read(Span::new(0, source.frames()), &mut samples)
        .unwrap();
    samples
}

fn cuts() -> CutList {
    CutList::new([
        Cut {
            cut_out: 60_000,
            cut_in: 70_000,
            fade: 2001,
            longer: editor_core::Longer::default(),
        },
        Cut {
            cut_out: 131_072,
            cut_in: 140_000,
            fade: 1000,
            longer: editor_core::Longer::default(),
        },
    ])
    .unwrap()
}

#[test]
fn t4_every_sample_outside_the_fades_is_untouched() {
    for (bits, channels) in [(16, 1), (24, 1), (24, 2), (32, 1)] {
        let dir = tempfile::tempdir().unwrap();
        let input = wav(&dir.path().join("in.wav"), spec(bits, channels), FRAMES, 7);
        let before = read(&input);
        let cuts = cuts();
        let out = render(
            &[track("A", ClipKind::Speech, &[(input.clone(), 0)])],
            &cuts.clone().into(),
            dir.path(),
            |_, _| (),
        )
        .unwrap();
        let after = read(&out[0]);
        assert_eq!(Source::open(&out[0]).unwrap().format().bits, bits);
        let channels = usize::from(channels);
        assert_eq!(after.len(), (FRAMES - cuts.removed()) as usize * channels);
        let mut compared = 0;
        for at in 0..FRAMES {
            if cuts
                .as_slice()
                .iter()
                .any(|c| (c.reach().start..c.reach().end).contains(&at))
            {
                continue;
            }
            let (from, to) = (at as usize * channels, cuts.map(at) as usize * channels);
            assert_eq!(
                before[from..from + channels],
                after[to..to + channels],
                "{bits} bit, frame {at}"
            );
            compared += 1;
        }
        assert!(compared > 170_000);
        assert_eq!(
            before,
            read(&input),
            "the recording itself is untouched (D1)"
        );
    }
}

#[test]
fn t2_t5_tracks_stay_lined_up_and_equal_in_length() {
    // The same recording on two tracks, one of them split into a late-starting file.
    let dir = tempfile::tempdir().unwrap();
    let whole = wav(&dir.path().join("whole.wav"), spec(24, 1), FRAMES, 3);
    let late = dir.path().join("late.wav");
    let mut writer = WavWriter::create(&late, spec(24, 1)).unwrap();
    let mut next = noise(3);
    for i in 0..150_000 {
        let sample = next() >> 8;
        if i >= 30_000 {
            writer.write_sample(sample).unwrap();
        }
    }
    writer.finalize().unwrap();
    let out = render(
        &[
            track("A", ClipKind::Speech, &[(whole, 0)]),
            track("B", ClipKind::Speech, &[(late, 30_000)]),
        ],
        &cuts().into(),
        dir.path(),
        |_, _| (),
    )
    .unwrap();
    let (a, b) = (read(&out[0]), read(&out[1]));
    assert_eq!(a.len(), b.len());
    let end = cuts().map(150_000) as usize;
    assert!(b[..30_000].iter().all(|s| *s == 0.0));
    assert_eq!(
        a[30_000..end],
        b[30_000..end],
        "identical through both joins"
    );
    assert!(b[end..].iter().all(|s| *s == 0.0));
}

#[test]
fn t3_music_plays_through_a_cut_unsliced() {
    let dir = tempfile::tempdir().unwrap();
    let voice = wav(&dir.path().join("v.wav"), spec(16, 1), FRAMES, 1);
    let music = wav(&dir.path().join("m.wav"), spec(16, 2), 50_000, 2);
    let out = render(
        &[
            track("Voice", ClipKind::Speech, &[(voice, 0)]),
            track(
                "Music",
                ClipKind::Music,
                &[(music.clone(), 50_000), (music.clone(), 145_000)],
            ),
        ],
        &cuts().into(),
        dir.path(),
        |_, _| (),
    )
    .unwrap();
    let (music, mixed) = (read(&music), read(&out[1]));
    assert_eq!(
        mixed[100_000..200_000],
        music,
        "first clip whole, start kept"
    );
    let second = cuts().map(145_000) as usize * 2;
    assert_eq!(
        mixed[second..second + 100_000],
        music,
        "second clip moved, whole"
    );
}

#[test]
fn a_join_keeps_background_noise_level() {
    let dir = tempfile::tempdir().unwrap();
    // Float, because full-range noise clips where two of it add up.
    let input = wav(&dir.path().join("in.wav"), spec(32, 1), FRAMES, 11);
    let cut = Cut {
        cut_out: 50_000,
        cut_in: 100_000,
        fade: 40_000,
        longer: editor_core::Longer::default(),
    };
    let out = render(
        &[track("A", ClipKind::Speech, &[(input, 0)])],
        &CutList::new([cut]).unwrap().into(),
        dir.path(),
        |_, _| (),
    )
    .unwrap();
    let after = read(&out[0]);
    let level = |s: &[f64]| (s.iter().map(|x| x * x).sum::<f64>() / s.len() as f64).sqrt();
    let db = 20.0 * (level(&after[30_000..70_000]) / level(&after[..30_000])).log10();
    assert!(db.abs() < 0.1, "{db} dB");
}

#[test]
fn i3_nothing_is_overwritten_and_failures_leave_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let input = wav(&dir.path().join("in.wav"), spec(16, 1), 1000, 1);
    let out = tempfile::tempdir().unwrap();
    std::fs::write(out.path().join("B - edited.wav"), "mine").unwrap();
    let tracks = [
        track("A", ClipKind::Speech, &[(input.clone(), 0)]),
        track("B", ClipKind::Speech, &[(input.clone(), 0)]),
    ];
    let none = CutList::default();
    assert!(matches!(
        render(&tracks, &none.clone().into(), out.path(), |_, _| ()),
        Err(AudioError::Exists { .. })
    ));
    assert_eq!(
        std::fs::read(out.path().join("B - edited.wav")).unwrap(),
        b"mine"
    );
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 1);

    let twins = [
        track("a/b", ClipKind::Speech, &[(input.clone(), 0)]),
        track("a:b", ClipKind::Speech, &[(input, 0)]),
    ];
    assert!(matches!(
        render(&twins, &none.clone().into(), out.path(), |_, _| ()),
        Err(AudioError::SameName { .. })
    ));
}

#[test]
fn mismatched_rates_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let a = wav(&dir.path().join("a.wav"), spec(16, 1), 1000, 1);
    let b = wav(
        &dir.path().join("b.wav"),
        WavSpec {
            sample_rate: 44_100,
            ..spec(16, 1)
        },
        1000,
        1,
    );
    let tracks = [
        track("A", ClipKind::Speech, &[(a, 0)]),
        track("B", ClipKind::Speech, &[(b, 0)]),
    ];
    assert!(matches!(
        render(&tracks, &Edit::default(), dir.path(), |_, _| ()),
        Err(AudioError::Rate { .. })
    ));
}

#[test]
fn flac_reads_the_same_as_the_wav_it_came_from() {
    // A made-up tone, encoded with ffmpeg.
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let wav = read(&fixtures.join("tone-24bit-stereo.wav"));
    assert!(wav.len() > 1000);
    assert_eq!(wav, read(&fixtures.join("tone-24bit-stereo.flac")));
}

/// The chunks of a RIFF list, by name.
fn chunks(mut bytes: &[u8]) -> Vec<(String, &[u8])> {
    let mut found = Vec::new();
    while bytes.len() >= 8 {
        let name = String::from_utf8(bytes[..4].to_vec()).unwrap();
        let length = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        found.push((name, &bytes[8..8 + length]));
        bytes = &bytes[(8 + length + length % 2).min(bytes.len())..];
    }
    assert!(bytes.is_empty(), "the lengths add up");
    found
}

#[test]
fn i5_a_marked_copy_has_the_same_sound_and_the_markers() {
    let dir = tempfile::tempdir().unwrap();
    for (bits, channels, frames) in [(16, 1, 5001), (24, 1, 5001), (24, 2, 5000), (32, 1, 5000)] {
        let original = dir.path().join(format!("{bits}-{channels}.wav"));
        wav(&original, spec(bits, channels), frames, 5);
        let before = std::fs::read(&original).unwrap();
        let new = original.with_extension("marked.wav");
        let markers = [
            (4000, "Um left"),
            (12, "Pause cut"),
            (9_000_000, "past the end"),
        ];
        copy_with_markers(&original, &new, &markers, |_| ()).unwrap();

        assert_eq!(read(&new), read(&original), "{bits} bits");
        assert_eq!(std::fs::read(&original).unwrap(), before);
        let bytes = std::fs::read(&new).unwrap();
        let length = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        assert_eq!(length + 8, bytes.len());
        let all = chunks(&bytes[12..]);
        let body = |name: &str| all.iter().find(|(n, _)| n == name).unwrap().1;
        let number = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let cue = body("cue ");
        assert_eq!(number(cue, 0), 2);
        assert_eq!((number(cue, 4), number(cue, 24)), (1, 12));
        assert_eq!((number(cue, 28), number(cue, 48)), (2, 4000));
        let names: Vec<_> = (chunks(&body("LIST")[4..]).iter())
            .map(|(_, b)| (number(b, 0), String::from_utf8(b[4..].to_vec()).unwrap()))
            .collect();
        assert_eq!(names, [(1, "Pause cut\0".into()), (2, "Um left\0".into())]);

        let again = copy_with_markers(&original, &new, &markers, |_| ());
        assert!(matches!(again, Err(AudioError::Exists { .. })));
    }
}
