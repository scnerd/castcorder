use crate::{Audio, Project, Result, Show};
use editor_core::{Cut, Decision, Edit, Kind, Removal, Review, Span, Suggestion, SuggestionId};
use editor_find::{FoundPart, PartKind, Phrases};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
            PartKind::Picked => "Picked by you",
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
        self.take_along(id);
        Ok(())
    }

    /// The small cuts that go as things stand, whether or not a part takes them out too.
    fn wanted(&self) -> impl Iterator<Item = &Suggestion> {
        let all = self.review().map_or(&[][..], Review::suggestions);
        let scale = self.scale();
        all.iter().filter(move |s| match s.decision() {
            _ if s.is_quiet() => false,
            Decision::Accepted => true,
            Decision::Rejected => false,
            Decision::Open => self
                .line(s.proposal().kind)
                .is_some_and(|line| scale.score(s.proposal()) >= line),
        })
    }

    /// What a cut comes to if it takes along each small cut that it runs into (L12). Only one of the
    /// two can be made, so what the small one takes out would be back otherwise.
    fn with_small(&self, mut cut: Cut, mut said: Span) -> (Cut, Span) {
        loop {
            let whole = Span::new(cut.cut_out, cut.cut_in);
            let beside = |s: &&Suggestion| {
                s.removal().reaches().any(|r| r.overlaps(cut.reach())) && !holds(whole, taken(s))
            };
            let Some(small) = self.wanted().find(beside) else {
                return (cut, said);
            };
            (cut, said) = joined(cut, said, small);
        }
    }

    /// Has a part that goes take along the small cuts beside it, unless it would run into another
    /// part.
    fn take_along(&mut self, id: u64) {
        let Some(part) = self.gone().find(|p| p.id == id) else {
            return;
        };
        let (cut, said) = self.with_small(part.cut, part.said);
        if cut == part.cut || self.check_clear(id, cut).is_err() {
            return;
        }
        if let Ok(part) = self.part_mut(id) {
            (part.cut, part.said) = (cut, said);
        }
        self.parts.sort_by_key(|p| (p.cut.cut_out, p.id));
    }

    /// The small cuts that would go if no part that goes ran into them: until L12, cutting a word
    /// right beside one brought it back. The person may also have put it back, which looks the same.
    pub fn lost(&self) -> Vec<&Suggestion> {
        let beside = |s: &&Suggestion| {
            let mut near = (self.gone())
                .filter(|p| s.removal().reaches().any(|r| r.overlaps(p.cut.reach())))
                .peekable();
            let within = |p: &Part| holds(Span::new(p.cut.cut_out, p.cut.cut_in), taken(s));
            near.peek().is_some() && !near.any(within)
        };
        self.wanted().filter(beside).collect()
    }

    /// Cuts these lost ones again, each with the part beside it, or leaves them in for good. Gives
    /// what goes now.
    pub fn settle(&mut self, lost: &[SuggestionId], go: bool) -> Result<Vec<Span>> {
        let mut gone = Vec::new();
        for id in lost {
            if !self.lost().iter().any(|s| s.id() == *id) {
                continue;
            }
            if !go {
                self.answer(*id, Decision::Rejected)?;
                continue;
            }
            let small = self.review()?.get(*id).ok_or("no such cut")?.clone();
            let near = |p: &&Part| small.removal().reaches().any(|r| r.overlaps(p.cut.reach()));
            let Some((part, cut, said)) = (self.gone().find(near)).map(|p| {
                let (cut, said) = joined(p.cut, p.said, &small);
                (p.id, cut, said)
            }) else {
                continue;
            };
            self.check_clear(part, cut)?;
            let now = self.part_mut(part)?;
            (now.cut, now.said, now.moved) = (cut, said, true);
            gone.push(cut.reach());
        }
        self.parts.sort_by_key(|p| (p.cut.cut_out, p.id));
        Ok(gone)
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
        self.take_along(id);
        Ok(())
    }

    /// Puts a part's edges exactly here, with a fade of this length, wherever the words are.
    pub fn shape_part(&mut self, id: u64, cut: Cut, audio: &Audio) -> Result<()> {
        let all = Span::new(cut.cut_out, cut.cut_in);
        let said = audio.spoken(all).unwrap_or(all);
        self.move_part(id, said, cut)
    }

    /// Takes out words that the person picked, wherever they are (L7). What goes right beside them
    /// becomes one part with them, and so does the part `on_screen` if it is not answered yet. Any
    /// other part that they are in is about just these words from then on.
    pub fn cut_words(
        &mut self,
        picked: Span,
        choice: Choice,
        on_screen: Option<u64>,
        audio: &mut Audio,
    ) -> Result<()> {
        if !choice.is_out() || picked.is_empty() {
            return Err("there is nothing to cut".into());
        }
        let style = self.style.clone();
        let mut said = picked;
        let mut joined: Vec<u64> = Vec::new();
        // What went before still goes, wherever its edges were put.
        let mut went: Option<Span> = None;
        let cut = loop {
            let mut cut = audio.take_out_words(said, &style)?;
            if let Some(went) = went {
                cut.cut_out = cut.cut_out.min(went.start);
                cut.cut_in = cut.cut_in.max(went.end);
            }
            (cut, said) = self.with_small(cut, said);
            let joins = |p: &&Part| {
                let open = Some(p.id) == on_screen && p.choice == Choice::Open;
                p.cut.reach().overlaps(cut.reach())
                    && !joined.contains(&p.id)
                    && (p.choice.is_out() || (open && !holds(p.said, picked)))
            };
            let Some(part) = self.parts.iter().find(joins) else {
                break cut;
            };
            joined.push(part.id);
            said = hull(said, part.said);
            if part.choice.is_out() {
                let gone = Span::new(part.cut.cut_out, part.cut.cut_in);
                went = Some(went.map_or(gone, |w| hull(w, gone)));
            }
        };
        let under: Vec<u64> = (self.parts.iter())
            .filter(|p| p.said.overlaps(said) && !joined.contains(&p.id))
            .map(|p| p.id)
            .collect();
        let Some(id) = joined.first().or(under.first()).copied() else {
            let found = FoundPart {
                kind: PartKind::Picked,
                said,
                why: String::new(),
                quoted: false,
                confidence: 1.0,
            };
            let id = self.add_part(found, cut, true);
            return self.choose(id, choice);
        };
        let part = self.part_mut(id)?;
        if !holds(said, part.said) {
            (part.kind, part.quoted) = (PartKind::Picked, false);
            part.why.clear();
        }
        if !part.choice.is_out() {
            part.choice = choice;
        }
        (part.said, part.cut, part.moved) = (said, cut, true);
        let gone = |p: &Part| p.id != id && (joined.contains(&p.id) || under.contains(&p.id));
        self.parts.retain(|p| !gone(p));
        self.parts.sort_by_key(|p| (p.cut.cut_out, p.id));
        Ok(())
    }

    /// Leaves words in that would go: out of every part they are in, which may leave a part on
    /// either side of them, and `small` cuts are rejected (L7).
    pub fn keep_words(
        &mut self,
        picked: Span,
        small: &[SuggestionId],
        audio: &mut Audio,
    ) -> Result<()> {
        // Also the ones that went with a part, or they would go by themselves now.
        let along = |s: &&Suggestion| {
            let cut = s.proposal().cut;
            s.proposal().kind == Kind::Um
                && self.is_moot(s)
                && (picked.start..picked.end).contains(&i64::midpoint(cut.cut_out, cut.cut_in))
        };
        let along: Vec<SuggestionId> = self.wanted().filter(along).map(Suggestion::id).collect();
        for id in small.iter().chain(&along) {
            self.answer(*id, Decision::Rejected)?;
        }
        let style = self.style.clone();
        let there = |p: &&Part| p.choice != Choice::Keep && p.said.overlaps(picked);
        let touched: Vec<Part> = self.parts.iter().filter(there).cloned().collect();
        let mut pieces = Vec::new();
        for part in touched {
            let sides = [
                Span::new(part.said.start, picked.start),
                Span::new(picked.end, part.said.end),
            ];
            let mut left = Vec::new();
            for side in sides {
                if let Some(side) = audio.spoken(side) {
                    left.push((side, audio.take_out_words(side, &style)?));
                }
            }
            let two = left.len() == 2;
            let Some((said, cut)) = left.first().copied() else {
                if part.kind == PartKind::Picked {
                    self.parts.retain(|p| p.id != part.id);
                } else {
                    self.part_mut(part.id)?.choice = Choice::Keep;
                }
                continue;
            };
            let now = self.part_mut(part.id)?;
            (now.said, now.cut, now.moved) = (said, cut, true);
            pieces.push(part.id);
            if two {
                // The show starts after the last of them, and ends before the first.
                if now.kind == PartKind::Before {
                    now.kind = PartKind::Picked;
                }
                let kind = match part.kind {
                    PartKind::After => PartKind::Picked,
                    kind => kind,
                };
                let (said, cut) = left[1];
                let found = FoundPart {
                    kind,
                    said,
                    why: part.why,
                    quoted: part.quoted,
                    confidence: part.confidence,
                };
                let id = self.add_part(found, cut, true);
                self.part_mut(id)?.choice = part.choice;
                pieces.push(id);
            }
        }
        self.parts.sort_by_key(|p| (p.cut.cut_out, p.id));
        let gone: Vec<Cut> = self.gone().map(|p| p.cut).collect();
        if gone.windows(2).any(|w| w[0].reach().overlaps(w[1].reach())) {
            return Err("there is not enough room for these words between two cuts".into());
        }
        // What went beside them still goes.
        pieces.into_iter().for_each(|id| self.take_along(id));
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
        let removal = suggestion.removal();
        self.gone()
            .any(|p| removal.reaches().any(|r| r.overlaps(p.cut.reach())))
    }

    /// Everything that is taken out as it stands, apart from one suggestion.
    fn removals(&self, but: Option<SuggestionId>) -> Result<Vec<Removal>> {
        let auto = self.auto();
        let small = (self.review()?.suggestions().iter())
            .filter(|s| Some(s.id()) != but)
            .filter(|s| s.decision() == Decision::Accepted || auto.contains(&s.id()))
            .filter(|s| !self.is_moot(s))
            .map(Suggestion::removal);
        let gone = self.gone().map(|p| Removal::from(p.cut));
        Ok(gone.chain(small).collect())
    }

    /// Moves a cut on some tracks to where it takes the least of what is heard there, and leaves
    /// it where it is on the others (T6).
    pub fn fit(&mut self, id: SuggestionId, tracks: &[String], audio: &mut Audio) -> Result<()> {
        let others = self.removals(Some(id))?;
        let cut = self.review()?.get(id).ok_or("no such cut")?.cut();
        let mut own = BTreeMap::new();
        for track in tracks {
            let reels = &audio.episode().reels;
            let reel = reels.iter().position(|r| r.name == *track);
            let reel = reel.ok_or("there is no such track")?;
            let taken = others.iter().filter_map(|r| r.on(track));
            let taken: Vec<Span> = taken.map(Cut::reach).collect();
            own.insert(track.clone(), audio.quiet_place(reel, cut, &taken)?);
        }
        self.reshape(id, cut, own, false)
    }

    /// The edit as it stands: the parts that go, and every accepted cut outside them (L5),
    /// whether the person accepted it or its score did (F3).
    pub fn edit(&self) -> Result<Edit> {
        Ok(Edit::new(&self.removals(None)?).map_err(|e| e.to_string())?)
    }
}

/// A cut that takes a small one along.
fn joined(mut cut: Cut, said: Span, small: &Suggestion) -> (Cut, Span) {
    let all = hull(Span::new(cut.cut_out, cut.cut_in), taken(small));
    (cut.cut_out, cut.cut_in) = (all.start, all.end);
    cut.fade = cut.fade.min(small.cut().fade);
    let um = small.proposal().kind == Kind::Um;
    (cut, if um { hull(said, taken(small)) } else { said })
}

/// All that a small cut takes out, wherever it falls on each track.
fn taken(small: &Suggestion) -> Span {
    let removal = small.removal();
    let own = removal.own.keys().filter_map(|track| removal.on(track));
    let whole = Span::new(removal.cut.cut_out, removal.cut.cut_in);
    own.fold(whole, |all, c| hull(all, Span::new(c.cut_out, c.cut_in)))
}

fn hull(a: Span, b: Span) -> Span {
    Span::new(a.start.min(b.start), a.end.max(b.end))
}

/// Whether all of `inner` is in `outer`.
fn holds(outer: Span, inner: Span) -> bool {
    outer.start <= inner.start && outer.end >= inner.end
}
