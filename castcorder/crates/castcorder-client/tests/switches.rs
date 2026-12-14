//! Every on/off choice in the app's pages is a toggle switch: a native
//! checkbox (keyboard, forms, screen readers) with `role="switch"` and the
//! `switch` class that `style.css` draws as a track with a sliding knob.
//! A bare checkbox would look and read differently from the rest.

use std::fs;
use std::path::Path;

/// The `<input ...>` tags in `src` that are checkboxes.
fn checkboxes(src: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = src;
    while let Some(at) = rest.find("<input") {
        let tag = &rest[at..];
        let end = tag
            .find("/>")
            .or_else(|| tag.find('>'))
            .unwrap_or(tag.len());
        let tag = &tag[..end];
        if tag.contains("type=\"checkbox\"") {
            found.push(tag.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        rest = &rest[at + "<input".len()..];
    }
    found
}

#[test]
fn every_checkbox_is_a_switch() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
    let mut seen = 0;
    let mut bare = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        for tag in checkboxes(&fs::read_to_string(&path).unwrap()) {
            seen += 1;
            let class_switch = tag
                .split("class=\"")
                .nth(1)
                .and_then(|c| c.split('"').next())
                .is_some_and(|c| c.split_whitespace().any(|c| c == "switch"));
            if !tag.contains("role=\"switch\"") || !class_switch {
                bare.push(format!(
                    "{}: {tag}",
                    path.file_name().unwrap().to_string_lossy()
                ));
            }
        }
    }
    assert!(seen > 0, "no checkboxes found under {}", dir.display());
    assert!(
        bare.is_empty(),
        "checkboxes not drawn as switches:\n{}",
        bare.join("\n")
    );
}

#[test]
fn the_stylesheet_draws_switches() {
    let css = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("style.css")).unwrap();
    for rule in [
        "input.switch {",
        "input.switch:checked",
        "input.switch:focus-visible",
    ] {
        assert!(css.contains(rule), "style.css has no `{rule}` rule");
    }
}
