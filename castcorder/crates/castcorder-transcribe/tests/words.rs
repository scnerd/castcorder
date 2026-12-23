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
    let all = whisper.words(&pcm, PROMPT, |p| done.push(p)).unwrap();
    let shown = show(&all);
    eprintln!("{shown}");
    assert!(done.is_sorted() && done.last() == Some(&1.0), "{done:?}");
    assert!(all.is_sorted_by(|a, b| a.end_ms <= b.start_ms), "{shown}");

    for start in starts {
        for (text, from, to) in SAID {
            let (from, to) = (start as f64 + from, start as f64 + to);
            // A word may take in the pause beside it, but most of the sound it
            // names is inside it.
            let there: Vec<String> = all
                .iter()
                .filter(|w| {
                    let (a, b) = (w.start_ms as f64 / 1000.0, w.end_ms as f64 / 1000.0);
                    b.min(to) - a.max(from) > 0.1
                })
                .flat_map(|w| words(&w.text))
                .collect();
            for word in words(text) {
                assert!(there.contains(&word), "{word:?} at {from:.1} s in\n{shown}");
            }
        }
    }
}

#[test]
fn silence_has_no_words() {
    let Some(path) = model() else { return };
    let mut whisper = Whisper::load_for_words(&path, Device::Auto).unwrap();
    let words = whisper.words(&vec![0.0; 80_000], PROMPT, |_| ()).unwrap();
    assert_eq!(words, []);
    assert_eq!(whisper.words(&[], PROMPT, |_| ()).unwrap(), []);
    assert!(whisper.words(&[0.1], "a\0b", |_| ()).is_err());
}

#[test]
fn a_model_whose_word_times_are_not_known_is_refused() {
    let err = Whisper::load_for_words(&PathBuf::from("ggml-other.bin"), Device::Cpu)
        .err()
        .expect("refused");
    assert!(err.contains("ggml-other.bin"), "{err}");
}
