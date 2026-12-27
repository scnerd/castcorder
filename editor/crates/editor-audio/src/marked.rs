use crate::AudioError;
use crate::source::{Source, full_scale, wav};
use editor_core::Span;
use hound::{SampleFormat, WavSpec, WavWriter};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

const BLOCK: i64 = 1 << 16;

/// Copies a recording to a new WAV file that carries markers (I5): the same samples, then a `cue `
/// chunk with the places and a `LIST` of type `adtl` with the names. The recording itself is only
/// read, and nothing already there is overwritten (I3).
///
/// Markers are in samples from the start of the file. Ones past its end are left out. `progress` is
/// told how much is written, 0 to 1.
pub fn copy_with_markers(
    original: &Path,
    new: &Path,
    markers: &[(i64, &str)],
    progress: impl FnMut(f32),
) -> Result<(), AudioError> {
    if new.exists() {
        return Err(AudioError::Exists { path: new.into() });
    }
    let mut source = Source::open(original)?;
    let format = source.format();
    let mut markers: Vec<(i64, &str)> = markers.to_vec();
    markers.retain(|(at, _)| (0..source.frames()).contains(at));
    markers.sort_by_key(|(at, _)| *at);
    let chunks = marker_chunks(&markers);
    let bytes = source.frames() * i64::from(format.channels) * i64::from(format.bits.div_ceil(8));
    if bytes + chunks.len() as i64 > i64::from(u32::MAX) - 1024 {
        return Err(AudioError::TooLong {
            track: new.display().to_string(),
        });
    }

    let io = |source| AudioError::Io {
        path: new.into(),
        source,
    };
    let folder = new.parent().filter(|p| !p.as_os_str().is_empty());
    let mut temp = tempfile::NamedTempFile::new_in(folder.unwrap_or(Path::new("."))).map_err(io)?;
    copy(
        &mut source,
        new,
        BufWriter::new(temp.as_file_mut()),
        progress,
    )?;
    append(temp.as_file_mut(), &chunks).map_err(io)?;
    temp.persist_noclobber(new).map_err(|e| io(e.error))?;
    Ok(())
}

fn copy(
    source: &mut Source,
    new: &Path,
    out: impl Write + Seek,
    mut progress: impl FnMut(f32),
) -> Result<(), AudioError> {
    let format = source.format();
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
    let scale = full_scale(format.bits);
    let mut writer = WavWriter::new(out, spec).map_err(wav(new))?;
    let mut samples = Vec::new();
    for from in (0..source.frames()).step_by(BLOCK as usize) {
        let block = Span::new(from, (from + BLOCK).min(source.frames()));
        source.read(block, &mut samples)?;
        for sample in &samples {
            if format.float {
                writer.write_sample(*sample as f32)
            } else {
                writer.write_sample((sample * scale) as i32)
            }
            .map_err(wav(new))?;
        }
        progress(block.end as f32 / source.frames() as f32);
    }
    writer.finalize().map_err(wav(new))
}

/// Adds whole chunks to the end of a WAV file and corrects the length in its header.
fn append(file: &mut std::fs::File, chunks: &[u8]) -> std::io::Result<()> {
    let end = file.seek(SeekFrom::End(0))?;
    if end % 2 == 1 {
        file.write_all(&[0])?;
    }
    file.write_all(chunks)?;
    let length = file.stream_position()?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&((length - 8) as u32).to_le_bytes())
}

fn marker_chunks(markers: &[(i64, &str)]) -> Vec<u8> {
    if markers.is_empty() {
        return Vec::new();
    }
    let mut cue = (markers.len() as u32).to_le_bytes().to_vec();
    let mut labels = b"adtl".to_vec();
    for (id, (at, name)) in (1u32..).zip(markers) {
        let at = *at as u32;
        for part in [id, at] {
            cue.extend(part.to_le_bytes());
        }
        cue.extend(b"data");
        for part in [0, 0, at] {
            cue.extend(part.to_le_bytes());
        }
        let mut label = id.to_le_bytes().to_vec();
        label.extend(name.as_bytes());
        label.push(0);
        labels.extend(chunk(b"labl", &label));
    }
    [chunk(b"cue ", &cue), chunk(b"LIST", &labels)].concat()
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut chunk = id.to_vec();
    chunk.extend((body.len() as u32).to_le_bytes());
    chunk.extend(body);
    if body.len() % 2 == 1 {
        chunk.push(0);
    }
    chunk
}
