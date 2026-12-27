use crate::progress::{Together, Tracker};
use crate::spectrum::{ROWS, Spectrum, shade};
use crate::{
    Episode, Library, Progress, Reel, Result, ShowStyle, Step, TrackKind, samples, sources,
};
use editor_audio::Source;
use editor_core::{Cut, Own, Proposal, Recording, Span};
use editor_find::{
    Found, FoundPart, Hearing, Levels, Noise, Phrases, Room, Sound, Speaker, Word, find_parts,
    phrases,
};
use editor_words::{Listener, PROMPT};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How much of a file is read at a time.
const BLOCK: i64 = 1 << 16;

/// How far from the others a cut may be put on one track, in seconds, to find it a quiet place.
const FAR: f64 = 2.0;

/// What the one who asked for it to stop is told, if they still listen.
const STOPPED: &str = "stopped";

/// An episode's recordings, open and listened to.
pub struct Audio {
    episode: Episode,
    sources: HashMap<PathBuf, Source>,
    room: Room,
    /// Which reel each speaker in the room is.
    speakers: Vec<usize>,
    /// What to do about every sound someone makes while they say nothing (N1).
    noises: Vec<Proposal>,
    /// Every such sound that the session leaves out already (N6).
    left_out: Vec<Proposal>,
    /// Loudness of each reel that is not music, for drawing.
    levels: Vec<Option<Levels>>,
    recordings: HashMap<PathBuf, Recording>,
    /// The loudest frequency on each reel that a picture was made of, in dB.
    loudest: HashMap<usize, f64>,
}

/// About how long the work on an hour of one recording takes, in seconds on a desktop with a
/// graphics card. Only for how the bar is shared out.
mod takes {
    pub const UNPACKING: f64 = 4.0;
    pub const LISTENING: f64 = 80.0;
    pub const MEASURING: f64 = 2.0;
    /// However long the recordings are.
    pub const LOADING: f64 = 3.0;
}

/// Opens every recording and listens to it. Words that were written down before are used again.
/// `tell` hears how far it is, and stops it with an error by answering `false`.
pub fn listen(
    episode: Episode,
    style: &ShowStyle,
    library: &Library,
    model: Option<&Path>,
    mut tell: impl FnMut(&Progress) -> bool,
) -> Result<Audio> {
    let files = sources(&episode, |kind| kind != TrackKind::Music);
    let speech = sources(&episode, |kind| kind == TrackKind::Speech);
    let prompt = style.prompt.as_deref().unwrap_or(PROMPT);
    let mut words = HashMap::new();
    for file in &speech {
        if let Some(known) = library.words(file, prompt)? {
            words.insert(file.clone(), known);
        }
    }
    let new: Vec<_> = (speech.into_iter())
        .filter(|file| !words.contains_key(file))
        .collect();
    let model = match model {
        None if !new.is_empty() => {
            return Err("this build has no Whisper model to listen with".into());
        }
        model => model,
    };

    // How long each file is, as far as the episode plays it.
    let mut lengths: HashMap<&Path, i64> = HashMap::new();
    for (clip, file) in episode.reels.iter().flat_map(|r| &r.clips) {
        let length = lengths.entry(file).or_default();
        *length = (*length).max(clip.source_start + clip.at.len());
    }
    let hours = |file: &PathBuf| lengths[file.as_path()] as f64 / f64::from(episode.rate) / 3600.0;
    let measured: Vec<_> = (episode.reels.iter().enumerate())
        .filter(|(_, reel)| reel.kind != TrackKind::Music)
        .map(|(i, reel)| (i, reel.clips.iter().map(|c| c.0.at.end).max().unwrap_or(0)))
        .collect();
    let to_measure: f64 = measured.iter().map(|(_, length)| *length as f64).sum();
    let mut opening = Together::new(files.iter().enumerate().map(|(i, file)| (i, hours(file))));
    let packed = |file: &&PathBuf| {
        file.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("flac"))
    };
    // They are unpacked at the same time, so the longest one counts.
    let unpacked = files.iter().filter(packed).map(hours).fold(0.0, f64::max);
    let plan = [
        (Step::Open, unpacked * takes::UNPACKING),
        (
            Step::Measure,
            to_measure / f64::from(episode.rate) / 3600.0 * takes::MEASURING,
        ),
        (
            Step::Load,
            if new.is_empty() { 0.0 } else { takes::LOADING },
        ),
        (
            Step::Listen,
            new.iter().map(hours).sum::<f64>() * takes::LISTENING,
        ),
    ];
    let mut tracker = Tracker::new(&plan, &mut tell);

    // Unpacking an hour of FLAC takes a while, and each file only needs one core.
    let (say, said) = std::sync::mpsc::channel();
    let mut going = tracker.tell(Step::Open, "", 0.0);
    let opened: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (files.iter().enumerate())
            .map(|(i, file)| {
                let say = say.clone();
                scope.spawn(move || {
                    let source = Source::open_with(file, |done| _ = say.send((i, done)));
                    _ = say.send((i, 1.0));
                    source
                })
            })
            .collect();
        // So that it ends with the last thread.
        drop(say);
        for (i, done) in said {
            going &= tracker.tell(Step::Open, "", opening.at(&i, done));
        }
        (threads.into_iter())
            .map(|one| one.join().expect("opening a file does not panic"))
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
    if !going {
        return Err(STOPPED.into());
    }

    let mut levels = vec![None; episode.reels.len()];
    // What a session leaves out of a track, played as well (N6).
    let filled: Vec<Option<Reel>> = episode.reels.iter().map(Reel::filled).collect();
    let mut filled_levels = vec![None; episode.reels.len()];
    let mut before = 0;
    for (i, length) in measured {
        let reel = &episode.reels[i];
        let mut own = Levels::new(episode.rate);
        let mut all = Levels::new(episode.rate);
        let mut mono = Vec::new();
        for from in (0..length).step_by(BLOCK as usize) {
            let span = Span::new(from, (from + BLOCK).min(length));
            read(&mut sources, reel, span, &mut mono)?;
            own.push(&mono);
            if let Some(filled) = &filled[i] {
                read(&mut sources, filled, span, &mut mono)?;
                all.push(&mono);
            }
            let done = (before + span.end) as f64 / to_measure;
            if !tracker.tell(Step::Measure, &reel.name, done as f32) {
                return Err(STOPPED.into());
            }
        }
        before += length;
        levels[i] = Some(own);
        filled_levels[i] = filled[i].is_some().then_some(all);
    }

    if let (Some(model), false) = (model, new.is_empty()) {
        if !tracker.tell(Step::Load, "", 0.0) {
            return Err(STOPPED.into());
        }
        let talk: Vec<_> = (new.iter())
            .map(|file| {
                Talk::of(
                    file,
                    lengths[file.as_path()],
                    &episode,
                    &levels,
                    &style.hearing,
                )
            })
            .collect();
        let all: f64 = talk.iter().map(|talk| talk.work(1.0)).sum();
        let mut before = 0.0;
        // The model takes gigabytes, and it is gone at the end of this block.
        let mut listener = Listener::load(model)?;
        for (i, (file, talk)) in new.iter().zip(&talk).enumerate() {
            let what = match new.len() {
                1 => short(file),
                of => format!("{} ({} of {of})", short(file), i + 1),
            };
            let mut heard = |done| {
                let done = (before + talk.work(done)) / all;
                tracker.tell(Step::Listen, &what, done as f32)
            };
            if !heard(0.0) {
                return Err(STOPPED.into());
            }
            let source = sources.get_mut(file).expect("every speech file is open");
            let written = listener.words(source, prompt, heard)?;
            library.keep_words(file, prompt, &written)?;
            words.insert(file.clone(), written);
            before += talk.work(1.0);
        }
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
    let mut noises = Vec::new();
    for noise in room.noises() {
        let reel = &episode.reels[speakers[noise.speaker]];
        let sound = sound_of(&noise, reel, episode.rate, &mut sources)?;
        let proposal = room.take_noise(&noise, reel.plays_around(noise.at), sound);
        if proposal.cut.reach().end <= episode.length() {
            noises.push(proposal);
        }
    }

    // The same tracks with nothing left out, to hear what was.
    let mut left_out = Vec::new();
    let mut whole = room.speakers().to_vec();
    for (speaker, i) in whole.iter_mut().zip(&speakers) {
        if let (Some(reel), Some(levels)) = (&filled[*i], filled_levels[*i].take()) {
            speaker.words = on_the_timeline(reel, &words);
            speaker.levels = levels;
        }
    }
    let whole = Room::listen(whole, &style.hearing, episode.rate);
    for noise in whole.noises() {
        let i = speakers[noise.speaker];
        let kept = |at: i64| {
            episode.reels[i]
                .heard()
                .any(|(c, _)| c.at.start <= at && at < c.at.end)
        };
        if let (Some(reel), false) = (
            &filled[i],
            kept(i64::midpoint(noise.at.start, noise.at.end)),
        ) {
            let sound = sound_of(&noise, reel, episode.rate, &mut sources)?;
            left_out.push(whole.take_noise(&noise, reel.plays_around(noise.at), sound));
        }
    }
    Ok(Audio {
        episode,
        sources,
        room,
        speakers,
        noises,
        left_out,
        levels,
        recordings: HashMap::new(),
        loudest: HashMap::new(),
    })
}

/// How a noise sounds on the reel that has it.
fn sound_of(
    noise: &Noise,
    reel: &Reel,
    rate: u32,
    sources: &mut HashMap<PathBuf, Source>,
) -> Result<Sound> {
    // Long ones are the same all through.
    let some = noise.at.len().min(10 * i64::from(rate));
    let mut mono = Vec::new();
    let part = Span::new(noise.at.start, noise.at.start + some);
    read(sources, reel, part, &mut mono)?;
    Ok(Sound::of(&mono, rate))
}

/// Where the talk in a file is, because that is what takes Whisper its time.
struct Talk {
    /// How long the file is, in samples.
    length: i64,
    /// Its loud stretches, in its own samples.
    loud: Vec<Span>,
}

impl Talk {
    /// How long Whisper takes for quiet, compared with talk.
    const QUIET: f64 = 0.2;

    fn of(
        file: &Path,
        length: i64,
        episode: &Episode,
        levels: &[Option<Levels>],
        hearing: &Hearing,
    ) -> Self {
        let mut loud = Vec::new();
        for (reel, levels) in episode.reels.iter().zip(levels) {
            let clips = reel.heard().filter(|(_, played)| played == file);
            let clips: Vec<_> = clips.map(|(clip, _)| clip).collect();
            let Some(levels) = levels.as_ref().filter(|_| !clips.is_empty()) else {
                continue;
            };
            let sounds = levels.sounds(hearing);
            for clip in clips {
                let shift = clip.source_start - clip.at.start;
                loud.extend((sounds.iter()).filter(|s| s.overlaps(clip.at)).map(|s| {
                    let start = s.start.max(clip.at.start);
                    Span::new(start + shift, s.end.min(clip.at.end) + shift)
                }));
            }
        }
        Self { length, loud }
    }

    /// About how much work the first part of the file is, up to `done` of it, 0 to 1.
    fn work(&self, done: f32) -> f64 {
        let to = (self.length as f64 * f64::from(done)) as i64;
        let loud = (self.loud.iter()).map(|s| (s.end.min(to) - s.start).max(0));
        // Never nothing, so that it can be divided by.
        1.0 + to as f64 * Self::QUIET + loud.sum::<i64>() as f64 * (1.0 - Self::QUIET)
    }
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
    for (clip, file) in reel.heard() {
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
    for (clip, file) in reel.heard().filter(|(c, _)| c.at.overlaps(span)) {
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
pub(crate) fn recording(
    source: &mut Source,
    hearing: &Hearing,
    mut progress: impl FnMut(f32),
) -> Result<Recording> {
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
        progress(to as f32 / source.frames() as f32);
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

    /// The files that were opened and how many samples a channel has.
    pub(crate) fn files(&self) -> impl Iterator<Item = (&Path, i64)> {
        self.sources
            .iter()
            .map(|(file, s)| (file.as_path(), s.frames()))
    }

    /// Whether [`Audio::recording`] answers at once.
    pub(crate) fn is_measured(&self, file: &Path) -> bool {
        self.recordings.contains_key(file)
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
        let found = Found {
            proposals: found.proposals.into_iter().filter(fits).collect(),
            ..found
        };
        let mut found = if style.talked_over {
            found
        } else {
            found.without_silencing()
        };
        if style.noises {
            found.proposals.extend(self.noises.iter().cloned());
        }
        found
    }

    /// Every sound that someone makes while they say nothing (N1).
    pub fn noises(&self) -> &[Proposal] {
        &self.noises
    }

    /// The sounds that someone makes while they say nothing and that the session leaves out already.
    pub fn left_out(&self) -> &[Proposal] {
        &self.left_out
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

    /// The cut that takes out words the person picked, and no others (L7). Where there is no pause
    /// beside them, its edge is where it is quietest between the last word that stays and the first
    /// that goes, as word times are loose.
    pub fn take_out_words(&mut self, said: Span, style: &ShowStyle) -> Result<Cut> {
        let mut cut = self.take_out(said, style);
        let length = self.episode.length();
        let middles = || {
            let words = self.room.speakers().iter().flat_map(|s| &s.words);
            words.map(|w| i64::midpoint(w.at.start, w.at.end))
        };
        let inside = |at: &i64| *at > said.start && *at < said.end;
        let first = middles().filter(inside).min().unwrap_or(said.start);
        let last = middles().filter(inside).max().unwrap_or(said.end);
        // An um is in what counts as a pause, so an edge that leaves some of that can be in the um.
        // Most of the first and the last word goes, whatever they are.
        let most = samples(0.05, self.episode.rate).min(said.len() / 4);
        let (first, last) = (first.min(said.start + most), last.max(said.end - most));
        let before = middles().filter(|at| *at <= said.start).max().unwrap_or(0);
        let after = middles().filter(|at| *at >= said.end).min();
        let after = after.unwrap_or(length);
        // For the same reason an edge can be in the middle of an um that stays.
        let ums = self.room.speakers().iter().flat_map(|s| &s.words);
        let ums: Vec<Span> = (ums.filter(|w| editor_find::is_um(&w.text)))
            .map(|w| w.at)
            .filter(|at| {
                let middle = i64::midpoint(at.start, at.end);
                middle <= said.start || middle >= said.end
            })
            .collect();
        let splits = |edge: i64| ums.iter().any(|um| um.start < edge && edge < um.end);
        let mut tight = false;
        if splits(cut.cut_out) || cut.cut_out < before || cut.cut_out > first {
            cut.cut_out = self.quietest(Span::new(before, first), said.start)?;
            tight = true;
        }
        if splits(cut.cut_in) || cut.cut_in < last || cut.cut_in > after {
            cut.cut_in = self.quietest(Span::new(last, after), said.end)?;
            tight = true;
        }
        cut.cut_in = cut.cut_in.max(cut.cut_out + 1);
        if tight {
            let shortest = samples(style.joins.min_fade, self.episode.rate);
            // What is before the start or after the end cannot be faded into.
            let room = cut.cut_out.min(length - cut.cut_in) * 2;
            cut.fade = shortest.min(cut.removed()).min(room).max(0);
        }
        Ok(cut)
    }

    /// Where the least is heard in a stretch, all speakers taken together and not far from `near`.
    fn quietest(&mut self, within: Span, near: i64) -> Result<i64> {
        let rate = self.episode.rate;
        let far = samples(0.4, rate);
        let within = Span::new(within.start.max(near - far), within.end.min(near + far));
        let step = samples(0.01, rate).max(1);
        if within.len() < 3 * step {
            return Ok(near.clamp(within.start, within.end.max(within.start)));
        }
        let seconds = |at: i64| at as f64 / f64::from(rate);
        let mut loud = vec![0.0; usize::try_from(within.len() / step).unwrap_or(0)];
        for reel in self.speakers.clone() {
            let heard = self.play(reel, seconds(within.start), seconds(within.end))?;
            for (sum, part) in loud.iter_mut().zip(heard.chunks(step as usize)) {
                *sum += part.iter().map(|s| f64::from(s * s)).sum::<f64>();
            }
        }
        let quiet = |i: &usize| loud[i - 1] + loud[*i] + loud[i + 1];
        let best = (1..loud.len() - 1).min_by(|a, b| quiet(a).total_cmp(&quiet(b)));
        Ok(best.map_or(near, |i| within.start + i as i64 * step + step / 2))
    }

    /// Where a cut takes the least from one reel: as near as can be to where the others have it, and
    /// not where `taken` says something else is done to that reel (T6).
    pub(crate) fn quiet_place(&mut self, reel: usize, cut: Cut, taken: &[Span]) -> Result<Own> {
        let rate = self.episode.rate;
        let step = samples(0.01, rate).max(1);
        let far = samples(FAR, rate) / step;
        let seconds = |at: i64| at as f64 / f64::from(rate);
        let from = cut.reach().start - far * step;
        let to = cut.reach().end + (far + 1) * step;
        let start = from.max(0);
        let heard = self.play(reel, seconds(start), seconds(to))?;
        // How loud each step is, more than what is always there.
        let mut loud: Vec<f64> = (heard.chunks(step as usize))
            .map(|part| part.iter().map(|s| f64::from(s * s)).sum())
            .collect();
        let mut sorted = loud.clone();
        sorted.sort_by(f64::total_cmp);
        let background = sorted.get(sorted.len() / 10).map_or(0.0, |b| b * 4.0);
        loud.iter_mut()
            .for_each(|l| *l = (*l - background).max(0.0));
        let length = self.episode.length();
        let places = (-far..=far).filter_map(|n| {
            let by = n * step;
            let there = Span::new(cut.reach().start + by, cut.reach().end + by);
            let free = there.start >= 0 && there.end <= length;
            if !free || taken.iter().any(|t| t.overlaps(there)) {
                return None;
            }
            let (a, b) = ((there.start - start) / step, (there.end - start) / step);
            let lost: f64 = (loud.iter().take(b as usize + 1).skip(a as usize)).sum();
            Some((by, lost))
        });
        let places: Vec<(i64, f64)> = places.collect();
        let most = places.iter().map(|p| p.1).fold(0.0, f64::max);
        // Next to nothing is as good as nothing, if it is nearer.
        let share = |lost: f64| if lost <= most * 0.01 { 0.0 } else { lost };
        let best = (places.iter())
            .min_by(|a, b| (share(a.1).total_cmp(&share(b.1))).then(a.0.abs().cmp(&b.0.abs())));
        Ok(Own {
            by: best.map_or(0, |p| p.0),
            fade: cut.fade,
            longer: editor_core::Longer::default(),
        })
    }

    /// From the first word said in a stretch to the last, or nothing if none is.
    pub fn spoken(&self, span: Span) -> Option<Span> {
        let words = self.room.speakers().iter().flat_map(|s| &s.words);
        let inside = words.map(|w| w.at).filter(|at| {
            let middle = i64::midpoint(at.start, at.end);
            middle > span.start && middle < span.end
        });
        inside.reduce(|a, b| Span::new(a.start.min(b.start), a.end.max(b.end)))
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

    /// Which frequencies are heard on a reel from `from` to `to`, in `columns` columns of
    /// [`ROWS`] shades, the lowest frequency first (V2). One shade means the same loudness all
    /// through a reel, so stretches can be compared.
    pub fn spectrum(&mut self, reel: usize, from: f64, to: f64, columns: usize) -> Result<Vec<u8>> {
        let rate = self.episode.rate;
        let length = self.episode.length() as f64 / f64::from(rate);
        let mut look = Spectrum::new(rate);
        let loudest = match self.loudest.get(&reel) {
            Some(known) => *known,
            None => {
                // Few looks are enough to know how loud someone talks.
                let some = self.loudness(&mut look, reel, 0.0, length, 1500, 1)?;
                let mut tops: Vec<f64> = (some.chunks(ROWS))
                    .map(|column| column.iter().copied().fold(f64::MIN, f64::max))
                    .collect();
                tops.sort_by(f64::total_cmp);
                let loudest = tops[tops.len() * 98 / 100].max(-60.0);
                self.loudest.insert(reel, loudest);
                loudest
            }
        };
        // Between two columns that are far apart something short would be missed.
        let apart = (to - from) / columns as f64 * f64::from(rate);
        let looks = (apart / look.size() as f64 * 2.0).ceil().clamp(1.0, 6.0) as usize;
        let loud = self.loudness(&mut look, reel, from, to, columns, looks)?;
        Ok(loud.into_iter().map(|l| shade(l, loudest)).collect())
    }

    /// The loudest of `looks` looks in each of `columns` parts of a stretch, for each row.
    fn loudness(
        &mut self,
        look: &mut Spectrum,
        reel: usize,
        from: f64,
        to: f64,
        columns: usize,
        looks: usize,
    ) -> Result<Vec<f64>> {
        let rate = self.episode.rate;
        let reel = self.episode.reels.get(reel).ok_or("no such track")?;
        let size = look.size() as i64;
        let steps = columns * looks;
        let apart = (to - from) * f64::from(rate) / steps as f64;
        // Looks that overlap are read together.
        let ahead = if apart < size as f64 { BLOCK } else { size };
        let mut held = Span::new(0, 0);
        let mut mono = Vec::new();
        let mut rows = [0.0; ROWS];
        let mut all = vec![f64::MIN; columns * ROWS];
        for step in 0..steps {
            let middle = from * f64::from(rate) + (step as f64 + 0.5) * apart;
            let start = middle as i64 - size / 2;
            if start < held.start || start + size > held.end {
                held = Span::new(start, start + ahead.max(size));
                read(&mut self.sources, reel, held, &mut mono)?;
            }
            let at = (start - held.start) as usize;
            look.look(&mono[at..at + size as usize], &mut rows);
            let column = &mut all[step / looks * ROWS..][..ROWS];
            for (out, row) in column.iter_mut().zip(&rows) {
                *out = out.max(*row);
            }
        }
        Ok(all)
    }

    /// Writes stretches of the episode one after another, a second apart, as one WAV for each track
    /// that is not music. All are the same length, so they stay together in an audio editor.
    pub(crate) fn write_stretches(
        &mut self,
        stretches: &[Span],
        folder: &Path,
        mut progress: impl FnMut(&str, f32),
    ) -> Result<()> {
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
        let reels = self.episode.reels.iter();
        let reels: Vec<_> = reels.filter(|r| r.kind != TrackKind::Music).collect();
        let all = reels.len() as i64 * stretches.iter().map(|s| s.len()).sum::<i64>();
        let mut written = 0;
        for reel in reels {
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
                    written += span.len();
                    progress(&reel.name, written as f32 / all as f32);
                }
            }
            file.finalize().map_err(wrong)?;
        }
        Ok(())
    }

    /// How loud each reel is in a stretch, 0 to 1 in `steps` steps, or `None` for music.
    pub fn overview(&self, of: Span, steps: usize) -> Vec<Option<Vec<f32>>> {
        (self.levels.iter())
            .map(|levels| Some(levels.as_ref()?.peaks(of, steps)))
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

    /// The same if it is known already, and what was found out elsewhere.
    pub fn measured(&self, file: &Path) -> Option<Recording> {
        self.recordings.get(file).cloned()
    }

    /// Remembers what [`handoff::recording`](crate::handoff::recording) found.
    pub fn keep_measured(&mut self, file: &Path, recording: Recording) {
        self.recordings.insert(file.to_owned(), recording);
    }

    /// What the ends of clips need to know of a file that is open.
    pub fn recording(
        &mut self,
        file: &Path,
        hearing: &Hearing,
        progress: impl FnMut(f32),
    ) -> Result<Recording> {
        if let Some(known) = self.recordings.get(file) {
            return Ok(known.clone());
        }
        let source = (self.sources.get_mut(file))
            .ok_or_else(|| format!("{} is not open", file.display()))?;
        let heard = recording(source, hearing, progress)?;
        self.recordings.insert(file.to_owned(), heard.clone());
        Ok(heard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talk_takes_whisper_longer_than_quiet() {
        let talk = |loud: &[(i64, i64)]| Talk {
            length: 1000,
            loud: loud.iter().map(|(a, b)| Span::new(*a, *b)).collect(),
        };
        let much = talk(&[(0, 400), (500, 700)]);
        let little = talk(&[(100, 200)]);
        assert!(much.work(1.0) > 2.0 * little.work(1.0));
        assert!((much.work(0.55) - (1.0 + 550.0 * 0.2 + 450.0 * 0.8)).abs() < 1.0);
        assert!(talk(&[]).work(0.0) > 0.0);
    }
}
