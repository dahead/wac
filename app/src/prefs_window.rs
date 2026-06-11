//! Preferences window: the DSP plugin chain manager.
//!
//! A self-drawn (non-skinned) panel. The upper half lists each plugin with an
//! enabled checkbox (click toggles, drag reorders, scroll wheel scrolls). The
//! lower half shows the selected plugin's parameters, each with `−`/`+` steppers.
//! Text uses the bitmap font; the panel and highlights are solid tinted fills.

use audio::Param;
use render::Sprite;

pub const W: f32 = 275.0;
pub const H: f32 = 238.0;
pub const TITLEBAR_H: f32 = 14.0;
const ROW_H: f32 = 9.0;
const LIST_Y: f32 = 18.0;
const PAD: f32 = 6.0;

/// Plugin rows visible at once (the list scrolls when there are more plugins).
pub const VISIBLE_ROWS: usize = 10;
const LIST_BOTTOM: f32 = LIST_Y + VISIBLE_ROWS as f32 * ROW_H;

// --- Parameter panel geometry ---
const PARAM_HDR_Y: f32 = LIST_BOTTOM + 4.0;
const PARAM_Y: f32 = PARAM_HDR_Y + 12.0;
const PARAM_H: f32 = 15.0;
const BTN_W: f32 = 13.0;
const BTN_H: f32 = 11.0;
const DEC_X: f32 = 150.0;
const VAL_X: f32 = 170.0;
const INC_X: f32 = 232.0;

const CLOSE: (f32, f32, f32, f32) = (264.0, 3.0, 9.0, 9.0);

// Panel palette (RGBA).
const BG: [f32; 4] = [0.12, 0.13, 0.18, 1.0];
const TITLE_BG: [f32; 4] = [0.20, 0.22, 0.32, 1.0];
const PANEL_BG: [f32; 4] = [0.08, 0.09, 0.13, 1.0];
const SEL_BG: [f32; 4] = [0.0, 0.0, 0.78, 1.0];
const BTN_BG: [f32; 4] = [0.28, 0.30, 0.40, 1.0];
const TEXT_ON: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const TEXT_OFF: [f32; 4] = [0.5, 0.5, 0.5, 1.0];
const TEXT_TITLE: [f32; 4] = [0.85, 0.87, 1.0, 1.0];
const TEXT_VALUE: [f32; 4] = [0.45, 0.85, 0.45, 1.0];
/// Close-button red, matching the settings panel's.
const CLOSE_BG: [f32; 4] = [0.55, 0.18, 0.18, 1.0];

/// What's under the cursor in the prefs window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Close,
    TitleBar,
    /// A visible plugin-list row offset (caller adds `scroll`).
    Row(usize),
    /// The `−` stepper of parameter `i` of the selected plugin.
    ParamDec(usize),
    /// The `+` stepper of parameter `i` of the selected plugin.
    ParamInc(usize),
}

/// Per-frame prefs render state.
#[derive(Debug, Clone, Copy)]
pub struct Ui<'a> {
    /// Plugins as `(name, enabled)`, in chain order.
    pub plugins: &'a [(String, bool)],
    pub selected: Option<usize>,
    /// Index of the first visible row.
    pub scroll: usize,
    /// Parameters of the selected plugin (empty if none/no params).
    pub params: &'a [Param],
}

fn in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

fn dec_rect(i: usize) -> (f32, f32, f32, f32) {
    (DEC_X, PARAM_Y + i as f32 * PARAM_H - 1.0, BTN_W, BTN_H)
}

fn inc_rect(i: usize) -> (f32, f32, f32, f32) {
    (INC_X, PARAM_Y + i as f32 * PARAM_H - 1.0, BTN_W, BTN_H)
}

/// What (if anything) is under the given canvas-space point.
pub fn hit_test(x: f32, y: f32) -> Option<Hit> {
    if in_rect(x, y, CLOSE) {
        return Some(Hit::Close);
    }
    if y < TITLEBAR_H {
        return Some(Hit::TitleBar);
    }
    if (LIST_Y..LIST_BOTTOM).contains(&y) {
        return Some(Hit::Row(((y - LIST_Y) / ROW_H) as usize));
    }
    if y >= PARAM_Y {
        let i = ((y - PARAM_Y) / PARAM_H) as usize;
        if in_rect(x, y, dec_rect(i)) {
            return Some(Hit::ParamDec(i));
        }
        if in_rect(x, y, inc_rect(i)) {
            return Some(Hit::ParamInc(i));
        }
    }
    None
}

/// Format a parameter value compactly (integers without decimals).
fn fmt_value(p: &Param) -> String {
    let v = p.value;
    if (v.fract()).abs() < 0.05 {
        format!("{:.0}{}", v, p.unit)
    } else {
        format!("{:.1}{}", v, p.unit)
    }
}

/// The sprites composing the prefs window for the current state.
pub fn frame_sprites(ui: &Ui) -> Vec<Sprite<'static>> {
    let mut out = Vec::new();
    out.push(Sprite::fill([0.0, 0.0, W, H], BG));
    out.push(Sprite::fill([0.0, 0.0, W, TITLEBAR_H], TITLE_BG));
    push_text(&mut out, "DSP PLUGINS", PAD, 4.0, TEXT_TITLE);
    // Close button (the hit-test for it always existed; it was never drawn).
    out.push(Sprite::fill([CLOSE.0, CLOSE.1, CLOSE.2, CLOSE.3], CLOSE_BG));
    push_text(&mut out, "X", CLOSE.0 + 2.0, CLOSE.1 + 1.0, TEXT_TITLE);

    // Plugin list.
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

    // Parameter panel for the selected plugin.
    out.push(Sprite::fill(
        [0.0, PARAM_HDR_Y - 2.0, W, H - PARAM_HDR_Y + 2.0],
        PANEL_BG,
    ));
    // Params show only for an enabled, selected plugin (the caller passes an
    // empty slice otherwise). A disabled or unselected plugin clears the panel;
    // an enabled one with no tunables still names itself.
    let header = match ui.selected.and_then(|i| ui.plugins.get(i)) {
        Some((name, true)) if !ui.params.is_empty() => format!("PARAMS: {name}"),
        Some((name, true)) => format!("{name} - NO PARAMETERS"),
        _ => "SELECT A PLUGIN".to_string(),
    };
    push_text(&mut out, &header, PAD, PARAM_HDR_Y, TEXT_TITLE);

    for (i, p) in ui.params.iter().enumerate() {
        let y = PARAM_Y + i as f32 * PARAM_H;
        push_text(&mut out, p.name, PAD, y, TEXT_TITLE);
        // − button
        let d = dec_rect(i);
        out.push(Sprite::fill([d.0, d.1, d.2, d.3], BTN_BG));
        push_text(&mut out, "-", d.0 + 4.0, y, TEXT_TITLE);
        // value
        push_text(&mut out, &fmt_value(p), VAL_X, y, TEXT_VALUE);
        // + button
        let n = inc_rect(i);
        out.push(Sprite::fill([n.0, n.1, n.2, n.3], BTN_BG));
        push_text(&mut out, "+", n.0 + 4.0, y, TEXT_TITLE);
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
