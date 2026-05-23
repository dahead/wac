//! Preferences window: the DSP plugin chain manager.
//!
//! A simple self-drawn panel (not the GEN/GENEX generic-window chrome yet —
//! that's deferred). Lists each plugin with an enabled checkbox; clicking a row
//! toggles it, dragging a row onto another reorders the chain. Text uses the
//! bitmap font; the panel and highlights are solid tinted fills.

use render::Sprite;

const W: f32 = 275.0;
const H: f32 = 116.0;
pub const TITLEBAR_H: f32 = 14.0;
const ROW_H: f32 = 9.0;
const LIST_Y: f32 = 18.0;
const PAD: f32 = 6.0;
/// Rows visible at once (the list scrolls when there are more plugins).
pub const VISIBLE_ROWS: usize = ((H - LIST_Y) / ROW_H) as usize;

const CLOSE: (f32, f32, f32, f32) = (264.0, 3.0, 9.0, 9.0);

// Panel palette (RGBA).
const BG: [f32; 4] = [0.12, 0.13, 0.18, 1.0];
const TITLE_BG: [f32; 4] = [0.20, 0.22, 0.32, 1.0];
const SEL_BG: [f32; 4] = [0.0, 0.0, 0.78, 1.0];
const TEXT_ON: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const TEXT_OFF: [f32; 4] = [0.5, 0.5, 0.5, 1.0];
const TEXT_TITLE: [f32; 4] = [0.85, 0.87, 1.0, 1.0];

/// What's under the cursor in the prefs window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Close,
    TitleBar,
    Row(usize),
}

/// Per-frame prefs render state.
#[derive(Debug, Clone, Copy)]
pub struct Ui<'a> {
    /// Plugins as `(name, enabled)`, in chain order.
    pub plugins: &'a [(String, bool)],
    pub selected: Option<usize>,
    /// Index of the first visible row.
    pub scroll: usize,
}

/// Which row a y-coordinate maps to (regardless of plugin count).
fn row_at_y(y: f32) -> Option<usize> {
    if y < LIST_Y {
        return None;
    }
    Some(((y - LIST_Y) / ROW_H) as usize)
}

/// What (if anything) is under the given canvas-space point.
pub fn hit_test(x: f32, y: f32) -> Option<Hit> {
    let in_rect = |r: (f32, f32, f32, f32)| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
    if in_rect(CLOSE) {
        return Some(Hit::Close);
    }
    if y < TITLEBAR_H {
        return Some(Hit::TitleBar);
    }
    row_at_y(y).map(Hit::Row)
}

/// The sprites composing the prefs window for the current state.
pub fn frame_sprites(ui: &Ui) -> Vec<Sprite<'static>> {
    let mut out = Vec::new();
    out.push(Sprite::fill([0.0, 0.0, W, H], BG));
    out.push(Sprite::fill([0.0, 0.0, W, TITLEBAR_H], TITLE_BG));
    push_text(&mut out, "DSP PLUGINS", PAD, 4.0, TEXT_TITLE);

    for row in 0..VISIBLE_ROWS {
        let i = ui.scroll + row;
        let Some((name, enabled)) = ui.plugins.get(i) else {
            break;
        };
        let y = LIST_Y + row as f32 * ROW_H;
        if ui.selected == Some(i) {
            out.push(Sprite::fill(
                [PAD - 2.0, y - 1.0, W - 2.0 * PAD + 4.0, ROW_H],
                SEL_BG,
            ));
        }
        let tint = if *enabled { TEXT_ON } else { TEXT_OFF };
        let mark = if *enabled { "[x] " } else { "[ ] " };
        push_text(&mut out, &format!("{mark}{name}"), PAD, y, tint);
    }
    out
}

/// Append a left-aligned bitmap-font string at `(x, y)` with `tint`.
fn push_text(out: &mut Vec<Sprite<'static>>, text: &str, x: f32, y: f32, tint: [f32; 4]) {
    let advance = skin::font::CHAR_W as f32;
    for (i, ch) in text.chars().enumerate() {
        let (gx, gy, gw, gh) = skin::font::glyph(ch);
        out.push(Sprite {
            sheet: skin::font::SHEET,
            src: [gx as f32, gy as f32, gw as f32, gh as f32],
            dst: [x + i as f32 * advance, y, gw as f32, gh as f32],
            tint,
        });
    }
}
