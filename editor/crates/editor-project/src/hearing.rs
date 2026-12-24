use crate::{Episode, Library, Reel, Result, ShowStyle, TrackKind, samples, sources};
use editor_audio::Source;
use editor_core::{Cut, Recording, Span};
use editor_find::{
    Found, FoundPart, Hearing, Levels, Phrases, Room, Speaker, Word, find_parts, phrases,
};
use editor_words::{Listener, PROMPT};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How much of a file is read at a time.
const BLOCK: i64 = 1 << 16;

/// What is being done, for the person who waits for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// Unpacking the recordings.
    Opening,
    /// Whisper is writing down a file.
    Listening {
        /// Its name.
        file: String,
        /// Which one it is, counted from 1.
        number: usize,
        /// How many there are to write down.
        of: usize,
    },
    /// Reading how loud every track is.
    Measuring(String),
}

/// An episode's recordings, open and listened to.
pub struct Audio {
    episode: Episode,
    sources: HashMap<PathBuf, Source>,
    room: Room,
    /// Which reel each speaker in the room is.
    speakers: Vec<usize>,
    /// Loudness of each reel that is not music, for drawing.
    levels: Vec<Option<Levels>>,
    recordings: HashMap<PathBuf, Recording>,
}

/// Opens every recording and listens to it. Words that were written down before are used again.
pub fn listen(
    episode: Episode,
    style: &ShowStyle,
    library: &Library,
    model: Option<&Path>,
    mut progress: impl FnMut(Stage, f32),
) -> Result<Audio> {
    let files = sources(&episode, |kind| kind != TrackKind::Music);
    let speech = sources(&episode, |kind| kind == TrackKind::Speech);
    progress(Stage::Opening, 0.0);
    // Unpacking an hour of FLAC takes a while, and each file only needs one core.
    let opened: Vec<_> = std::thread::scope(|scope| {
        let opening: Vec<_> = (files.iter())
            .map(|file| scope.spawn(move || Source::open(file)))
            .collect();
        (opening.into_iter().enumerate())
            .map(|(i, one)| {
                let source = one.join().expect("opening a file does not panic");
                progress(Stage::Opening, (i + 1) as f32 / files.len() as f32);
                source
            })
            .collect()
    });
    let mut sources = HashMap::new();
    for (file, source) in files.into_iter().zip(opened) {
        let source = source?;
        if source.format().rate != episode.rate {
            return Err(format!("{} has another sample rate", file.display()).into());
        }
        sources.insert(file, source);
    }

    let prompt = style.prompt.as_deref().unwrap_or(PROMPT);
    let mut listener = None;
    let mut words = HashMap::new();
    let known: Vec<_> = (speech.iter())
        .map(|file| library.words(file, prompt))
        .collect::<Result<_>>()?;
    let of = known.iter().filter(|k| k.is_none()).count();
    let mut number = 0;
    for (file, known) in speech.into_iter().zip(known) {
        let heard = match known {
            Some(words) => words,
            None => {
                let model = model.ok_or("this build has no Whisper model to listen with")?;
                number += 1;
                let stage = Stage::Listening {
                    file: short(&file),
                    number,
                    of,
                };
                progress(stage.clone(), 0.0);
                let listener = match &mut listener {
                    Some(listener) => listener,
                    none => none.insert(Listener::load(model)?),
                };
                let source = sources.get_mut(&file).expect("every speech file is open");
                let words = listener.words(source, prompt, |done| {
                    progress(stage.clone(), done);
                })?;
                library.keep_words(&file, prompt, &words)?;
                words
            }
        };
        words.insert(file, heard);
    }
    // The model takes gigabytes, and it is not needed again.
    drop(listener);

    let mut levels = Vec::new();
    for reel in &episode.reels {
        if reel.kind == TrackKind::Music {
            levels.push(None);
            continue;
        }
        let stage = Stage::Measuring(reel.name.clone());
        let length = reel.clips.iter().map(|c| c.0.at.end).max().unwrap_or(0);
        let mut own = Levels::new(episode.rate);
        let mut mono = Vec::new();
        for from in (0..length).step_by(BLOCK as usize) {
            let span = Span::new(from, (from + BLOCK).min(length));
            read(&mut sources, reel, span, &mut mono)?;
            own.push(&mono);
            progress(stage.clone(), span.end as f32 / length as f32);
        }
        levels.push(Some(own));
    }

    let mut speakers = Vec::new();
    let mut people = Vec::new();
    for (i, reel) in episode.reels.iter().enumerate() {
        let (TrackKind::Speech, Some(levels)) = (reel.kind, &levels[i]) else {
            continue;
        };
        speakers.push(i);
        people.push(Speaker {
            name: reel.name.clone(),
            words: on_the_timeline(reel, &words),
            levels: levels.clone(),
        });
    }
    let room = Room::listen(people, &style.hearing, episode.rate);
    Ok(Audio {
        episode,
        sources,
        room,
        speakers,
        levels,
        recordings: HashMap::new(),
    })
}

/// A track's name, as far as a file can have it.
fn file_name(track: &str) -> String {
    let plain = |c: char| {
        if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
            '_'
        } else {
            c
        }
    };
    track.chars().map(plain).collect::<String>().trim().into()
}

fn short(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The words that a reel's clips play, where they play them.
fn on_the_timeline(reel: &Reel, words: &HashMap<PathBuf, Vec<Word>>) -> Vec<Word> {
    let mut placed: Vec<Word> = Vec::new();
    for (clip, file) in &reel.clips {
        let shift = clip.at.start - clip.source_start;
        for word in words.get(file).into_iter().flatten() {
            let at = Span::new(word.at.start + shift, word.at.end + shift);
            // Half a word at the edge of a clip belongs to the clip that has more of it.
            if (clip.at.start..clip.at.end).contains(&((at.start + at.end) / 2)) {
                placed.push(Word { at, ..word.clone() });
            }
        }
    }
    placed.sort_by_key(|w| w.at.start);
    placed
}

/// One reel as it plays, in one channel. Quiet where there is no clip.
fn read(
    sources: &mut HashMap<PathBuf, Source>,
    reel: &Reel,
    span: Span,
    mono: &mut Vec<f64>,
) -> Result<()> {
    mono.clear();
    mono.resize(span.len().max(0) as usize, 0.0);
    let mut samples = Vec::new();
    for (clip, file) in reel.clips.iter().filter(|(c, _)| c.at.overlaps(span)) {
        let source = sources.get_mut(file).ok_or("a recording is not open")?;
        let part = Span::new(span.start.max(clip.at.start), span.end.min(clip.at.end));
        let shift = clip.source_start - clip.at.start;
        // A session may ask for a little more than the file has.
        let end = (part.end + shift).min(source.frames());
        if part.start + shift >= end {
            continue;
        }
        source.read(Span::new(part.start + shift, end), &mut samples)?;
        let channels = usize::from(source.format().channels);
        for (i, frame) in samples.chunks(channels).enumerate() {
            let at = part.start + i as i64;
            let fade = |length: i64, from: i64| {
                if from < length {
                    from as f64 / length as f64
                } else {
                    1.0
                }
            };
            let gain = fade(clip.fades.fade_in, at - clip.at.start)
                * fade(clip.fades.fade_out, clip.at.end - 1 - at);
            mono[(at - span.start) as usize] += gain * frame.iter().sum::<f64>() / channels as f64;
        }
    }
    Ok(())
}

/// Reads how loud a whole file is, and where its sounds are.
pub(crate) fn recording(source: &mut Source, hearing: &Hearing) -> Result<Recording> {
    let channels = usize::from(source.format().channels);
    let mut levels = Levels::new(source.format().rate);
    let mut samples = Vec::new();
    for from in (0..source.frames()).step_by(BLOCK as usize) {
        let to = (from + BLOCK).min(source.frames());
        source.read(Span::new(from, to), &mut samples)?;
        let mono: Vec<f64> = (samples.chunks(channels))
            .map(|frame| frame.iter().sum::<f64>() / channels as f64)
            .collect();
        levels.push(&mono);
    }
    Ok(Recording {
        length: source.frames(),
        sounds: levels.sounds(hearing),
    })
}

impl Audio {
    /// What was opened.
    pub fn episode(&self) -> &Episode {
        &self.episode
    }

    pub(crate) fn speakers(&self) -> &[Speaker] {
        self.room.speakers()
    }

    /// Looks for everything the show wants cut.
    pub fn find(&self, style: &ShowStyle) -> Found {
        let music = self.episode.music();
        let nothing = Found::default();
        let found = match (style.ums, style.shorten_pauses) {
            (true, true) => self.room.everything(&music, &style.pauses, &style.joins),
            (true, false) => self.room.ums(&style.joins),
            (false, true) => (self.room).pauses(&[], &music, &style.pauses, &style.joins),
            (false, false) => nothing,
        };
        // Speech ends before the episode does if music plays it out, but a cut stays inside both.
        let length = self.episode.length();
        let fits = |p: &editor_core::Proposal| p.cut.reach().end <= length;
        Found {
            proposals: found.proposals.into_iter().filter(fits).collect(),
            ..found
        }
    }

    /// Looks for longer parts that may not belong in the episode, and how each would be cut.
    pub fn find_parts(&self, style: &ShowStyle, known: &Phrases) -> Vec<(FoundPart, Cut)> {
        if !style.parts {
            return Vec::new();
        }
        let length = self.episode.length();
        let found = find_parts(self.room.speakers(), known, length, self.episode.rate);
        let cut = |part: FoundPart| {
            let cut = self.take_out(part.said, style);
            (part, cut)
        };
        found.into_iter().map(cut).collect()
    }

    /// The cut that takes out what is said in `said`.
    pub fn take_out(&self, said: Span, style: &ShowStyle) -> Cut {
        self.room
            .take_out(said, &style.joins, self.episode.length())
    }

    /// How the episode starts and ends, by the words said between two moments.
    pub fn phrases(&self, starts: i64, ends: i64) -> Phrases {
        phrases(self.room.speakers(), starts, ends)
    }

    /// A stretch of one reel, in one channel.
    pub fn play(&mut self, reel: usize, from: f64, to: f64) -> Result<Vec<f32>> {
        let rate = self.episode.rate;
        let reel = self.episode.reels.get(reel).ok_or("no such track")?;
        let from = samples(from, rate).max(0);
        let span = Span::new(
            from,
            samples(to, rate).clamp(from, from + 120 * i64::from(rate)),
        );
        let mut mono = Vec::new();
        read(&mut self.sources, reel, span, &mut mono)?;
        Ok(mono.into_iter().map(|s| s as f32).collect())
    }

    /// Writes stretches of the episode one after another, a second apart, as one WAV for each track
    /// that is not music. All are the same length, so they stay together in an audio editor.
    pub(crate) fn write_stretches(&mut self, stretches: &[Span], folder: &Path) -> Result<()> {
        let rate = self.episode.rate;
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        std::fs::create_dir(folder).map_err(crate::ProjectError::about(folder.display()))?;
        // Enough that a stretch does not start or end with a click.
        let ramp = i64::from(rate) / 100;
        let mut mono = Vec::new();
        for reel in self
            .episode
            .reels
            .iter()
            .filter(|r| r.kind != TrackKind::Music)
        {
            let path = folder.join(format!("{}.wav", file_name(&reel.name)));
            let wrong = |e: hound::Error| format!("{}: {e}", path.display());
            let mut file = hound::WavWriter::create(&path, spec).map_err(wrong)?;
            for (i, stretch) in stretches.iter().enumerate() {
                let silence = if i == 0 { 0 } else { rate };
                for _ in 0..silence {
                    file.write_sample(0.0_f32).map_err(wrong)?;
                }
                for from in (stretch.start..stretch.end).step_by(BLOCK as usize) {
                    let span = Span::new(from, (from + BLOCK).min(stretch.end));
                    read(&mut self.sources, reel, span, &mut mono)?;
                    for (at, sample) in (from..).zip(&mono) {
                        let edge = (at - stretch.start).min(stretch.end - 1 - at);
                        let gain = (edge as f64 / ramp as f64).min(1.0);
                        file.write_sample((sample * gain) as f32).map_err(wrong)?;
                    }
                }
            }
            file.finalize().map_err(wrong)?;
        }
        Ok(())
    }

    /// How loud each reel is over the whole episode, 0 to 1 in `steps` steps, or `None` for music.
    pub fn overview(&self, steps: usize) -> Vec<Option<Vec<f32>>> {
        let length = self.episode.length();
        (self.levels.iter())
            .map(|levels| Some(levels.as_ref()?.peaks(length, steps)))
            .collect()
    }

    /// Words said in a stretch, as speaker's reel and word.
    pub fn words(&self, span: Span) -> Vec<(usize, &Word)> {
        let said = self.speakers.iter().zip(self.room.speakers());
        let mut words: Vec<(usize, &Word)> = said
            .flat_map(|(reel, s)| s.words.iter().map(move |w| (*reel, w)))
            .filter(|(_, w)| w.at.overlaps(span))
            .collect();
        words.sort_by_key(|(_, w)| w.at.start);
        words
    }

    /// Breaths heard in a stretch, as speaker's reel and place.
    pub fn breaths(&self, span: Span) -> Vec<(usize, Span)> {
        let all = self.speakers.iter().zip(self.room.breaths());
        all.flat_map(|(reel, b)| b.into_iter().map(move |b| (*reel, b)))
            .filter(|(_, b)| b.overlaps(span))
            .collect()
    }

    /// What the ends of clips need to know of a file that is open.
    pub fn recording(&mut self, file: &Path, hearing: &Hearing) -> Result<Recording> {
        if let Some(known) = self.recordings.get(file) {
            return Ok(known.clone());
        }
        let source = (self.sources.get_mut(file))
            .ok_or_else(|| format!("{} is not open", file.display()))?;
        let heard = recording(source, hearing)?;
        self.recordings.insert(file.to_owned(), heard.clone());
        Ok(heard)
    }
}
