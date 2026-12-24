//! Whose recordings a take expects, so one that never comes is known to be
//! missing.
//!
//! A device offers its track once its take stops. One that drops out while
//! the take records and stays away never offers anything, and the manifest
//! alone cannot tell its absence from a person who was never there: the take
//! looked complete with one person fewer. So the host notes, in the take's
//! folder, every device that said its microphone is recording
//! ([`RECORDERS`], JSON lines like the take's times). A device noted there
//! with no audio track in the manifest is missing ([`Expected::missing`]).
//!
//! A person's recording may never come (a borrowed laptop, a cleared
//! browser). Whoever keeps the library can stop waiting for it
//! ([`stop_waiting`]); it is still received if it comes after all.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use castcorder_port_disk::{Storage, StorageFile};
use castcorder_protocol::SourceKind;
use serde::{Deserialize, Serialize};

use crate::library::{ManifestEntry, append_line};

/// The file in a take's folder naming the devices that recorded it.
pub const RECORDERS: &str = "recorders.jsonl";

/// A line of [`RECORDERS`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mark {
    /// This device's microphone recorded in the take.
    Recorded { device: String, name: String },
    /// This device was in the call when the take stopped and never said its
    /// microphone recorded.
    NotRecorded { device: String, name: String },
    /// Nobody waits any more for this person's recordings of the take.
    StoppedWaiting { name: String },
}

/// Who recorded a take, as far as its [`RECORDERS`] file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expected {
    /// Device -> the person's display name.
    devices: BTreeMap<String, String>,
    /// Device -> the display name of who was there and not recorded.
    not_recorded: BTreeMap<String, String>,
    /// People nobody waits for any more.
    stopped: BTreeSet<String>,
}

/// A person whose device recorded the take and has offered no audio of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    /// Their device.
    pub device: String,
    /// Their display name.
    pub name: String,
}

impl Expected {
    /// Parse a [`RECORDERS`] file; parsing stops at a torn line.
    fn parse(buf: &[u8]) -> Self {
        let mut e = Expected::default();
        for line in buf.split_inclusive(|b| *b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            let Ok(m) = serde_json::from_slice::<Mark>(&line[..line.len() - 1]) else {
                break;
            };
            e.apply(m);
        }
        e
    }

    fn apply(&mut self, mark: Mark) {
        match mark {
            Mark::Recorded { device, name } => {
                self.devices.insert(device, name);
            }
            Mark::NotRecorded { device, name } => {
                self.not_recorded.insert(device, name);
            }
            Mark::StoppedWaiting { name } => {
                self.stopped.insert(name);
            }
        }
    }

    /// A take's, from its folder (nothing if it has no such file: a take of
    /// an older version).
    pub fn read<S: Storage>(dir: &S) -> io::Result<Self> {
        if !dir.exists(RECORDERS)? {
            return Ok(Expected::default());
        }
        let mut f = dir.open(RECORDERS)?;
        let mut buf = vec![0u8; f.len()? as usize];
        castcorder_transfer::io::read_exact_at(&mut f, 0, &mut buf)?;
        Ok(Expected::parse(&buf))
    }

    /// Note that `device`, `name`'s, records the take. Does nothing if that is
    /// known. Not synced: it is written as takes start, on the thread that
    /// answers clock pings, and a power cut seconds later costs only this.
    pub fn recorded<S: Storage>(&mut self, dir: &S, device: &str, name: &str) -> io::Result<()> {
        if self.devices.get(device).is_some_and(|n| n == name) {
            return Ok(());
        }
        self.mark(
            dir,
            Mark::Recorded {
                device: device.into(),
                name: name.into(),
            },
        )
    }

    /// The take stopped with `device`, `name`'s, in the call: note that it
    /// recorded nothing, unless it said it did.
    pub fn ended<S: Storage>(&mut self, dir: &S, device: &str, name: &str) -> io::Result<()> {
        if self.devices.contains_key(device) || self.not_recorded.contains_key(device) {
            return Ok(());
        }
        self.mark(
            dir,
            Mark::NotRecorded {
                device: device.into(),
                name: name.into(),
            },
        )
    }

    /// Who was in the call as the take stopped and has no recording of it, by
    /// name: not somebody whose other device recorded, nor anybody with audio
    /// in the manifest after all.
    pub fn not_recorded(&self, entries: &[ManifestEntry]) -> Vec<String> {
        let recorded = |device: &String, name: &String| {
            self.devices.values().any(|n| n == name)
                || entries.iter().any(|e| {
                    e.offer.kind == SourceKind::Audio
                        && (e.offer.device == *device || e.participant == *name)
                })
        };
        let names: BTreeSet<&String> = self
            .not_recorded
            .iter()
            .filter(|(device, name)| !recorded(device, name))
            .map(|(_, name)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// Note that nobody waits any more for `name`'s recordings.
    pub fn stop_waiting<S: Storage>(&mut self, dir: &S, name: &str) -> io::Result<()> {
        if self.stopped.contains(name) {
            return Ok(());
        }
        self.mark(dir, Mark::StoppedWaiting { name: name.into() })
    }

    fn mark<S: Storage>(&mut self, dir: &S, mark: Mark) -> io::Result<()> {
        let line = serde_json::to_vec(&mark).map_err(io::Error::other)?;
        append_line(dir, RECORDERS, line, false)?;
        self.apply(mark);
        Ok(())
    }

    /// Whether anybody still waits for `name`'s recordings.
    pub fn waits_for(&self, name: &str) -> bool {
        !self.stopped.contains(name)
    }

    /// Everyone whose device recorded the take and has no audio track in its
    /// manifest, but for those nobody waits for, by device.
    pub fn missing(&self, entries: &[ManifestEntry]) -> Vec<Missing> {
        self.devices
            .iter()
            .filter(|(device, name)| {
                self.waits_for(name)
                    && !entries
                        .iter()
                        .any(|e| e.offer.kind == SourceKind::Audio && e.offer.device == **device)
            })
            .map(|(device, name)| Missing {
                device: device.clone(),
                name: name.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_port_disk::SimDisk;
    use castcorder_protocol::{SourceId, TakeId, TrackOffer};

    fn audio(device: &str, name: &str) -> ManifestEntry {
        ManifestEntry {
            offer: TrackOffer {
                take: TakeId(1),
                source: SourceId("mic".into()),
                kind: SourceKind::Audio,
                device: device.into(),
                name: "take0001-mic".into(),
                format: "flac".into(),
                size: 1,
                root: [1; 32],
            },
            participant: name.into(),
            file: format!("{name}.flac"),
            verified: false,
        }
    }

    fn names(m: &[Missing]) -> Vec<&str> {
        m.iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn a_device_that_recorded_and_offered_nothing_is_missing() {
        let disk = SimDisk::new(1);
        let mut e = Expected::read(&disk).expect("no file is nobody");
        e.recorded(&disk, "dev-ann", "Ann").expect("ann");
        e.recorded(&disk, "dev-greg", "Greg").expect("greg");
        assert_eq!(names(&e.missing(&[])), ["Ann", "Greg"]);
        assert_eq!(names(&e.missing(&[audio("dev-ann", "Ann")])), ["Greg"]);

        // The same after a restart, and once only for a device said twice.
        e.recorded(&disk, "dev-greg", "Greg").expect("again");
        let mut e = Expected::read(&disk).expect("read back");
        assert_eq!(names(&e.missing(&[audio("dev-ann", "Ann")])), ["Greg"]);

        // Nobody waits any more: it stays that way.
        e.stop_waiting(&disk, "Greg").expect("stop");
        let e = Expected::read(&disk).expect("read back");
        assert_eq!(e.missing(&[audio("dev-ann", "Ann")]), []);
        assert!(!e.waits_for("Greg") && e.waits_for("Ann"));
    }

    #[test]
    fn somebody_there_to_the_end_without_a_recording_is_not_recorded() {
        let disk = SimDisk::new(2);
        let mut e = Expected::default();
        e.recorded(&disk, "dev-ann", "Ann").expect("ann");
        for (device, name) in [
            ("dev-ann", "Ann"),
            ("dev-greg", "Greg"),
            ("ann-phone", "Ann"),
            ("dev-tess", "Tess"),
        ] {
            e.ended(&disk, device, name).expect("noted");
        }
        let e = Expected::read(&disk).expect("read back");
        assert_eq!(e.not_recorded(&[]), ["Greg", "Tess"]);
        assert_eq!(
            e.not_recorded(&[audio("dev-tess", "Tess")]),
            ["Greg"],
            "her track came after all"
        );
        assert_eq!(names(&e.missing(&[])), ["Ann"], "nobody waits for Greg's");
    }

    #[test]
    fn a_torn_last_line_is_ignored() {
        let e = Expected::parse(
            b"{\"recorded\":{\"device\":\"d\",\"name\":\"Ann\"}}\n{\"recorded\":{\"devi",
        );
        assert_eq!(names(&e.missing(&[])), ["Ann"]);
    }
}
