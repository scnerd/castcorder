use crate::AudioError;
use editor_core::Span;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use tempfile::TempPath;

/// Channel count and sample type of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Samples a second.
    pub rate: u32,
    /// Channels a frame.
    pub channels: u16,
    /// Bits a sample.
    pub bits: u16,
    /// Floating point rather than integer.
    pub float: bool,
}

impl From<WavSpec> for Format {
    fn from(spec: WavSpec) -> Self {
        Self {
            rate: spec.sample_rate,
            channels: spec.channels,
            bits: spec.bits_per_sample,
            float: spec.sample_format == SampleFormat::Float,
        }
    }
}

/// An audio file opened for reading only (D1).
///
/// Samples come out as `f64` in -1..1, which holds every 32-bit integer or float sample exactly,
/// so writing one back in the same format gives the same bits (T4).
pub struct Source {
    path: PathBuf,
    format: Format,
    frames: i64,
    reader: WavReader<BufReader<File>>,
    /// FLAC has no cheap seek here, so it is unpacked beside the system's temporary files first.
    _unpacked: Option<TempPath>,
}

impl Source {
    /// Opens a WAV or FLAC file, told apart by its extension.
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        Self::open_with(path, |_| ())
    }

    /// The same, telling `progress` how much is unpacked, 0 to 1. A WAV opens at once.
    pub fn open_with(path: &Path, progress: impl FnMut(f32)) -> Result<Self, AudioError> {
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        let unpacked = match extension.as_deref() {
            Some("wav") => None,
            Some("flac") => Some(unpack(path, progress)?),
            _ => return Err(AudioError::UnknownKind { path: path.into() }),
        };
        let reader = WavReader::open(unpacked.as_deref().unwrap_or(path)).map_err(wav(path))?;
        Ok(Self {
            path: path.into(),
            format: reader.spec().into(),
            frames: i64::from(reader.duration()),
            reader,
            _unpacked: unpacked,
        })
    }

    /// What the samples are.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Length, in samples per channel.
    pub fn frames(&self) -> i64 {
        self.frames
    }

    /// Reads whole frames, channels interleaved, replacing what is in `into`.
    pub fn read(&mut self, span: Span, into: &mut Vec<f64>) -> Result<(), AudioError> {
        if span.start < 0 || span.end > self.frames {
            return Err(AudioError::PastEnd {
                path: self.path.clone(),
            });
        }
        into.clear();
        let error = |e: hound::Error| wav(&self.path)(e);
        self.reader
            .seek(span.start as u32)
            .map_err(|e| error(e.into()))?;
        let count = span.len().max(0) as usize * usize::from(self.format.channels);
        if self.format.float {
            for sample in self.reader.samples::<f32>().take(count) {
                into.push(f64::from(sample.map_err(error)?));
            }
        } else {
            let scale = full_scale(self.format.bits);
            for sample in self.reader.samples::<i32>().take(count) {
                into.push(f64::from(sample.map_err(error)?) / scale);
            }
        }
        if into.len() != count {
            return Err(AudioError::PastEnd {
                path: self.path.clone(),
            });
        }
        Ok(())
    }
}

/// What a file is and how many frames it has, without reading its audio.
pub fn probe(path: &Path) -> Result<(Format, i64), AudioError> {
    let flac = (path.extension()).is_some_and(|e| e.eq_ignore_ascii_case("flac"));
    if flac {
        let reader = claxon::FlacReader::open(path).map_err(|source| AudioError::Flac {
            path: path.into(),
            source,
        })?;
        let info = reader.streaminfo();
        if let Some(frames) = info.samples {
            let format = Format {
                rate: info.sample_rate,
                channels: info.channels as u16,
                bits: info.bits_per_sample as u16,
                float: false,
            };
            return Ok((format, frames as i64));
        }
    }
    // A WAV opens at once, and a FLAC written as a stream does not say how long it is.
    let source = Source::open(path)?;
    Ok((source.format(), source.frames()))
}

pub(crate) fn full_scale(bits: u16) -> f64 {
    2f64.powi(i32::from(bits) - 1)
}

pub(crate) fn wav(path: &Path) -> impl Fn(hound::Error) -> AudioError + '_ {
    |source| AudioError::Wav {
        path: path.into(),
        source,
    }
}

fn unpack(path: &Path, mut progress: impl FnMut(f32)) -> Result<TempPath, AudioError> {
    let flac = |source| AudioError::Flac {
        path: path.into(),
        source,
    };
    let io = |source| AudioError::Io {
        path: path.into(),
        source,
    };
    let mut reader = claxon::FlacReader::open(path).map_err(flac)?;
    let info = reader.streaminfo();
    let spec = WavSpec {
        channels: info.channels as u16,
        sample_rate: info.sample_rate,
        bits_per_sample: info.bits_per_sample as u16,
        sample_format: SampleFormat::Int,
    };
    let temp = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile()
        .map_err(io)?;
    let (file, temp) = temp.into_parts();
    let mut writer = WavWriter::new(std::io::BufWriter::new(file), spec).map_err(wav(path))?;
    let all = info.samples.unwrap_or(0) * u64::from(info.channels);
    for (n, sample) in (0u64..).zip(reader.samples()) {
        if n.is_multiple_of(1 << 20) && n < all {
            progress(n as f32 / all as f32);
        }
        writer
            .write_sample(sample.map_err(flac)?)
            .map_err(wav(path))?;
    }
    writer.finalize().map_err(wav(path))?;
    Ok(temp)
}
