use crate::AudioError;
use crate::source::{Format, Source, full_scale, wav};
use editor_core::{Clip, ClipKind, Edge, Edit, Fades, Piece, Span, arrange};
use hound::{SampleFormat, WavSpec, WavWriter};
use std::collections::HashSet;
use std::f64::consts::FRAC_PI_2;
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};

const BLOCK: i64 = 1 << 16;
/// About how much of the time goes into unpacking the recordings, if they are FLAC.
const UNPACKING: f32 = 0.4;

/// A file placed on the timeline, starting at sample `at`.
#[derive(Debug, Clone)]
pub struct Placed {
    /// The recording.
    pub path: PathBuf,
    /// Where it starts.
    pub at: i64,
}

/// One input track, which becomes one output file.
#[derive(Debug, Clone)]
pub struct Track {
    /// Names the output file.
    pub name: String,
    /// Whether cuts may slice it.
    pub kind: ClipKind,
    /// What is on it.
    pub files: Vec<Placed>,
}

struct Prepared {
    path: PathBuf,
    format: Format,
    sources: Vec<Source>,
    pieces: Vec<Piece>,
}

/// Writes one edited WAV per track into `folder`, all the same length (T5), and returns their
/// paths in track order. Nothing already there is overwritten (I3), and nothing is written at all
/// if any track is unusable. `progress` is told the track at hand and how much of everything is
/// done, 0 to 1.
pub fn render(
    tracks: &[Track],
    edit: &Edit,
    folder: &Path,
    mut progress: impl FnMut(&str, f32),
) -> Result<Vec<PathBuf>, AudioError> {
    let flac = |p: &Placed| {
        p.path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("flac"))
    };
    let packed = tracks.iter().flat_map(|t| &t.files).any(flac);
    let opening = if packed { UNPACKING } else { 0.0 };
    let count = tracks.len() as f32;
    let mut prepared = Vec::new();
    let mut names = HashSet::new();
    let mut rate = None;
    let mut length = 0;
    for (i, track) in tracks.iter().enumerate() {
        let track = prepare(track, edit, folder, &mut rate, |done| {
            progress(&track.name, opening * (i as f32 + done) / count);
        })?;
        if !names.insert(track.path.to_string_lossy().to_lowercase()) {
            return Err(AudioError::SameName { path: track.path });
        }
        if track.path.exists() {
            return Err(AudioError::Exists { path: track.path });
        }
        length = length.max(track.pieces.iter().map(|p| p.at.end).max().unwrap_or(0));
        prepared.push(track);
    }
    if prepared.is_empty() {
        return Err(AudioError::Nothing);
    }
    for (track, given) in prepared.iter().zip(tracks) {
        let format = track.format;
        let bytes = length * i64::from(format.channels) * i64::from(format.bits / 8);
        if bytes > i64::from(u32::MAX) - 1024 {
            return Err(AudioError::TooLong {
                track: given.name.clone(),
            });
        }
    }
    for (i, (track, given)) in prepared.iter_mut().zip(tracks).enumerate() {
        write(track, length, folder, |done| {
            let written = (i as f32 + done) / count;
            progress(&given.name, opening + (1.0 - opening) * written);
        })?;
    }
    Ok(prepared.into_iter().map(|t| t.path).collect())
}

fn prepare(
    track: &Track,
    edit: &Edit,
    folder: &Path,
    rate: &mut Option<u32>,
    mut progress: impl FnMut(f32),
) -> Result<Prepared, AudioError> {
    let mut sources = Vec::new();
    let mut clips = Vec::new();
    let mut format: Option<Format> = None;
    for (i, placed) in track.files.iter().enumerate() {
        let source = Source::open_with(&placed.path, |done| {
            progress((i as f32 + done) / track.files.len() as f32);
        })?;
        let found = source.format();
        let expected = *rate.get_or_insert(found.rate);
        if found.rate != expected {
            return Err(AudioError::Rate {
                path: placed.path.clone(),
                found: found.rate,
                expected,
            });
        }
        let so_far = format.unwrap_or(found);
        if so_far.channels != found.channels {
            return Err(AudioError::Channels {
                track: track.name.clone(),
            });
        }
        format = Some(Format {
            bits: so_far.bits.max(found.bits),
            float: so_far.float || found.float,
            ..found
        });
        clips.push(Clip {
            at: Span::new(placed.at, placed.at + source.frames()),
            source_start: 0,
            kind: track.kind,
            fades: Fades::default(),
        });
        sources.push(source);
    }
    let mut format = format.ok_or(AudioError::Nothing)?;
    if format.float {
        format.bits = 32;
    }
    Ok(Prepared {
        path: folder.join(file_name(&track.name)),
        format,
        sources,
        pieces: arrange(&clips, &edit.on(&track.name)),
    })
}

fn write(
    track: &mut Prepared,
    length: i64,
    folder: &Path,
    progress: impl FnMut(f32),
) -> Result<(), AudioError> {
    let path = track.path.clone();
    let io = |source| AudioError::Io {
        path: path.clone(),
        source,
    };
    // Written under a temporary name, so a file with the real name is always complete.
    let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(io)?;
    mix(track, length, BufWriter::new(temp.as_file_mut()), progress)?;
    temp.persist_noclobber(&path).map_err(|e| io(e.error))?;
    Ok(())
}

fn mix(
    track: &mut Prepared,
    length: i64,
    out: impl Write + Seek,
    mut progress: impl FnMut(f32),
) -> Result<(), AudioError> {
    let format = track.format;
    let channels = usize::from(format.channels);
    let spec = WavSpec {
        channels: format.channels,
        sample_rate: format.rate,
        bits_per_sample: format.bits,
        sample_format: if format.float {
            SampleFormat::Float
        } else {
            SampleFormat::Int
        },
    };
    let mut writer = WavWriter::new(out, spec).map_err(wav(&track.path))?;
    let scale = full_scale(format.bits);
    let mut samples = Vec::new();
    let mut block = Vec::new();
    for start in (0..length).step_by(BLOCK as usize) {
        let window = Span::new(start, (start + BLOCK).min(length));
        block.clear();
        block.resize(window.len() as usize * channels, 0.0);
        for piece in track.pieces.iter().filter(|p| p.at.overlaps(window)) {
            let part = Span::new(
                piece.at.start.max(window.start),
                piece.at.end.min(window.end),
            );
            let offset = piece.source_start - piece.at.start;
            track.sources[piece.clip].read(
                Span::new(part.start + offset, part.end + offset),
                &mut samples,
            )?;
            let first = (part.start - window.start) as usize * channels;
            for (i, frame) in samples.chunks(channels).enumerate() {
                let gain = gain(piece, part.start + i as i64);
                for (c, sample) in frame.iter().enumerate() {
                    block[first + i * channels + c] += sample * gain;
                }
            }
        }
        for sample in &block {
            if format.float {
                writer.write_sample(*sample as f32)
            } else {
                let value = (sample * scale).round().clamp(-scale, scale - 1.0);
                writer.write_sample(value as i32)
            }
            .map_err(wav(&track.path))?;
        }
        progress(window.end as f32 / length as f32);
    }
    writer.finalize().map_err(wav(&track.path))
}

/// Equal power, so steady background noise keeps its level through a join. Exactly 1 outside the
/// fades, which is what keeps the rest of the audio untouched (T4).
fn gain(piece: &Piece, at: i64) -> f64 {
    let mut gain = 1.0;
    let mut fade = |edge: Edge, distance: i64| {
        if let Edge::Join { fade } = edge
            && distance < fade
        {
            gain *= (FRAC_PI_2 * (distance as f64 + 0.5) / fade as f64).sin();
        }
    };
    fade(piece.start, at - piece.at.start);
    fade(piece.end, piece.at.end - 1 - at);
    gain
}

/// A track name as a file name that Windows, macOS and Linux all accept.
fn file_name(track: &str) -> String {
    let safe: String = track
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("{} - edited.wav", safe.trim())
}
