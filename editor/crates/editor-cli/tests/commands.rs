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

#[test]
fn f2_ums_are_found_and_the_result_can_be_cut_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    // The file starts one second into the episode.
    let sounds = [("so", 0.5, 1.5), ("um", 2.5, 2.9), ("yes", 3.9, 4.5)];
    let mut writer = hound::WavWriter::create(dir.path().join("ann.wav"), spec).unwrap();
    for i in 0..48_000 {
        let time = f64::from(i) / 8000.0;
        let loud = sounds
            .iter()
            .any(|(_, start, end)| (*start..*end).contains(&time));
        let sample = if loud { 8000.0 } else { 4.0 } * (f64::from(i) * 0.3).sin();
        writer.write_sample(sample as i16).unwrap();
        writer.write_sample(sample as i16).unwrap();
    }
    writer.finalize().unwrap();
    let words: Vec<String> = sounds
        .iter()
        .map(|(text, start, end)| {
            let (start, end) = (start + 1.0, end + 1.0);
            format!(r#"{{ "text": "{text}", "start": {start}, "end": {end}, "confidence": 1 }}"#)
        })
        .collect();
    std::fs::write(
        dir.path().join("ann.json"),
        format!("[{}]", words.join(",")),
    )
    .unwrap();
    let plan = dir.path().join("plan.json");
    let track = r#""name": "Ann", "files": [{ "path": "ann.wav", "at": 1.0 }]"#;
    let style = r#""style": { "fade_share": 0.6, "min_fade": 0.15, "max_fade": 1.0, "before_next": 0.1, "pause": 0.8 }"#;
    std::fs::write(
        &plan,
        format!(r#"{{ "tracks": [{{ {track}, "words": "ann.json" }}], {style} }}"#),
    )
    .unwrap();
    let found = dir.path().join("found.json");
    let done = run("find", &[&plan, &found]);
    assert!(done.status.success(), "{done:?}");

    let found: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&found).unwrap()).unwrap();
    assert_eq!(found["proposed"].as_array().unwrap().len(), 1);
    let cut = |name: &str| found["proposed"][0][name].as_f64().unwrap();
    assert!(cut("cut_out") > 2.5 && cut("cut_out") < 3.5);
    assert!(cut("cut_in") > 3.9 && cut("cut_in") < 4.9);
    assert!((cut("gap_before") - 2.4).abs() < 0.03);
    assert!((cut("gap_after") - 0.8).abs() < 0.03);
    assert_eq!(found["proposed"][0]["kind"], "um");
    let kept = 6.0 + 1.0 - (cut("cut_in") - cut("cut_out"));

    let cuts = format!(
        r#"[{{ "cut_out": {}, "cut_in": {}, "fade": {} }}]"#,
        cut("cut_out"),
        cut("cut_in"),
        cut("fade")
    );
    std::fs::write(
        &plan,
        format!(r#"{{ "tracks": [{{ {track} }}], "cuts": {cuts} }}"#),
    )
    .unwrap();
    let out = dir.path().join("out");
    assert!(run("tracks", &[&plan, &out]).status.success());
    let edited = hound::WavReader::open(out.join("Ann - edited.wav")).unwrap();
    assert!((f64::from(edited.duration()) / 8000.0 - kept).abs() < 0.001);
}

#[test]
fn f1_a_track_without_words_needs_a_model_to_listen_with() {
    let dir = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(dir.path().join("ann.wav"), spec).unwrap();
    writer.write_sample(0i16).unwrap();
    writer.finalize().unwrap();
    let plan = dir.path().join("plan.json");
    let found = dir.path().join("found.json");
    let fails_with = |words: &str, whisper: &str| {
        let track = format!(
            r#"{{ "name": "Ann", "files": [{{ "path": "ann.wav" }}], "words": "{words}" }}"#
        );
        let style = r#"{ "fade_share": 0.6, "min_fade": 0.15, "max_fade": 1.0, "before_next": 0.1, "pause": 0.8 }"#;
        let text = format!(r#"{{ "tracks": [{track}], "style": {style} {whisper} }}"#);
        std::fs::write(&plan, text).unwrap();
        let done = run("find", &[&plan, &found]);
        assert!(!done.status.success() && !found.exists());
        assert!(!dir.path().join(words).exists());
        String::from_utf8(done.stderr).unwrap()
    };
    assert!(fails_with("ann.json", "").contains("no `whisper`"));
    let model = r#", "whisper": { "model": "ggml-none.bin" }"#;
    assert!(fails_with("ann.json", model).contains("ggml-none.bin"));
    assert!(fails_with("nowhere/ann.json", model).contains("no folder"));
}

#[test]
fn a_session_is_cut_as_found_and_its_markers_say_why() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("show.sesx");
    let text = r#"<sesx><session sampleRate="1000" duration="90000"><tracks>
      <audioTrack id="1"><trackParameters><name>Ann</name></trackParameters></audioTrack>
    </tracks><xmpMetadata><![CDATA[<x xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:d="http://ns.adobe.com/xmp/1.0/DynamicMedia/"><r:li r:parseType="Resource"><d:trackType>Cue</d:trackType><d:frameRate>f1000</d:frameRate></r:li></x>]]></xmpMetadata></session><files/></sesx>"#;
    std::fs::write(&original, text).unwrap();
    let found = r#"{ "proposed": [
        { "kind": "um", "speaker": "Ann", "cut_out": 1.0, "cut_in": 3.0, "fade": 0.5,
          "gap_before": 2.9, "gap_after": 0.9, "confidence": 1, "cleanliness": 0.8 },
        { "kind": "pause", "speaker": null, "cut_out": 10.0, "cut_in": 15.0, "fade": 0.5,
          "gap_before": 6.0, "gap_after": 1.0, "confidence": 1, "cleanliness": 0.8 }],
      "dropped": [
        { "kind": "um", "speaker": "Ann", "start": 20.0, "end": 20.4, "reason": "breath" }] }"#;
    std::fs::write(dir.path().join("found.json"), found).unwrap();
    let plan = dir.path().join("plan.json");
    let cut = |name: &str, rest: &str| {
        let new = dir.path().join(name);
        std::fs::write(&plan, format!(r#"{{ "found": "found.json" {rest} }}"#)).unwrap();
        let done = run("session", &[&plan, &original, &new]);
        assert!(done.status.success(), "{done:?}");
        std::fs::read_to_string(&new).unwrap()
    };
    let usual = cut("usual.sesx", "");
    assert!(usual.contains("duration=\"83000\""));
    assert!(usual.contains("Um (Ann) cut: gap 2.9 s to 0.9 s"));
    assert!(usual.contains("Pause cut: gap 6.0 s to 1.0 s"));
    assert!(usual.contains("Um (Ann) left: a breath is in the way"));
    let other = cut("other.sesx", r#", "mark_cuts": false, "mark_left": false"#);
    assert!(!other.contains("left"));
    assert!(!other.contains("Pause cut"));
}

#[test]
fn i5_markers_go_into_copies_of_the_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../editor-audio/tests/fixtures");
    let mut files = String::new();
    let mut tracks = String::new();
    for (i, kind) in ["flac", "wav"].iter().enumerate() {
        let path = dir.path().join(format!("voice {i}.{kind}"));
        std::fs::copy(fixtures.join(format!("tone-24bit-stereo.{kind}")), &path).unwrap();
        tracks += &format!(
            r#"<audioTrack id="{i}"><trackParameters><name>T{i}</name></trackParameters>
            <audioClip id="0" fileID="{i}" startPoint="1000" endPoint="2000" sourceInPoint="500"
              sourceOutPoint="1500" zOrder="0" crossFadeHeadClipID="-1" crossFadeTailClipID="-1">
              <fadeIn startPoint="0" endPoint="0" shape="1" type="log"/>
              <fadeOut startPoint="1000" endPoint="1000" shape="1" type="log"/></audioClip>
            </audioTrack>"#
        );
        let full = path.display();
        files += &format!(r#"<file id="{i}" absolutePath="{full}" relativePath="x"/>"#);
    }
    let original = dir.path().join("show.sesx");
    let text = format!(
        r#"<sesx><session sampleRate="1000" duration="9000"><tracks>{tracks}</tracks></session><files>{files}</files></sesx>"#
    );
    std::fs::write(&original, text).unwrap();
    let left = |who: &str, at: f64| {
        format!(
            r#"{{ "kind": "um", "speaker": "{who}", "start": {at}, "end": 9, "reason": "no_room" }}"#
        )
    };
    let made = |cut_out: f64, cut_in: f64| {
        format!(
            r#"{{ "kind": "um", "speaker": "T0", "also": ["T1"], "cut_out": {cut_out},
              "cut_in": {cut_in}, "fade": 0.02, "gap_before": 2.0, "gap_after": 1.0,
              "confidence": 1, "cleanliness": 0.8 }}"#
        )
    };
    let found = format!(
        r#"{{ "proposed": [{}, {}], "dropped": [{}, {}] }}"#,
        made(1.2, 1.3),
        made(1.9, 2.2),
        left("T0", 1.5),
        left("T1", 1.8)
    );
    std::fs::write(dir.path().join("found.json"), found).unwrap();
    let plan = dir.path().join("plan.json");
    std::fs::write(
        &plan,
        r#"{ "found": "found.json", "markers_in_files": true }"#,
    )
    .unwrap();
    let new = dir.path().join("cut.sesx");
    let done = run("session", &[&plan, &original, &new]);
    assert!(done.status.success(), "{done:?}");

    let session = std::fs::read_to_string(&new).unwrap();
    assert!(session.contains(r#"relativePath="voice 0 - cut.flac""#));
    assert!(session.contains(r#"relativePath="voice 1 - cut.wav""#));
    let same = |a: &str, b: &str| {
        std::fs::read(dir.path().join(a)).unwrap() == std::fs::read(dir.path().join(b)).unwrap()
    };
    assert!(same("voice 0.flac", "voice 0 - cut.flac"));
    // Half a second into the clip, which starts half a second into its file.
    let xmp = std::fs::read_to_string(dir.path().join("voice 0 - cut.xmp")).unwrap();
    assert!(
        xmp.contains("<xmpDM:startTime>1000</xmpDM:startTime>"),
        "{xmp}"
    );
    assert!(xmp.contains("Um (T0) left: no room for a fade"));
    // Just after the first join, where the clip that follows it is on top. After the second cut
    // the track is silent, so its marker goes well before the end of the clip.
    assert!(
        xmp.contains("<xmpDM:startTime>811</xmpDM:startTime>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<xmpDM:startTime>889</xmpDM:startTime>"),
        "{xmp}"
    );
    assert_eq!(xmp.matches("Um (T0, T1) cut: gap 2.0 s").count(), 2);
    assert!(!xmp.contains("(T1)"));
    let wav = std::fs::read(dir.path().join("voice 1 - cut.wav")).unwrap();
    assert!(wav.windows(8).any(|w| w == b"Um (T1) "));
    assert!(!dir.path().join("voice 0.xmp").exists());

    let again = run("session", &[&plan, &original, &new]);
    assert!(!again.status.success());
}
