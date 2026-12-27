//! Answers the page over HTTP on this machine, for tests and for working on the page.
//!
//! `cargo run --example serve -- PORT FOLDER [MODEL|RECORDINGS]`
//!
//! FOLDER is where the app keeps its things. Given a folder of RECORDINGS instead of a Whisper
//! model, it takes the words of each `NAME.wav` in it from `NAME.json`, as `editor-cli` writes them.

use editor_core::Span;
use editor_find::Word;
use editor_project::{Library, samples};
use editor_ui::Studio;
use editor_words::PROMPT;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [port, folder, model @ ..] = &args[..] else {
        panic!("usage: serve PORT FOLDER [MODEL]");
    };
    let folder = Path::new(folder);
    let given = model.first().map(PathBuf::from);
    let recordings = given.as_ref().filter(|path| path.is_dir());
    if let Some(recordings) = recordings {
        write_down(recordings, &Library::open(folder).unwrap());
    }
    let model = given.clone().filter(|path| path.is_file());
    let studio = Studio::open(folder, model).unwrap();
    let server = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    println!("http://{}", server.local_addr().unwrap());
    for page in server.incoming().flatten() {
        let studio = studio.clone();
        // A browser may well hang up halfway.
        std::thread::spawn(move || _ = answer(&studio, page));
    }
}

/// Answers one request and hangs up, so that no other one ever waits for this connection.
fn answer(studio: &Studio, mut page: TcpStream) -> std::io::Result<()> {
    let mut lines = BufReader::new(page.try_clone()?).lines();
    let first = lines.next().transpose()?.unwrap_or_default();
    // What else the browser says about itself does not matter, but it wants to be heard out.
    while lines
        .next()
        .transpose()?
        .is_some_and(|line| !line.is_empty())
    {}
    let Some(url) = first.split(' ').nth(1) else {
        return Ok(());
    };
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let answer = studio.answer(path, query);
    write!(
        page,
        "HTTP/1.1 {} -\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        answer.status,
        answer.kind,
        answer.body.len()
    )?;
    page.write_all(&answer.body)
}

fn write_down(recordings: &Path, library: &Library) {
    for file in std::fs::read_dir(recordings).unwrap() {
        let audio = file.unwrap().path();
        let words = audio.with_extension("json");
        if audio.extension().is_none_or(|e| e != "wav") || !words.exists() {
            continue;
        }
        let rate = hound::WavReader::open(&audio).unwrap().spec().sample_rate;
        let words: Value = serde_json::from_reader(std::fs::File::open(words).unwrap()).unwrap();
        let words: Vec<Word> = (words.as_array().unwrap().iter())
            .map(|word| {
                let at = |name: &str| samples(word[name].as_f64().unwrap(), rate);
                Word {
                    text: word["text"].as_str().unwrap().into(),
                    at: Span::new(at("start"), at("end")),
                    confidence: word["confidence"].as_f64().unwrap() as f32,
                }
            })
            .collect();
        library.keep_words(&audio, PROMPT, &words).unwrap();
    }
}
