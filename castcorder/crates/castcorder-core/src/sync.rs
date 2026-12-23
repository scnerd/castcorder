//! What both ends of outbox sync share: the transfer geometry and the order in
//! which a participant's tracks are pulled.

use castcorder_protocol::{SourceKind, TrackOffer};
use castcorder_transfer::geometry::{
    DEFAULT_BLOCK_LOG, DEFAULT_FRAME_PAYLOAD, DEFAULT_UNIT_LOG, Geometry,
};

/// Transfer geometry. Guest and host must use the same values (they are not on
/// the wire); [`SyncConfig::default`] is what real calls use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncConfig {
    /// log2 of the bao chunk group in 1 KiB chunks.
    pub block_log: u8,
    /// log2 of the transfer unit in bytes (the unit of request and resume).
    pub unit_log: u8,
    /// Largest data payload per "data" channel message.
    pub frame_payload: usize,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            block_log: DEFAULT_BLOCK_LOG,
            unit_log: DEFAULT_UNIT_LOG,
            frame_payload: DEFAULT_FRAME_PAYLOAD,
        }
    }
}

impl SyncConfig {
    /// The geometry of a blob of `size` bytes.
    pub fn geometry(&self, size: u64) -> Geometry {
        Geometry::new(size, self.block_log, self.unit_log)
    }
}

/// The name suffix of an audio track's original WAV when its FLAC copy is
/// offered first under the track's own name (cast-4yhj: an app guest's float
/// track as 24-bit FLAC, then the WAV itself).
pub const ORIGINAL: &str = "-original";

/// Whether `offer` is such an original ([`ORIGINAL`]).
pub fn is_original(offer: &TrackOffer) -> bool {
    offer.kind == SourceKind::Audio && offer.format == "wav" && offer.name.ends_with(ORIGINAL)
}

/// The name the FLAC copy of the original `offer` went under ([`ORIGINAL`]);
/// `None` if it is no original.
pub fn copy_name(offer: &TrackOffer) -> Option<&str> {
    is_original(offer)
        .then(|| offer.name.strip_suffix(ORIGINAL))
        .flatten()
}

/// Whether `offer` is of a backup microphone (`mic-2`, ...), which records
/// beside the main one (`mic`).
fn is_backup(offer: &TrackOffer) -> bool {
    offer.source.0.starts_with("mic-")
}

/// The one ordering rule of the outbox: audio, then video, then logs; oldest take first
/// (then the main microphone before backups, then by name, for determinism). Smaller sorts first. Originals whose FLAC
/// copy went first ([`ORIGINAL`]) come after all other audio: every take is
/// usable on the host before any original is sent.
pub fn sync_order(offer: &TrackOffer) -> (u8, bool, u32, bool, String) {
    let kind = match offer.kind {
        SourceKind::Audio => 0,
        SourceKind::Video => 1,
        SourceKind::Log => 2,
    };
    (
        kind,
        is_original(offer),
        offer.take.0,
        is_backup(offer),
        offer.name.clone(),
    )
}

/// Lowercase hex of a root, for logs and manifests.
pub fn hex(root: &[u8; 32]) -> String {
    root.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_protocol::{SourceId, TakeId};

    fn offer(kind: SourceKind, take: u32, name: &str) -> TrackOffer {
        TrackOffer {
            device: "d".into(),
            take: TakeId(take),
            source: SourceId("s".into()),
            kind,
            name: name.into(),
            size: 0,
            root: [0; 32],
            format: "wav".into(),
        }
    }

    #[test]
    fn audio_before_video_then_oldest_take_first() {
        let mut v = [
            offer(SourceKind::Video, 1, "a"),
            offer(SourceKind::Audio, 2, "b"),
            offer(SourceKind::Audio, 1, "c"),
            offer(SourceKind::Video, 2, "d"),
        ];
        v.sort_by_key(sync_order);
        let names: Vec<&str> = v.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["c", "b", "a", "d"]);
    }

    #[test]
    fn logs_sort_after_audio_and_video_of_any_take() {
        let mut v = [
            offer(SourceKind::Log, 0, "log-1"),
            offer(SourceKind::Video, 9, "v"),
            offer(SourceKind::Audio, 9, "a"),
            offer(SourceKind::Log, 0, "log-0"),
        ];
        v.sort_by_key(sync_order);
        let names: Vec<&str> = v.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["a", "v", "log-0", "log-1"]);
    }

    /// A microphone switched during a take leaves a second part, whose name
    /// sorts after the backup's (walkthrough, 2026-12-23).
    #[test]
    fn every_part_of_the_main_microphone_goes_before_a_backup_of_its_take() {
        let from = |source: &str, take, name: &str| TrackOffer {
            source: SourceId(source.into()),
            ..offer(SourceKind::Audio, take, name)
        };
        let mut v = [
            from("mic-2", 1, "take0001-10-mic-2"),
            from("mic", 1, "take0001-20-mic"),
            from("mic", 2, "take0002-30-mic"),
            from("mic", 1, "take0001-10-mic"),
        ];
        v.sort_by_key(sync_order);
        assert_eq!(
            v.each_ref().map(|o| o.name.as_str()),
            [
                "take0001-10-mic",
                "take0001-20-mic",
                "take0001-10-mic-2",
                "take0002-30-mic"
            ]
        );
    }

    #[test]
    fn originals_whose_flac_went_first_follow_all_other_audio() {
        let flac = |take, name: &str| TrackOffer {
            format: "flac".into(),
            ..offer(SourceKind::Audio, take, name)
        };
        let mut v = [
            offer(SourceKind::Audio, 1, "t1-original"),
            flac(1, "t1"),
            offer(SourceKind::Audio, 1, "t1-timing"),
            offer(SourceKind::Audio, 2, "t2-original"),
            flac(2, "t2"),
            offer(SourceKind::Video, 1, "v1"),
        ];
        v.sort_by_key(sync_order);
        let names: Vec<&str> = v.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(
            names,
            ["t1", "t1-timing", "t2", "t1-original", "t2-original", "v1"]
        );
        // Only a WAV named so is an original.
        assert!(!is_original(&flac(1, "x-original")));
    }
}
