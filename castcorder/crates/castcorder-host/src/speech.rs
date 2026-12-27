//! The speech models the live transcript needs, which are too large to ship
//! with every update: the app downloads them once, in the background, and
//! keeps them in its own data folder.
//!
//! A call never waits for them. Until they are here it goes untranscribed
//! and its pages say why ([`castcorder_protocol::Event::TranscriptAwaited`]);
//! when they arrive during a call the transcript starts there. While a call
//! is on the download keeps to [`CALL_RATE`], and it never takes the disk's
//! last [`DISK_RESERVE`] from a recording. Settings shows how far it is
//! (`GET /settings` `speech_model`) and tries again on request (`POST
//! /settings/speech-model`, the host machine's own page only); by itself it
//! tries again after each of [`RETRY`].
//!
//! Each file is fetched in pieces into `<name>.part`, which a later run goes
//! on from, and gets its name only once its SHA-256 is right, so a file with
//! its name and length is whole. Models an installer put beside the app (the
//! full one, or any up to v0.1.5) are taken from there instead, so they
//! outlast the small installers that updates bring.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tracing::{info, warn};
use ureq::tls::{RootCerts, TlsConfig};

use crate::transcript::Engine;

/// A model to download, and how to know it arrived whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFile {
    /// Its file name (`castcorder_transcribe` finds it by this).
    pub name: String,
    /// Where it is; the server must answer range requests.
    pub url: String,
    /// Its length in bytes.
    pub size: u64,
    /// Its SHA-256, in lower case hex.
    pub sha256: String,
}

/// A release of Castcorder's own repository that holds only these files and
/// never changes (speech-models.yml). Updates come from the same server, so a
/// network that lets the app update lets it have these.
const SOURCE: &str = "https://github.com/scnerd/castcorder/releases/download/speech-models-1/";

/// The models the transcript picks from: `small.en` for a machine with a
/// usable GPU, `base.en` for the CPU.
pub fn files() -> Vec<ModelFile> {
    [
        (
            "ggml-small.en-q5_1.bin",
            190_098_681,
            "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30",
        ),
        (
            "ggml-base.en-q8_0.bin",
            81_781_811,
            "a4d4a0768075e13cfd7e19df3ae2dbc4a68d37d36a7dad45e8410c9a34f8c87e",
        ),
    ]
    .map(|(name, size, sha256)| ModelFile {
        name: name.into(),
        url: format!("{SOURCE}{name}"),
        size,
        sha256: sha256.into(),
    })
    .to_vec()
}

/// How much one request asks for.
const PIECE: u64 = 8 << 20;
/// How long one request may take, so a connection that hangs is given up.
const PATIENCE: Duration = Duration::from_secs(300);
/// How many requests in a row may bring nothing before an attempt fails.
const TRIES: u32 = 4;
/// The most the download takes while a call is on, in bytes per second.
pub const CALL_RATE: u64 = 500_000;
/// How often the download asks whether a call is on.
const CALL_CHECK: Duration = Duration::from_secs(2);
/// Free space the download leaves for recordings.
pub const DISK_RESERVE: u64 = 1 << 30;
/// How long after a failed attempt the next one starts; the last repeats.
pub const RETRY: [Duration; 4] = [
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
    Duration::from_secs(60 * 60),
];

/// Where the models are, or how far their download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// On their way: this many bytes of all of them are here.
    Downloading(u64),
    /// The last attempt failed, and why; another follows.
    Failed(String),
    /// All of them are in this folder.
    Ready(PathBuf),
}

/// The speech models; clones are the same ones.
#[derive(Clone, Debug)]
pub struct SpeechModels(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    files: Vec<ModelFile>,
    /// Transcribe with the port's simulation once they are here (tests).
    simulated: bool,
    state: Mutex<State>,
    /// Someone asked to try again now.
    again: Mutex<bool>,
    wake: Condvar,
}

impl PartialEq for SpeechModels {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SpeechModels {}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SpeechModels {
    /// These files; nothing happens until [`SpeechModels::start`].
    pub fn new(files: Vec<ModelFile>) -> Self {
        Self::with(files, false)
    }

    /// As [`SpeechModels::new`], but once the files are here the transcript
    /// runs on the transcription port's simulation. For tests.
    pub fn simulated(files: Vec<ModelFile>) -> Self {
        Self::with(files, true)
    }

    fn with(files: Vec<ModelFile>, simulated: bool) -> Self {
        SpeechModels(Arc::new(Shared {
            files,
            simulated,
            state: Mutex::new(State::Downloading(0)),
            again: Mutex::new(false),
            wake: Condvar::new(),
        }))
    }

    /// Where they are, or how far.
    pub fn state(&self) -> State {
        lock(&self.0.state).clone()
    }

    /// The engine that runs them, once they are here.
    pub fn engine(&self) -> Option<Engine> {
        match self.state() {
            State::Ready(_) if self.0.simulated => Some(Engine::Simulated),
            State::Ready(dir) => Some(Engine::Whisper(dir)),
            _ => None,
        }
    }

    /// The length of all of them, in bytes.
    pub fn size(&self) -> u64 {
        self.0.files.iter().map(|f| f.size).sum()
    }

    /// What Settings shows.
    pub(crate) fn view(&self) -> serde_json::Value {
        let (state, done, why) = match self.state() {
            State::Downloading(done) => ("downloading", done, None),
            State::Failed(why) => ("failed", 0, Some(why)),
            State::Ready(_) => ("ready", self.size(), None),
        };
        serde_json::json!({
            "state": state, "done_bytes": done, "total_bytes": self.size(), "why": why,
        })
    }

    /// Try again now, if the last attempt failed.
    pub fn retry(&self) {
        let mut state = lock(&self.0.state);
        if matches!(*state, State::Failed(_)) {
            *state = State::Downloading(0);
            *lock(&self.0.again) = true;
            self.0.wake.notify_all();
        }
    }

    /// Have them in `folder`: at once if they are there, else on a thread of
    /// its own, from the first of `beside` (where an installer may have put
    /// them) that has a file, or by download. `in_call` says whether a call
    /// is on. Call it once.
    pub fn start(
        &self,
        folder: PathBuf,
        beside: Vec<PathBuf>,
        in_call: impl Fn() -> bool + Send + 'static,
    ) {
        if self.0.files.iter().all(|f| is_here(&folder, f)) {
            *lock(&self.0.state) = State::Ready(folder);
            return;
        }
        let me = self.clone();
        let spawned = thread::Builder::new()
            .name("speech-model".into())
            .spawn(move || me.run(&folder, &beside, in_call));
        if let Err(e) = spawned {
            *lock(&self.0.state) = State::Failed(format!("the download did not start: {e}"));
        }
    }

    fn run(&self, folder: &Path, beside: &[PathBuf], in_call: impl Fn() -> bool) {
        let mut pace = Pace::new(in_call);
        let mut failed = 0;
        loop {
            match self.fetch(folder, beside, &mut pace) {
                Ok(()) => {
                    info!(folder = %folder.display(), "the speech models are here");
                    *lock(&self.0.state) = State::Ready(folder.to_path_buf());
                    return;
                }
                Err(why) => {
                    warn!(error = %why, "the speech models did not download");
                    *lock(&self.0.state) = State::Failed(why);
                }
            }
            let wait = RETRY[failed.min(RETRY.len() - 1)];
            failed += 1;
            let again = lock(&self.0.again);
            let (mut again, _) = self
                .0
                .wake
                .wait_timeout_while(again, wait, |again| !*again)
                .unwrap_or_else(PoisonError::into_inner);
            *again = false;
        }
    }

    /// One attempt at every file that is not here.
    fn fetch(
        &self,
        folder: &Path,
        beside: &[PathBuf],
        pace: &mut Pace<impl Fn() -> bool>,
    ) -> Result<(), String> {
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut before = 0;
        for file in &self.0.files {
            let tell = |here: u64| *lock(&self.0.state) = State::Downloading(before + here);
            if !is_here(folder, file) && !adopt(folder, beside, file) {
                download(folder, file, pace, tell)?;
            }
            before += file.size;
        }
        Ok(())
    }
}

/// Have the models in `folder` as [`SpeechModels::start`] does, with no call
/// to spare and before returning (`--fetch-models` and CI).
pub fn fetch_now(folder: &Path, beside: &[PathBuf]) -> Result<(), String> {
    SpeechModels::new(files()).fetch(folder, beside, &mut Pace::new(|| false))
}

/// Whether `file` is whole in `folder`: it only gets its name once checked.
fn is_here(folder: &Path, file: &ModelFile) -> bool {
    fs::metadata(folder.join(&file.name)).is_ok_and(|m| m.is_file() && m.len() == file.size)
}

fn part(folder: &Path, file: &ModelFile) -> PathBuf {
    folder.join(format!("{}.part", file.name))
}

/// Whether a model beside the app may be moved away. Not out of a macOS app,
/// which is one signed whole; a copy on the same disk takes no space there.
const MOVES: bool = !cfg!(target_os = "macos");

/// Take `file` from the first folder of `beside` that has it whole: moved, or
/// copied where the app may not move it.
fn adopt(folder: &Path, beside: &[PathBuf], file: &ModelFile) -> bool {
    for dir in beside {
        let old = dir.join(&file.name);
        if !is_here(dir, file) || hash(&old).ok().as_deref() != Some(&file.sha256) {
            continue;
        }
        let new = folder.join(&file.name);
        let part = part(folder, file);
        let moved = MOVES && fs::rename(&old, &new).is_ok();
        let taken = if moved {
            Ok(())
        } else {
            copy(&old, &part, &new)
        };
        match taken {
            Ok(()) => {
                info!(from = %old.display(), "kept the speech model already installed");
                if MOVES {
                    // Fails if it was moved, or may not be deleted.
                    let _ = fs::remove_file(&old);
                    // Only an empty folder goes.
                    let _ = fs::remove_dir(dir);
                }
                return true;
            }
            Err(e) => {
                let _ = fs::remove_file(&part);
                warn!(from = %old.display(), error = %e, "the installed speech model was not kept");
            }
        }
    }
    false
}

/// Copy `old` to `new` by way of `part`, so `new` is never half a file.
fn copy(old: &Path, part: &Path, new: &Path) -> io::Result<()> {
    fs::copy(old, part)?;
    File::options().write(true).open(part)?.sync_all()?;
    fs::rename(part, new)
}

/// Holds the download to [`CALL_RATE`] while a call is on.
struct Pace<F> {
    in_call: F,
    /// The last answer, and when it was asked.
    asked: Option<(Instant, bool)>,
}

impl<F: Fn() -> bool> Pace<F> {
    fn new(in_call: F) -> Self {
        Pace {
            in_call,
            asked: None,
        }
    }

    /// `bytes` arrived in `took`: wait until that is no faster than allowed.
    fn keep(&mut self, bytes: usize, took: Duration) {
        let slow = match self.asked {
            Some((at, slow)) if at.elapsed() < CALL_CHECK => slow,
            _ => {
                let slow = (self.in_call)();
                self.asked = Some((Instant::now(), slow));
                slow
            }
        };
        if slow {
            let due = Duration::from_secs_f64(bytes as f64 / CALL_RATE as f64);
            thread::sleep(due.saturating_sub(took));
        }
    }
}

/// Fetch what is still missing of `file` and give it its name once it is
/// whole and right.
fn download(
    folder: &Path,
    file: &ModelFile,
    pace: &mut Pace<impl Fn() -> bool>,
    tell: impl Fn(u64),
) -> Result<(), String> {
    let path = part(folder, file);
    let on_disk = |e: io::Error| format!("{}: {e}", path.display());
    let mut out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(on_disk)?;
    let mut here = out.metadata().map_err(on_disk)?.len();
    if here > file.size {
        out.set_len(0).map_err(on_disk)?;
        here = 0;
    }
    let free = castcorder_port_disk::FsStorage::new(folder)
        .and_then(|d| castcorder_port_disk::Storage::free_space(&d));
    if free.is_ok_and(|free| free < file.size - here + DISK_RESERVE) {
        return Err("Not enough free disk space.".into());
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(PATIENCE))
        // The certificates the computer trusts, as the app's updates do: some
        // networks and virus scanners put their own in.
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent();
    let mut empty = 0;
    tell(here);
    while here < file.size {
        let start = here;
        let ended = piece(&agent, file, start, pace, |bytes| {
            out.write_all(bytes)?;
            here += bytes.len() as u64;
            tell(here);
            Ok(())
        });
        match ended {
            Ok(()) => empty = 0,
            Err(Broken::Disk(e)) => return Err(on_disk(e)),
            Err(Broken::Net(why)) => {
                // What came before the connection broke is kept.
                empty = if here > start { 1 } else { empty + 1 };
                if empty >= TRIES {
                    return Err(why);
                }
                thread::sleep(Duration::from_secs(1 << (empty - 1)));
            }
        }
    }
    out.sync_all().map_err(on_disk)?;
    drop(out);
    if hash(&path).map_err(on_disk)? != file.sha256 {
        fs::remove_file(&path).map_err(on_disk)?;
        return Err("The download arrived damaged.".into());
    }
    fs::rename(&path, folder.join(&file.name)).map_err(on_disk)
}

/// Why a piece did not arrive whole.
enum Broken {
    Net(String),
    Disk(io::Error),
}

/// Ask for the next piece of `file` from `start` on and give it to `take` as
/// it comes.
fn piece(
    agent: &ureq::Agent,
    file: &ModelFile,
    start: u64,
    pace: &mut Pace<impl Fn() -> bool>,
    mut take: impl FnMut(&[u8]) -> io::Result<()>,
) -> Result<(), Broken> {
    let net = |e: &dyn std::fmt::Display| {
        info!(error = %e, at = start, "a piece of the speech model did not arrive");
        Broken::Net("No connection to the server.".into())
    };
    let end = (start + PIECE).min(file.size);
    let answer = agent
        .get(&file.url)
        .header("Range", format!("bytes={start}-{}", end - 1))
        .call()
        .map_err(|e| net(&e))?;
    if answer.status().as_u16() != 206 {
        return Err(net(&format!("answer {}", answer.status().as_u16())));
    }
    let mut body = answer.into_body().into_reader().take(end - start);
    let mut left = end - start;
    let mut block = vec![0; 64 << 10];
    while left > 0 {
        let asked = Instant::now();
        let n = body.read(&mut block).map_err(|e| net(&e))?;
        if n == 0 {
            return Err(net(&"it was lost"));
        }
        take(&block[..n]).map_err(Broken::Disk)?;
        left -= n as u64;
        pace.keep(n, asked.elapsed());
    }
    Ok(())
}

fn hash(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests;
