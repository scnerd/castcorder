//! The command as a person runs it.

use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_editor-cli"))
        .arg("tracks")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn i2_loose_files_go_in_and_equal_length_tracks_come_out() {
    let dir = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    for (name, frames) in [("ann.wav", 40_000), ("intro.wav", 8_000)] {
        let mut writer = hound::WavWriter::create(dir.path().join(name), spec).unwrap();
        for i in 0..frames {
            writer.write_sample((i % 1000) as i16).unwrap();
        }
        writer.finalize().unwrap();
    }
    let plan = dir.path().join("plan.json");
    std::fs::write(
        &plan,
        r#"{ "tracks": [
              { "name": "Ann", "files": [{ "path": "ann.wav" }] },
              { "name": "Music", "kind": "music", "files": [{ "path": "intro.wav", "at": 0.5 }] }
            ],
            "cuts": [{ "cut_out": 1.0, "cut_in": 2.0, "fade": 0.25 }] }"#,
    )
    .unwrap();
    let out = dir.path().join("out");

    let first = run(&[&plan, &out]);
    assert!(first.status.success(), "{first:?}");
    for name in ["Ann - edited.wav", "Music - edited.wav"] {
        let reader = hound::WavReader::open(out.join(name)).unwrap();
        assert_eq!(reader.duration(), 32_000);
    }

    let second = run(&[&plan, &out]);
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("never overwrite"));
}
