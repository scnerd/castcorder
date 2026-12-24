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
use std::path::{Path, PathBuf};
use tiny_http::{Header, Response, Server};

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
    let server = Server::http(format!("127.0.0.1:{port}")).unwrap();
    println!("http://{}", server.server_addr());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for request in server.incoming_requests() {
                    let url = request.url().to_owned();
                    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
                    let answer = studio.answer(path, query);
                    let kind = Header::from_bytes("Content-Type", answer.kind).unwrap();
                    let response = Response::from_data(answer.body)
                        .with_status_code(answer.status)
                        .with_header(kind);
                    let _ = request.respond(response);
                }
            });
        }
    });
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
