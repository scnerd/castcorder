//! Where tracks stand on their way to the host, as the pages show it: a
//! guest's own tracks ("Your recordings", from its outbox) and, for
//! producers, every take's tracks as the host reports them
//! ([`castcorder_protocol::Event::Tracks`]).

use std::collections::{BTreeMap, BTreeSet};

use castcorder_core::sync::ORIGINAL;
use castcorder_protocol::{SourceKind, TrackOffer, TrackState};

/// Where one of this device's tracks stands on its way to the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The take is recording it.
    Recording,
    /// Finished; waits in the outbox until the host pulls it (after the
    /// take, while this page is connected).
    Waiting,
    /// The host is pulling it: how far it has got, 0 to 99.
    Uploading(u8),
    /// The host holds it verified; the copy here was removed.
    Delivered,
}

impl Delivery {
    /// The text the page shows.
    pub fn label(self) -> String {
        match self {
            Delivery::Recording => "recording".into(),
            Delivery::Waiting => "waiting to send".into(),
            Delivery::Uploading(p) => format!("uploading {p}%"),
            Delivery::Delivered => "delivered".into(),
        }
    }
}

/// A track of this device in words: `take0003-<time>-mic` is "Take 3,
/// microphone". A name of another shape is shown as it is.
pub fn in_words(track: &str) -> String {
    let words = || {
        let (take, rest) = track.strip_prefix("take")?.split_once('-')?;
        let take: u32 = take.parse().ok()?;
        let (_, source) = rest.split_once('-')?;
        let source = match source {
            "mic" => "microphone",
            "cam" => "camera",
            s if s.starts_with("mic-") => "backup microphone",
            _ => return None,
        };
        Some(format!("Take {take}, {source}"))
    };
    words().unwrap_or_else(|| track.to_string())
}

/// The take a track of this device belongs to: `take0003-<time>-mic` is 3.
pub fn take_of(track: &str) -> Option<u32> {
    let (take, _) = track.strip_prefix("take")?.split_once('-')?;
    take.parse().ok()
}

/// [`in_words`] for a list of tracks, told apart: a microphone changed or
/// lost mid-take leaves its take in parts ("Take 3, microphone, part 2").
pub fn all_in_words(tracks: &[&str]) -> Vec<String> {
    let words: Vec<String> = tracks.iter().map(|t| in_words(t)).collect();
    tracks
        .iter()
        .zip(&words)
        .map(|(track, w)| {
            let mut same: Vec<&str> = tracks
                .iter()
                .zip(&words)
                .filter(|(_, x)| *x == w)
                .map(|(t, _)| *t)
                .collect();
            // Their names carry the time they began.
            same.sort_unstable();
            match same.iter().position(|t| t == track) {
                Some(i) if same.len() > 1 => format!("{w}, part {}", i + 1),
                _ => w.clone(),
            }
        })
        .collect()
}

/// The track an outbox item belongs to: a track's sidecar (`<track>-sidecar`)
/// and timing metadata (`<track>-timing`) travel as items of their own, and so
/// does the original WAV of a track whose FLAC copy goes first
/// (`<track>-original`).
pub fn track_of(item: &str) -> &str {
    item.strip_suffix("-sidecar")
        .or_else(|| item.strip_suffix("-timing"))
        .or_else(|| item.strip_suffix(ORIGINAL))
        .unwrap_or(item)
}

/// The recording an outbox item is part of, by which pages count: its track in
/// its take, or none for a log.
pub fn recording_of(offer: &TrackOffer) -> Option<String> {
    (offer.kind != SourceKind::Log).then(|| track_of(&offer.name).to_string())
}

/// Whether an outbox item is webcam video (the track, its timing or sidecar):
/// the camera source is named `takeNNNN-<n>-cam`.
pub fn is_video_item(name: &str) -> bool {
    track_of(name).ends_with("-cam")
}

/// The producer's warning that these guests' video will not upload while their
/// connection is relayed: a relay's bytes are billed, video is large, so the
/// host never pulls it that way (cast-btf).
pub fn relay_video_warning(names: &[String]) -> String {
    format!(
        "Video from {} can't be received automatically while their connection goes through a relay server. \
         It stays on their device and uploads once their connection is direct; audio is not affected.",
        names.join(", ")
    )
}

/// This device's tracks, each with where it stands: `listed` are the tracks
/// on this device as (name, recording now); `progress` the outbox's
/// transfers in flight by item name; `delivered` the items the host
/// confirmed this session (their tracks are gone from `listed`), FLAC copies
/// left out: a track is delivered when its original is.
pub fn rows(
    listed: &[(String, bool)],
    progress: &BTreeMap<String, u8>,
    delivered: &BTreeSet<String>,
) -> Vec<(String, Delivery)> {
    let done: BTreeSet<&str> = delivered.iter().map(|d| track_of(d)).collect();
    let mut out: BTreeMap<String, Delivery> = BTreeMap::new();
    for (name, recording) in listed {
        let original = format!("{name}{ORIGINAL}");
        let d = if *recording {
            Delivery::Recording
        } else if let Some(p) = progress.get(&original).or_else(|| progress.get(name)) {
            Delivery::Uploading(*p)
        } else if delivered.contains(&original) || delivered.contains(name) {
            Delivery::Delivered
        } else {
            Delivery::Waiting
        };
        out.insert(name.clone(), d);
    }
    for (name, p) in progress {
        let track = track_of(name);
        out.entry(track.to_string())
            .or_insert(Delivery::Uploading(*p));
    }
    for track in done {
        out.entry(track.to_string()).or_insert(Delivery::Delivered);
    }
    out.into_iter().collect()
}

/// The text a producer's page shows for a track's state on the host.
pub fn track_state_label(s: TrackState) -> String {
    match s {
        TrackState::Recording => "recording".into(),
        TrackState::Pending => "pending sync".into(),
        TrackState::Receiving { percent } => format!("receiving {percent}%"),
        TrackState::Verified => "verified (received)".into(),
        TrackState::Aligned => "verified, aligned".into(),
        TrackState::Offline => "their device is offline".into(),
        TrackState::NoRoom => "no room on the host's disk".into(),
        TrackState::NotRecorded => "not recorded".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn video_items_and_the_producer_warning() {
        assert!(is_video_item("take0001-9-cam"));
        assert!(is_video_item("take0001-9-cam-timing"));
        assert!(is_video_item("take0001-9-cam-sidecar"));
        assert!(!is_video_item("take0001-9-mic"));
        let w = relay_video_warning(&["Ann".into(), "Bo".into()]);
        assert!(
            w.contains("Ann, Bo") && w.contains("relay") && w.contains("audio is not affected")
        );
    }

    #[test]
    fn a_track_goes_recording_waiting_uploading_delivered() {
        let t = "take0001-1-mic".to_string();
        let none = BTreeMap::new();
        assert_eq!(
            rows(&[(t.clone(), true)], &none, &s(&[])),
            vec![(t.clone(), Delivery::Recording)]
        );
        assert_eq!(
            rows(&[(t.clone(), false)], &none, &s(&[])),
            vec![(t.clone(), Delivery::Waiting)]
        );
        let p: BTreeMap<String, u8> = [(t.clone(), 40)].into();
        assert_eq!(
            rows(&[(t.clone(), false)], &p, &s(&[])),
            vec![(t.clone(), Delivery::Uploading(40))]
        );
        // Removed from the device once delivered: listed no more.
        assert_eq!(
            rows(&[], &none, &s(&["take0001-1-mic"])),
            vec![(t.clone(), Delivery::Delivered)]
        );
        // Delivered while the list is not yet refreshed.
        assert_eq!(
            rows(&[(t.clone(), false)], &none, &s(&["take0001-1-mic"])),
            vec![(t, Delivery::Delivered)]
        );
    }

    #[test]
    fn sidecar_and_timing_items_count_for_their_track_only() {
        assert_eq!(track_of("take0001-1-mic-sidecar"), "take0001-1-mic");
        assert_eq!(track_of("take0001-1-mic-timing"), "take0001-1-mic");
        assert_eq!(track_of("take0001-1-mic"), "take0001-1-mic");
        let r = rows(
            &[],
            &BTreeMap::new(),
            &s(&["a-sidecar", "a-timing", "b-timing"]),
        );
        assert_eq!(
            r,
            vec![
                ("a".into(), Delivery::Delivered),
                ("b".into(), Delivery::Delivered)
            ]
        );
        // A recording track stays recording whatever else is known.
        let r = rows(
            &[("a".into(), true)],
            &[("a".to_string(), 5)].into(),
            &s(&["a-sidecar"]),
        );
        assert_eq!(r, vec![("a".into(), Delivery::Recording)]);
    }

    /// The FLAC copy is in, and the sidecar with it, while the original WAV
    /// waits or goes: the banner must not clear, or a guest would close the
    /// page on it.
    #[test]
    fn a_track_is_not_delivered_before_its_original() {
        let listed = [("a".to_string(), false)];
        let extras = s(&["a-sidecar", "a-timing"]);
        assert_eq!(
            rows(&listed, &BTreeMap::new(), &extras),
            vec![("a".into(), Delivery::Waiting)]
        );
        assert_eq!(
            rows(&listed, &[("a-original".to_string(), 30)].into(), &extras),
            vec![("a".into(), Delivery::Uploading(30))]
        );
        assert_eq!(
            rows(&listed, &BTreeMap::new(), &s(&["a-sidecar", "a-original"])),
            vec![("a".into(), Delivery::Delivered)]
        );
    }

    #[test]
    fn a_track_is_named_in_words() {
        assert_eq!(in_words("take0003-1798-mic"), "Take 3, microphone");
        assert_eq!(in_words("take0012-1798-cam"), "Take 12, camera");
        assert_eq!(in_words("take0001-9-mic-2"), "Take 1, backup microphone");
        assert_eq!(take_of("take0012-1798-cam"), Some(12));
        assert_eq!(take_of("notes"), None);
        // A microphone changed mid-take, listed newest first.
        assert_eq!(
            all_in_words(&[
                "take0001-1799-mic",
                "take0001-1798-mic",
                "take0002-1800-mic"
            ]),
            [
                "Take 1, microphone, part 2",
                "Take 1, microphone, part 1",
                "Take 2, microphone"
            ]
        );
        assert_eq!(in_words("take0001"), "take0001");
    }

    #[test]
    fn labels_say_where_each_track_is() {
        assert_eq!(Delivery::Uploading(7).label(), "uploading 7%");
        assert_eq!(Delivery::Waiting.label(), "waiting to send");
        assert_eq!(
            track_state_label(TrackState::Receiving { percent: 3 }),
            "receiving 3%"
        );
        assert_eq!(track_state_label(TrackState::Pending), "pending sync");
        assert!(track_state_label(TrackState::Verified).starts_with("verified"));
        assert!(track_state_label(TrackState::Aligned).starts_with("verified"));
    }
}
