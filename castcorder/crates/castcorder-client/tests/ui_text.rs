//! Help text stays short (docs/ui-text.md): text always on the page, the text
//! behind a "?" and hover text each have a limit. Text over it belongs one
//! step further away from the control, or nowhere.

use std::fs;
use std::path::Path;

/// The string literals in `src` that directly follow `before`, with their
/// adjacent literals joined (`"a " "b"`).
fn literals_after(src: &str, before: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in src.match_indices(before) {
        let mut rest = &src[at + before.len()..];
        let mut text = String::new();
        while let Some(body) = rest.trim_start().strip_prefix('"') {
            let Some(end) = body.find('"') else { break };
            text.push_str(&body[..end]);
            rest = &body[end + 1..];
        }
        if !text.is_empty() {
            found.push(text);
        }
    }
    found
}

/// The texts of `<Info ...>"..."</Info>`.
fn info_texts(src: &str) -> Vec<String> {
    src.match_indices("<Info ")
        .filter_map(|(at, _)| {
            let tag = &src[at..];
            literals_after(&tag[..tag.find("</Info>")?], ">").pop()
        })
        .collect()
}

fn check(what: &str, limit: usize, texts: impl Fn(&str) -> Vec<String>) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
    let mut seen = 0;
    let mut long = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        for text in texts(&fs::read_to_string(&path).unwrap()) {
            seen += 1;
            if text.len() > limit {
                let file = path.file_name().unwrap().to_string_lossy().into_owned();
                long.push(format!("{file}: {} characters: {text}", text.len()));
            }
        }
    }
    assert!(seen > 0, "no {what} found under {}", dir.display());
    assert!(
        long.is_empty(),
        "{what} over {limit} characters (docs/ui-text.md says where it goes instead):\n{}",
        long.join("\n")
    );
}

#[test]
fn text_always_shown_is_short() {
    check("help text", 100, |src| {
        let mut all = literals_after(src, "class=\"small muted\">");
        all.extend(literals_after(src, "class=\"small muted room-line\">"));
        all
    });
}

#[test]
fn text_behind_a_question_mark_is_short() {
    check("\"?\" text", 200, info_texts);
}

#[test]
fn hover_text_is_short() {
    check("hover text", 90, |src| literals_after(src, " title="));
}
