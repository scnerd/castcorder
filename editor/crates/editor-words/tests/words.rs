//! Getting audio ready for Whisper, and Whisper itself when `CASTCORDER_WHISPER_MODEL` names a
//! model (it must be set where `CASTCORDER_REQUIRE_WHISPER` is, as in CI).

use editor_audio::Source;
use editor_find::is_um;
use editor_words::{Listener, PROMPT, Resampler, WHISPER_RATE, for_whisper};
use std::path::PathBuf;

fn tone(rate: u32, pitch: f64, seconds: f64) -> Vec<f64> {
    (0..(f64::from(rate) * seconds) as usize)
        .map(|i| (i as f64 / f64::from(rate) * pitch * std::f64::consts::TAU).sin())
        .collect()
}

fn resample(input: &[f64], rate: u32, piece: usize) -> Vec<f32> {
    let mut resampler = Resampler::new(rate, WHISPER_RATE);
    let mut out = Vec::new();
    for piece in input.chunks(piece) {
        resampler.push(piece, &mut out);
    }
    resampler.finish(&mut out);
    out
}

#[test]
fn speech_keeps_its_place_and_its_level_at_any_rate() {
    for rate in [8_000, 16_000, 44_100, 48_000, 96_000] {
        let out = resample(&tone(rate, 1000.0, 1.0), rate, 1000);
        assert_eq!(out.len(), 16_000, "{rate}");
        let expected = tone(WHISPER_RATE, 1000.0, 1.0);
        // Away from the ends, where the tone starts and stops at once.
        for i in 200..15_800 {
            let off = (f64::from(out[i]) - expected[i]).abs();
            assert!(off < 0.001, "{rate}: {off} off at {i}");
        }
    }
}

#[test]
fn pitches_whisper_cannot_hold_do_not_come_back_as_others() {
    let out = resample(&tone(48_000, 10_000.0, 1.0), 48_000, 1000);
    let loudest = out[200..15_800].iter().fold(0.0f32, |a, s| a.max(s.abs()));
    assert!(loudest < 0.001, "{loudest}");
}

#[test]
fn the_size_of_the_pieces_makes_no_difference() {
    let input = tone(44_100, 440.0, 0.3);
    let whole = resample(&input, 44_100, input.len());
    for piece in [1, 7, 1000] {
        assert_eq!(resample(&input, 44_100, piece), whole);
    }
    assert_eq!(resample(&[], 44_100, 1), []);
}

/// Speech with ums at 1.885..2.257 s and 7.108..7.378 s.
fn speech() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../castcorder/crates/castcorder-transcribe/tests/data/ums.wav")
}

#[test]
fn f1_whisper_writes_down_the_ums_where_they_are() {
    let Some(model) = std::env::var_os("CASTCORDER_WHISPER_MODEL") else {
        assert!(
            std::env::var_os("CASTCORDER_REQUIRE_WHISPER").is_none(),
            "no CASTCORDER_WHISPER_MODEL"
        );
        eprintln!("no CASTCORDER_WHISPER_MODEL: Whisper was not tested");
        return;
    };
    // The same speech in stereo at 48 kHz, to go through everything a real file does.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("speech.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for sample in hound::WavReader::open(speech()).unwrap().samples::<i16>() {
        let sample = sample.unwrap();
        (0..6).for_each(|_| writer.write_sample(sample).unwrap());
    }
    writer.finalize().unwrap();

    let mut file = Source::open(&path).unwrap();
    assert_eq!(for_whisper(&mut file).unwrap().len(), 153_538);
    let mut listener = Listener::load(model.as_ref()).unwrap();
    let words = listener.words(&mut file, PROMPT, |_| true).unwrap();
    let ums: Vec<_> = words.iter().filter(|w| is_um(&w.text)).collect();
    assert_eq!(ums.len(), 2, "{words:?}");
    for (um, (from, to)) in ums.iter().zip([(1.885, 2.257), (7.108, 7.378)]) {
        let middle = ((from + to) / 2.0 * 48_000.0) as i64;
        assert!(um.at.start < middle && middle < um.at.end, "{words:?}");
    }
}
