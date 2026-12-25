use crate::{Project, Result, Show};
use editor_core::{Cut, CutList, Span, Suggestion};
use editor_find::{FoundPart, PartKind, Phrases};
use serde::{Deserialize, Serialize};

/// What the person says about a part (L4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Nothing yet, so it stays in.
    #[default]
    Open,
    /// It belongs in the episode.
    Keep,
    /// It goes.
    Cut,
    /// It goes, and is worth keeping by itself.
    Outtake,
}

impl Choice {
    /// Whether the part is taken out.
    pub fn is_out(self) -> bool {
        matches!(self, Self::Cut | Self::Outtake)
    }
}

/// A longer part of the recording that may not belong in the episode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// Names it. It stays the same.
    pub id: u64,
    /// What it seems to be.
    pub kind: PartKind,
    /// From its first word to its last.
    pub said: Span,
    /// The cut that takes it out, with its edges in the quiet around it.
    pub cut: Cut,
    /// What gave it away. Empty if the person pointed it out.
    pub why: String,
    /// Whether that is what was said, and not a description of it.
    pub quoted: bool,
    /// How sure the app is, 0 to 1.
    pub confidence: f32,
    /// What the person says.
    pub choice: Choice,
    /// Whether the person moved its edges or made it.
    pub moved: bool,
    /// The person's marker (D3), with a note that may be empty.
    #[serde(default)]
    pub marker: Option<String>,
    /// Whether the person has listened to it.
    #[serde(default)]
    pub heard: bool,
}

impl Part {
    /// What it is, in a few words.
    pub fn title(&self) -> &'static str {
        match self.kind {
            PartKind::Before => "Before the show",
            PartKind::After => "After the show",
            PartKind::Retake => "Said again right after",
            PartKind::Talk => "Production talk",
            PartKind::Outtake => "Maybe an outtake",
        }
    }
}

impl Project {
    /// The longer parts that were found, in time order.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// Takes what was found, leaving every part the person has touched as it is (D4). One that is
    /// found in the same place again is still the same part.
    pub fn propose_parts(&mut self, found: Vec<(FoundPart, Cut)>) {
        let touched = |p: &Part| p.moved || p.choice != Choice::Open || p.marker.is_some();
        let (kept, before): (Vec<_>, Vec<_>) = std::mem::take(&mut self.parts)
            .into_iter()
            .partition(touched);
        self.parts = kept;
        self.add_parts(found);
        for part in &mut self.parts {
            let same = |p: &&Part| p.kind == part.kind && p.said == part.said;
            if let Some(was) = before.iter().find(same) {
                (part.id, part.heard) = (was.id, was.heard);
            }
        }
    }

    /// Adds parts that someone else found, where there is none yet.
    pub fn add_parts(&mut self, found: Vec<(FoundPart, Cut)>) {
        for (part, cut) in found {
            if !(self.parts.iter()).any(|p| p.cut.reach().overlaps(cut.reach())) {
                self.add_part(part, cut, false);
            }
        }
    }

    fn add_part(&mut self, found: FoundPart, cut: Cut, moved: bool) -> u64 {
        let id = self.next_part;
        self.next_part += 1;
        self.parts.push(Part {
            id,
            kind: found.kind,
            said: found.said,
            cut,
            why: found.why,
            quoted: found.quoted,
            confidence: found.confidence,
            choice: Choice::Open,
            moved,
            marker: None,
            heard: false,
        });
        self.parts.sort_by_key(|p| (p.cut.cut_out, p.id));
        id
    }

    /// Says where the show starts or ends, where nothing was found.
    pub fn point_out(&mut self, kind: PartKind, said: Span, cut: Cut) -> Result<()> {
        if self.parts.iter().any(|p| p.kind == kind) {
            return Err("that part is already there".into());
        }
        let found = FoundPart {
            kind,
            said,
            why: String::new(),
            quoted: false,
            confidence: 1.0,
        };
        self.add_part(found, cut, true);
        Ok(())
    }

    fn part_mut(&mut self, id: u64) -> Result<&mut Part> {
        let part = self.parts.iter_mut().find(|p| p.id == id);
        Ok(part.ok_or("there is no such part")?)
    }

    /// Says what happens to a part. Two that run into each other cannot both go (D5).
    pub fn choose(&mut self, id: u64, choice: Choice) -> Result<()> {
        let cut = self.part_mut(id)?.cut;
        if choice.is_out() {
            self.check_clear(id, cut)?;
        }
        self.part_mut(id)?.choice = choice;
        Ok(())
    }

    /// Puts a marker on a part or takes it away, whatever happens to the part (D3).
    pub fn mark_part(&mut self, id: u64, marker: Option<String>) -> Result<()> {
        self.part_mut(id)?.marker = marker;
        Ok(())
    }

    /// Remembers that the person has listened to a part.
    pub fn hear_part(&mut self, id: u64) -> Result<()> {
        self.part_mut(id)?.heard = true;
        Ok(())
    }

    /// Moves a part's edges.
    pub fn move_part(&mut self, id: u64, said: Span, cut: Cut) -> Result<()> {
        cut.check().map_err(|e| e.to_string())?;
        if self.part_mut(id)?.choice.is_out() {
            self.check_clear(id, cut)?;
        }
        let part = self.part_mut(id)?;
        (part.said, part.cut, part.moved) = (said, cut, true);
        self.parts.sort_by_key(|p| (p.cut.cut_out, p.id));
        Ok(())
    }

    fn check_clear(&self, id: u64, cut: Cut) -> Result<()> {
        let hit = |p: &&Part| p.id != id && p.cut.reach().overlaps(cut.reach());
        match self.gone().find(hit) {
            Some(other) => {
                Err(format!("it runs into another part that goes: {}", other.title()).into())
            }
            None => Ok(()),
        }
    }

    /// Teaches a show how its episodes start and end, if this episode says so: `phrases` gives the
    /// words of a stretch.
    pub fn teach_phrases(&self, show: &mut Show, phrases: impl Fn(i64, i64) -> Phrases) {
        let at = |kind| self.gone().find(|p| p.kind == kind).map(|p| p.said);
        let (before, after) = (at(PartKind::Before), at(PartKind::After));
        let said = phrases(
            before.map_or(0, |s| s.end),
            after.map_or(i64::MAX, |s| s.start),
        );
        if before.is_some() {
            show.phrases.opening = said.opening;
        }
        if after.is_some() {
            show.phrases.closing = said.closing;
        }
    }

    /// The parts that are taken out.
    pub fn gone(&self) -> impl Iterator<Item = &Part> {
        self.parts.iter().filter(|p| p.choice.is_out())
    }

    /// Whether a suggested cut lies in or against a part that goes, so that it no longer matters.
    pub fn is_moot(&self, suggestion: &Suggestion) -> bool {
        let reach = suggestion.cut().reach();
        self.gone().any(|p| p.cut.reach().overlaps(reach))
    }

    /// The edit as it stands: the parts that go, and every accepted cut outside them (L5),
    /// whether the person accepted it or its score did (F3).
    pub fn cuts(&self) -> Result<CutList> {
        let auto = self.auto();
        let small = (self.review()?.suggestions().iter())
            .filter(|s| s.decision() == editor_core::Decision::Accepted || auto.contains(&s.id()))
            .filter(|s| !self.is_moot(s))
            .map(Suggestion::cut);
        let all = self.gone().map(|p| p.cut).chain(small);
        Ok(CutList::new(all).map_err(|e| e.to_string())?)
    }
}
