//! Playlist-window layout: tiled PLEDIT chrome, the track list (bitmap-font text
//! in `pledit.txt` colors), and selection/current-row highlight bars.
//!
//! Fixed at the main window's 275×116 for now (Winamp's playlist is resizable;
//! that's deferred). The central list background and highlights are solid fills
//! ([`render::Sprite::fill`]); text glyphs come from [`skin::font`], tinted.

use render::Sprite;

const W: f32 = 275.0;
const H: f32 = 116.0;
pub const TITLEBAR_H: f32 = 20.0;
const BOTTOM_H: f32 = 38.0;
const LEFT_W: f32 = 12.0;
const RIGHT_W: f32 = 20.0;

/// Track-list area.
const LIST_X: f32 = LEFT_W;
const LIST_Y: f32 = TITLEBAR_H;
const LIST_W: f32 = W - LEFT_W - RIGHT_W;
const LIST_H: f32 = H - TITLEBAR_H - BOTTOM_H;
/// Row height (the bitmap font is 6px tall).
pub const ROW_H: f32 = 6.0;
/// Number of track rows visible at once.
pub const VISIBLE_ROWS: usize = (LIST_H / ROW_H) as usize;

const CLOSE: (f32, f32, f32, f32) = (264.0, 3.0, 9.0, 9.0);

/// RGBA colors (0..1) for the playlist, derived from `pledit.txt`.
#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub normal: [f32; 4],
    pub current: [f32; 4],
    pub normal_bg: [f32; 4],
    pub selected_bg: [f32; 4],
}

impl Colors {
    /// Build from a parsed `pledit.txt`.
    pub fn from_pledit(p: &skin::PlEdit) -> Self {
        Self {
            normal: rgb(p.normal),
            current: rgb(p.current),
            normal_bg: rgb(p.normal_bg),
            selected_bg: rgb(p.selected_bg),
        }
    }
}

fn rgb(c: [u8; 3]) -> [f32; 4] {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        1.0,
    ]
}

/// What's under the cursor in the playlist window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Close,
    TitleBar,
    /// A visible row offset (0..VISIBLE_ROWS); caller adds `scroll`.
    Row(usize),
}

// --- Bottom-left menu buttons (Add / Rem / Sel / Misc) and their flyouts ---

/// A bottom playlist menu button (ADD/REM/SEL/MISC at the left, LIST at the right).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlButton {
    Add,
    Remove,
    Select,
    Misc,
    List,
}

pub const MENU_BUTTONS: [PlButton; 5] = [
    PlButton::Add,
    PlButton::Remove,
    PlButton::Select,
    PlButton::Misc,
    PlButton::List,
];
/// Number of items in each flyout.
pub const FLYOUT_LEN: usize = 3;

const MENU_BTN_Y: f32 = 94.0;
const MENU_BTN_H: f32 = 12.0;
const FLY_W: f32 = 22.0;
const FLY_H: f32 = 18.0;

/// Left x of menu button `b` (and its flyout column). ADD/REM/SEL/MISC cluster at
/// the bottom-left; LIST sits at the bottom-right.
fn menu_btn_x(b: PlButton) -> f32 {
    match b {
        PlButton::Add => 11.0,
        PlButton::Remove => 40.0,
        PlButton::Select => 67.0,
        PlButton::Misc => 92.0,
        PlButton::List => 228.0,
    }
}

/// Top y of flyout item `i` (0 = topmost), stacked above the menu button.
fn flyout_y(i: usize) -> f32 {
    MENU_BTN_Y - (FLYOUT_LEN - i) as f32 * FLY_H
}

/// `(normal, selected)` sprite names for flyout item `i` of button `b`.
fn flyout_sprite(b: PlButton, i: usize) -> (&'static str, &'static str) {
    match (b, i) {
        (PlButton::Add, 0) => ("PLAYLIST_ADD_URL", "PLAYLIST_ADD_URL_SELECTED"),
        (PlButton::Add, 1) => ("PLAYLIST_ADD_DIR", "PLAYLIST_ADD_DIR_SELECTED"),
        (PlButton::Add, _) => ("PLAYLIST_ADD_FILE", "PLAYLIST_ADD_FILE_SELECTED"),
        (PlButton::Remove, 0) => ("PLAYLIST_REMOVE_ALL", "PLAYLIST_REMOVE_ALL_SELECTED"),
        (PlButton::Remove, 1) => ("PLAYLIST_CROP", "PLAYLIST_CROP_SELECTED"),
        (PlButton::Remove, _) => (
            "PLAYLIST_REMOVE_SELECTED",
            "PLAYLIST_REMOVE_SELECTED_SELECTED",
        ),
        (PlButton::Select, 0) => (
            "PLAYLIST_INVERT_SELECTION",
            "PLAYLIST_INVERT_SELECTION_SELECTED",
        ),
        (PlButton::Select, 1) => ("PLAYLIST_SELECT_ZERO", "PLAYLIST_SELECT_ZERO_SELECTED"),
        (PlButton::Select, _) => ("PLAYLIST_SELECT_ALL", "PLAYLIST_SELECT_ALL_SELECTED"),
        (PlButton::Misc, 0) => ("PLAYLIST_SORT_LIST", "PLAYLIST_SORT_LIST_SELECTED"),
        (PlButton::Misc, 1) => ("PLAYLIST_FILE_INFO", "PLAYLIST_FILE_INFO_SELECTED"),
        (PlButton::Misc, _) => ("PLAYLIST_MISC_OPTIONS", "PLAYLIST_MISC_OPTIONS_SELECTED"),
        (PlButton::List, 0) => ("PLAYLIST_NEW_LIST", "PLAYLIST_NEW_LIST_SELECTED"),
        (PlButton::List, 1) => ("PLAYLIST_SAVE_LIST", "PLAYLIST_SAVE_LIST_SELECTED"),
        (PlButton::List, _) => ("PLAYLIST_LOAD_LIST", "PLAYLIST_LOAD_LIST_SELECTED"),
    }
}

/// Which bottom menu button is under `(x, y)`, if any.
pub fn menu_button_at(x: f32, y: f32) -> Option<PlButton> {
    if !(MENU_BTN_Y..MENU_BTN_Y + MENU_BTN_H).contains(&y) {
        return None;
    }
    MENU_BUTTONS
        .iter()
        .copied()
        .find(|&b| (menu_btn_x(b)..menu_btn_x(b) + FLY_W).contains(&x))
}

/// Which flyout item of the open menu `b` is under `(x, y)`, if any.
pub fn flyout_item_at(b: PlButton, x: f32, y: f32) -> Option<usize> {
    let bx = menu_btn_x(b);
    if !(bx..bx + FLY_W).contains(&x) {
        return None;
    }
    (0..FLYOUT_LEN).find(|&i| (flyout_y(i)..flyout_y(i) + FLY_H).contains(&y))
}

/// Per-frame playlist render state.
#[derive(Debug, Clone, Copy)]
pub struct Ui<'a> {
    pub titles: &'a [String],
    pub current: Option<usize>,
    /// Per-track selection flags (parallel to `titles`).
    pub selected: &'a [bool],
    pub scroll: usize,
    pub colors: Colors,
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
    if (LIST_X..LIST_X + LIST_W).contains(&x) && (LIST_Y..LIST_Y + LIST_H).contains(&y) {
        return Some(Hit::Row(((y - LIST_Y) / ROW_H) as usize));
    }
    None
}

/// The sprites composing the playlist window. `open_menu` (and the hovered item)
/// draw the bottom-button flyout on top.
pub fn frame_sprites(
    ui: &Ui,
    open_menu: Option<PlButton>,
    menu_hover: Option<usize>,
) -> Vec<Sprite<'static>> {
    let mut out = Vec::new();

    // List background fill.
    out.push(Sprite::fill(
        [LIST_X, LIST_Y, LIST_W, LIST_H],
        ui.colors.normal_bg,
    ));

    chrome(&mut out);

    // Track rows.
    for row in 0..VISIBLE_ROWS {
        let idx = ui.scroll + row;
        let Some(title) = ui.titles.get(idx) else {
            break;
        };
        let y = LIST_Y + row as f32 * ROW_H;
        if ui.selected.get(idx).copied().unwrap_or(false) {
            out.push(Sprite::fill(
                [LIST_X, y, LIST_W, ROW_H],
                ui.colors.selected_bg,
            ));
        }
        let tint = if ui.current == Some(idx) {
            ui.colors.current
        } else {
            ui.colors.normal
        };
        push_text(&mut out, title, LIST_X + 2.0, y, LIST_W - 4.0, tint);
    }

    // Open flyout (3 stacked sub-buttons above the clicked menu button).
    if let Some(b) = open_menu {
        let bx = menu_btn_x(b);
        for i in 0..FLYOUT_LEN {
            let (normal, selected) = flyout_sprite(b, i);
            let name = if menu_hover == Some(i) {
                selected
            } else {
                normal
            };
            push(&mut out, name, bx, flyout_y(i));
        }
    }
    out
}

/// Append a left-aligned bitmap-font string, clipped to `max_w` pixels.
fn push_text(
    out: &mut Vec<Sprite<'static>>,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    tint: [f32; 4],
) {
    let advance = skin::font::CHAR_W as f32;
    let max_chars = (max_w / advance) as usize;
    for (i, ch) in text.chars().take(max_chars).enumerate() {
        let (gx, gy, gw, gh) = skin::font::glyph(ch);
        out.push(Sprite {
            sheet: skin::font::SHEET,
            src: [gx as f32, gy as f32, gw as f32, gh as f32],
            dst: [x + i as f32 * advance, y, gw as f32, gh as f32],
            tint,
        });
    }
}

/// Push the tiled window chrome (active/selected variants).
fn chrome(out: &mut Vec<Sprite<'static>>) {
    // Title bar: corners + tiled fill + centered title piece.
    tile_h(out, "PLAYLIST_TOP_TILE_SELECTED", 0.0, W, 0.0);
    push(out, "PLAYLIST_TOP_LEFT_SELECTED", 0.0, 0.0);
    push(out, "PLAYLIST_TITLE_BAR_SELECTED", (W - 100.0) / 2.0, 0.0);
    push(out, "PLAYLIST_TOP_RIGHT_CORNER_SELECTED", W - 25.0, 0.0);

    // Side edges.
    tile_v(out, "PLAYLIST_LEFT_TILE", 0.0, LIST_Y, LIST_Y + LIST_H);
    tile_v(
        out,
        "PLAYLIST_RIGHT_TILE",
        W - RIGHT_W,
        LIST_Y,
        LIST_Y + LIST_H,
    );

    // Bottom bar: the two corners span the full width (125 + 150 = 275).
    push(out, "PLAYLIST_BOTTOM_LEFT_CORNER", 0.0, H - BOTTOM_H);
    push(out, "PLAYLIST_BOTTOM_RIGHT_CORNER", 125.0, H - BOTTOM_H);
}

/// Tile a sprite horizontally to cover `[x0, x1)` at height `y`.
fn tile_h(out: &mut Vec<Sprite<'static>>, name: &str, x0: f32, x1: f32, y: f32) {
    let Some((file, s)) = skin::find_sprite(name) else {
        return;
    };
    let (sw, sh) = (s.width as f32, s.height as f32);
    let mut x = x0;
    while x < x1 {
        let w = sw.min(x1 - x);
        out.push(Sprite::new(
            file,
            [s.x as f32, s.y as f32, w, sh],
            [x, y, w, sh],
        ));
        x += sw;
    }
}

/// Tile a sprite vertically to cover `[y0, y1)` at left `x`.
fn tile_v(out: &mut Vec<Sprite<'static>>, name: &str, x: f32, y0: f32, y1: f32) {
    let Some((file, s)) = skin::find_sprite(name) else {
        return;
    };
    let (sw, sh) = (s.width as f32, s.height as f32);
    let mut y = y0;
    while y < y1 {
        let h = sh.min(y1 - y);
        out.push(Sprite::new(
            file,
            [s.x as f32, s.y as f32, sw, h],
            [x, y, sw, h],
        ));
        y += sh;
    }
}

fn push(out: &mut Vec<Sprite<'static>>, name: &str, x: f32, y: f32) {
    if let Some((file, s)) = skin::find_sprite(name) {
        out.push(Sprite::new(
            file,
            [s.x as f32, s.y as f32, s.width as f32, s.height as f32],
            [x, y, s.width as f32, s.height as f32],
        ));
    }
}
