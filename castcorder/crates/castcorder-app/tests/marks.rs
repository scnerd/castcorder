//! Marks during a take across the host's real boundaries (real TCP, UDP and
//! str0m guests): a producer drops them, every producer sees them, they are
//! filed in the take's folder, and a page that comes later is sent them.

mod part;

use castcorder_core::marks::FILE;
use castcorder_host::{Config, Running};
use castcorder_protocol::{ErrorKind, Event, Request, Response, TakeId, TakeMark};
use part::Part;

fn start(root: &std::path::Path) -> Running {
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>").unwrap();
    let mut c = Config::new(dist);
    c.library = root.join("h");
    c.room = "show".into();
    c.bind = std::net::Ipv4Addr::LOCALHOST.into();
    c.https_port = 0;
    c.http_port = 0;
    c.udp_port = 0;
    c.align = None;
    castcorder_host::start(c, |_| {}).unwrap()
}

/// The marks of `take` as last told.
fn told(events: &[Event], take: u32) -> Option<Vec<TakeMark>> {
    events.iter().rev().find_map(|e| match e {
        Event::Marks { take: t, marks } if t.0 == take => Some(marks.clone()),
        _ => None,
    })
}

fn names(marks: &[TakeMark]) -> Vec<(u32, &str)> {
    marks.iter().map(|m| (m.id, m.name.as_str())).collect()
}

fn refused(r: &Response, want: ErrorKind) -> bool {
    matches!(r, Response::Error { kind, .. } if *kind == want)
}

#[test]
fn producers_mark_a_take_and_name_the_marks_after() {
    let root = std::env::temp_dir().join(format!("castcorder-app-marks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("h").join("show")).unwrap();
    std::fs::write(
        root.join("h").join("show").join("room.json"),
        r#"{"open":true}"#,
    )
    .unwrap();
    let h = start(&root);
    let mut hal = Part::join_at_host(&h, &[5; 32], "Hal");
    let mut gia = Part::join(&h, &[7; 32], None, "Gia");

    let early = hal.call(Request::Mark);
    assert!(refused(&early, ErrorKind::InvalidState), "{early:?}");
    let started = hal.call(Request::StartTake);
    assert!(matches!(started, Response::TakeStartedAt { .. }));
    let take = TakeId(1);
    for mark in [1, 2, 3] {
        assert_eq!(hal.call(Request::Mark), Response::Marked { take, mark });
    }
    let edit = |mark, name: Option<&str>| Request::EditMark {
        take,
        mark,
        name: name.map(str::to_string),
    };
    assert_eq!(hal.call(edit(1, Some("Retake"))), Response::Done);
    // Only producers.
    for r in [Request::Mark, edit(1, None)] {
        let r = gia.call(r);
        assert!(refused(&r, ErrorKind::NotAllowed), "{r:?}");
    }
    // A name or a second thought may come once the take is over.
    let stopped = hal.call(Request::StopTake);
    assert!(matches!(stopped, Response::TakeStoppedAt { .. }));
    assert_eq!(hal.call(edit(2, Some("Good bit"))), Response::Done);
    assert_eq!(hal.call(edit(3, None)), Response::Done);
    let gone = hal.call(edit(3, Some("late")));
    assert!(refused(&gone, ErrorKind::InvalidState), "{gone:?}");

    let want = [(1, "Retake"), (2, "Good bit")];
    let seen = hal.until(&mut [&mut gia], |e| told(e, 1).filter(|m| names(m) == want));
    assert!(seen[0].at_ms <= seen[1].at_ms && seen[0].by == "Hal");
    assert_eq!(told(&gia.events, 1), None, "a guest is not told");
    drop((hal, gia));
    h.stop();

    // The host starts again: the marks are the call's still.
    let h = start(&root);
    let mut hal = Part::join_at_host(&h, &[5; 32], "Hal");
    let again = hal.until(&mut [], |e| told(e, 1));
    assert_eq!(again, seen);
    let files = std::fs::read_dir(root.join("h").join("show"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().join("take01").join(FILE).exists())
        .count();
    assert_eq!(files, 1);
    h.stop();
    let _ = std::fs::remove_dir_all(&root);
}
