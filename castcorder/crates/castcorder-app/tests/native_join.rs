//! The person at the host joins and leaves the call with a natively captured
//! input at runtime, through the app's host control, across real boundaries
//! (ADR 0003): the in-process host on OS-picked loopback ports, a library on
//! disk, and GStreamer capturing a WAV file (the capture port's file source,
//! teed into the recording and the live Opus branch exactly as a microphone
//! is). Each round records the whole file into a take's raw track, byte for
//! byte. Needs GStreamer: `task test:gst`.

#![cfg(feature = "native-capture")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use castcorder_app::host_control::HostControl;
use castcorder_host::{Config, NativeInput};
use castcorder_port_capture::{AudioFormat, Generator, SampleFormat, contract, encode_wav};

fn request(addr: SocketAddr, method: &str, path: &str, headers: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: localhost:{}\r\n{headers}Content-Length: 0\r\nConnection: close\r\n\r\n",
        addr.port()
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out[9..12].parse().unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, body)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("castcorder-app-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn config(root: &Path) -> Config {
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(
        dist.join("index.html"),
        "<!doctype html><title>client</title>",
    )
    .unwrap();
    let mut c = Config::new(dist);
    c.library = root.join("library");
    c.room = "native-join".into();
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    c
}

/// A WAV file's `data` chunk.
fn wav_data(bytes: &[u8]) -> &[u8] {
    assert_eq!(&bytes[..4], b"RIFF", "not a WAV file");
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        if id == b"data" {
            return &bytes[at + 8..(at + 8 + len).min(bytes.len())];
        }
        at += 8 + len + (len & 1);
    }
    panic!("no data chunk");
}

/// Wait until the take's raw track holds at least `len` bytes and stops
/// growing (the file source has played to its end).
fn wait_for_track(path: &Path, len: u64) {
    let end = Instant::now() + Duration::from_secs(30);
    let mut last = (0, 0);
    loop {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        last = if size == last.0 {
            (size, last.1 + 1)
        } else {
            (size, 0)
        };
        if size >= len && last.1 >= 5 {
            return;
        }
        assert!(
            Instant::now() < end,
            "{} has {size} bytes, expected over {len}",
            path.display()
        );
        sleep(Duration::from_millis(50));
    }
}

fn take(addr: SocketAddr, action: &str) {
    let (status, body) = request(addr, "POST", &format!("/take/{action}"), "");
    assert_eq!(status, 200, "take {action}: {body}");
}

#[test]
fn the_host_joins_and_leaves_natively_at_runtime_and_records_bit_exact() {
    let root = scratch("native-join");
    let format = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
        sample_format: SampleFormat::I24,
    };
    let (_, pcm) = contract::drain(Generator::new(format, 480, Some(48_000 * 2)));
    let source = root.join("source.wav");
    std::fs::write(&source, encode_wav(format, &pcm)).unwrap();

    let control = HostControl::new(config(&root));
    let status = control.start().unwrap();
    let http = status.http_addr;
    let native = "X-Castcorder-Native: 1\r\n";
    let state = control.native_state().unwrap();
    assert!(state.available, "{state:?}");
    assert_eq!(state.joined, None);
    // Round 1: join after the take started; the take stops, then leave.
    take(http, "start");
    // The take opened the default room's current call: <room>/<date>.
    let call_dir = control.recordings_folder();
    assert_eq!(
        call_dir.parent().and_then(|p| p.file_name()),
        Some(std::ffi::OsStr::new("native-join")),
        "{}",
        call_dir.display()
    );
    control
        .join_native(NativeInput::File(source.clone()))
        .unwrap();
    let again = control.join_native(NativeInput::File(source.clone()));
    assert!(again.is_err(), "joined twice: {again:?}");
    // The producer page sees it (with the native header only).
    let (code, body) = request(http, "GET", "/native", native);
    assert_eq!(code, 200, "{body}");
    let seen: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        seen["joined"]
            .as_str()
            .is_some_and(|j| j.starts_with("file ")),
        "{body}"
    );
    let (code, _) = request(http, "GET", "/native", "");
    assert_eq!(code, 403, "no native header");
    let (code, _) = request(http, "POST", "/native/leave", "");
    assert_eq!(code, 403, "no native header");
    // Muted in the call for the rest of take 1: only the live stream goes
    // silent (capture-gst `tee` tests the encoder input); the track below
    // stays bit-exact.
    assert!(control.mute_native(true), "muted while joined");
    assert!(control.native_state().unwrap().muted);
    let wav1 = call_dir.join("take01").join("take01_host_mic.wav");
    wait_for_track(&wav1, pcm.len() as u64);
    take(http, "stop");
    assert!(control.leave_native().unwrap(), "was joined");
    assert!(!control.leave_native().unwrap(), "left twice");
    assert_eq!(control.native_state().unwrap().joined, None);
    assert!(!control.mute_native(true), "nothing to mute once left");
    let bytes = std::fs::read(&wav1).unwrap();
    assert!(
        wav_data(&bytes) == pcm.as_slice(),
        "take 1 differs from the source"
    );

    // Round 2: joined before the take (the file plays out with no take to
    // record into), then left and joined again while the take records, and
    // left mid-take: leaving waits until the microphone's files of that take
    // are final (WAV and FLAC).
    control
        .join_native(NativeInput::File(source.clone()))
        .unwrap();
    // The file plays in real time, as a microphone: let its two seconds end.
    sleep(Duration::from_millis(2_500));
    take(http, "start");
    let wav2 = call_dir.join("take02").join("take02_host_mic.wav");
    sleep(Duration::from_millis(300));
    assert!(control.leave_native().unwrap());
    assert!(!wav2.exists(), "nothing to record before the rejoin");
    control
        .join_native(NativeInput::File(source.clone()))
        .unwrap();
    wait_for_track(&wav2, pcm.len() as u64);
    assert!(control.leave_native().unwrap());
    let flac2 = call_dir.join("take02").join("take02_host_mic.flac");
    assert!(flac2.exists(), "leaving mid-take finishes the FLAC");
    take(http, "stop");
    let bytes = std::fs::read(&wav2).unwrap();
    assert!(
        wav_data(&bytes) == pcm.as_slice(),
        "take 2 differs from the source"
    );

    control.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// The person at the host joins under the name typed in the lobby: their tile
/// says it, and the track's files and manifest carry it, as a guest's do.
/// Without a name they are `host`.
#[test]
fn the_host_joins_natively_under_the_name_they_typed() {
    let root = scratch("native-name");
    let format = AudioFormat {
        sample_rate: 48_000,
        channels: 1,
        sample_format: SampleFormat::I24,
    };
    let (_, pcm) = contract::drain(Generator::new(format, 480, Some(48_000)));
    let source = root.join("source.wav");
    std::fs::write(&source, encode_wav(format, &pcm)).unwrap();
    let control = HostControl::new(config(&root));
    let http = control.start().unwrap().http_addr;
    let native = "X-Castcorder-Native: 1\r\n";

    // The page's request (no such input: it joins and keeps trying to open it).
    let body = r#"{"device":"no such input","name":"  Ann   Lee "}"#;
    let (code, answer) = request_body(http, "/native/join", native, body);
    assert_eq!(code, 200, "{answer}");
    let (_, rooms) = request(http, "GET", "/rooms", native);
    assert!(rooms.contains("\"Ann Lee\""), "{rooms}");
    assert!(control.leave_native().unwrap());

    take(http, "start");
    control
        .join_native_as(NativeInput::File(source.clone()), "Ann Lee")
        .unwrap();
    let dir = control.recordings_folder().join("take01");
    let who = castcorder_core::names::file_slug("Ann Lee", 32, "host");
    let wav = dir.join(format!("take01_{who}_mic.wav"));
    wait_for_track(&wav, pcm.len() as u64);
    assert!(control.leave_native().unwrap());
    take(http, "stop");

    // A blank name is no name.
    take(http, "start");
    control
        .join_native_as(NativeInput::File(source.clone()), "  ")
        .unwrap();
    let dir = control.recordings_folder().join("take02");
    wait_for_track(&dir.join("take02_host_mic.wav"), pcm.len() as u64);
    assert!(control.leave_native().unwrap());
    take(http, "stop");
    control.stop();
}

/// A backup microphone beside the native one (cast-q8v): a second input,
/// recorder only, gets a track of its own in the take (source `mic-2`, as a
/// browser guest's backup), byte for byte, with its timing file and manifest
/// items; leaving mid-take waits for its FLAC too, and the take still aligns.
#[test]
fn a_backup_microphone_records_its_own_track_beside_the_native_one() {
    let root = scratch("native-backup");
    let main_format = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
        sample_format: SampleFormat::I24,
    };
    let backup_format = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
        sample_format: SampleFormat::I24,
    };
    let (_, main_pcm) = contract::drain(Generator::new(main_format, 480, Some(48_000 / 2)));
    let (_, backup_pcm) = contract::drain(Generator::new(backup_format, 480, Some(48_000 * 8)));
    let main_wav = root.join("main.wav");
    let backup_wav = root.join("backup.wav");
    std::fs::write(&main_wav, encode_wav(main_format, &main_pcm)).unwrap();
    std::fs::write(&backup_wav, encode_wav(backup_format, &backup_pcm)).unwrap();

    let mut c = config(&root);
    c.align = Some(Default::default());
    let control = HostControl::new(c);
    let status = control.start().unwrap();
    let http = status.http_addr;
    let native = "X-Castcorder-Native: 1\r\n";
    // Not joined: no backup.
    let e = control
        .add_native_backup(NativeInput::File(backup_wav.clone()))
        .unwrap_err();
    assert!(e.contains("not in the call"), "{e}");

    take(http, "start");
    let take_dir = control.recordings_folder().join("take01");
    control
        .join_native(NativeInput::File(main_wav.clone()))
        .unwrap();
    // The native input itself is no backup; the backup is added once.
    let e = control
        .add_native_backup(NativeInput::File(main_wav.clone()))
        .unwrap_err();
    assert!(e.contains("itself"), "{e}");
    let source = control
        .add_native_backup(NativeInput::File(backup_wav.clone()))
        .unwrap();
    assert_eq!(source, "mic-2");
    let e = control
        .add_native_backup(NativeInput::File(backup_wav.clone()))
        .unwrap_err();
    assert!(e.contains("already"), "{e}");
    let label = format!("file {}", backup_wav.display());
    let (code, body) = request(http, "GET", "/native", native);
    assert_eq!(code, 200, "{body}");
    let seen: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(seen["backups"], serde_json::json!([label]), "{body}");

    let mic = take_dir.join("take01_host_mic.wav");
    let backup = take_dir.join("take01_host_mic-2.wav");
    wait_for_track(&mic, main_pcm.len() as u64);
    wait_for_track(&backup, backup_pcm.len() as u64);
    take(http, "stop");
    // The take aligns once both tracks' files are final (and recorded).
    let summary = take_dir.join("aligned").join("take01_alignment.json");
    let end = Instant::now() + Duration::from_secs(60);
    while !summary.exists() {
        assert!(Instant::now() < end, "take 1 was not aligned");
        sleep(Duration::from_millis(100));
    }
    for f in ["take01_host_mic.flac", "take01_host_mic-2.flac"] {
        assert!(take_dir.join(f).exists(), "{f}");
        let a = f.replace(".flac", ".aligned.flac");
        assert!(take_dir.join("aligned").join(&a).exists(), "aligned/{a}");
    }

    let bytes = std::fs::read(&backup).unwrap();
    assert!(
        wav_data(&bytes) == backup_pcm.as_slice(),
        "the backup track differs from its input"
    );
    let bytes = std::fs::read(&mic).unwrap();
    assert!(
        wav_data(&bytes) == main_pcm.as_slice(),
        "the native track differs from its input"
    );
    let timing = std::fs::read_to_string(take_dir.join("take01_host_mic-2.timing.jsonl")).unwrap();
    assert!(timing.contains("\"source\":\"mic-2\""), "{timing}");
    let manifest = std::fs::read_to_string(take_dir.join("manifest.jsonl")).unwrap();
    for name in [
        "take01_host_mic-2",
        "take01_host_mic-2-timing",
        "take01_host_mic",
    ] {
        assert!(
            manifest.contains(&format!("\"name\":\"{name}\"")),
            "{name} not in the manifest: {manifest}"
        );
    }
    assert!(manifest.contains("\"mic-2\""), "{manifest}");

    // Take 2: leaving mid-take finishes both tracks' files before it returns.
    take(http, "start");
    let take2 = control.recordings_folder().join("take02");
    control
        .leave_native()
        .unwrap()
        .then_some(())
        .expect("was joined");
    control
        .join_native(NativeInput::File(main_wav.clone()))
        .unwrap();
    control
        .add_native_backup(NativeInput::File(backup_wav.clone()))
        .unwrap();
    wait_for_track(
        &take2.join("take02_host_mic-2.wav"),
        backup_pcm.len() as u64,
    );
    assert!(control.leave_native().unwrap());
    assert!(
        take2.join("take02_host_mic.flac").exists(),
        "the native track's FLAC"
    );
    assert!(
        take2.join("take02_host_mic-2.flac").exists(),
        "leaving waits for the backup's FLAC too"
    );
    assert!(
        control.native_state().unwrap().backups.is_empty(),
        "backups end with the native input"
    );
    take(http, "stop");

    // The backup control over HTTP (the host page): a file backup added
    // here is removed there by its label.
    control
        .join_native(NativeInput::File(main_wav.clone()))
        .unwrap();
    control
        .add_native_backup(NativeInput::File(backup_wav.clone()))
        .unwrap();
    let off = format!(
        "{{\"device\":{},\"on\":false}}",
        serde_json::to_string(&label).unwrap()
    );
    let (code, body) = request_body(http, "/native/backup", native, &off);
    assert_eq!(code, 200, "{body}");
    let seen: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(seen["backups"], serde_json::json!([]), "{body}");
    let (code, body) = request_body(http, "/native/backup", native, "{}");
    assert_eq!(code, 400, "{body}");
    assert!(control.leave_native().unwrap());

    control.stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// A POST with a JSON body.
fn request_body(addr: SocketAddr, path: &str, headers: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: localhost:{}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        addr.port(),
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out[9..12].parse().unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, body)
}

/// The host's own microphone is told when it is too loud, as a guest's page
/// tells it for its own: the tray's "needs a look" counts it in a take.
#[test]
fn a_native_microphone_that_distorts_needs_a_look() {
    let root = scratch("native-loud");
    let format = AudioFormat {
        sample_rate: 48_000,
        channels: 1,
        sample_format: SampleFormat::I16,
    };
    let tone = |name: &str, scale: f64| {
        let pcm: Vec<u8> = (0..48_000 * 8)
            .map(|i| (f64::from(i) * 440.0 / 48_000.0 * std::f64::consts::TAU).sin())
            .flat_map(|s| ((s * scale * 32767.0) as i16).to_le_bytes())
            .collect();
        let path = root.join(name);
        std::fs::write(&path, encode_wav(format, &pcm)).unwrap();
        path
    };
    let (fine, loud) = (tone("fine.wav", 0.5), tone("loud.wav", 1.0));
    let control = HostControl::new(config(&root));
    let http = control.start().unwrap().http_addr;
    let attention = || control.live_status().unwrap().attention;
    let before = attention();
    take(http, "start");
    for (source, more) in [(fine, 0), (loud, 1)] {
        control.join_native(NativeInput::File(source)).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let mut most = 0;
        while Instant::now() < end {
            most = most.max(attention());
            sleep(Duration::from_millis(50));
        }
        assert_eq!(most, before + more);
        assert!(control.leave_native().unwrap());
    }
    take(http, "stop");
    control.stop();
    let _ = std::fs::remove_dir_all(&root);
}
