//! At the host's start: finish what an earlier run left undone in the takes on
//! disk, whichever call they are of and whether or not anybody opens it again.
//! A host that quit or crashed right after a take owes its own microphone's
//! track (never finalised) and the take's aligned files.

use std::io;

use castcorder_core::library::Library;
use castcorder_core::sync::SyncConfig;
use castcorder_port_clock::Clock;
use castcorder_port_disk::{FsStorage, Storage};
use castcorder_protocol::TakeId;
use tracing::{info, warn};

use super::Call;
use crate::rooms;

/// Note on disk that the take in `dir` is to be aligned: its `aligned` folder,
/// which has no summary (or one without the newest track) until that is done.
/// A folder the user deleted since is not made again at the next start.
pub(super) fn owe(dir: &FsStorage) {
    if let Err(e) = dir.subdir(castcorder_align::ALIGNED_DIR) {
        warn!(dir = %dir.root().display(), error = %e, "aligned folder not made");
    }
}

/// Whether the take in `dir` is owed an alignment ([`owe`]).
fn owed(dir: &FsStorage, take: u32) -> io::Result<bool> {
    Ok(dir.root().join(castcorder_align::ALIGNED_DIR).is_dir()
        && castcorder_align::behind(dir, take)?)
}

impl<C: Clock + Clone> Call<C> {
    /// Recover the host's own unfinished tracks and queue the alignments still
    /// owed, in every call. Before anybody can join: nothing else has a
    /// library open yet.
    pub(super) fn catch_up(&mut self) {
        for room in rooms::list_rooms(&self.rooms.library) {
            let room_dir = self.rooms.room_dir(&room);
            let keep_wav = self.keep_wav_for(&room);
            // The newest first: the take somebody is waiting for.
            for call in rooms::list_calls(&room_dir).iter().rev() {
                let call_dir = room_dir.join(&call.id);
                for n in rooms::take_numbers(&call_dir).into_iter().rev() {
                    if let Err(e) = self.catch_up_take(&room, &call.id, n, keep_wav) {
                        warn!(room = %room, call = %call.id, take = n, error = %e,
                            "take not looked through for unfinished work");
                    }
                }
            }
        }
    }

    /// What converts a recovered track: the convert thread, so that neither
    /// the start nor a call opening waits for it; here without one.
    pub(super) fn converting(&self, keep_wav: bool) -> impl FnMut(&FsStorage, &[String]) + use<C> {
        let tx = self.convert.clone();
        move |dir, wavs| {
            let sent = tx
                .as_ref()
                .is_some_and(|tx| tx.send((dir.clone(), wavs.to_vec(), keep_wav)).is_ok());
            if !sent {
                crate::local::convert_recovered(dir, wavs, keep_wav);
            }
        }
    }

    fn catch_up_take(&self, room: &str, call: &str, n: u32, keep_wav: bool) -> io::Result<()> {
        let room_dir = self.rooms.room_dir(room);
        let dir = FsStorage::new(room_dir.join(call).join(crate::tracks::take_dir(TakeId(n))))?;
        if crate::local::has_unclaimed(&dir, n)? {
            let root = FsStorage::new(&room_dir)?;
            let mut library = Library::open(&root, call, SyncConfig::default())?;
            let device = &self.rooms.host_device;
            let mut convert = self.converting(keep_wav);
            if !crate::local::recover_takes(&mut library, &[n], device, &mut convert).is_empty() {
                owe(&dir);
            }
        }
        if !owed(&dir, n)? {
            return Ok(());
        }
        info!(room = %room, call = %call, take = n, "aligning a take an earlier run did not finish");
        if let Some(tx) = &self.align
            && tx.send((TakeId(n), dir, None, keep_wav)).is_err()
        {
            warn!(take = n, "align thread gone; take not aligned");
        }
        Ok(())
    }
}
