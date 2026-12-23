//! The marks producers drop during a take ("retake from here", "good bit"):
//! kept in the take's folder as [`FILE`], JSON lines like the take's times,
//! and exported with the aligned tracks as editor markers.
//!
//! A mark is dropped first and named after, so its place is the moment the
//! button was pressed. Naming and removing add a line; nothing is rewritten.

use std::io;

use castcorder_port_disk::{Storage, StorageFile};
use serde::{Deserialize, Serialize};

use crate::library::append_line;

/// The marks' file in a take's folder.
pub const FILE: &str = "marks.jsonl";
/// The most marks one take keeps.
pub const MOST: usize = 300;
/// The most characters a mark's name keeps.
pub const NAME_CHARS: usize = 60;

/// One mark in a take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// Its number in the take, from 1. Never used again once removed.
    pub id: u32,
    /// When it was dropped, on the host timeline (microseconds).
    pub host_us: i64,
    /// The same, after the take's start (microseconds).
    pub at_us: i64,
    /// Who dropped it (display name).
    pub by: String,
    /// What it is called; empty until someone names it.
    pub name: String,
}

impl Mark {
    /// What it is shown as: its name, else its number.
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            format!("Mark {}", self.id)
        } else {
            self.name.clone()
        }
    }
}

/// A line of [`FILE`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Dropped {
        id: u32,
        host_us: i64,
        at_us: i64,
        by: String,
    },
    Named {
        id: u32,
        name: String,
    },
    Removed {
        id: u32,
    },
}

/// A take's marks, in the order they were dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    list: Vec<Mark>,
    last_id: u32,
}

impl Marks {
    /// Parse a [`FILE`]; parsing stops at a torn line.
    fn parse(buf: &[u8]) -> Self {
        let mut m = Marks::default();
        for line in buf.split_inclusive(|b| *b == b'\n') {
            let Some(line) = line.strip_suffix(b"\n") else {
                break;
            };
            let Ok(l) = serde_json::from_slice::<Line>(line) else {
                break;
            };
            m.apply(l);
        }
        m
    }

    fn apply(&mut self, line: Line) {
        match line {
            Line::Dropped {
                id,
                host_us,
                at_us,
                by,
            } => {
                self.last_id = self.last_id.max(id);
                self.list.push(Mark {
                    id,
                    host_us,
                    at_us,
                    by,
                    name: String::new(),
                });
            }
            Line::Named { id, name } => {
                if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                    m.name = name;
                }
            }
            Line::Removed { id } => self.list.retain(|m| m.id != id),
        }
    }

    /// A take's, from its folder (none if it has no such file).
    pub fn read<S: Storage>(dir: &S) -> io::Result<Self> {
        if !dir.exists(FILE)? {
            return Ok(Marks::default());
        }
        let mut f = dir.open(FILE)?;
        let mut buf = vec![0u8; f.len()? as usize];
        castcorder_transfer::io::read_exact_at(&mut f, 0, &mut buf)?;
        Ok(Marks::parse(&buf))
    }

    /// Every mark.
    pub fn list(&self) -> &[Mark] {
        &self.list
    }

    /// Drop a mark; its number, or none when the take has its [`MOST`]. Not
    /// synced, like the other notes written while a take records.
    pub fn drop_at<S: Storage>(
        &mut self,
        dir: &S,
        host_us: i64,
        at_us: i64,
        by: &str,
    ) -> io::Result<Option<u32>> {
        if self.list.len() >= MOST {
            return Ok(None);
        }
        let id = self.last_id + 1;
        self.write(
            dir,
            Line::Dropped {
                id,
                host_us,
                at_us,
                by: by.into(),
            },
        )?;
        Ok(Some(id))
    }

    /// Name mark `id`, or remove it (`None`). False if there is no such mark.
    pub fn edit<S: Storage>(&mut self, dir: &S, id: u32, name: Option<&str>) -> io::Result<bool> {
        let Some(m) = self.list.iter().find(|m| m.id == id) else {
            return Ok(false);
        };
        let line = match name {
            None => Line::Removed { id },
            Some(n) => {
                let name = clean(n);
                if name == m.name {
                    return Ok(true);
                }
                Line::Named { id, name }
            }
        };
        self.write(dir, line)?;
        Ok(true)
    }

    fn write<S: Storage>(&mut self, dir: &S, line: Line) -> io::Result<()> {
        let text = serde_json::to_vec(&line).map_err(io::Error::other)?;
        append_line(dir, FILE, text, false)?;
        self.apply(line);
        Ok(())
    }
}

/// A name on one line, without control characters, at most [`NAME_CHARS`].
fn clean(raw: &str) -> String {
    let words: String = raw
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        // Nor what makes a line read in another order than it is written.
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let short: String = words.trim().chars().take(NAME_CHARS).collect();
    short.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use castcorder_port_disk::SimDisk;

    #[test]
    fn marks_are_named_and_removed_and_read_back_the_same() {
        let dir = SimDisk::new(3);
        let mut m = Marks::read(&dir).expect("none yet");
        assert_eq!(m.list(), []);
        for (host, at) in [(1_000, 0), (2_000, 1_000), (3_000, 2_000)] {
            m.drop_at(&dir, host, at, "David").expect("dropped");
        }
        assert!(
            m.edit(&dir, 1, Some("  Retake\nfrom here\t"))
                .expect("named")
        );
        assert!(m.edit(&dir, 3, None).expect("removed"));
        assert!(!m.edit(&dir, 3, Some("gone")).expect("no such mark"));
        let labels: Vec<_> = m.list().iter().map(Mark::label).collect();
        assert_eq!(labels, ["Retake from here", "Mark 2"]);
        let mut again = Marks::read(&dir).expect("read");
        assert_eq!(again, m);
        // A removed mark's number is not another's: a late edit of it must
        // not land on a new one.
        assert_eq!(
            again.drop_at(&dir, 4_000, 3_000, "Bea").expect("dropped"),
            Some(4)
        );
        assert_eq!(clean(&"x".repeat(100)).len(), NAME_CHARS);
    }

    #[test]
    fn a_take_keeps_only_so_many() {
        let dir = SimDisk::new(3);
        let list = (1..=MOST as u32)
            .map(|id| Mark {
                id,
                host_us: 0,
                at_us: 0,
                by: String::new(),
                name: String::new(),
            })
            .collect();
        let mut m = Marks {
            list,
            last_id: MOST as u32,
        };
        assert_eq!(m.drop_at(&dir, 1, 1, "A").expect("no error"), None);
    }
}
