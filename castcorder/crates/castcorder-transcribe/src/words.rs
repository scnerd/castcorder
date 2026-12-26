//! Every word of a recording with its time, for editing after the call.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use castcorder_port_transcribe::SAMPLE_RATE;
use whisper_rs::{DtwMode, DtwModelPreset, DtwParameters, WhisperContextParameters};

use crate::{Device, QUIET_RMS, Whisper, engine, is_marker};

/// A word and roughly where it is, timed from the start of the audio given.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    /// Start, in milliseconds. A pause before a word can count as part of it
    /// or of the word before.
    pub start_ms: u64,
    /// End, in milliseconds (at or after `start_ms`).
    pub end_ms: u64,
    /// The word with its punctuation, trimmed; never empty.
    pub text: String,
    /// How sure the model is, 0 to 1: that of its least sure part.
    pub probability: f32,
}

/// The longest piece given to the model at once. Its window is 30 s; a little
/// less keeps a word at the end from being cut short.
const LONGEST_PIECE: usize = 28 * SAMPLE_RATE as usize;
/// A piece ends at the quietest moment of at most this much of its end.
const CUT_WITHIN: usize = 10 * SAMPLE_RATE as usize;
/// How long a moment is when looking for the quietest one.
const MOMENT: usize = SAMPLE_RATE as usize / 10;
/// Silence put before what the model is given. whisper.cpp stops the program
/// when it times words in less than 0.16 s, so no phrase may end before that.
const LEAD: usize = SAMPLE_RATE as usize / 5;
/// Less than this after the last phrase is not listened to.
const LEFTOVER: usize = SAMPLE_RATE as usize * 16 / 100;
/// With less than this left, what was said before confuses the model more than
/// it helps (whisper.cpp's own rule).
const ALONE: usize = 5 * SAMPLE_RATE as usize;

impl Whisper {
    /// Load the ggml model at `path` so that [`Whisper::words`] works. This
    /// takes more memory than [`Whisper::load`]. The model must be one of
    /// OpenAI's, under whisper.cpp's name for it ("ggml-base.en.bin",
    /// "ggml-large-v3-turbo-q5_0.bin"): the name says which parts of it follow
    /// the audio.
    pub fn load_for_words(path: &Path, device: Device) -> Result<Self, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let model_preset =
            preset(&name).ok_or_else(|| format!("no word times are known for the model {name}"))?;
        let mut params = WhisperContextParameters::default();
        params.dtw_parameters(DtwParameters {
            mode: DtwMode::ModelPreset { model_preset },
            ..DtwParameters::default()
        });
        Self::load_with(path, device, params)
    }

    /// Every word of `pcm` (mono, [`SAMPLE_RATE`], full scale at +-1.0), which
    /// can be hours long. The model imitates the style of `prompt`: it leaves
    /// out most ums unless the prompt has some.
    ///
    /// Unlike a call's transcript, this keeps what the model thinks may not be
    /// speech, so an um alone in a long pause is not lost. Expect some words
    /// where there are none.
    ///
    /// `progress` is told how much of `pcm` is done, 0 to 1, about every half
    /// minute of audio. If it answers `false`, this stops with an error.
    pub fn words(
        &mut self,
        pcm: &[f32],
        prompt: &str,
        mut progress: impl FnMut(f32) -> bool,
    ) -> Result<Vec<Word>, String> {
        if prompt.contains('\0') {
            return Err("the prompt has a NUL character".into());
        }
        let mut words = Vec::new();
        let mut start = 0;
        while start < pcm.len() {
            let end = start + piece(&pcm[start..]);
            self.piece_words(&pcm[start..end], prompt, start, &mut words)?;
            start = end;
            if !progress(start as f32 / pcm.len() as f32) {
                return Err("stopped".into());
            }
        }
        Ok(words)
    }

    /// The words of one piece, which begins `offset` samples into the whole.
    ///
    /// The model may stop before the end of what it is given. It then listens
    /// again from there. whisper.cpp would do so by itself, but it stops the
    /// program if very little is left.
    fn piece_words(
        &mut self,
        pcm: &[f32],
        prompt: &str,
        offset: usize,
        words: &mut Vec<Word>,
    ) -> Result<(), String> {
        let mut said = prompt.to_string();
        let mut start = 0;
        while worth_hearing(&pcm[start..]) {
            let rest = &pcm[start..];
            if start > 0 && rest.len() < ALONE {
                said.clear();
            }
            match self.window_words(rest, &mut said, offset + start, words)? {
                Some(heard) if heard > 0 => start = (start + heard).min(pcm.len()),
                _ => break,
            }
        }
        Ok(())
    }

    /// The words of the first window of `pcm`, which begins `offset` samples
    /// into the whole. `said` is what the model is told was said before, and
    /// gets what it hears now. Answers how many samples it has listened to if
    /// there is more.
    fn window_words(
        &mut self,
        pcm: &[f32],
        said: &mut String,
        offset: usize,
        words: &mut Vec<Word>,
    ) -> Result<Option<usize>, String> {
        let mut audio = vec![0.0; LEAD];
        audio.extend(pcm);
        audio.resize(audio.len().max(SAMPLE_RATE as usize * 11 / 10), 0.0);

        let _one = engine();
        let mut p = self.params();
        p.set_initial_prompt(said);
        // Stop at the second window. whisper.cpp tells its progress before each.
        let windows = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&windows);
        p.set_progress_callback_safe(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        let count = Arc::clone(&windows);
        // whisper-rs reads the closure back as the type given here, but has put
        // it in this box: only with the box as that type are they the same.
        let stop: Box<dyn FnMut() -> bool> = Box::new(move || count.load(Ordering::Relaxed) > 1);
        p.set_abort_callback_safe(stop);
        let (state, context) = self.inner.as_mut().ok_or("the model is closed")?;
        let more = match state.full(p, &audio) {
            Ok(_) => false,
            Err(_) if windows.load(Ordering::Relaxed) > 1 => true,
            Err(e) => return Err(format!("transcription failed: {e}")),
        };

        // Times are in 10 ms steps, and count from before the silence.
        let lead = LEAD as u64 * 1000 / u64::from(SAMPLE_RATE);
        let ms = |at: i64| (at.max(0) as u64 * 10).saturating_sub(lead);
        let offset = offset as u64 * 1000 / u64::from(SAMPLE_RATE);
        let length = pcm.len() as u64 * 1000 / u64::from(SAMPLE_RATE);
        let mut heard = 0;
        let mut until = None;
        for segment in state.as_iter() {
            let text = segment
                .to_str_lossy()
                .map_err(|e| format!("bad segment text: {e}"))?;
            until = Some(ms(segment.end_timestamp()));
            said.extend(text.chars().filter(|c| *c != '\0'));
            let mut parts = Vec::new();
            heard = heard.max(ms(segment.start_timestamp()));
            for i in 0..segment.n_tokens() {
                let Some(token) = segment.get_token(i) else {
                    continue;
                };
                if token.token_id() >= context.token_eot() {
                    continue;
                }
                // Despite its name in whisper.cpp, this is when the audio moves
                // on from the token: its end.
                let end = ms(token.token_data().t_dtw).clamp(heard, length.max(heard));
                parts.push(Part {
                    bytes: token
                        .to_bytes()
                        .map_err(|e| format!("bad token text: {e}"))?
                        .to_vec(),
                    start_ms: offset + heard,
                    end_ms: offset + end,
                    probability: token.token_probability(),
                });
                heard = end;
            }
            if !is_marker(&text) {
                words.extend(join(parts));
            }
        }
        Ok(until
            .filter(|_| more)
            .map(|ms| (ms * u64::from(SAMPLE_RATE) / 1000) as usize))
    }
}

/// Part of a word, as the model writes them. Letters outside ASCII can be split
/// between two.
struct Part {
    bytes: Vec<u8>,
    start_ms: u64,
    end_ms: u64,
    probability: f32,
}

/// Puts parts together into words. A part that starts with a space starts a
/// word.
fn join(parts: Vec<Part>) -> Vec<Word> {
    let mut groups: Vec<Part> = Vec::new();
    for part in parts {
        match groups.last_mut() {
            Some(word) if !part.bytes.starts_with(b" ") => {
                word.bytes.extend(part.bytes);
                word.end_ms = part.end_ms;
                word.probability = word.probability.min(part.probability);
            }
            _ => groups.push(part),
        }
    }
    groups
        .into_iter()
        .map(|word| Word {
            start_ms: word.start_ms,
            end_ms: word.end_ms,
            text: String::from_utf8_lossy(&word.bytes).trim().to_string(),
            probability: word.probability,
        })
        .filter(|word| !word.text.is_empty())
        .collect()
}

/// Whether the model is to listen to what is left of a piece: not if it is so
/// little that whisper.cpp would stop the program, nor if it is silent.
fn worth_hearing(rest: &[f32]) -> bool {
    // One loud moment is enough: a short um hardly shows in the average.
    rest.len() >= LEFTOVER
        && rest
            .chunks(MOMENT)
            .any(|m| mean_square(m) >= QUIET_RMS * QUIET_RMS)
}

/// How much of `pcm` to give the model next: all of it if it fits, else up to
/// the quietest moment near the end of what does.
fn piece(pcm: &[f32]) -> usize {
    if pcm.len() <= LONGEST_PIECE {
        return pcm.len();
    }
    let from = LONGEST_PIECE - CUT_WITHIN;
    let quietest = pcm[from..LONGEST_PIECE]
        .as_chunks::<MOMENT>()
        .0
        .iter()
        .map(|m| mean_square(m))
        .enumerate()
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map_or(0, |(i, _)| i);
    from + quietest * MOMENT + MOMENT / 2
}

fn mean_square(pcm: &[f32]) -> f32 {
    pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32
}

/// Which model a file holds, going by whisper.cpp's names.
fn preset(file: &str) -> Option<DtwModelPreset> {
    let name = file.strip_prefix("ggml-")?.strip_suffix(".bin")?;
    // The ones that begin like another come first.
    [
        ("tiny.en", DtwModelPreset::TinyEn),
        ("tiny", DtwModelPreset::Tiny),
        ("base.en", DtwModelPreset::BaseEn),
        ("base", DtwModelPreset::Base),
        ("small.en", DtwModelPreset::SmallEn),
        ("small", DtwModelPreset::Small),
        ("medium.en", DtwModelPreset::MediumEn),
        ("medium", DtwModelPreset::Medium),
        ("large-v1", DtwModelPreset::LargeV1),
        ("large-v2", DtwModelPreset::LargeV2),
        ("large-v3-turbo", DtwModelPreset::LargeV3Turbo),
        ("large-v3", DtwModelPreset::LargeV3),
    ]
    .into_iter()
    .find(|(model, _)| {
        name.strip_prefix(model)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("-q"))
    })
    .map(|(_, preset)| preset)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// whisper.cpp stops the program when it times words in 7 or fewer steps of
    /// 20 ms, so it must never be left with so little.
    #[test]
    fn a_leftover_too_short_to_time_is_not_listened_to() {
        let loud = |ms: usize| vec![0.1; ms * SAMPLE_RATE as usize / 1000];
        for ms in 0..160 {
            assert!(!worth_hearing(&loud(ms)), "{ms} ms");
        }
        assert!(worth_hearing(&loud(160)));
        assert!(!worth_hearing(&vec![0.0; 2 * SAMPLE_RATE as usize]));
        let um = [vec![0.0; 9 * SAMPLE_RATE as usize], loud(200)].concat();
        assert!(worth_hearing(&um), "a short um after a long pause");
        // Nor can a phrase at the very start be that short.
        const { assert!(LEAD >= LEFTOVER) };
    }

    fn part(bytes: &[u8], start_ms: u64, end_ms: u64, probability: f32) -> Part {
        Part {
            bytes: bytes.to_vec(),
            start_ms,
            end_ms,
            probability,
        }
    }

    #[test]
    fn parts_become_words_with_the_time_of_all_of_them() {
        let words = join(vec![
            part(b" Um", 0, 300, 0.9),
            part(b",", 300, 310, 0.5),
            part(b" caf", 900, 1100, 0.8),
            // One letter in two parts.
            part(b"\xc3", 1100, 1150, 0.9),
            part(b"\xa9", 1150, 1200, 0.9),
            part(b" ", 1200, 1210, 0.9),
        ]);
        let shown: Vec<_> = words
            .iter()
            .map(|w| (w.text.as_str(), w.start_ms, w.end_ms, w.probability))
            .collect();
        assert_eq!(shown, [("Um,", 0, 310, 0.5), ("caf\u{e9}", 900, 1200, 0.8)]);
    }

    #[test]
    fn a_long_recording_is_split_at_its_quietest_moments() {
        let second = SAMPLE_RATE as usize;
        let mut pcm = vec![0.1; 60 * second];
        pcm[22 * second..22 * second + second / 2].fill(0.0);
        let first = piece(&pcm);
        assert!((22 * second..22 * second + second / 2).contains(&first));
        assert!(piece(&pcm[first..]) <= LONGEST_PIECE);
        assert_eq!(piece(&pcm[..LONGEST_PIECE]), LONGEST_PIECE);
    }

    #[test]
    fn models_are_known_by_their_names() {
        let is = |name: &str| preset(name).map(|p| format!("{p:?}"));
        assert_eq!(is("ggml-base.en.bin").as_deref(), Some("BaseEn"));
        assert_eq!(is("ggml-small.en-q5_1.bin").as_deref(), Some("SmallEn"));
        assert_eq!(
            is("ggml-large-v3-turbo.bin").as_deref(),
            Some("LargeV3Turbo")
        );
        assert_eq!(
            is("ggml-large-v3-turbo-q5_0.bin").as_deref(),
            Some("LargeV3Turbo")
        );
        assert_eq!(is("ggml-large-v3-q5_0.bin").as_deref(), Some("LargeV3"));
        assert_eq!(is("ggml-large-v9.bin"), None);
        assert_eq!(is("my-model.bin"), None);
    }
}
