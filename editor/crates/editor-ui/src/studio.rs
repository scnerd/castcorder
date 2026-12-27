use crate::read;
use editor_core::{
    Cut, Decision, Kind, Longer, Own, Recording, Review, Span, Suggestion, SuggestionId,
};
use editor_project::{
    Audio, Choice, Flag, FoundPart, Input, Library, LooseFile, Part, PartKind, Preferences,
    Progress, Project, ProjectTrack, Result, Setting, Show, ShowStyle, Step, TrackKind, episode,
    follow, guess_kind, handoff, listen, samples,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Everything the window shows, and the work behind it.
///
/// Calls answer at once. What takes longer runs on a thread of its own, and the page asks how far
/// it is.
#[derive(Clone)]
pub struct Studio(Arc<Shared>);

struct Shared {
    library: Library,
    model: Option<PathBuf>,
    desk: Mutex<Desk>,
    /// Apart from the desk, so playing a cut never waits for an answer to be saved.
    audio: Mutex<Option<Audio>>,
    job: Mutex<Job>,
    /// Never held together with the desk or the audio.
    follow: Mutex<Follow>,
    /// Held while a recording is measured, so that none is measured twice. Taken before the others.
    measuring: Mutex<()>,
}

/// The cut copy that follows every answer, and the work on it.
#[derive(Default)]
struct Follow {
    /// The project as it was last changed, until that is written, and when that was.
    due: Option<(Project, Instant)>,
    /// Whether a thread is at it.
    busy: bool,
    /// Whether the person asked for another copy, and the last one stays as it is.
    another: bool,
    /// Which project the rest is about.
    id: String,
    /// The copy that the person has made their own, if that is why there is another now.
    left: Option<PathBuf>,
    error: Option<String>,
}

/// How long nothing has to change before the cut copy is written.
const PAUSE: Duration = Duration::from_millis(800);

/// Changes that come in many small steps while something is dragged.
#[derive(Clone, Copy, PartialEq)]
enum Run {
    /// Of the settings.
    Tune,
    /// Of the line from which cuts of a kind are accepted.
    Line(Kind),
}

#[derive(Default)]
struct Desk {
    project: Option<Project>,
    /// The review before each change, the last one at the end.
    past: Vec<Project>,
    /// What the last change was a step of, so one more of those is part of the same change.
    run: Option<Run>,
    handoff: Option<Value>,
}

/// Work that is going on, or what became of it.
#[derive(Default, Clone)]
struct Job {
    /// Counts jobs, so one that was left behind cannot speak for its successor.
    number: u64,
    running: bool,
    /// What it is for: `listen`, `ask` or `write`.
    kind: &'static str,
    /// Everything it has to do, and how much of the time each is expected to take.
    steps: Vec<(String, f32)>,
    /// Which of them it is at, and with which file or track.
    at: usize,
    what: String,
    /// How much of all of it is done, 0 to 1.
    done: f32,
    started: Option<Instant>,
    error: Option<String>,
}

/// How many changes can be undone.
const UNDO: usize = 200;

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere leaves nothing half-changed that saving would make worse.
    of.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Deserialize)]
struct Said {
    id: SuggestionId,
    decision: Decision,
}

/// The score from which cuts of a kind are accepted unheard, or none.
#[derive(Deserialize)]
struct Line {
    kind: Kind,
    score: Option<f64>,
}

#[derive(Deserialize)]
struct Edges {
    id: SuggestionId,
    cut_out: f64,
    cut_in: f64,
    fade: f64,
    #[serde(default)]
    longer: (f64, f64),
    /// Where it falls on tracks that do not go along, if that changes.
    own: Option<BTreeMap<String, OwnEdges>>,
    /// Whether it only silences who says it, if that changes.
    quiet: Option<bool>,
}

/// How much later a cut falls on one track, and its fade there, in seconds.
#[derive(Deserialize)]
struct OwnEdges {
    by: f64,
    fade: f64,
    #[serde(default)]
    longer: (f64, f64),
}

#[derive(Deserialize)]
struct Fit {
    id: SuggestionId,
    tracks: Vec<String>,
}

#[derive(Deserialize)]
struct Note {
    id: SuggestionId,
    marker: Option<String>,
}

/// A marker by itself: put there on one track or none, or taken away without a text. One that is
/// there keeps its track.
#[derive(Deserialize)]
struct Planted {
    at: f64,
    text: Option<String>,
    #[serde(default)]
    on: Option<String>,
}

/// What the person has listened to, or wants to hear again.
#[derive(Deserialize)]
struct Listened {
    from: f64,
    to: f64,
    heard: bool,
}

#[derive(Deserialize)]
struct Setup {
    name: String,
    style: ShowStyle,
    tracks: Vec<ProjectTrack>,
}

#[derive(Deserialize)]
struct Stretch {
    from: f64,
    to: f64,
}

/// How loud the tracks are, over all of the episode if nothing else is said.
#[derive(Deserialize)]
struct Overview {
    steps: usize,
    from: Option<f64>,
    to: Option<f64>,
}

#[derive(Deserialize)]
struct Play {
    track: usize,
    from: f64,
    to: f64,
}

/// A picture of the frequencies on one track.
#[derive(Deserialize)]
struct Columns {
    track: usize,
    from: f64,
    to: f64,
    steps: usize,
}

/// Where a part starts and ends, in seconds.
#[derive(Deserialize)]
struct PartEdges {
    part: Which,
    from: f64,
    to: f64,
}

/// Words the person picked in the transcript.
#[derive(Deserialize)]
struct Picked {
    from: f64,
    to: f64,
    /// What becomes of them, if they go.
    #[serde(default)]
    choice: Choice,
    /// The part on screen.
    part: Option<u64>,
    /// The small cuts that take some of them out.
    #[serde(default)]
    cuts: Vec<SuggestionId>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Which {
    There(u64),
    New(PartKind),
}

impl Studio {
    /// Keeps everything in `folder`, and listens with the Whisper model at `model`.
    pub fn open(folder: &Path, model: Option<PathBuf>) -> Result<Self> {
        Ok(Self(Arc::new(Shared {
            library: Library::open(folder)?,
            model,
            desk: Mutex::default(),
            audio: Mutex::default(),
            job: Mutex::default(),
            follow: Mutex::default(),
            measuring: Mutex::default(),
        })))
    }

    fn library(&self) -> &Library {
        &self.0.library
    }

    fn desk(&self) -> MutexGuard<'_, Desk> {
        lock(&self.0.desk)
    }

    /// Does one thing the page asks for, and says what the page should show now.
    pub(crate) fn call(&self, call: &str, input: Value) -> Result<Value> {
        match call {
            "state" => self.state(),
            "job" => Ok(self.job()),
            "open" => self.open_paths(read(input)?),
            "reopen" => self.reopen(&read::<String>(input)?),
            "forget" => {
                self.library().forget_project(&read::<String>(input)?)?;
                self.state()
            }
            "close" => {
                self.close();
                self.state()
            }
            "show" => self.choose_show(&read::<String>(input)?),
            "setup" => self.set_up(read(input)?),
            "answer" => {
                // Cuts that are heard together are answered together. What goes back in goes first,
                // as it may make room for the others (D5).
                let mut said: Vec<Said> = read(input)?;
                said.sort_by_key(|one| one.decision == Decision::Accepted);
                self.change(|p| {
                    said.iter()
                        .try_for_each(|one| p.answer(one.id, one.decision))
                })
            }
            "line" => {
                let line: Line = read(input)?;
                self.change_on(Run::Line(line.kind), |p| p.set_line(line.kind, line.score))
            }
            "rescore" => self.change(|p| {
                p.rescore();
                Ok(())
            }),
            "adjust" => {
                let edges: Edges = read(input)?;
                self.change(|p| {
                    let cut = Cut {
                        cut_out: samples(edges.cut_out, p.rate),
                        cut_in: samples(edges.cut_in, p.rate),
                        fade: samples(edges.fade, p.rate),
                        longer: longer(edges.longer, p.rate),
                    };
                    let now = p.review()?.get(edges.id).ok_or("no such cut")?;
                    let samples = |own: &OwnEdges| Own {
                        by: samples(own.by, p.rate),
                        fade: samples(own.fade, p.rate),
                        longer: longer(own.longer, p.rate),
                    };
                    let own = match &edges.own {
                        Some(own) => own.iter().map(|(t, o)| (t.clone(), samples(o))).collect(),
                        None => now.own().clone(),
                    };
                    let quiet = edges.quiet.unwrap_or(now.is_quiet());
                    p.reshape(edges.id, cut, own, quiet)
                })
            }
            "fit" => {
                let fit: Fit = read(input)?;
                self.change(|p| {
                    let mut audio = lock(&self.0.audio);
                    let audio = audio.as_mut().ok_or("the recordings are not open yet")?;
                    p.fit(fit.id, &fit.tracks, audio)
                })
            }
            "mark" => {
                let note: Note = read(input)?;
                self.change(|p| Ok(p.review_mut()?.mark(note.id, note.marker)?))
            }
            "choose" => {
                let (id, choice): (u64, Choice) = read(input)?;
                self.change(|p| p.choose(id, choice))
            }
            "mark_part" => {
                let (id, marker): (u64, Option<String>) = read(input)?;
                self.change(|p| p.mark_part(id, marker))
            }
            "heard" => self.heard(read(input)?),
            "shape_part" => {
                let (id, from, to, fade, more): (u64, f64, f64, f64, (f64, f64)) = read(input)?;
                self.change(|p| {
                    let cut = Cut {
                        cut_out: samples(from, p.rate),
                        cut_in: samples(to, p.rate),
                        fade: samples(fade, p.rate),
                        longer: longer(more, p.rate),
                    };
                    let audio = lock(&self.0.audio);
                    p.shape_part(
                        id,
                        cut,
                        audio.as_ref().ok_or("the recordings are not open yet")?,
                    )
                })
            }
            "flag" => {
                let planted: Planted = read(input)?;
                self.change(|p| {
                    let at = samples(planted.at, p.rate);
                    let was = p.notes.remove(&at);
                    if let Some(text) = planted.text {
                        let on = planted.on.or(was.and_then(|f| f.on));
                        p.notes.insert(at, Flag { text, on });
                    }
                    Ok(())
                })
            }
            "move_flag" => {
                let (from, to): (f64, f64) = read(input)?;
                self.change(|p| {
                    if let Some(flag) = p.notes.remove(&samples(from, p.rate)) {
                        p.notes.insert(samples(to, p.rate), flag);
                    }
                    Ok(())
                })
            }
            "listened" => {
                let desk = self.desk();
                let project = desk.project.as_ref().ok_or("nothing is open")?;
                self.library().doubt_heard(&project.id, &unheard(project))?;
                Ok(json!(self.library().heard(&project.id)?))
            }
            "listen" => {
                let desk = self.desk();
                let project = desk.project.as_ref().ok_or("nothing is open")?;
                let id = &project.id;
                self.library().doubt_heard(id, &unheard(project))?;
                for Listened { from, to, heard } in read::<Vec<Listened>>(input)? {
                    self.library().keep_heard(id, from, to, heard)?;
                }
                Ok(json!(null))
            }
            "part" => self.part(read(input)?),
            "cut_words" => {
                let words: Picked = read(input)?;
                self.change_words(&words, |p, said, audio| {
                    p.cut_words(said, words.choice, words.part, audio)
                })
            }
            "keep_words" => {
                let words: Picked = read(input)?;
                self.change_words(&words, |p, said, audio| {
                    p.keep_words(said, &words.cuts, audio)
                })
            }
            "settle" => self.settle(read(input)?),
            "ask_helper" => {
                self.ask_helper()?;
                self.state()
            }
            "stop" => {
                self.stop();
                self.state()
            }
            "tune" => {
                self.tune(read(input)?)?;
                let now = self.desk().project.clone();
                now.into_iter().for_each(|now| self.follow(now));
                self.state()
            }
            "adopt" => self.adopt(read(input)?),
            "undo" => self.undo(),
            "around" => self.around(read(input)?),
            "overview" => self.overview(read(input)?),
            "gaps" => self.gaps(),
            "preferences" => {
                let preferences: Preferences = read(input)?;
                let before = self.library().preferences();
                self.library().keep_preferences(&preferences)?;
                let project = self.desk().project.clone();
                if let (true, Some(project)) = (preferences.follow && !before.follow, project) {
                    self.follow(project);
                }
                Ok(json!(preferences))
            }
            "hand_over" => self.hand_over(read(input)?),
            "copy" => self.copy(),
            "save_copy" => {
                let project = self.desk().project.clone().ok_or("nothing is open")?;
                self.save(project);
                self.copy()
            }
            "new_copy" => {
                let project = self.desk().project.clone().ok_or("nothing is open")?;
                lock(&self.0.follow).another = true;
                self.save(project);
                self.copy()
            }
            "outtakes" => self.write_outtakes(),
            _ => Err(format!("there is no call {call:?}").into()),
        }
    }

    fn state(&self) -> Result<Value> {
        let wrong = self.library().preferences().wrong.clamp(0.001, 0.5);
        let desk = self.desk();
        let project = desk.project.as_ref();
        let mut state = json!({
            "defaults": ShowStyle::default(),
            "version": env!("CARGO_PKG_VERSION"),
            "preferences": self.library().preferences(),
            "job": self.job(),
            "undo": desk.past.len(),
            "handoff": desk.handoff,
            "project": project.map(|p| describe(p, wrong)).transpose()?,
        });
        if project.is_none_or(|p| p.review.is_none()) {
            let shows = self.library().shows()?;
            state["shows"] = json!(shows.iter().map(|s| &s.name).collect::<Vec<_>>());
            state["recent"] = json!(self.library().recent()?);
        }
        Ok(state)
    }

    fn job(&self) -> Value {
        let job = lock(&self.0.job);
        json!({
            "number": job.number,
            "running": job.running,
            "kind": job.kind,
            "steps": job.steps,
            "at": job.at,
            "what": job.what,
            "done": job.done,
            "took": job.started.map(|s| s.elapsed().as_secs_f32()),
            "error": job.error,
        })
    }

    /// Forgets the job that is running. Whatever it still finds is thrown away.
    fn stop(&self) {
        let mut job = lock(&self.0.job);
        *job = Job {
            number: job.number + 1,
            ..Job::default()
        };
    }

    fn close(&self) {
        *self.desk() = Desk::default();
        self.stop();
        // Playing may hold it for a moment. The unpacked recordings go with it.
        *lock(&self.0.audio) = None;
    }

    /// Opens a session or loose recordings. One that was opened before goes on where it was.
    fn open_paths(&self, paths: Vec<PathBuf>) -> Result<Value> {
        let is = |path: &Path, kind: &str| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(kind))
        };
        let mut files = Vec::new();
        let mut session = None;
        for path in paths {
            if is(&path, "sesx") {
                session = Some(path);
            } else if path.is_dir() {
                let inside = std::fs::read_dir(&path)?;
                let inside: std::io::Result<Vec<_>> = inside.map(|e| Ok(e?.path())).collect();
                files.extend((inside?.into_iter()).filter(|p| is(p, "wav") || is(p, "flac")));
            } else {
                files.push(path);
            }
        }
        let input = match session {
            Some(_) if !files.is_empty() => {
                return Err("open either a session or loose recordings, not both".into());
            }
            Some(path) => Input::Session(path),
            None if files.is_empty() => return Err("no recordings were found there".into()),
            None => {
                files.sort();
                Input::Files(
                    (files.into_iter())
                        .map(|path| LooseFile { path, at: 0.0 })
                        .collect(),
                )
            }
        };
        if let Some(known) = self.library().project(&Library::id_of(&input))? {
            return self.take_up(known);
        }
        let opened = episode(&input, guess_kind)?;
        if opened.reels.is_empty() {
            return Err("there is no audio in it".into());
        }
        // The show of the last project is the best guess.
        let last = self.library().recent()?.into_iter().next();
        let show = last.map_or("My show".into(), |r| r.show);
        let show = self.library().show(&show)?;
        let project = Project::new(name_of(&input), input, &opened, &show);
        self.close();
        self.desk().project = Some(project);
        self.state()
    }

    fn reopen(&self, id: &str) -> Result<Value> {
        let project = self.library().project(id)?.ok_or("no such project")?;
        self.take_up(project)
    }

    fn take_up(&self, project: Project) -> Result<Value> {
        self.close();
        let listened = project.review.is_some();
        self.desk().project = Some(project);
        if listened {
            self.start_listening(false)?;
        }
        self.state()
    }

    /// Moves an episode that is being set up to another show.
    fn choose_show(&self, name: &str) -> Result<Value> {
        if name.trim().is_empty() {
            return Err("the show needs a name".into());
        }
        let show = self.library().show(name)?;
        let mut desk = self.desk();
        let project = desk.project.as_mut().ok_or("nothing is open")?;
        project.belongs_to(&show);
        drop(desk);
        self.state()
    }

    /// Takes the settings and looks for cuts, listening first if that is still to be done.
    fn set_up(&self, setup: Setup) -> Result<Value> {
        setup.style.check()?;
        if lock(&self.0.job).running {
            return Err("it is still listening".into());
        }
        let mut desk = self.desk();
        let project = desk.project.as_mut().ok_or("nothing is open")?;
        let same = project.tracks == setup.tracks
            && project.style.hearing == setup.style.hearing
            && project.style.prompt == setup.style.prompt;
        project.name = setup.name.trim().into();
        project.style = setup.style;
        project.tracks = setup.tracks;
        self.library().keep_project(project)?;
        // The show remembers its style as soon as it is chosen, for the next episode.
        let mut show = self.library().show(&project.show)?;
        show.style = project.style.clone();
        for track in &project.tracks {
            show.tracks.insert(track.name.clone(), track.kind);
        }
        self.library().keep_show(&show)?;
        let audio = lock(&self.0.audio);
        if let (true, Some(audio)) = (same, audio.as_ref()) {
            let before = project.clone();
            find_again(project, audio, &show)?;
            self.library().keep_project(project)?;
            desk.past.push(before);
            desk.run = None;
            desk.handoff = None;
            drop((audio, desk));
        } else {
            drop((audio, desk));
            self.start_listening(true)?;
        }
        self.state()
    }

    /// Opens the recordings and listens to them on a thread of its own.
    fn start_listening(&self, find: bool) -> Result<()> {
        let project = self.desk().project.clone().ok_or("nothing is open")?;
        self.start("listen", "Opening the recordings", move |studio, number| {
            studio.work(project, find, number)
        });
        Ok(())
    }

    /// Does something that takes long on a thread of its own. `work` gets the job's number, and
    /// must leave everything alone once the job has another.
    fn start(
        &self,
        kind: &'static str,
        first: &str,
        work: impl FnOnce(&Self, u64) -> Result<()> + Send + 'static,
    ) {
        let number = {
            let mut job = lock(&self.0.job);
            *job = Job {
                number: job.number + 1,
                running: true,
                kind,
                steps: vec![(first.into(), 1.0)],
                started: Some(Instant::now()),
                ..Job::default()
            };
            job.number
        };
        let studio = self.clone();
        std::thread::spawn(move || {
            // Whatever goes wrong in there, the person must not be left waiting.
            let result = catch_unwind(AssertUnwindSafe(|| work(&studio, number)))
                .unwrap_or_else(|_| Err("something went wrong with these recordings".into()));
            let mut job = lock(&studio.0.job);
            if job.number == number {
                job.running = false;
                job.error = result.err().map(|e| e.to_string());
            }
        });
    }

    /// Says how far a job is, and answers whether anyone still waits for it.
    fn tell(&self, number: u64, now: &Progress) -> bool {
        let mut job = lock(&self.0.job);
        if job.number != number {
            return false;
        }
        job.steps = (now.steps.iter())
            .map(|(step, share)| (name_of_step(*step).into(), *share))
            .collect();
        job.at = now.at;
        job.what.clone_from(&now.what);
        job.done = now.done;
        true
    }

    fn work(&self, project: Project, find: bool, number: u64) -> Result<()> {
        let opened = episode(&project.input, |name| project.kind(name))?;
        let model = self.0.model.as_deref();
        let heard = listen(opened, &project.style, self.library(), model, |now| {
            self.tell(number, now)
        })?;
        let mut desk = self.desk();
        if lock(&self.0.job).number != number {
            return Ok(());
        }
        let now = desk.project.as_mut().ok_or("nothing is open")?;
        now.left_out = heard.left_out().iter().filter_map(|p| p.traits).collect();
        if find {
            now.propose(heard.find(&now.style), heard.episode().length())?;
            let show = self.library().show(&now.show)?;
            now.propose_parts(heard.find_parts(&now.style, &show.phrases));
            self.library().keep_project(now)?;
        } else if of_silent_tracks(now, &heard) {
            // It was found when a muted track still counted (V3).
            now.propose(heard.find(&now.style), heard.episode().length())?;
            self.library().keep_project(now)?;
        } else if now.wants_noises() {
            // It was found before noises were looked for (N1).
            now.propose_noises(heard.find(&now.style))?;
            self.library().keep_project(now)?;
        }
        *lock(&self.0.audio) = Some(heard);
        let now = now.clone();
        drop(desk);
        self.measure_ahead(now.clone(), number);
        // Something may have been in the way of its cut copy the last time.
        let copy = self.library().copy(&now.id)?;
        if copy.is_none_or(|copy| !copy.is_written()) {
            self.follow(now);
        }
        Ok(())
    }

    /// Changes the project, saves it, and makes the change something that can be undone.
    fn change(&self, change: impl FnOnce(&mut Project) -> Result<()>) -> Result<Value> {
        self.change_in(None, change)
    }

    /// The same for one step of many. Undoing takes back all that came after each other.
    fn change_on(
        &self,
        run: Run,
        change: impl FnOnce(&mut Project) -> Result<()>,
    ) -> Result<Value> {
        self.change_in(Some(run), change)
    }

    fn change_in(
        &self,
        run: Option<Run>,
        change: impl FnOnce(&mut Project) -> Result<()>,
    ) -> Result<Value> {
        let mut desk = self.desk();
        let project = desk.project.as_mut().ok_or("nothing is open")?;
        let before = project.clone();
        if let Err(error) = change(project).and_then(|()| self.library().keep_project(project)) {
            *project = before;
            return Err(error);
        }
        desk.handoff = None;
        if run.is_none() || desk.run != run {
            desk.past.push(before);
        }
        desk.run = run;
        if desk.past.len() > UNDO {
            desk.past.remove(0);
        }
        let now = desk.project.clone();
        drop(desk);
        now.into_iter().for_each(|now| self.follow(now));
        self.state()
    }

    /// Has the person's language model look for longer parts, on a thread of its own.
    fn ask_helper(&self) -> Result<()> {
        let helper = self.library().preferences().helper;
        let transcript = {
            let audio = lock(&self.0.audio);
            let audio = audio.as_ref().ok_or("the recordings are not open yet")?;
            audio.transcript()
        };
        let stage = format!("Asking {}", helper.model);
        self.start("ask", &stage, move |studio, number| {
            let found = helper.read(&transcript, |answered, of| {
                let mut job = lock(&studio.0.job);
                if job.number == number {
                    job.what = format!("question {} of {of}", answered + 1);
                    job.done = answered as f32 / of as f32;
                }
                job.number == number
            })?;
            let mut desk = studio.desk();
            if lock(&studio.0.job).number != number {
                return Ok(());
            }
            let audio = lock(&studio.0.audio);
            let audio = audio.as_ref().ok_or("the recordings are not open yet")?;
            let project = desk.project.as_mut().ok_or("nothing is open")?;
            let before = project.clone();
            let style = project.style.clone();
            let cut = |part: FoundPart| {
                let cut = audio.take_out(part.said, &style);
                (part, cut)
            };
            project.add_parts(found.into_iter().map(cut).collect());
            studio.library().keep_project(project)?;
            desk.past.push(before);
            Ok(())
        });
        Ok(())
    }

    /// Moves a part's edges to what the person pointed at, or makes one where nothing was found.
    fn part(&self, edges: PartEdges) -> Result<Value> {
        let project = self.desk().project.clone().ok_or("nothing is open")?;
        let said = Span::new(
            samples(edges.from, project.rate),
            samples(edges.to, project.rate),
        );
        if said.is_empty() {
            return Err("a part has to end after it starts".into());
        }
        let cut = {
            let mut audio = lock(&self.0.audio);
            let audio = audio.as_mut().ok_or("the recordings are not open yet")?;
            audio.take_out_words(said, &project.style)?
        };
        self.change(|p| match edges.part {
            Which::There(id) => p.move_part(id, said, cut),
            Which::New(kind) => p.point_out(kind, said, cut),
        })
    }

    fn change_words(
        &self,
        words: &Picked,
        change: impl FnOnce(&mut Project, Span, &mut Audio) -> Result<()>,
    ) -> Result<Value> {
        self.change(|p| {
            let said = Span::new(samples(words.from, p.rate), samples(words.to, p.rate));
            let mut audio = lock(&self.0.audio);
            let audio = audio.as_mut().ok_or("the recordings are not open yet")?;
            change(p, said, audio)
        })
    }

    /// Takes other settings and finds everything nobody has touched again, while the person moves
    /// a slider. However many come after each other, undoing takes back all of them.
    fn tune(&self, style: ShowStyle) -> Result<()> {
        style.check()?;
        let mut desk = self.desk();
        let desk = &mut *desk;
        let project = desk.project.as_mut().ok_or("nothing is open")?;
        if project.style.hearing != style.hearing || project.style.prompt != style.prompt {
            return Err("that needs the recordings to be listened to again".into());
        }
        let mut show = self.library().show(&project.show)?;
        let before = project.clone();
        project.style = style;
        let found = {
            let audio = lock(&self.0.audio);
            let audio = audio.as_ref().ok_or("the recordings are not open yet")?;
            find_again(project, audio, &show)
        };
        if let Err(error) = found.and_then(|()| self.library().keep_project(project)) {
            *project = before;
            return Err(error);
        }
        show.style = project.style.clone();
        self.library().keep_show(&show)?;
        if desk.run != Some(Run::Tune) {
            desk.past.push(before);
            desk.run = Some(Run::Tune);
        }
        desk.handoff = None;
        Ok(())
    }

    /// Cuts what a cut beside it brought back, or leaves it in (L12), as one change.
    fn settle(&self, (lost, go): (Vec<SuggestionId>, bool)) -> Result<Value> {
        self.change(|project| {
            self.library().keep_before(project)?;
            let gone = project.settle(&lost, go)?;
            // It is to be heard, with a little of what is around it.
            let seconds = |samples: i64| samples as f64 / f64::from(project.rate);
            gone.iter().try_for_each(|span| {
                let (from, to) = (seconds(span.start) - 1.5, seconds(span.end) + 1.5);
                (self.library()).keep_heard(&project.id, from.max(0.0), to, false)
            })
        })
    }

    /// Makes a habit the show's setting, for this episode and the next.
    fn adopt(&self, setting: Setting) -> Result<Value> {
        let handoff = self.desk().handoff.clone();
        let mut state = self.change(|project| {
            project.adopt(setting)?;
            let mut show = self.library().show(&project.show)?;
            show.style = project.style.clone();
            self.library().keep_show(&show)
        })?;
        // What was written is still what these cuts make.
        self.desk().handoff.clone_from(&handoff);
        state["handoff"] = json!(handoff);
        Ok(state)
    }

    /// Remembers that a part was listened to, which is nothing to undo.
    fn heard(&self, id: u64) -> Result<Value> {
        let mut desk = self.desk();
        let project = desk.project.as_mut().ok_or("nothing is open")?;
        project.hear_part(id)?;
        self.library().keep_project(project)?;
        for before in &mut desk.past {
            // It may not have been there yet.
            _ = before.hear_part(id);
        }
        Ok(json!(null))
    }

    fn undo(&self) -> Result<Value> {
        let mut desk = self.desk();
        if let Some(before) = desk.past.pop() {
            self.library().keep_project(&before)?;
            // The show has the settings that were chosen last.
            if (desk.project.as_ref()).is_some_and(|now| now.style != before.style) {
                let mut show = self.library().show(&before.show)?;
                show.style = before.style.clone();
                self.library().keep_show(&show)?;
            }
            desk.project = Some(before);
            desk.run = None;
            desk.handoff = None;
        }
        let now = desk.project.clone();
        drop(desk);
        now.into_iter().for_each(|now| self.follow(now));
        self.state()
    }

    /// What is said and breathed in a stretch.
    fn around(&self, stretch: Stretch) -> Result<Value> {
        let audio = lock(&self.0.audio);
        let audio = audio.as_ref().ok_or("the recordings are not open yet")?;
        let rate = audio.episode().rate;
        let span = Span::new(samples(stretch.from, rate), samples(stretch.to, rate));
        let seconds = |samples: i64| samples as f64 / f64::from(rate);
        let words = audio.words(span);
        let words = words.iter().map(|(track, word)| {
            json!([
                track,
                word.text,
                seconds(word.at.start),
                seconds(word.at.end)
            ])
        });
        let breaths = audio.breaths(span);
        let breaths = (breaths.iter()).map(|(t, b)| json!([t, seconds(b.start), seconds(b.end)]));
        Ok(json!({
            "words": words.collect::<Vec<_>>(),
            "breaths": breaths.collect::<Vec<_>>(),
        }))
    }

    /// Where each track has nothing to be heard.
    fn gaps(&self) -> Result<Value> {
        let audio = lock(&self.0.audio);
        let audio = audio.as_ref().ok_or("the recordings are not open yet")?;
        let episode = audio.episode();
        let seconds = |samples: i64| samples as f64 / f64::from(episode.rate);
        let gaps = episode.reels.iter().map(|reel| {
            let gaps = reel.gaps(episode.length()).into_iter();
            gaps.map(|gap| (seconds(gap.start), seconds(gap.end)))
                .collect::<Vec<_>>()
        });
        Ok(json!(gaps.collect::<Vec<_>>()))
    }

    fn overview(&self, wanted: Overview) -> Result<Value> {
        let audio = lock(&self.0.audio);
        let audio = audio.as_ref().ok_or("the recordings are not open yet")?;
        let length = audio.episode().length();
        let at = |seconds: f64| samples(seconds, audio.episode().rate).clamp(0, length);
        let of = Span::new(wanted.from.map_or(0, at), wanted.to.map_or(length, at));
        Ok(json!(audio.overview(of, wanted.steps.clamp(1, 10_000))))
    }

    /// One track's samples.
    pub(crate) fn audio(&self, input: Value) -> Result<Vec<f32>> {
        let play: Play = read(input)?;
        let mut audio = lock(&self.0.audio);
        let audio = audio.as_mut().ok_or("the recordings are not open yet")?;
        audio.play(play.track, play.from, play.to)
    }

    /// The frequencies that are heard on one track, as a column of shades for each step.
    pub(crate) fn spectrum(&self, input: Value) -> Result<Vec<u8>> {
        let wanted: Columns = read(input)?;
        let mut audio = lock(&self.0.audio);
        let audio = audio.as_mut().ok_or("the recordings are not open yet")?;
        let columns = wanted.steps.clamp(1, 4000);
        audio.spectrum(wanted.track, wanted.from, wanted.to, columns)
    }

    /// Has the cut copy of a session follow what was changed, a moment after the last change and on
    /// a thread of its own. Nothing waits for it.
    fn follow(&self, project: Project) {
        if self.library().preferences().follow {
            self.save(project);
        }
    }

    /// Brings the cut copy of a session up to date, a moment from now and on a thread of its own.
    fn save(&self, project: Project) {
        if !matches!(project.input, Input::Session(_)) {
            return;
        }
        let mut follow = lock(&self.0.follow);
        if follow.id != project.id {
            follow.id.clone_from(&project.id);
            (follow.left, follow.error, follow.another) = (None, None, follow.another);
        }
        follow.due = Some((project, Instant::now()));
        if std::mem::replace(&mut follow.busy, true) {
            return;
        }
        let studio = self.clone();
        std::thread::spawn(move || {
            loop {
                let project = {
                    let mut follow = lock(&studio.0.follow);
                    match follow.due.take() {
                        None => {
                            follow.busy = false;
                            return;
                        }
                        Some((project, since)) if since.elapsed() >= PAUSE => project,
                        early => {
                            follow.due = early;
                            drop(follow);
                            std::thread::sleep(PAUSE / 4);
                            continue;
                        }
                    }
                };
                let written = catch_unwind(AssertUnwindSafe(|| studio.write_copy(&project)))
                    .unwrap_or_else(|_| Err("something went wrong with this session".into()));
                let mut follow = lock(&studio.0.follow);
                if follow.id == project.id {
                    follow.error = written.as_ref().err().map(ToString::to_string);
                    if let Ok(Some(left)) = written {
                        follow.left = Some(left);
                    }
                }
            }
        });
    }

    /// What the ends of clips need to know of a recording. That takes seconds to find out, and
    /// playing a cut must not wait for it.
    fn measure(&self, project: &Project, file: &Path) -> Result<Recording> {
        let _one = lock(&self.0.measuring);
        let known = lock(&self.0.audio).as_ref().and_then(|a| a.measured(file));
        if let Some(known) = known {
            return Ok(known);
        }
        let heard = handoff::recording(file, &project.style.hearing)?;
        // Another episode may be open by now, or this one be heard in another way.
        let desk = self.desk();
        let same =
            |now: &Project| now.id == project.id && now.style.hearing == project.style.hearing;
        if desk.project.as_ref().is_some_and(same)
            && let Some(audio) = lock(&self.0.audio).as_mut()
        {
            audio.keep_measured(file, heard.clone());
        }
        Ok(heard)
    }

    /// Measures a session's recordings once it is open, so that its first cut copy is there as
    /// quickly as the later ones.
    fn measure_ahead(&self, project: Project, number: u64) {
        if !matches!(project.input, Input::Session(_))
            || !project.style.soften_edges
            || !self.library().preferences().follow
        {
            return;
        }
        let studio = self.clone();
        std::thread::spawn(move || {
            let Some(files) = lock(&studio.0.audio).as_ref().map(|audio| {
                let sliced = audio.episode().reels.iter();
                let sliced = sliced.filter(|reel| reel.kind != TrackKind::Music);
                let files = sliced
                    .flat_map(|reel| &reel.clips)
                    .map(|(_, file)| file.clone());
                files.collect::<BTreeSet<_>>()
            }) else {
                return;
            };
            for file in files {
                let mine = lock(&studio.0.job).number == number;
                // What goes wrong here is said once the copy is written.
                if !mine || studio.measure(&project, &file).is_err() {
                    return;
                }
            }
        });
    }

    fn write_copy(&self, project: &Project) -> Result<Option<PathBuf>> {
        let another = std::mem::take(&mut lock(&self.0.follow).another);
        let mut copy = self.library().copy(&project.id)?.filter(|_| !another);
        if copy.is_none() && !project.is_started() {
            return Ok(None);
        }
        let written = follow(project, &mut copy, |file| self.measure(project, file));
        // Also after an error: what was written until then is known to be ours.
        self.library().keep_copy(&project.id, copy.as_ref())?;
        let left = written?;
        // The show learns as it goes, as there may be no other moment that says it is done.
        let desk = self.desk();
        if let Some(now) = desk.project.as_ref().filter(|now| now.id == project.id) {
            let mut show = self.library().show(&now.show)?;
            if let Some(audio) = lock(&self.0.audio).as_ref() {
                now.teach_phrases(&mut show, |from, to| audio.phrases(from, to));
            }
            now.teach(&mut show);
            self.library().keep_show(&show)?;
        }
        Ok(left)
    }

    /// What has become of a session's cut copy.
    fn copy(&self) -> Result<Value> {
        let project = self.desk().project.clone();
        let Some(project) = project.filter(|p| matches!(p.input, Input::Session(_))) else {
            return Ok(Value::Null);
        };
        let copy = self.library().copy(&project.id)?;
        let follow = lock(&self.0.follow);
        let ours = follow.id == project.id;
        Ok(json!({
            "current": copy.as_ref().map_or(Ok(false), |c| c.is_current(&project))?,
            "path": copy.as_ref().filter(|c| c.is_written()).map(|c| &c.path),
            "saved": copy.as_ref().and_then(|c| c.saved.as_ref()),
            "suggested": handoff::suggested(&project),
            "busy": ours && follow.busy,
            "left": follow.left.as_ref().filter(|_| ours),
            "error": follow.error.as_ref().filter(|_| ours),
        }))
    }

    /// Writes the outtakes beside the cut copy, on a thread of its own.
    fn write_outtakes(&self) -> Result<Value> {
        let project = self.desk().project.clone().ok_or("nothing is open")?;
        let copy = self.library().copy(&project.id)?;
        let copy = copy.ok_or("there is no cut copy yet")?.path;
        if lock(&self.0.job).running {
            return Err("it is still busy".into());
        }
        self.start("write", "Getting ready to write", move |studio, number| {
            let folder = {
                let mut audio = lock(&studio.0.audio);
                let audio = audio.as_mut().ok_or("the recordings are not open yet")?;
                handoff::write_outtakes_of(&project, audio, &copy, |now| {
                    _ = studio.tell(number, now);
                })?
            };
            let mut desk = studio.desk();
            if lock(&studio.0.job).number == number {
                desk.handoff = Some(json!({ "outtakes": folder }));
            }
            Ok(())
        });
        self.state()
    }

    /// Writes the edit on a thread of its own.
    fn hand_over(&self, to: PathBuf) -> Result<Value> {
        let project = self.desk().project.clone().ok_or("nothing is open")?;
        if lock(&self.0.job).running {
            return Err("it is still busy".into());
        }
        self.start("write", "Getting ready to write", move |studio, number| {
            studio.write(project, &to, number)
        });
        self.state()
    }

    fn write(&self, project: Project, to: &Path, number: u64) -> Result<()> {
        // Whoever holds both locks takes the desk first, so this one lets go before it does.
        let mut show = self.library().show(&project.show)?;
        let done = {
            let mut audio = lock(&self.0.audio);
            let audio = audio.as_mut().ok_or("the recordings are not open yet")?;
            project.teach_phrases(&mut show, |from, to| audio.phrases(from, to));
            handoff::hand_over(&project, audio, to, |now| _ = self.tell(number, now))?
        };
        project.teach(&mut show);
        self.library().keep_show(&show)?;
        let mut desk = self.desk();
        if lock(&self.0.job).number != number {
            return Ok(());
        }
        if let Some(project) = desk.project.as_mut() {
            project.handed_over = Some(done.path.clone());
            self.library().keep_project(project)?;
        }
        desk.handoff = Some(json!(done));
        Ok(())
    }
}

/// Looks for cuts with the project's settings. What the person has touched stays.
fn find_again(project: &mut Project, audio: &Audio, show: &Show) -> Result<()> {
    project.propose(audio.find(&project.style), audio.episode().length())?;
    project.propose_parts(audio.find_parts(&project.style, &show.phrases));
    Ok(())
}

/// Whether some cuts are about somebody who is not heard at all.
fn of_silent_tracks(project: &Project, audio: &Audio) -> bool {
    let reels = audio.episode().reels.iter();
    let silent: Vec<&String> = (reels.filter(|r| r.heard().next().is_none()))
        .map(|r| &r.name)
        .collect();
    let all = project.review.iter().flat_map(|r| r.suggestions());
    let mut open = all.filter(|s| s.decision() == Decision::Open);
    open.any(|s| s.proposal().speakers().any(|who| silent.contains(&who)))
}

fn name_of_step(step: Step) -> &'static str {
    match step {
        Step::Open => "Opening the recordings",
        Step::Load => "Starting Whisper",
        Step::Listen => "Writing down what is said",
        Step::Measure => "Measuring the sound",
        Step::Edges => "Looking for quiet places around the clips",
        Step::Copy => "Copying the recordings",
        Step::Render => "Writing the edited tracks",
        Step::Outtakes => "Writing the outtakes",
    }
}

fn name_of(input: &Input) -> String {
    let stem = |path: &Path| {
        let stem = path.file_stem().unwrap_or_default();
        stem.to_string_lossy().into_owned()
    };
    match input {
        Input::Session(path) => stem(path),
        // Loose recordings of one call lie in a folder named after it.
        Input::Files(files) => {
            let folder = files.first().and_then(|f| f.path.parent());
            let name = folder.map(|f| f.file_name().unwrap_or_default().to_string_lossy());
            name.map_or("Episode".into(), |n| n.into_owned())
        }
    }
}

/// A project as the page shows it, in seconds.
fn describe(project: &Project, wrong: f64) -> Result<Value> {
    let review = project.review.as_ref();
    let cuts = review.map(|review| cuts(project, review)).transpose()?;
    let files = match &project.input {
        Input::Session(path) => vec![path],
        Input::Files(files) => files.iter().map(|f| &f.path).collect(),
    };
    let left = project.left.iter().filter(|l| l.speaker.is_some());
    Ok(json!({
        "id": project.id,
        "name": project.name,
        "session": matches!(project.input, Input::Session(_)),
        "files": files,
        "show": project.show,
        "style": project.style,
        "tracks": project.tracks,
        "rate": project.rate,
        "left": left.count(),
        "left_out": project.left_out.len(),
        "learned": project.taste().answers,
        "handed_over": project.handed_over,
        "suggested": handoff::suggested(project),
        "length": review.map(|r| r.length() as f64 / f64::from(project.rate)),
        "cuts": cuts,
        "parts": project.parts().iter().map(|p| describe_part(p, project.rate)).collect::<Vec<_>>(),
        "lost": project.lost().iter().map(|s| describe_lost(s, project.rate)).collect::<Vec<_>>(),
        "notes": (project.notes.iter())
            .map(|(at, f)| json!([*at as f64 / f64::from(project.rate), f.text, f.on]))
            .collect::<Vec<_>>(),
        "auto": {
            "um": auto(project, Kind::Um, wrong),
            "pause": auto(project, Kind::Pause, wrong),
            "noise": auto(project, Kind::Noise, wrong),
            "crossing": project.crossing(),
        },
        "habits": project.habits(),
    }))
}

/// How a part looks to the page.
fn describe_lost(small: &Suggestion, rate: u32) -> Value {
    let seconds = |samples: i64| samples as f64 / f64::from(rate);
    let Cut {
        cut_out, cut_in, ..
    } = small.cut();
    json!({
        "id": small.id(),
        "kind": small.proposal().kind,
        "from": seconds(cut_out),
        "to": seconds(cut_in),
    })
}

fn describe_part(part: &Part, rate: u32) -> Value {
    let seconds = |samples: i64| samples as f64 / f64::from(rate);
    json!({
        "id": part.id,
        "kind": part.kind,
        "title": part.title(),
        "said": [seconds(part.said.start), seconds(part.said.end)],
        "cut_out": seconds(part.cut.cut_out),
        "cut_in": seconds(part.cut.cut_in),
        "fade": seconds(part.cut.fade),
        "longer": [seconds(part.cut.longer.out), seconds(part.cut.longer.into)],
        "why": part.why,
        "quoted": part.quoted,
        "confidence": part.confidence,
        "choice": part.choice,
        "marker": part.marker,
        "heard": part.heard,
    })
}

/// The line for one kind of cut, and where the answers so far say it could be.
fn auto(project: &Project, kind: Kind, wrong: f64) -> Value {
    let trusted = project.trusted(kind, wrong);
    json!({
        "line": project.line(kind),
        // Either where it could be, or how many answers are missing.
        "missing": trusted.err(),
        "trusted": trusted.ok().map(|t| json!({
            "score": t.score,
            "heard": t.heard,
            "rejected": t.rejected,
            "wrong": t.wrong,
        })),
    })
}

fn longer((out, into): (f64, f64), rate: u32) -> Longer {
    Longer {
        out: samples(out, rate),
        into: samples(into, rate),
    }
}

/// Where the cuts are that nobody has approved, in seconds.
fn unheard(project: &Project) -> Vec<(f64, f64)> {
    let auto = project.auto();
    let seconds = |samples: i64| samples as f64 / f64::from(project.rate);
    let all = project.review.as_ref().map_or(&[][..], Review::suggestions);
    all.iter()
        .filter(|s| auto.contains(&s.id()))
        .map(|s| (seconds(s.cut().cut_out), seconds(s.cut().cut_in)))
        .collect()
}

fn cuts(project: &Project, review: &Review) -> Result<Vec<Value>> {
    let seconds = |samples: i64| samples as f64 / f64::from(project.rate);
    let edges = |cut: Cut| {
        json!({
            "cut_out": seconds(cut.cut_out),
            "cut_in": seconds(cut.cut_in),
            "fade": seconds(cut.fade),
            "longer": [seconds(cut.longer.out), seconds(cut.longer.into)],
        })
    };
    let scale = project.scale();
    let auto = project.auto();
    let answers = project.answers();
    let described = review
        .suggestions()
        .iter()
        .filter(|s| !project.is_moot(s))
        .map(|s| {
            let p = s.proposal();
            let answer = answers.iter().find(|a| a.id == s.id());
            Ok(json!({
                "id": s.id(),
                "cut": edges(s.cut()),
                "own": s.own().iter().map(|(track, own)| {
                    (track, json!({
                        "by": seconds(own.by),
                        "fade": seconds(own.fade),
                        "longer": [seconds(own.longer.out), seconds(own.longer.into)],
                    }))
                }).collect::<BTreeMap<_, _>>(),
                "quiet": s.is_quiet(),
                "was": edges(p.cut),
                "was_quiet": p.quiet,
                "kind": p.kind,
                "who": p.speaker,
                "also": p.also,
                "gap": [seconds(p.gap.start), seconds(p.gap.end)],
                "takes_sound": p.takes_sound,
                "unsure": p.is_unsure(),
                "score": scale.score(p),
                "auto": auto.contains(&s.id()),
                "decision": s.decision(),
                "unheard": answer.is_some_and(|a| a.unheard),
                "marker": s.marker(),
            }))
        });
    described.collect()
}
