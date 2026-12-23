//! Laying out the call stage's tiles (cast-m429): a grid sized to the stage
//! and the number of tiles ([`crate::layout::grid`]), or, with a tile
//! pinned, that tile large and the others in a strip
//! ([`crate::layout::spotlight`]). Each tile has a Pin button; pinning
//! another moves the spotlight, Unpin goes back to the grid, and a pinned
//! participant who leaves takes the pin with them. Phones keep their own
//! layout (style.css): nothing is set there.
//!
//! Remote tiles come and go outside Leptos (rpc.rs), so the stage is
//! measured a few times a second and styles are written only when the
//! layout changed.

use std::cell::{Cell, RefCell};

use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

use super::window;
use crate::layout::{self, Strip};

/// The gap between tiles (px), as `.stage` has it.
const GAP: f64 = 12.0;

/// The self tile's key; a remote tile's is its `data-origin`.
pub(super) const SELF: &str = "self";

thread_local! {
    static PINNED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The grid's columns now, kept while they still fit well.
    static COLS: Cell<Option<u32>> = const { Cell::new(None) };
    /// What was last written, so an unchanged layout writes nothing.
    static LAST: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Pin the tile `key`, or unpin it if it is pinned.
pub(super) fn toggle_pin(key: &str) {
    PINNED.with(|p| {
        let mut p = p.borrow_mut();
        *p = if p.as_deref() == Some(key) {
            None
        } else {
            Some(key.to_string())
        };
    });
    relayout();
}

fn key_of(tile: &Element) -> String {
    tile.get_attribute("data-origin")
        .unwrap_or_else(|| SELF.to_string())
}

/// The stage's tiles, own first.
fn tiles(stage: &Element) -> Vec<HtmlElement> {
    let mut out = Vec::new();
    let mut push_tiles = |parent: &Element| {
        let kids = parent.children();
        for i in 0..kids.length() {
            if let Some(k) = kids.item(i)
                && k.class_list().contains("tile")
                && let Ok(h) = k.dyn_into::<HtmlElement>()
            {
                out.push(h);
            }
        }
    };
    push_tiles(stage);
    if let Some(remote) = stage.query_selector("#remote").ok().flatten() {
        push_tiles(&remote);
    }
    out
}

fn set_style(el: &HtmlElement, css: &str) {
    if css.is_empty() {
        let _ = el.remove_attribute("style");
    } else {
        let _ = el.set_attribute("style", css);
    }
}

/// Lay the stage out for its size, its tiles and the pin.
pub(super) fn relayout() {
    let Some(doc) = window().document() else {
        return;
    };
    let Some(stage) = doc
        .query_selector(".stage")
        .ok()
        .flatten()
        .and_then(|s| s.dyn_into::<HtmlElement>().ok())
    else {
        return;
    };
    let tiles = tiles(&stage);
    let phone = super::view::page_width() <= super::view::PHONE_WIDTH;
    let (w, h) = (
        f64::from(stage.client_width()),
        f64::from(stage.client_height()),
    );
    // A pin whose tile is gone (they left) is dropped.
    let pinned = PINNED.with(|p| {
        let mut p = p.borrow_mut();
        if p.as_ref()
            .is_some_and(|k| !tiles.iter().any(|t| key_of(t) == *k))
        {
            *p = None;
        }
        p.clone()
    });
    let keys: Vec<String> = tiles.iter().map(|t| key_of(t)).collect();
    // `.stage.fitted` neither grows with its tiles nor shrinks below its
    // share of the column (it scrolls), so its own size is the space.
    let avail_h = h;
    // Kept every time: other code may rewrite a tile's classes.
    for t in &tiles {
        let key = key_of(t);
        let on = pinned.as_deref() == Some(key.as_str());
        let _ = t.class_list().toggle_with_force("pinned", on);
        if let Some(b) = t.query_selector(".tile-pin").ok().flatten() {
            let _ = b.set_attribute("aria-pressed", if on { "true" } else { "false" });
            let label = if on { "Unpin" } else { "Pin" };
            if b.text_content().as_deref() != Some(label) {
                b.set_text_content(Some(label));
            }
        }
    }
    let sig = format!("{phone} {w} {avail_h} {pinned:?} {keys:?}");
    if LAST.with(|l| *l.borrow() == sig) {
        return;
    }
    LAST.with(|l| *l.borrow_mut() = sig);
    let classes = stage.class_list();
    if phone || tiles.is_empty() || w < 1.0 || avail_h < 1.0 {
        let _ = classes.remove_2("fitted", "spotlight");
        set_style(&stage, "");
        for t in &tiles {
            set_style(t, "");
        }
        return;
    }
    let _ = classes.add_1("fitted");
    let Some(pin) = pinned else {
        let _ = classes.remove_1("spotlight");
        let n = tiles.len() as u32;
        let g = layout::steady(n, COLS.get(), w, avail_h, GAP);
        COLS.set(Some(g.cols));
        set_style(
            &stage,
            &format!(
                "grid-template-columns: repeat({}, {:.1}px); grid-auto-rows: {:.0}px;",
                2 * g.cols,
                ((g.w - GAP) / 2.0).max(0.0),
                g.h
            ),
        );
        for (i, t) in tiles.iter().enumerate() {
            let at = layout::half_column(tiles.len() as u32, g.cols, i as u32);
            set_style(t, &format!("grid-column: {at} / span 2;"));
        }
        return;
    };
    let _ = classes.add_1("spotlight");
    let others = (tiles.len() - 1) as u32;
    let s = layout::spotlight(others, w, avail_h, GAP);
    let rows = others.max(1);
    match s.strip {
        Strip::Right => set_style(
            &stage,
            &format!(
                "grid-template-columns: minmax(0, 1fr) {:.0}px; grid-template-rows: repeat({rows}, minmax(0, 1fr));",
                s.small_w
            ),
        ),
        Strip::Below => set_style(
            &stage,
            &format!(
                "grid-template-columns: repeat({rows}, minmax(0, 1fr)); grid-template-rows: minmax(0, 1fr) {:.0}px;",
                s.small_h
            ),
        ),
    }
    let mut i = 0;
    for t in &tiles {
        if key_of(t) == pin {
            set_style(
                t,
                match s.strip {
                    Strip::Right => "grid-column: 1; grid-row: 1 / -1;",
                    Strip::Below => "grid-column: 1 / -1; grid-row: 1;",
                },
            );
            continue;
        }
        i += 1;
        set_style(
            t,
            &match s.strip {
                Strip::Right => format!(
                    "grid-column: 2; grid-row: {i}; height: {:.0}px; align-self: center;",
                    s.small_h
                ),
                Strip::Below => format!(
                    "grid-row: 2; grid-column: {i}; width: {:.0}px; justify-self: center;",
                    s.small_w
                ),
            },
        );
    }
}

/// The Pin button of a remote tile, built with it (rpc.rs).
pub(super) fn pin_button(doc: &web_sys::Document, origin: &str, name: &str) -> Option<Element> {
    let b = doc.create_element("button").ok()?;
    b.set_class_name("tile-pin");
    let _ = b.set_attribute("type", "button");
    let _ = b.set_attribute("aria-pressed", "false");
    let _ = b.set_attribute("aria-label", &format!("Pin {name}: show them large"));
    b.set_text_content(Some("Pin"));
    let key = origin.to_string();
    let on_click = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || toggle_pin(&key));
    let _ = b.add_event_listener_with_callback("click", on_click.as_ref().unchecked_ref());
    on_click.forget();
    Some(b)
}
