//! An episode from opening it to handing it over, with real files and no Whisper.

use editor_core::{Cut, Decision, Kind, Span};
use editor_find::Word;
use editor_project::handoff::Handoff;
use editor_project::*;
use editor_words::PROMPT;
use std::f64::consts::TAU;
use std::path::{Path, PathBuf};

const RATE: u32 = 16_000;

fn at(seconds: f64) -> i64 {
    samples(seconds, RATE)
}

/// What each sound of a track is, and when.
type Script<'a> = &'a [(&'a str, f64, f64)];

const ANN: Script = &[
    ("so", 1.0, 2.0),
    ("um", 2.6, 3.0),
    ("yes", 3.6, 5.0),
    ("um", 12.0, 12.4),
    ("then", 13.0, 14.0),
    ("um", 14.6, 15.0),
    ("well", 15.6, 17.0),
];
const BEN: Script = &[("right", 5.5, 6.5), ("no", 10.5, 11.4)];

fn record(path: &Path, seconds: f64, sounds: Script) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut file = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..at(seconds) {
        let t = i as f64 / f64::from(RATE);
        let now = sounds
            .iter()
            .find(|(_, from, to)| (*from..*to).contains(&t));
        let level = if now.is_some() { 0.3 } else { 0.0005 };
        // A "~" is a rustle, which no transcript has.
        let rustle = now.is_some_and(|(text, ..)| *text == "~");
        let wave = if rustle {
            (i * i * 7919 % 10_007) as f64 / 5003.5 - 1.0
        } else {
            (TAU * 220.0 * t).sin()
        };
        let sample = level * wave;
        file.write_sample((sample * 32767.0) as i16).unwrap();
    }
    file.finalize().unwrap();
}

struct Desk {
    dir: tempfile::TempDir,
    library: Library,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("app")).unwrap();
        Self { dir, library }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Records a track, and writes down its words as Whisper would.
    fn speaker(&self, name: &str, sounds: Script) -> PathBuf {
        let path = self.path(name);
        record(&path, 20.0, sounds);
        let word = |(text, from, to): &(&str, f64, f64)| Word {
            text: (*text).into(),
            at: Span::new(at(*from), at(*to)),
            confidence: 0.9,
        };
        let words: Vec<Word> = sounds.iter().map(word).collect();
        self.library.keep_words(&path, PROMPT, &words).unwrap();
        path
    }

    fn files(&self) -> Input {
        let files = [("Ann.wav", ANN), ("Ben.wav", BEN)];
        let mut files: Vec<LooseFile> = (files.into_iter())
            .map(|(name, sounds)| LooseFile {
                path: self.speaker(name, sounds),
                at: 0.0,
            })
            .collect();
        let music = self.path("Theme music.wav");
        record(&music, 1.5, &[("la", 0.0, 1.5)]);
        files.push(LooseFile {
            path: music,
            at: 6.6,
        });
        Input::Files(files)
    }

    fn open(&self, input: Input) -> (Project, Audio) {
        let mut project = {
            let opened = episode(&input, guess_kind).unwrap();
            let show = self.library.show("Bread").unwrap();
            Project::new("One".into(), input, &opened, &show)
        };
        let audio = self.listen(&project);
        let found = audio.find(&project.style);
        project.propose(found, audio.episode().length()).unwrap();
        (project, audio)
    }

    fn listen(&self, project: &Project) -> Audio {
        let opened = episode(&project.input, |name| project.kind(name)).unwrap();
        let mut told = Vec::new();
        let audio = listen(opened, &project.style, &self.library, None, |now| {
            told.push(now.clone());
            true
        });
        // A FLAC is unpacked first.
        let packed = self.path("ann.flac").exists();
        let steps = [Step::Open, Step::Measure];
        whole(&told, &steps[usize::from(!packed)..]);
        audio.unwrap()
    }

    fn hand_over(
        &self,
        project: &Project,
        audio: &mut Audio,
        to: &Path,
        steps: &[Step],
    ) -> Handoff {
        let mut told = Vec::new();
        let done = handoff::hand_over(project, audio, to, |now| told.push(now.clone())).unwrap();
        whole(&told, steps);
        done
    }
}

/// The bar has these steps, only goes forward, and ends full.
fn whole(told: &[Progress], steps: &[Step]) {
    let last = told.last().unwrap();
    let planned: Vec<_> = last.steps.iter().map(|(step, _)| *step).collect();
    assert_eq!(planned, steps);
    assert_eq!(last.at + 1, steps.len());
    assert!(told.is_sorted_by(|a, b| a.at <= b.at && a.done <= b.done));
    assert!((last.done - 1.0).abs() < 0.001, "{}", last.done);
}

fn ids(project: &Project) -> Vec<editor_core::SuggestionId> {
    let all = project.review().unwrap().suggestions();
    all.iter().map(|s| s.id()).collect()
}

#[test]
fn loose_files_become_edited_tracks() {
    let desk = Desk::new();
    let (mut project, mut audio) = desk.open(desk.files());
    assert_eq!(project.kind("Theme music"), TrackKind::Music);
    let review = project.review().unwrap();
    let ums = review.suggestions().iter().map(|s| s.proposal());
    let ums: Vec<_> = ums.filter(|p| p.kind == Kind::Um).collect();
    assert_eq!(ums.len(), 3, "{ums:?}");
    // The long pause has music under it, so it is left, and the reason is kept.
    assert!(project.left.iter().any(|l| l.kind == Kind::Pause));

    // What is played is the recording.
    let heard = audio.play(0, 1.5, 2.5).unwrap();
    let loudest = |from: usize, to: usize| heard[from..to].iter().fold(0f32, |m, s| m.max(s.abs()));
    assert_eq!(heard.len(), at(1.0) as usize);
    assert!(loudest(0, 7900) > 0.25 && loudest(8100, 16000) < 0.01);

    let all = ids(&project);
    project.answer(all[0], Decision::Accepted).unwrap();
    project.answer(all[1], Decision::Rejected).unwrap();
    let review = project.review_mut().unwrap();
    review.mark(all[1], Some("listen again".into())).unwrap();
    let to = handoff::suggested(&project);
    assert_eq!(to, desk.path("One - tightened"));
    let done = desk.hand_over(&project, &mut audio, &to, &[Step::Render]);
    assert_eq!(done.cuts, 1);
    let length = |name: &str| {
        let file = hound::WavReader::open(to.join(name)).unwrap();
        f64::from(file.duration()) / f64::from(RATE)
    };
    assert!((length("Ann - edited.wav") - (20.0 - done.shorter)).abs() < 0.001);
    let labels = std::fs::read_to_string(to.join("Markers (Audacity labels).txt")).unwrap();
    assert!(labels.contains("\tUm (Ann) cut: gap 1.6 s to "), "{labels}");
    assert!(
        labels.contains("\tlisten again - Cut rejected\n"),
        "{labels}"
    );
    // Another one goes somewhere else, and what is there is never written over (I3).
    assert_eq!(handoff::suggested(&project), desk.path("One - tightened 2"));
    assert!(handoff::hand_over(&project, &mut audio, &to, |_| ()).is_err());
}

#[test]
fn listening_stops_when_nobody_waits_for_it() {
    let desk = Desk::new();
    let (project, _) = desk.open(desk.files());
    let opened = episode(&project.input, |name| project.kind(name)).unwrap();
    let mut told = 0;
    let stopped = listen(opened, &project.style, &desk.library, None, |now| {
        told += 1;
        now.done < 0.1
    });
    assert_eq!(stopped.err().unwrap().to_string(), "stopped");
    assert!(told < 5, "{told}");
}

#[test]
fn answers_are_there_again_after_closing() {
    let desk = Desk::new();
    let input = desk.files();
    let (mut project, _) = desk.open(input.clone());
    let all = ids(&project);
    project.answer(all[0], Decision::Accepted).unwrap();
    let own = project.review().unwrap().get(all[1]).unwrap().cut();
    let dragged = Cut {
        cut_in: own.cut_in + 160,
        ..own
    };
    project.adjust(all[1], dragged).unwrap();
    desk.library.keep_project(&project).unwrap();

    let id = Library::id_of(&input);
    let mut again = desk.library.project(&id).unwrap().unwrap();
    assert_eq!(again, project);
    let recent = desk.library.recent().unwrap();
    assert_eq!(
        (recent.len(), recent[0].answered, recent[0].there),
        (1, 1, true)
    );

    // Other settings find other cuts, but what was touched stays (D4).
    again.style.joins.pause = 0.4;
    let audio = desk.listen(&again);
    let found = audio.find(&again.style);
    again.propose(found, audio.episode().length()).unwrap();
    let review = again.review().unwrap();
    assert_eq!(review.get(all[0]).unwrap().decision(), Decision::Accepted);
    assert_eq!(review.get(all[1]).unwrap().cut(), dragged);
    desk.library.forget_project(&id).unwrap();
    assert_eq!(desk.library.project(&id).unwrap(), None);
    assert!(desk.path("Ann.wav").exists());
}

#[test]
fn t6_t7_a_laugh_over_an_um_is_kept_and_everyone_stays_in_step() {
    const LAUGH: Script = &[("ha", 2.8, 3.3), ("right", 5.5, 6.5), ("no", 10.5, 11.4)];
    let desk = Desk::new();
    let file = |path| LooseFile { path, at: 0.0 };
    let paths = [desk.speaker("Ann.wav", ANN), desk.speaker("Ben.wav", LAUGH)];
    let (mut project, mut audio) = desk.open(Input::Files(paths.map(file).to_vec()));
    let um = project.review().unwrap().suggestions()[0].clone();
    assert!(um.is_quiet() && um.cut().cut_out < at(2.6) && um.cut().cut_in > at(3.0));
    // Never without being heard.
    accept_unheard(&mut project);
    assert!(!project.auto().contains(&um.id()));
    for kind in [Kind::Um, Kind::Pause] {
        project.set_line(kind, None).unwrap();
    }

    project.answer(um.id(), Decision::Accepted).unwrap();
    let read = |path: &Path| -> Vec<i16> {
        let mut file = hound::WavReader::open(path).unwrap();
        file.samples().map(|s| s.unwrap()).collect()
    };
    let loud = |sound: &[i16], from: f64, to: f64| {
        let part = &sound[at(from) as usize..at(to) as usize];
        part.iter().filter(|s| s.unsigned_abs() > 100).count()
    };
    let (ann, ben) = (read(&desk.path("Ann.wav")), read(&desk.path("Ben.wav")));
    let mut written = |project: &Project, to: &str| {
        let to = desk.path(to);
        handoff::hand_over(project, &mut audio, &to, |_| ()).unwrap();
        ["Ann", "Ben"].map(|name| read(&to.join(format!("{name} - edited.wav"))))
    };
    let [quiet, all] = written(&project, "silenced");
    assert_eq!(all, ben, "nothing of Ben changes");
    assert_eq!((quiet.len(), loud(&quiet, 2.1, 3.5)), (ann.len(), 0));

    // Cut instead, with Ben's own edges where nothing is heard of him.
    project.fit(um.id(), &["Ben".into()], &mut audio).unwrap();
    let now = project.review().unwrap().get(um.id()).unwrap().clone();
    assert!(!now.is_quiet() && now.own()["Ben"].by != 0);
    let gone = now.cut().removed() as usize;
    let mut written = |project: &Project, to: &str| {
        let to = desk.path(to);
        handoff::hand_over(project, &mut audio, &to, |_| ()).unwrap();
        ["Ann", "Ben"].map(|name| read(&to.join(format!("{name} - edited.wav"))))
    };
    let [a, b] = written(&project, "cut");
    assert_eq!((a.len(), b.len()), (ann.len() - gone, ben.len() - gone));
    assert_eq!(loud(&b, 0.0, 5.0), loud(&ben, 0.0, 5.0), "all of the laugh");
    let later = at(5.4) as usize;
    assert_eq!(a[later - gone..], ann[later..]);
    assert_eq!(b[later - gone..], ben[later..]);
}

/// Puts both lines below every score.
fn accept_unheard(project: &mut Project) {
    for kind in [Kind::Um, Kind::Pause] {
        project.set_line(kind, Some(0.0)).unwrap();
    }
}

#[test]
fn f3_a_line_accepts_unheard_and_gives_everything_back() {
    let desk = Desk::new();
    let (mut project, _) = desk.open(desk.files());
    let all = ids(&project);
    let cuts = |project: &Project| project.edit().unwrap().time().as_slice().len();
    accept_unheard(&mut project);
    assert_eq!(cuts(&project), all.len());
    assert_eq!(project.progress(), (all.len(), all.len()));
    // They are no answers: nothing is learned from them, and the person's own win.
    assert_eq!(project.taste().answers, 0);
    project.answer(all[0], Decision::Rejected).unwrap();
    assert_eq!(
        (cuts(&project), project.taste().answers),
        (all.len() - 1, 1)
    );

    // Every score is lower after that answer, but nothing crosses a line unasked.
    let proposal = project.review().unwrap().get(all[1]).unwrap().proposal();
    let (now, then) = (
        project.scale().score(proposal),
        project.taste().score(proposal),
    );
    assert!(then < now);
    let line = (now + then) / 2.0;
    let kind = proposal.kind;
    project.set_line(kind, Some(line)).unwrap();
    assert!(project.auto().contains(&all[1]));
    let (_, fewer) = project.crossing();
    assert!(fewer >= 1);
    let before = project.auto().len();
    desk.library.keep_project(&project).unwrap();
    let mut project = desk.library.project(&project.id).unwrap().unwrap();
    assert_eq!(
        (project.auto().len(), project.line(kind)),
        (before, Some(line))
    );
    project.rescore();
    assert_eq!(
        (project.auto().len(), project.crossing()),
        (before - fewer, (0, 0))
    );

    for kind in [Kind::Um, Kind::Pause] {
        project.set_line(kind, None).unwrap();
    }
    assert_eq!((cuts(&project), project.progress()), (0, (all.len(), 1)));
}

#[test]
fn a_show_remembers_what_an_episode_taught() {
    let desk = Desk::new();
    let (mut project, _) = desk.open(desk.files());
    let all = ids(&project);
    let proposal = project.review().unwrap().get(all[0]).unwrap().proposal();
    let proposal = proposal.clone();
    let first = project.taste().score(&proposal);
    for id in &all {
        project.answer(*id, Decision::Rejected).unwrap();
    }
    assert!(project.taste().score(&proposal) < first);
    // Changing one's mind counts once, as the last answer.
    project.answer(all[0], Decision::Accepted).unwrap();
    assert_eq!(project.taste().answers, all.len());

    let mut show = desk.library.show("Bread").unwrap();
    project.style.joins.pause = 0.5;
    project.teach(&mut show);
    desk.library.keep_show(&show).unwrap();
    let show = desk.library.show("bread ").unwrap();
    assert_eq!(show.style.joins.pause, 0.5);
    assert_eq!(show.tracks["Theme music"], TrackKind::Music);
    assert!(show.taste.carried_over().score(&proposal) < first);
}

/// Writes a session that plays `ann.wav`, and gives its path and text.
fn session(desk: &Desk) -> (PathBuf, String) {
    // Ann's file is on a track that plays it in two clips, a second later than it was recorded.
    let clip = |id: i32, from: f64, to: f64| {
        format!(
            r#"<audioClip id="{id}" fileID="0" startPoint="{}" endPoint="{}" sourceInPoint="{}"
              sourceOutPoint="{}" zOrder="{id}" crossFadeHeadClipID="-1" crossFadeTailClipID="-1">
              <fadeIn startPoint="0" endPoint="0" shape="1" type="log"/>
              <fadeOut startPoint="{length}" endPoint="{length}" shape="1" type="log"/></audioClip>"#,
            at(from + 1.0),
            at(to + 1.0),
            at(from),
            at(to),
            length = at(to - from)
        )
    };
    let text = format!(
        r#"<sesx><session sampleRate="{RATE}" duration="{}"><tracks>
        <audioTrack id="1"><trackParameters><name>Ann</name></trackParameters>{}{}</audioTrack>
        <audioTrack id="2"><trackParameters><name>Empty</name></trackParameters></audioTrack>
        </tracks></session><files><file id="0" absolutePath="E:\gone\ann.wav" relativePath="ann.wav"/></files></sesx>"#,
        at(21.0),
        clip(0, 0.0, 5.0),
        clip(1, 11.5, 20.0)
    );
    let path = desk.path("show.sesx");
    std::fs::write(&path, &text).unwrap();
    (path, text)
}

#[test]
fn a_session_becomes_a_cut_copy() {
    let desk = Desk::new();
    desk.speaker("ann.wav", ANN);
    let (path, text) = session(&desk);
    let (mut project, mut audio) = desk.open(Input::Session(path.clone()));
    assert_eq!(
        project.tracks.len(),
        1,
        "a track with nothing on it is left out"
    );
    // The words are where the clips play them.
    let words = audio.words(Span::new(0, at(21.0)));
    let first_um = words.iter().find(|(_, w)| w.text == "um").unwrap();
    assert_eq!(first_um.1.at.start, at(3.6));

    let all = ids(&project);
    accept_unheard(&mut project);
    let to = handoff::suggested(&project);
    assert_eq!(to, desk.path("show - tightened.sesx"));
    let done = desk.hand_over(&project, &mut audio, &to, &[Step::Edges, Step::Copy]);
    assert_eq!(done.cuts, all.len());
    let cut = std::fs::read_to_string(&to).unwrap();
    assert!(cut.contains(r#"relativePath="ann - show - tightened.wav""#));
    assert!(desk.path("ann - show - tightened.wav").exists());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

    // Nowhere but beside the session, and a refusal leaves nothing behind.
    let elsewhere = desk.path("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    assert!(handoff::hand_over(&project, &mut audio, &elsewhere.join("a.sesx"), |_| ()).is_err());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    // Audition lists only names that end in .sesx.
    let done = handoff::hand_over(&project, &mut audio, &desk.path("v1.2"), |_| ()).unwrap();
    assert_eq!(done.path, desk.path("v1.2.sesx"));
    assert!(done.path.exists());
}

#[test]
fn numbers_that_make_no_sense_are_refused() {
    let mut style = ShowStyle::default();
    style.check().unwrap();
    style.joins.max_fade = 0.01;
    assert!(
        style
            .check()
            .unwrap_err()
            .to_string()
            .contains("Longest fade")
    );
    style.joins.max_fade = f64::NAN;
    assert!(style.check().is_err());
}

/// Every um with half a second of quiet on both sides, accepted after `change`.
fn accepted(change: impl Fn(usize, Cut) -> Cut) -> Project {
    let desk = Desk::new();
    let path = desk.path("ann.wav");
    record(&path, 60.0, &[]);
    let input = Input::Files(vec![LooseFile { path, at: 0.0 }]);
    let opened = episode(&input, guess_kind).unwrap();
    let mut project = Project::new("e".into(), input, &opened, &Show::default());
    let proposals = (0..10).map(|i| {
        let um = at(3.0 + 5.0 * f64::from(i));
        editor_core::Proposal {
            quiet: false,
            cut: Cut {
                cut_out: um - at(0.3),
                cut_in: um + at(0.7),
                fade: at(0.4),
                longer: editor_core::Longer::default(),
            },
            kind: Kind::Um,
            speaker: Some("ann".into()),
            also: Vec::new(),
            // The cut leaves just the pause that the show likes.
            gap: Span::new(
                um - at(0.6),
                um + at(0.4) + at(ShowStyle::default().joins.pause),
            ),
            confidence: 0.9,
            cleanliness: 0.9,
            takes_sound: false,
            traits: None,
        }
    });
    let found = editor_find::Found {
        proposals: proposals.collect(),
        dropped: Vec::new(),
    };
    project.propose(found, at(60.0)).unwrap();
    for (i, id) in ids(&project).into_iter().enumerate() {
        let cut = change(i, project.review().unwrap().get(id).unwrap().cut());
        project.adjust(id, cut).unwrap();
        project.answer(id, Decision::Accepted).unwrap();
    }
    project
}

#[test]
fn f4_a_change_made_again_and_again_is_offered_as_the_setting() {
    assert_eq!(accepted(|_, cut| cut).habits(), []);
    let twice = |cut: Cut| Cut {
        fade: cut.fade * 3 / 2,
        ..cut
    };
    let few = accepted(|i, cut| if i < 4 { twice(cut) } else { cut });
    assert_eq!(few.habits(), [], "four are no habit");
    let mut most = accepted(|i, cut| if i < 7 { twice(cut) } else { cut });
    let share = most.style.joins.fade_share;
    let [habit] = &most.habits()[..] else {
        panic!("{:?}", most.habits());
    };
    assert_eq!((habit.setting, habit.changed), (Setting::FadeShare, 7));
    assert!((habit.to - (share * 1.5).min(1.0)).abs() < 0.01);
    let to = habit.to;
    most.adopt(Setting::FadeShare).unwrap();
    assert_eq!((most.style.joins.fade_share, most.habits()), (to, vec![]));

    // Leaving 0.2 s more every time.
    let roomy = accepted(|_, cut| Cut {
        cut_in: cut.cut_in - at(0.2),
        ..cut
    });
    let [habit] = &roomy.habits()[..] else {
        panic!("{:?}", roomy.habits());
    };
    assert_eq!(habit.setting, Setting::UmPause);
    assert!((habit.to - habit.from - 0.2).abs() < 0.01);
}

/// Where each clip of a session is and what it plays, in seconds.
fn clips(session: &Path) -> Vec<[f64; 3]> {
    let text = std::fs::read_to_string(session).unwrap();
    let clips = text.split("<audioClip").skip(1);
    let number = |clip: &str, name: &str| {
        let from = clip.split_once(&format!(" {name}=\"")).unwrap().1;
        let samples: f64 = from.split('"').next().unwrap().parse().unwrap();
        samples / f64::from(RATE)
    };
    let names = ["startPoint", "endPoint", "sourceInPoint"];
    clips.map(|c| names.map(|n| number(c, n))).collect()
}

#[test]
fn l5_longer_parts_leave_a_session_and_take_their_small_cuts_along() {
    let desk = Desk::new();
    desk.speaker("ann.wav", ANN);
    let (path, _) = session(&desk);
    let (mut project, mut audio) = desk.open(Input::Session(path));
    project.style.soften_edges = false;
    accept_unheard(&mut project);
    let small = project.edit().unwrap().time().as_slice().len();

    // The show runs from "yes" to "then".
    let length = audio.episode().length();
    let ends = [
        (PartKind::Before, Span::new(at(2.0), at(4.0))),
        (PartKind::After, Span::new(at(16.6), at(18.0))),
    ];
    for (kind, said) in ends {
        let cut = audio.take_out(said, &project.style);
        project.point_out(kind, said, cut).unwrap();
    }
    let parts: Vec<_> = project.parts().iter().map(|p| (p.id, p.cut)).collect();
    assert_eq!((parts[0].1.cut_out, parts[1].1.cut_in), (0, length));
    assert_eq!(
        project.edit().unwrap().time().as_slice().len(),
        small,
        "still in"
    );
    project.choose(parts[0].0, Choice::Cut).unwrap();
    project.choose(parts[1].0, Choice::Outtake).unwrap();
    // With what they took along.
    let parts: Vec<_> = project.parts().iter().map(|p| (p.id, p.cut)).collect();
    let cuts = project.edit().unwrap().time().clone();
    assert!(cuts.as_slice().len() < small + 2, "the first um went along");
    let (all, answered) = project.progress();
    assert!(all == answered && all < small, "it needs no answer now");

    let to = desk.path("short.sesx");
    let done = handoff::hand_over(&project, &mut audio, &to, |_| ()).unwrap();
    let kept = (length - cuts.removed()) as f64 / f64::from(RATE);
    let clips = clips(&to);
    assert!(clips[0][0].abs() < 0.001, "{clips:?}");
    let start = parts[0].1.cut_in as f64 / f64::from(RATE);
    assert!((clips[0][2] - (start - 1.0)).abs() < 0.001, "{clips:?}");
    let end = clips.iter().map(|c| c[1]).fold(0.0, f64::max);
    assert!((end - kept).abs() < 0.001, "{end} {kept}");
    let outtakes = done.outtakes.unwrap();
    assert_eq!(outtakes, desk.path("short - outtakes"));
    let outtake = hound::WavReader::open(outtakes.join("Ann.wav")).unwrap();
    assert_eq!(i64::from(outtake.duration()), parts[1].1.removed());

    // The show knows its own words next time.
    let mut show = Show::default();
    project.teach_phrases(&mut show, |from, to| audio.phrases(from, to));
    assert_eq!(show.phrases.opening[0], "yes");
    // Taking a part back brings its small cuts back.
    project.choose(parts[0].0, Choice::Keep).unwrap();
    project.choose(parts[1].0, Choice::Open).unwrap();
    let cuts = project.edit().unwrap().time().clone();
    assert_eq!(cuts.as_slice().len(), small);

    // One that stays can still have a marker where it starts (D3), and is not found away again.
    project.style.mark_cuts = false;
    project.style.mark_left = false;
    project.mark_part(parts[1].0, Some("check".into())).unwrap();
    project.propose_parts(Vec::new());
    let marks = handoff::marks(&project, &project.edit().unwrap()).unwrap();
    let marks: Vec<_> = marks.iter().map(|m| (m.at, m.name.as_str())).collect();
    assert_eq!(
        marks,
        [(
            project.parts()[1].said.start,
            "check - After the show, 0:01"
        )]
    );
    project.choose(parts[1].0, Choice::Cut).unwrap();
    let marks = handoff::marks(&project, &project.edit().unwrap()).unwrap();
    assert!(marks[0].name.starts_with("check - Cut chatter after"));
}

/// The same recording as a FLAC.
fn pack(wav: &Path) -> PathBuf {
    use flacenc::component::BitRepr as _;
    use flacenc::error::Verify as _;
    let samples: Vec<i32> = (hound::WavReader::open(wav).unwrap().into_samples::<i32>())
        .map(|sample| sample.unwrap())
        .collect();
    let config = flacenc::config::Encoder::default().into_verified().unwrap();
    let source = flacenc::source::MemSource::from_samples(&samples, 1, 16, RATE as usize);
    let block = config.block_size;
    let stream = flacenc::encode_with_fixed_block_size(&config, source, block).unwrap();
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).unwrap();
    let path = wav.with_extension("flac");
    std::fs::write(&path, sink.as_slice()).unwrap();
    path
}

#[test]
fn a_cut_copy_follows_every_answer() {
    let desk = Desk::new();
    let wav = desk.speaker("ann.wav", ANN);
    let flac = pack(&wav);
    let words = desk.library.words(&wav, PROMPT).unwrap().unwrap();
    desk.library.keep_words(&flac, PROMPT, &words).unwrap();
    std::fs::remove_file(&wav).unwrap();
    let (path, text) = session(&desk);
    let text = text.replace("ann.wav", "ann.flac");
    std::fs::write(&path, &text).unwrap();
    std::fs::write(flac.with_extension("xmp"), "not ours").unwrap();
    let recorded = std::fs::read(&flac).unwrap();

    let (mut project, mut audio) = desk.open(Input::Session(path.clone()));
    let mut copy = None;
    let mut keep = |project: &Project, copy: &mut Option<Copy>| {
        follow(project, copy, |file| {
            audio.recording(file, &project.style.hearing, |_| ())
        })
        .unwrap()
    };
    let read = |name: &str| std::fs::read_to_string(desk.path(name)).unwrap();
    let clips = |name: &str| read(name).matches("<audioClip ").count();
    let marks = |name: &str| read(name).matches("<xmpDM:startTime>").count();
    assert!(!project.is_started());
    let all = ids(&project);
    let last = *all.last().unwrap();
    project.answer(all[0], Decision::Accepted).unwrap();
    assert!(project.is_started());
    assert_eq!(keep(&project, &mut copy), None);
    let first = copy.clone().unwrap();
    assert_eq!(first.path, desk.path("show - tightened.sesx"));
    let (one, marked) = (
        clips("show - tightened.sesx"),
        marks("ann - show - tightened.xmp"),
    );
    assert!(one > 2 && marked > 0);
    assert!(
        read("show - tightened.sesx").contains(r#"relativePath="ann - show - tightened.flac""#)
    );

    // The next answer changes the same files, and the recording is not copied again.
    let packed = desk.path("ann - show - tightened.flac");
    let made = || std::fs::metadata(&packed).unwrap().modified().unwrap();
    let was = made();
    project.answer(last, Decision::Accepted).unwrap();
    keep(&project, &mut copy);
    assert_eq!(copy.as_ref().unwrap().path, first.path);
    assert_eq!(clips("show - tightened.sesx"), one + 1);
    assert_eq!(marks("ann - show - tightened.xmp"), marked + 1);
    assert_eq!(made(), was);
    project.answer(last, Decision::Rejected).unwrap();
    keep(&project, &mut copy);
    assert_eq!(clips("show - tightened.sesx"), one);
    // What is remembered of it is enough to go on another day.
    desk.library.keep_copy(&project.id, copy.as_ref()).unwrap();
    assert_eq!(desk.library.copy(&project.id).unwrap(), copy);

    // Once the person has saved it, it is theirs, and another one follows.
    let theirs = read("show - tightened.sesx") + "<!-- edited -->";
    std::fs::write(&first.path, &theirs).unwrap();
    project.answer(last, Decision::Accepted).unwrap();
    assert_eq!(keep(&project, &mut copy), Some(first.path));
    assert_eq!(read("show - tightened.sesx"), theirs);
    assert_eq!(marks("ann - show - tightened.xmp"), marked);
    assert_eq!(clips("show - tightened 2.sesx"), one + 1);
    // The same goes for its markers.
    let xmp = desk.path("ann - show - tightened 2.xmp");
    std::fs::write(&xmp, "mine").unwrap();
    assert!(keep(&project, &mut copy).is_some());
    assert_eq!(copy.unwrap().path, desk.path("show - tightened 3.sesx"));
    assert_eq!(std::fs::read_to_string(&xmp).unwrap(), "mine");

    // One that was given up halfway is not in the way of a handoff.
    std::fs::remove_file(desk.path("show - tightened 3.sesx")).unwrap();
    let to = handoff::suggested(&project);
    assert_eq!(to, desk.path("show - tightened 4.sesx"));
    handoff::hand_over(&project, &mut audio, &to, |_| ()).unwrap();
    assert_eq!(clips("show - tightened 4.sesx"), one + 1);

    // Nothing of the person's was written to.
    assert_eq!(read("show.sesx"), text);
    assert_eq!(std::fs::read(&flac).unwrap(), recorded);

    // What cannot be cut leaves nothing behind.
    let there = || std::fs::read_dir(desk.path("")).unwrap().count();
    let automated = text.replacen(
        "<audioClip ",
        r#"<parameterKeyframe sampleOffset="0" value="1"/><audioClip "#,
        1,
    );
    std::fs::write(&path, automated).unwrap();
    let was = there();
    let mut none = None;
    let hearing = &project.style.hearing;
    let measure = |file: &std::path::Path| audio.recording(file, hearing, |_| ());
    assert!(follow(&project, &mut none, measure).is_err());
    let to = handoff::suggested(&project);
    assert!(handoff::hand_over(&project, &mut audio, &to, |_| ()).is_err());
    assert_eq!((none, there()), (None, was));
    assert_eq!(read("ann.xmp"), "not ours");
}

#[test]
fn l9_what_was_heard_is_remembered_beside_the_project() {
    let desk = Desk::new();
    let id = uuid::Uuid::nil().to_string();
    let hear = |from, to, heard| {
        desk.library.keep_heard(&id, from, to, heard).unwrap();
        desk.library.heard(&id).unwrap()
    };
    assert_eq!(hear(1.0, 2.0, true), [(1.0, 2.0)]);
    assert_eq!(hear(5.0, 6.0, true), [(1.0, 2.0), (5.0, 6.0)]);
    assert_eq!(hear(2.0, 3.0, true), [(1.0, 3.0), (5.0, 6.0)]);
    assert_eq!(hear(2.5, 5.5, true), [(1.0, 6.0)]);
    assert_eq!(hear(2.0, 4.0, false), [(1.0, 2.0), (4.0, 6.0)]);
    assert_eq!(hear(0.0, 9.0, false), []);

    // At first a cut counted as heard once it had played as recorded. Those are taken back, once.
    let file = desk.path(&format!("app/heard/{id}.json"));
    std::fs::write(file, "[[1.0, 9.0]]").unwrap();
    let doubt = || {
        desk.library.doubt_heard(&id, &[(3.0, 4.0)]).unwrap();
        desk.library.heard(&id).unwrap()
    };
    assert_eq!(doubt(), [(1.0, 3.0), (4.0, 9.0)]);
    assert_eq!(hear(3.0, 4.0, true), [(1.0, 9.0)]);
    assert_eq!(doubt(), [(1.0, 9.0)]);
}

#[test]
fn l7_words_are_cut_and_put_back_like_text() {
    let desk = Desk::new();
    // Three words without a pause between them, and one by itself.
    let path = desk.speaker(
        "Ann.wav",
        &[
            ("one", 2.0, 2.5),
            ("two", 2.52, 3.0),
            ("three", 3.02, 3.5),
            ("four", 3.52, 4.0),
            ("five", 8.0, 9.0),
        ],
    );
    let files = Input::Files(vec![LooseFile { path, at: 0.0 }]);
    let (mut project, mut audio) = desk.open(files);
    let said = |project: &Project| -> Vec<(f64, f64)> {
        let seconds = |at: i64| (at as f64 / f64::from(RATE) * 100.0).round() / 100.0;
        let parts = project.parts().iter();
        parts
            .map(|p| (seconds(p.cut.cut_out), seconds(p.cut.cut_in)))
            .collect()
    };
    let word = |from, to| Span::new(at(from), at(to));

    let (two, three) = (word(2.52, 3.0), word(3.02, 3.5));
    project
        .cut_words(two, Choice::Cut, None, &mut audio)
        .unwrap();
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 0.03 && (a.1 - b.1).abs() < 0.03;
    // Its edges are in the quiet between the words, and the words beside it stay whole.
    assert!(
        near(said(&project)[0], (2.51, 3.01)),
        "{:?}",
        said(&project)
    );
    project
        .cut_words(three, Choice::Cut, None, &mut audio)
        .unwrap();
    assert_eq!(said(&project).len(), 1, "it joins the one beside it");
    assert!(
        near(said(&project)[0], (2.51, 3.51)),
        "{:?}",
        said(&project)
    );
    project.edit().unwrap();
    project.keep_words(two, &[], &mut audio).unwrap();
    assert!(
        near(said(&project)[0], (3.01, 3.51)),
        "{:?}",
        said(&project)
    );
    project.keep_words(three, &[], &mut audio).unwrap();
    assert!(project.parts().is_empty());

    // Some of a suggestion can go by itself, and what is left of it is not asked about again.
    let all = word(2.0, 4.0);
    let cut = audio.take_out(all, &project.style);
    project.point_out(PartKind::Before, all, cut).unwrap();
    let id = project.parts()[0].id;
    project
        .cut_words(two, Choice::Cut, Some(id), &mut audio)
        .unwrap();
    let part = &project.parts()[0];
    assert_eq!((part.id, part.kind, part.said), (id, PartKind::Picked, two));
    assert_eq!(project.parts().len(), 1);
}

/// Everything that is taken out, joined up.
fn taken_out(project: &Project) -> Vec<(i64, i64)> {
    let edit = project.edit().unwrap();
    let cuts = edit.time().as_slice().iter();
    cuts.map(|c| (c.cut_out, c.cut_in)).collect()
}

#[test]
fn l12_cutting_a_word_never_brings_back_what_was_cut() {
    // Ums and long pauses right beside words, with less and less room between them.
    for gap in [0.04, 0.1, 0.2, 0.35, 0.6] {
        let desk = Desk::new();
        let mut words: Vec<(&str, f64, f64)> = Vec::new();
        let mut t = 1.0;
        for text in [
            "so", "um", "well", "um", "um", "yes", "no", "um", "then", "right", "um", "now",
        ] {
            words.push((text, t, t + 0.4));
            t += 0.4 + gap;
            if text == "yes" {
                t += 2.5;
            }
        }
        let ann = desk.speaker("Ann.wav", &words);
        let ben = desk.speaker("Ben.wav", &[("mhm", 16.0, 16.4)]);
        let file = |path| LooseFile { path, at: 0.0 };
        let (first, _) = desk.open(Input::Files(vec![file(ann), file(ben)]));
        let texts: Vec<usize> = (0..words.len()).filter(|i| words[*i].0 != "um").collect();
        // One after the other, in a few orders.
        for step in [1, 3, 5] {
            let (mut project, mut audio) = (first.clone(), None);
            let (_, opened) = desk.open(first.input.clone());
            let audio = audio.insert(opened);
            accept_unheard(&mut project);
            for k in 0..texts.len() {
                let (_, from, to) = words[texts[(k * step) % texts.len()]];
                let before = taken_out(&project);
                let word = Span::new(at(from), at(to));
                project.cut_words(word, Choice::Cut, None, audio).unwrap();
                let after = taken_out(&project);
                for (a, b) in before {
                    assert!(
                        after.iter().any(|(from, to)| *from <= a && *to >= b),
                        "{a}..{b} is back after cutting {from}..{to} with gaps of {gap}: {after:?}"
                    );
                }
                let middle = i64::midpoint(word.start, word.end);
                assert!(after.iter().any(|(a, b)| *a < middle && *b > middle));
            }
        }
    }
}

#[test]
fn l12_what_went_with_a_part_comes_back_only_when_asked_for() {
    let desk = Desk::new();
    let words = [
        ("so", 2.0, 2.5),
        ("um", 2.7, 3.1),
        ("right", 3.3, 3.8),
        ("then", 4.0, 4.5),
    ];
    let path = desk.speaker("Ann.wav", &words);
    let files = Input::Files(vec![LooseFile { path, at: 0.0 }]);
    let (mut project, mut audio) = desk.open(files);
    accept_unheard(&mut project);
    let goes = |project: &Project, from: f64, to: f64| {
        let middle = at(f64::midpoint(from, to));
        let all = taken_out(project);
        all.iter().any(|(a, b)| *a < middle && *b > middle)
    };
    let word = |from, to| Span::new(at(from), at(to));
    assert!(goes(&project, 2.7, 3.1), "the um goes by itself");
    let right = word(3.3, 3.8);
    project
        .cut_words(right, Choice::Cut, None, &mut audio)
        .unwrap();
    assert!(goes(&project, 2.7, 3.1) && goes(&project, 3.3, 3.8));
    assert!(!goes(&project, 2.0, 2.5) && !goes(&project, 4.0, 4.5));
    assert!(project.lost().is_empty());
    // The word alone comes back, and the um still goes.
    project.keep_words(right, &[], &mut audio).unwrap();
    assert!(goes(&project, 2.7, 3.1) && !goes(&project, 3.3, 3.8));
    // Both again, and then the um alone.
    project
        .cut_words(right, Choice::Cut, None, &mut audio)
        .unwrap();
    project.keep_words(word(2.7, 3.1), &[], &mut audio).unwrap();
    assert!(!goes(&project, 2.7, 3.1) && goes(&project, 3.3, 3.8));
}

#[test]
fn l12_what_was_lost_is_listed_and_cut_only_when_asked_for() {
    let desk = Desk::new();
    let words = [
        ("so", 2.0, 2.5),
        ("um", 2.7, 3.1),
        ("right", 3.3, 3.8),
        ("um", 4.0, 4.4),
        ("then", 4.6, 5.1),
    ];
    let path = desk.speaker("Ann.wav", &words);
    let files = Input::Files(vec![LooseFile { path, at: 0.0 }]);
    let (mut project, mut audio) = desk.open(files);
    accept_unheard(&mut project);
    let right = Span::new(at(3.3), at(3.8));
    (project.cut_words(right, Choice::Cut, None, &mut audio)).unwrap();
    // As it was saved before: only the word goes, with half of the ums beside it.
    let mut alone = project.parts()[0].cut;
    (alone.cut_out, alone.cut_in) = (at(2.9), at(4.2));
    let id = project.parts()[0].id;
    let mut saved = serde_json::to_value(&project).unwrap();
    saved["parts"][0]["cut"] = serde_json::to_value(alone).unwrap();
    saved["parts"][0]["said"] = serde_json::to_value(right).unwrap();
    let mut project: Project = serde_json::from_value(saved).unwrap();
    assert_eq!(project.parts()[0].id, id);
    assert_eq!(taken_out(&project), [(alone.cut_out, alone.cut_in)]);

    let lost: Vec<_> = project.lost().iter().map(|s| s.id()).collect();
    assert_eq!(lost.len(), 2);
    let before = taken_out(&project);
    assert!(project.settle(&lost[1..], false).unwrap().is_empty());
    assert_eq!(taken_out(&project), before, "left in for good");
    assert_eq!(project.lost().len(), 1);
    assert_eq!(project.settle(&lost, true).unwrap().len(), 1);
    assert!(project.lost().is_empty());
    let [(from, to)] = taken_out(&project)[..] else {
        panic!("one cut")
    };
    assert!(from <= at(2.7) && to == at(4.2), "{from} {to}");
}

#[test]
fn v3_what_a_session_leaves_out_or_mutes_is_not_heard() {
    let desk = Desk::new();
    desk.speaker("ann.wav", ANN);
    let (path, text) = session(&desk);
    let mute = |id: &str, on: u8| {
        format!(
            r#"<component componentID="Audition.Mute" id="{id}" name="Mute" powered="true">
              <parameter index="0" parameterValue="0"/>
              <parameter index="1" name="mute" parameterValue="{on}"/></component>"#
        )
    };
    let gaps = |text: &str| {
        std::fs::write(&path, text).unwrap();
        let (_, mut audio) = desk.open(Input::Session(path.clone()));
        let reel = &audio.episode().reels[0];
        let gaps = reel.gaps(audio.episode().length());
        for gap in &gaps {
            let seconds = |at: i64| at as f64 / f64::from(RATE);
            let heard = audio.play(0, seconds(gap.start), seconds(gap.end)).unwrap();
            assert!(heard.iter().all(|s| *s == 0.0));
            let all = audio.words(*gap);
            let middle = |w: &editor_find::Word| i64::midpoint(w.at.start, w.at.end);
            assert!(
                !all.iter()
                    .any(|(_, w)| gap.start < middle(w) && middle(w) < gap.end)
            );
        }
        gaps
    };
    let span = |from, to| Span::new(at(from), at(to));
    assert_eq!(gaps(&text), [span(0.0, 1.0), span(6.0, 12.5)]);
    // Its first clip is muted.
    let first = |on| text.replacen("<fadeIn", &format!("{}<fadeIn", mute("clipMute", on)), 1);
    assert_eq!(gaps(&first(0)), [span(0.0, 1.0), span(6.0, 12.5)]);
    assert_eq!(gaps(&first(1)), [span(0.0, 12.5)]);
    // The whole track is.
    let track = format!(
        "</trackParameters><trackAudioParameters>{}</trackAudioParameters>",
        mute("trackMute", 1)
    );
    let muted = text.replacen("</trackParameters>", &track, 1);
    assert_eq!(gaps(&muted), [span(0.0, 21.0)]);
}

#[test]
fn n6_a_sound_the_session_leaves_out_is_not_asked_about() {
    let desk = Desk::new();
    let rustles: Script = &[
        ("so", 1.0, 2.0),
        ("~", 7.0, 7.4),
        ("then", 13.0, 14.0),
        ("~", 17.0, 17.4),
    ];
    desk.speaker("ann.wav", rustles);
    // It plays that file a second later, and leaves out what was recorded from 5 to 11.5.
    let (path, _) = session(&desk);
    let (mut project, mut audio) = desk.open(Input::Session(path.clone()));
    assert_eq!(audio.left_out().len(), 1);
    assert!((at(7.9)..at(8.1)).contains(&audio.left_out()[0].gap.start));
    let found = audio.find(&project.style);
    project.propose(found, audio.episode().length()).unwrap();
    let noises = |project: &Project| -> Vec<_> {
        let all = project.review().unwrap().suggestions().iter();
        all.filter(|s| s.proposal().kind == Kind::Noise)
            .map(|s| (s.id(), s.cut()))
            .collect()
    };
    let [(id, cut)] = noises(&project)[..] else {
        panic!("only the one that is played");
    };
    assert!(cut.cut_out < at(17.9) && cut.cut_in > at(18.5));
    assert!(!project.wants_noises());

    // Gone, it is a hole in the clip, and nothing else moves.
    project.answer(id, Decision::Accepted).unwrap();
    let to = desk.path("new.sesx");
    handoff::hand_over(&project, &mut audio, &to, |_| ()).unwrap();
    let (before, after) = (clips(&path), clips(&to));
    assert_eq!((before.len(), after.len()), (2, 3));
    let quiet = after[1][1]..after[2][0];
    assert!(quiet.contains(&18.0) && quiet.contains(&18.4), "{quiet:?}");
    assert!((after[2][0] - after[2][2] - 1.0).abs() < 0.001);
}
