//! The command as a person runs it.

use std::path::Path;
use std::process::{Command, Output};

fn run(command: &str, args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_editor-cli"))
        .arg(command)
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

    let first = run("tracks", &[&plan, &out]);
    assert!(first.status.success(), "{first:?}");
    for name in ["Ann - edited.wav", "Music - edited.wav"] {
        let reader = hound::WavReader::open(out.join(name)).unwrap();
        assert_eq!(reader.duration(), 32_000);
    }

    let second = run("tracks", &[&plan, &out]);
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("never overwrite"));
}

#[test]
fn i1_a_session_goes_in_and_a_cut_copy_comes_out() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("show.sesx");
    let text = r#"<sesx><session sampleRate="1000" duration="9000"><tracks>
      <audioTrack id="1"><trackParameters><name>Ann</name></trackParameters></audioTrack>
    </tracks></session><files/></sesx>"#;
    std::fs::write(&original, text).unwrap();
    let plan = dir.path().join("plan.json");
    let new = dir.path().join("cut.sesx");
    let cuts = r#""cuts": [{ "cut_out": 1.0, "cut_in": 3.0, "fade": 0.5 }]"#;

    std::fs::write(&plan, format!(r#"{{ "music": ["Them"], {cuts} }}"#)).unwrap();
    let misspelt = run("session", &[&plan, &original, &new]);
    assert!(String::from_utf8_lossy(&misspelt.stderr).contains("no track called"));

    std::fs::write(&plan, format!("{{ {cuts} }}")).unwrap();
    let done = run("session", &[&plan, &original, &new]);
    assert!(done.status.success(), "{done:?}");
    let cut = std::fs::read_to_string(&new).unwrap();
    assert_eq!(cut, text.replace("9000", "7000"));
    assert_eq!(std::fs::read_to_string(&original).unwrap(), text);
}
