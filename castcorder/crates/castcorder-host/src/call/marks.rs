//! Marks in the open call's takes ([`Request::Mark`]): a producer drops one
//! while a take records, and names or removes it then or later. Filed in the
//! take's folder (`castcorder_core::marks`), exported as editor markers when
//! the take is aligned, and shown to every producer.

use castcorder_core::marks::Marks;
use castcorder_protocol::TakeMark;

use super::*;

/// The open call's marks, and what each producer was sent of them.
#[derive(Default)]
pub(super) struct CallMarks {
    /// By take; read from the folders when the call opens.
    takes: BTreeMap<u32, Marks>,
    /// By connection and take.
    sent: BTreeMap<u64, BTreeMap<u32, Vec<TakeMark>>>,
}

impl CallMarks {
    /// The marks of a call whose takes are `takes`.
    pub(super) fn load(library: &mut Library<FsStorage>, takes: &[u32]) -> Self {
        let mut c = CallMarks::default();
        for take in takes {
            match library.take_dir(TakeId(*take)).and_then(Marks::read) {
                Ok(m) if !m.list().is_empty() => {
                    c.takes.insert(*take, m);
                }
                Ok(_) => {}
                Err(e) => warn!(take, error = %e, "marks not read"),
            }
        }
        c
    }

    fn of(&self, take: u32) -> Vec<TakeMark> {
        let Some(m) = self.takes.get(&take) else {
            return vec![];
        };
        m.list()
            .iter()
            .map(|m| TakeMark {
                id: m.id,
                at_ms: u32::try_from(m.at_us / 1000).unwrap_or(0),
                by: m.by.clone(),
                name: m.name.clone(),
            })
            .collect()
    }
}

fn refused(message: &str) -> Response {
    Response::Error {
        kind: ErrorKind::InvalidState,
        message: message.into(),
    }
}

impl<C: Clock + Clone> Call<C> {
    /// `from` marks this moment of the take.
    pub(super) fn drop_mark(&mut self, from: GuestId) -> Response {
        let now = self.timeline.now_us();
        let TakeStatus::Recording {
            take, started_us, ..
        } = self.status
        else {
            return refused("no take is recording");
        };
        let Some(by) = self.names.get(&from).cloned() else {
            return refused("join first");
        };
        let Some(dir) = self.take_folder(take) else {
            return refused("the take has no folder on the host");
        };
        let marks = self.marks.takes.entry(take.0).or_default();
        match marks.drop_at(&dir, now, now - started_us, &by) {
            Ok(Some(mark)) => {
                self.publish_marks();
                Response::Marked { take, mark }
            }
            Ok(None) => refused("this take has as many marks as it can hold"),
            Err(e) => {
                warn!(take = take.0, error = %e, "mark not saved");
                refused("the mark could not be saved on the host")
            }
        }
    }

    /// Name mark `mark` of `take`, or remove it (`None`).
    pub(super) fn edit_mark(&mut self, take: TakeId, mark: u32, name: Option<&str>) -> Response {
        let gone = "that mark is gone";
        if !self.marks.takes.contains_key(&take.0) {
            return refused(gone);
        }
        let Some(dir) = self.take_folder(take) else {
            return refused("the take has no folder on the host");
        };
        let Some(marks) = self.marks.takes.get_mut(&take.0) else {
            return refused(gone);
        };
        match marks.edit(&dir, mark, name) {
            Ok(true) => {}
            Ok(false) => return refused(gone),
            Err(e) => {
                warn!(take = take.0, error = %e, "mark not saved");
                return refused("the mark could not be saved on the host");
            }
        }
        self.publish_marks();
        // The editor files of a take that is already lined up say so too
        // (one still recording is lined up later anyway).
        self.align_completed(vec![take]);
        Response::Done
    }

    /// Send each producer the marks that changed for it.
    pub(super) fn publish_marks(&mut self) {
        let producers = self.room.producers();
        self.marks.sent.retain(|c, _| producers.contains(c));
        for id in producers {
            let changed: Vec<(u32, Vec<TakeMark>)> = self
                .marks
                .takes
                .keys()
                .map(|t| (*t, self.marks.of(*t)))
                .filter(|(t, m)| self.marks.sent.get(&id).and_then(|s| s.get(t)) != Some(m))
                .collect();
            let Some(rpc) = self.rpc.get_mut(&GuestId(id)) else {
                continue;
            };
            for (take, marks) in changed {
                let event = Event::Marks {
                    take: TakeId(take),
                    marks: marks.clone(),
                };
                if rpc.emit(event).is_err() {
                    warn!(guest = id, "marks not sent: channel closed");
                    break;
                }
                self.marks.sent.entry(id).or_default().insert(take, marks);
            }
        }
    }
}
