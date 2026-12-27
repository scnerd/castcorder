//! Has Whisper write down what is said on a track, ums included.
//!
//! Stock Whisper leaves most ums out. Given a prompt that has some, it keeps them (rule F1). The
//! times it gives are loose, so they only say which sound is meant: `editor-find` takes the edges
//! of a cut from the sound itself.

mod resample;

use castcorder_transcribe::{Device, Whisper};
use editor_audio::{AudioError, Source};
use editor_core::Span;
use editor_find::Word;
pub use resample::Resampler;
use std::path::Path;
use thiserror::Error;

/// What Whisper takes, in samples a second.
pub const WHISPER_RATE: u32 = 16_000;

/// A prompt with ums in it, in no show's words.
pub const PROMPT: &str = "Um, so, uh, I was, um, thinking about, uh, that.";

/// Why a file could not be written down.
#[derive(Debug, Error)]
pub enum WordsError {
    /// The file cannot be read.
    #[error(transparent)]
    Audio(#[from] AudioError),
    /// Whisper cannot be loaded or failed.
    #[error("{0}")]
    Whisper(String),
}

/// Whisper with a model loaded.
pub struct Listener(Whisper);

impl Listener {
    /// Loads a ggml model, onto the GPU if this build and the machine have one. The file must keep
    /// whisper.cpp's own name for the model.
    pub fn load(model: &Path) -> Result<Self, WordsError> {
        Whisper::load_for_words(model, Device::Auto)
            .map(Self)
            .map_err(WordsError::Whisper)
    }

    /// The words in a file, timed in the file's own samples. `progress` is told how much of the
    /// listening is done, 0 to 1, and stops it by answering `false`.
    pub fn words(
        &mut self,
        file: &mut Source,
        prompt: &str,
        progress: impl FnMut(f32) -> bool,
    ) -> Result<Vec<Word>, WordsError> {
        let audio = for_whisper(file)?;
        let rate = f64::from(file.format().rate);
        let end = file.frames();
        let place = |ms: u64| ((ms as f64 / 1000.0 * rate).round() as i64).min(end);
        let words = self
            .0
            .words(&audio, prompt, progress)
            .map_err(WordsError::Whisper)?;
        Ok(words
            .into_iter()
            .map(|word| Word {
                text: word.text,
                at: Span::new(place(word.start_ms), place(word.end_ms)),
                confidence: word.probability,
            })
            .collect())
    }
}

/// The whole file as Whisper takes it: one channel at [`WHISPER_RATE`].
pub fn for_whisper(file: &mut Source) -> Result<Vec<f32>, AudioError> {
    const BLOCK: i64 = 1 << 16;
    let format = file.format();
    let channels = usize::from(format.channels);
    let mut resampler = Resampler::new(format.rate, WHISPER_RATE);
    let mut samples = Vec::new();
    let mut out = Vec::new();
    for from in (0..file.frames()).step_by(BLOCK as usize) {
        let to = (from + BLOCK).min(file.frames());
        file.read(Span::new(from, to), &mut samples)?;
        let mono: Vec<f64> = samples
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f64>() / channels as f64)
            .collect();
        resampler.push(&mono, &mut out);
    }
    resampler.finish(&mut out);
    Ok(out)
}
