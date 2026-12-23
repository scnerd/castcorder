use crate::{SesxError, missing};
use roxmltree::Node;
use std::ops::Range;

/// Replacements to make in a text, by byte range. They must not overlap.
#[derive(Default)]
pub(crate) struct Edits(Vec<(Range<usize>, String)>);

impl Edits {
    pub(crate) fn replace(&mut self, range: Range<usize>, with: impl Into<String>) {
        self.0.push((range, with.into()));
    }

    /// Replaces an attribute's value and nothing around it.
    pub(crate) fn set(
        &mut self,
        node: Node,
        name: &str,
        value: impl ToString,
    ) -> Result<(), SesxError> {
        let attribute = node
            .attribute_node(name)
            .ok_or_else(|| missing(format!("{name} on <{}>", node.tag_name().name())))?;
        self.replace(attribute.range_value(), value.to_string());
        Ok(())
    }

    pub(crate) fn apply(self, text: &str) -> String {
        self.apply_within(text, 0..text.len())
    }

    /// Just the part of the text in `range`, with the edits that fall inside it.
    pub(crate) fn apply_within(mut self, text: &str, range: Range<usize>) -> String {
        self.0.sort_by_key(|(r, _)| (r.start, r.end));
        let mut out = String::with_capacity(range.len());
        let mut at = range.start;
        for (edit, with) in self.0 {
            debug_assert!(at <= edit.start && edit.end <= range.end, "edits overlap");
            out.push_str(&text[at..edit.start]);
            out.push_str(&with);
            at = edit.end;
        }
        out.push_str(&text[at..range.end]);
        out
    }
}
