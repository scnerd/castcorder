//! Words with times from whisper.cpp, on speech with ums in known places
//! (`tests/data/ums.wav`, espeak-ng at 16 kHz with pauses put in between).
//!
//! It needs a model, as `contract.rs` does and with the same variables. The
//! file name must be whisper.cpp's name for the model.

use std::path::PathBuf;

use castcorder_port_capture::{CaptureSource, WavSource};
use castcorder_port_transcribe::{SAMPLE_RATE, words};
use castcorder_transcribe::{Device, Whisper, Word};

/// What the recording says, and from when to when, in seconds.
const SAID: [(&str, f64, f64); 6] = [
    ("Today we talk about", 0.0, 1.385),
    ("um", 1.885, 2.257),
    ("recording a podcast at home.", 2.857, 4.84),
    ("You will need", 5.84, 6.608),
    ("uh", 7.108, 7.378),
    ("a good microphone.", 7.978, 9.096),
];

const PROMPT: &str = "Um, so, uh, I was, um, thinking about, uh, that.";

fn recording() -> Vec<f32> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/ums.wav");
    let mut src = WavSource::open(path, 4096).unwrap();
    assert_eq!(src.format().sample_rate, SAMPLE_RATE);
    let mut pcm = Vec::new();
    while let Some(b) = src.next_buffer().unwrap() {
        let samples = b.data.as_chunks::<2>().0;
        pcm.extend(
            samples
                .iter()
                .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0),
        );
    }
    pcm
}

fn model() -> Option<PathBuf> {
    let m = std::env::var_os("CASTCORDER_WHISPER_MODEL").map(PathBuf::from);
    assert!(
        m.is_some() || std::env::var_os("CASTCORDER_REQUIRE_WHISPER").is_none(),
        "CASTCORDER_REQUIRE_WHISPER is set but CASTCORDER_WHISPER_MODEL is not"
    );
    if m.is_none() {
        eprintln!("no CASTCORDER_WHISPER_MODEL: words were not tested");
    }
    m
}

fn show(all: &[Word]) -> String {
    all.iter()
        .map(|w| {
            let (start, end) = (w.start_ms as f64 / 1000.0, w.end_ms as f64 / 1000.0);
            format!("{start:.2}-{end:.2} {:?} {:.2}\n", w.text, w.probability)
        })
        .collect()
}

/// A recording longer than the model's window, with a silence longer than it
/// too: the same speech three times over.
#[test]
fn every_word_comes_with_its_place_and_a_prompt_keeps_the_ums() {
    let Some(path) = model() else { return };
    let once = recording();
    let second = SAMPLE_RATE as usize;
    let starts = [0, 14, 55];
    let mut pcm = vec![0.0; 66 * second];
    for start in starts {
        pcm[start * second..][..once.len()].copy_from_slice(&once);
    }
    let mut whisper = Whisper::load_for_words(&path, Device::Auto).unwrap();
    let mut done = Vec::new();
    let tell = |p| {
        done.push(p);
        true
    };
    let all = whisper.words(&pcm, PROMPT, tell).unwrap();
    let shown = show(&all);
    eprintln!("{shown}");
    assert!(done.is_sorted() && done.last() == Some(&1.0), "{done:?}");
    assert!(all.is_sorted_by(|a, b| a.end_ms <= b.start_ms), "{shown}");

    // Seconds that a word shares with a stretch of the recording.
    let shared = |w: &Word, from: f64, to: f64| {
        (w.end_ms as f64 / 1000.0).min(to) - (w.start_ms as f64 / 1000.0).max(from)
    };
    let (mut said, mut found) = (0, 0);
    for start in starts {
        for (text, from, to) in SAID {
            let (from, to) = (start as f64 + from, start as f64 + to);
            let hear = |word: &str, least: f64, slack: f64| {
                all.iter().any(|w| {
                    shared(w, from - slack, to + slack) > least
                        && words(&w.text).iter().any(|heard| heard == word)
                })
            };
            if matches!(text, "um" | "uh") {
                // What this is for: every one, over most of its sound.
                let least = (to - from) / 2.0;
                assert!(
                    hear(text, least, 0.0),
                    "{text:?} at {from:.1} s in\n{shown}"
                );
            } else {
                // The edges of short words are rougher, and the small model CI
                // uses mishears the odd one in this voice.
                for word in words(text) {
                    said += 1;
                    found += usize::from(hear(&word, 0.05, 0.3));
                }
            }
        }
    }
    assert!(
        found * 10 >= said * 9,
        "{found} of {said} words in\n{shown}"
    );
}

#[test]
fn silence_has_no_words() {
    let Some(path) = model() else { return };
    let mut whisper = Whisper::load_for_words(&path, Device::Auto).unwrap();
    let words = whisper.words(&vec![0.0; 80_000], PROMPT, |_| true).unwrap();
    assert_eq!(words, []);
    assert_eq!(whisper.words(&[], PROMPT, |_| true).unwrap(), []);
    assert!(whisper.words(&[0.1], "a\0b", |_| true).is_err());
}

#[test]
fn it_stops_when_told_to() {
    let Some(path) = model() else { return };
    let mut whisper = Whisper::load_for_words(&path, Device::Auto).unwrap();
    let mut asked = 0;
    let stop = |_| {
        asked += 1;
        false
    };
    let minute = vec![0.0; 60 * SAMPLE_RATE as usize];
    assert_eq!(whisper.words(&minute, PROMPT, stop), Err("stopped".into()));
    assert_eq!(asked, 1);
}

#[test]
fn a_model_whose_word_times_are_not_known_is_refused() {
    let err = Whisper::load_for_words(&PathBuf::from("ggml-other.bin"), Device::Cpu)
        .err()
        .expect("refused");
    assert!(err.contains("ggml-other.bin"), "{err}");
}

/// What is left after the last phrase can be of any length. whisper.cpp stopped
/// the whole program when that was between 0.1 and 0.15 s.
#[test]
fn speech_may_end_anywhere_near_the_end_of_the_recording() {
    let Some(path) = model() else { return };
    let mut whisper = Whisper::load_for_words(&path, Device::Auto).unwrap();
    let mut once = recording();
    once.resize(once.len() + SAMPLE_RATE as usize, 0.0);
    for (last, end) in [("um", 2.257), ("home", 4.84), ("microphone", 9.096)] {
        for tail in 0..12 {
            let length = end + f64::from(tail) * 0.03;
            let all = whisper
                .words(
                    &once[..(length * SAMPLE_RATE as f64) as usize],
                    PROMPT,
                    |_| true,
                )
                .unwrap();
            let shown = show(&all);
            assert!(
                all.iter().any(|w| words(&w.text).iter().any(|w| w == last)),
                "{last:?} in {length:.2} s\n{shown}"
            );
            assert!(
                all.iter().all(|w| w.end_ms as f64 <= length * 1000.0 + 1.0),
                "{length:.2} s\n{shown}"
            );
        }
    }
}
