use crate::{Copy, Input, Preferences, Project, ProjectError, Result, Show};
use editor_find::Word;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// The app's own folder: shows, projects, and the words that Whisper wrote down.
#[derive(Debug, Clone)]
pub struct Library(PathBuf);

/// A project that can be opened again.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recent {
    /// Names it in [`Library::project`].
    pub id: String,
    /// The episode's name.
    pub name: String,
    /// Which show it belongs to.
    pub show: String,
    /// The session or first file it was made from.
    pub path: PathBuf,
    /// Whether that is still there.
    pub there: bool,
    /// Cuts proposed.
    pub cuts: usize,
    /// Cuts answered.
    pub answered: usize,
    /// When it last changed, in seconds since 1970.
    pub changed: u64,
}

#[derive(Serialize, Deserialize)]
struct Words {
    prompt: String,
    words: Vec<(String, i64, i64, f32)>,
}

/// What was listened to, as it is saved.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Listened {
    Now {
        heard: Vec<(f64, f64)>,
    },
    /// From before a cut had to be heard as it will be.
    Early(Vec<(f64, f64)>),
}

impl Library {
    /// Uses `folder`, making it if needed.
    pub fn open(folder: &Path) -> Result<Self> {
        for part in ["shows", "projects", "words", "copies", "heard"] {
            let part = folder.join(part);
            std::fs::create_dir_all(&part).map_err(ProjectError::about(part.display()))?;
        }
        Ok(Self(folder.into()))
    }

    /// How the person likes the app. The usual ways if that cannot be read.
    pub fn preferences(&self) -> Preferences {
        read(&self.0.join("preferences.json"))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Remembers them.
    pub fn keep_preferences(&self, preferences: &Preferences) -> Result<()> {
        write(&self.0.join("preferences.json"), preferences)
    }

    /// Every show, by name.
    pub fn shows(&self) -> Result<Vec<Show>> {
        let mut shows: Vec<Show> = self.all("shows")?;
        shows.sort_by_key(|s| s.name.to_lowercase());
        Ok(shows)
    }

    /// A show by name, or a new one with the usual style.
    pub fn show(&self, name: &str) -> Result<Show> {
        Ok(read(&self.show_file(name))?.unwrap_or_else(|| Show {
            name: name.trim().into(),
            ..Show::default()
        }))
    }

    /// Remembers a show.
    pub fn keep_show(&self, show: &Show) -> Result<()> {
        write(&self.show_file(&show.name), show)
    }

    fn show_file(&self, name: &str) -> PathBuf {
        let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, name.trim().to_lowercase().as_bytes());
        self.0.join("shows").join(format!("{id}.json"))
    }

    /// The project id of something that was opened. The same files always have the same one.
    pub fn id_of(input: &Input) -> String {
        let of = |path: &Path| {
            let full = path.canonicalize().unwrap_or_else(|_| path.into());
            full.to_string_lossy().into_owned()
        };
        let text = match input {
            Input::Session(path) => of(path),
            Input::Files(files) => {
                let mut files: Vec<String> = files.iter().map(|f| of(&f.path)).collect();
                files.sort();
                files.join("\n")
            }
        };
        Uuid::new_v5(&Uuid::NAMESPACE_URL, text.as_bytes()).to_string()
    }

    fn project_file(&self, id: &str) -> Result<PathBuf> {
        let id = Uuid::parse_str(id).map_err(|_| "no such project")?;
        Ok(self.0.join("projects").join(format!("{id}.json")))
    }

    /// A project by id, if there is one.
    pub fn project(&self, id: &str) -> Result<Option<Project>> {
        read(&self.project_file(id)?)
    }

    /// Saves a project.
    pub fn keep_project(&self, project: &Project) -> Result<()> {
        write(&self.project_file(&project.id)?, project)
    }

    /// Keeps a copy of a project as it was before lost cuts were settled (L12), the first time.
    pub fn keep_before(&self, project: &Project) -> Result<()> {
        let folder = self.0.join("before-l12");
        let path = folder.join(format!("{}.json", project.id));
        if path.exists() {
            return Ok(());
        }
        std::fs::create_dir_all(&folder).map_err(ProjectError::about(folder.display()))?;
        write(&path, project)
    }

    /// The cut copy that follows a project, if there is one.
    pub fn copy(&self, id: &str) -> Result<Option<Copy>> {
        Ok(read::<Option<Copy>>(&self.copy_file(id)?)?.flatten())
    }

    /// Remembers it, or with `None` lets the next one be another. It is no part of the project, as
    /// undoing an answer does not undo what was written.
    pub fn keep_copy(&self, id: &str, copy: Option<&Copy>) -> Result<()> {
        write(&self.copy_file(id)?, &copy)
    }

    fn copy_file(&self, id: &str) -> Result<PathBuf> {
        let id = Uuid::parse_str(id).map_err(|_| "no such project")?;
        Ok(self.0.join("copies").join(format!("{id}.json")))
    }

    /// Which stretches of a project's recording the person has listened to, in seconds, in order. It
    /// is no part of the project either: undoing an answer does not undo having heard something.
    pub fn heard(&self, id: &str) -> Result<Vec<(f64, f64)>> {
        Ok(match read(&self.heard_file(id)?)? {
            Some(Listened::Now { heard }) => heard,
            Some(Listened::Early(heard)) => heard,
            None => Vec::new(),
        })
    }

    /// Takes back that these stretches were heard, if that was written down when hearing a cut as
    /// recorded still counted as having heard it. Each is asked for once.
    pub fn doubt_heard(&self, id: &str, cuts: &[(f64, f64)]) -> Result<()> {
        if !matches!(read(&self.heard_file(id)?)?, Some(Listened::Early(_))) {
            return Ok(());
        }
        let heard = self.heard(id)?;
        write(&self.heard_file(id)?, &Listened::Now { heard })?;
        for &(from, to) in cuts {
            self.keep_heard(id, from, to, false)?;
        }
        Ok(())
    }

    /// Remembers that a stretch was listened to, or that it is to be heard again.
    pub fn keep_heard(&self, id: &str, from: f64, to: f64, heard: bool) -> Result<()> {
        let mut all: Vec<(f64, f64)> = Vec::new();
        let mut now = (from, to);
        for (a, b) in self.heard(id)? {
            if b < from || a > to {
                all.push((a, b));
            } else if heard {
                now = (now.0.min(a), now.1.max(b));
            } else {
                let rest = [(a, from), (to, b)];
                all.extend(rest.into_iter().filter(|(a, b)| a < b));
            }
        }
        if heard && now.0 < now.1 {
            all.push(now);
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        write(&self.heard_file(id)?, &Listened::Now { heard: all })
    }

    fn heard_file(&self, id: &str) -> Result<PathBuf> {
        let id = Uuid::parse_str(id).map_err(|_| "no such project")?;
        Ok(self.0.join("heard").join(format!("{id}.json")))
    }

    /// Forgets a project and its answers. Recordings, sessions and handoffs stay.
    pub fn forget_project(&self, id: &str) -> Result<()> {
        let path = self.project_file(id)?;
        _ = std::fs::remove_file(self.heard_file(id)?);
        std::fs::remove_file(&path).map_err(ProjectError::about(path.display()))
    }

    /// Projects, the last changed first. One that cannot be read is left out.
    pub fn recent(&self) -> Result<Vec<Recent>> {
        let mut recent = Vec::new();
        for entry in std::fs::read_dir(self.0.join("projects"))? {
            let path = entry?.path();
            let Ok(Some(project)) = read::<Project>(&path) else {
                continue;
            };
            let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            let changed = changed.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            let path = match &project.input {
                Input::Session(path) => path.clone(),
                Input::Files(files) => files.first().map(|f| f.path.clone()).unwrap_or_default(),
            };
            let (cuts, answered) = project.progress();
            recent.push(Recent {
                there: path.exists(),
                path,
                cuts,
                answered,
                id: project.id,
                name: project.name,
                show: project.show,
                changed: changed.map_or(0, |t| t.as_secs()),
            });
        }
        recent.sort_by_key(|r| std::cmp::Reverse(r.changed));
        Ok(recent)
    }

    /// The words Whisper wrote down for a file before, unless the file or the prompt has changed.
    pub fn words(&self, file: &Path, prompt: &str) -> Result<Option<Vec<Word>>> {
        let kept: Option<Words> = read(&self.words_file(file)?).unwrap_or_default();
        let kept = kept.filter(|kept| kept.prompt == prompt);
        Ok(kept.map(|kept| {
            let word = |(text, start, end, confidence)| Word {
                text,
                at: editor_core::Span::new(start, end),
                confidence,
            };
            kept.words.into_iter().map(word).collect()
        }))
    }

    /// Remembers a file's words.
    pub fn keep_words(&self, file: &Path, prompt: &str, words: &[Word]) -> Result<()> {
        let word = |w: &Word| (w.text.clone(), w.at.start, w.at.end, w.confidence);
        let kept = Words {
            prompt: prompt.into(),
            words: words.iter().map(word).collect(),
        };
        write(&self.words_file(file)?, &kept)
    }

    fn words_file(&self, file: &Path) -> Result<PathBuf> {
        let about = || ProjectError::about(file.display());
        let full = file.canonicalize().map_err(about())?;
        let facts = std::fs::metadata(&full).map_err(about())?;
        let changed = facts.modified()?.duration_since(UNIX_EPOCH);
        let changed = changed.map_or(0, |t| t.as_millis());
        let text = format!("{}\n{}\n{changed}", full.display(), facts.len());
        let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, text.as_bytes());
        Ok(self.0.join("words").join(format!("{id}.json")))
    }

    fn all<T: DeserializeOwned>(&self, part: &str) -> Result<Vec<T>> {
        let mut all = Vec::new();
        for entry in std::fs::read_dir(self.0.join(part))? {
            if let Ok(Some(one)) = read(&entry?.path()) {
                all.push(one);
            }
        }
        Ok(all)
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ProjectError::about(path.display())(error)),
    }
}

/// Writes a new file and then puts it in place of the old one, so a crash loses neither.
fn write<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let about = || ProjectError::about(path.display());
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(about())?;
    temp.write_all(&serde_json::to_vec(value)?)
        .map_err(about())?;
    temp.persist(path).map_err(|e| about()(e.error))?;
    Ok(())
}
