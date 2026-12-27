//! The download against a real HTTP server on loopback that answers ranges
//! and, when told to, drops connections or sends the wrong bytes.

use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

struct Server {
    url: String,
    /// Body bytes sent so far, over all requests.
    sent: Arc<AtomicU64>,
    /// Requests still to be cut off half way.
    cut: Arc<AtomicUsize>,
    /// Requests still to be refused with a 503.
    refuse: Arc<AtomicUsize>,
}

fn take_one(n: &AtomicUsize) -> bool {
    n.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

fn serve(data: Vec<u8>) -> Server {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let s = Server {
        url: format!("http://{}/model.bin", l.local_addr().unwrap()),
        sent: Default::default(),
        cut: Default::default(),
        refuse: Default::default(),
    };
    let (sent, cut, refuse) = (s.sent.clone(), s.cut.clone(), s.refuse.clone());
    thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let mut range = None;
            for line in BufReader::new(c.try_clone().unwrap()).lines() {
                let line = line.unwrap().to_lowercase();
                if let Some(r) = line.strip_prefix("range: bytes=") {
                    let (a, b) = r.split_once('-').unwrap();
                    range = Some((a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                }
                if line.is_empty() {
                    break;
                }
            }
            if take_one(&refuse) {
                let _ = c.write_all(
                    b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            }
            let (a, b) = range.expect("every request names a range");
            let body = &data[a..=b];
            let _ = write!(
                c,
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let n = if take_one(&cut) {
                body.len() / 2
            } else {
                body.len()
            };
            if c.write_all(&body[..n]).is_ok() {
                sent.fetch_add(n as u64, Ordering::SeqCst);
            }
        }
    });
    s
}

fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 % 251) as u8).collect()
}

fn file(url: &str, data: &[u8]) -> ModelFile {
    ModelFile {
        name: "model.bin".into(),
        url: url.into(),
        size: data.len() as u64,
        sha256: Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("castcorder-speech-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn until(m: &SpeechModels, what: impl Fn(&State) -> bool) -> State {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let s = m.state();
        if what(&s) {
            return s;
        }
        assert!(Instant::now() < end, "still {s:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn ready(s: &State) -> bool {
    matches!(s, State::Ready(_))
}

#[test]
fn it_downloads_once_and_is_there_at_the_next_start() {
    let data = bytes(PIECE as usize + 100_000);
    let s = serve(data.clone());
    let dir = scratch("once");
    let m = SpeechModels::new(vec![file(&s.url, &data)]);
    assert_eq!(m.engine(), None);
    m.start(dir.clone(), vec![], || false);
    until(&m, ready);
    assert_eq!(m.engine(), Some(Engine::Whisper(dir.clone())));
    assert_eq!(fs::read(dir.join("model.bin")).unwrap(), data);
    assert!(!dir.join("model.bin.part").exists());

    let next = SpeechModels::new(vec![file(&s.url, &data)]);
    next.start(dir.clone(), vec![], || false);
    assert!(ready(&next.state()), "ready before start returns");
    assert_eq!(s.sent.load(Ordering::SeqCst), data.len() as u64);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn what_an_earlier_run_or_a_lost_connection_left_is_kept() {
    let data = bytes(1_000_000);
    let s = serve(data.clone());
    s.cut.store(1, Ordering::SeqCst);
    let dir = scratch("resume");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("model.bin.part"), &data[..400_000]).unwrap();
    let m = SpeechModels::new(vec![file(&s.url, &data)]);
    m.start(dir.clone(), vec![], || false);
    until(&m, ready);
    assert_eq!(fs::read(dir.join("model.bin")).unwrap(), data);
    assert_eq!(
        s.sent.load(Ordering::SeqCst),
        600_000,
        "nothing is sent twice"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_download_is_thrown_away_and_a_retry_gets_it_right() {
    let data = bytes(300_000);
    let s = serve(data.clone());
    let dir = scratch("damaged");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("model.bin.part"), vec![0xff; 1000]).unwrap();
    let m = SpeechModels::new(vec![file(&s.url, &data)]);
    m.start(dir.clone(), vec![], || false);
    let failed = until(&m, |s| !matches!(s, State::Downloading(_)));
    assert!(matches!(failed, State::Failed(_)), "{failed:?}");
    assert!(!dir.join("model.bin").exists());
    m.retry();
    until(&m, ready);
    assert_eq!(fs::read(dir.join("model.bin")).unwrap(), data);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_server_that_is_briefly_away_is_asked_again() {
    let data = bytes(1000);
    let s = serve(data.clone());
    s.refuse.store(2, Ordering::SeqCst);
    let dir = scratch("away");
    let m = SpeechModels::new(vec![file(&s.url, &data)]);
    m.start(dir.clone(), vec![], || false);
    until(&m, ready);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_model_an_installer_put_beside_the_app_is_taken_not_downloaded() {
    let data = bytes(5000);
    let dir = scratch("adopt");
    let (old, new) = (dir.join("app/models"), dir.join("data/models"));
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("model.bin"), &data).unwrap();
    // Nothing answers at this address.
    let m = SpeechModels::new(vec![file("http://127.0.0.1:1/model.bin", &data)]);
    m.start(new.clone(), vec![dir.join("none"), old.clone()], || false);
    until(&m, ready);
    assert_eq!(fs::read(new.join("model.bin")).unwrap(), data);
    assert_eq!(
        old.exists(),
        cfg!(target_os = "macos"),
        "moved, or copied out of a macOS app"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_model_beside_the_app_is_not_taken() {
    let data = bytes(5000);
    let s = serve(data.clone());
    let dir = scratch("adopt-bad");
    let old = dir.join("app/models");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("model.bin"), vec![1; 5000]).unwrap();
    let m = SpeechModels::new(vec![file(&s.url, &data)]);
    m.start(dir.join("data"), vec![old], || false);
    until(&m, ready);
    assert_eq!(fs::read(dir.join("data/model.bin")).unwrap(), data);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn during_a_call_it_leaves_the_connection_to_the_call() {
    let data = bytes(CALL_RATE as usize);
    let s = serve(data.clone());
    let dir = scratch("pace");
    let m = SpeechModels::new(vec![file(&s.url, &data)]);
    let began = Instant::now();
    m.start(dir.clone(), vec![], || true);
    until(&m, ready);
    assert!(
        began.elapsed() >= Duration::from_millis(950),
        "a second's worth took {:?}",
        began.elapsed()
    );
    let _ = fs::remove_dir_all(&dir);
}
