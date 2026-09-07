//! Playlist-window layout: tiled PLEDIT chrome, the track list (bitmap-font text
//! in `pledit.txt` colors), and selection/current-row highlight bars.
//!
//! The window is resizable (≥ 275×116): the chrome corners stay fixed while the
//! top/side/bottom tiles repeat to fill the current size, and the visible row
//! count grows with the height. Layout is computed from the live `(w, h)`. The
//! central list background and highlights are solid fills
//! ([`render::Sprite::fill`]); text glyphs come from [`skin::font`], tinted.

use render::Sprite;

/// Minimum (and default) window size — the classic 275×116.
pub const MIN_W: f32 = 275.0;
pub const MIN_H: f32 = 116.0;
pub const TITLEBAR_H: f32 = 20.0;
const BOTTOM_H: f32 = 38.0;
const LEFT_W: f32 = 12.0;
const RIGHT_W: f32 = 20.0;
/// Glyph size for the track list: the 5×6 `TEXT.BMP` cell blown up by 1px in
/// each axis. The 5×6 original is unreadable on a 1× Linux surface; the extra
/// pixel is a nearest-neighbour stretch (the sampler is `FilterMode::Nearest`),
/// so glyphs stay crisp instead of blurring.
const GLYPH_W: f32 = skin::font::CHAR_W as f32 + 1.0;
const GLYPH_H: f32 = skin::font::CHAR_H as f32 + 1.0;

/// Row height: the 7px glyph plus 1px of leading, so adjacent rows no longer
/// touch (the old 6px rows put a 6px glyph in a 6px row).
pub const ROW_H: f32 = GLYPH_H + 1.0;

/// Height of the track-list area for a window of total height `h`.
fn list_h(h: f32) -> f32 {
    h - TITLEBAR_H - BOTTOM_H
}

/// Number of track rows visible in a window of height `h`.
pub fn visible_rows(h: f32) -> usize {
    (list_h(h) / ROW_H).max(0.0) as usize
}

/// Close button (top-right corner).
fn close_rect(w: f32) -> (f32, f32, f32, f32) {
    (w - 11.0, 3.0, 9.0, 9.0)
}

/// Resize grip (bottom-right corner).
const GRIP: f32 = 18.0;
fn grip_rect(w: f32, h: f32) -> (f32, f32, f32, f32) {
    (w - GRIP, h - GRIP, GRIP, GRIP)
}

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

/// A bottom-right mini transport button (replicates the main-window controls).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mini {
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
}

const MINI: [Mini; 6] = [
    Mini::Prev,
    Mini::Play,
    Mini::Pause,
    Mini::Stop,
    Mini::Next,
    Mini::Eject,
];

/// Which mini transport button is under `(x, y)`, for a window of size `(w, h)`.
/// The cluster sits in the bottom-right corner at corner-local (3 + i*10, 22),
/// each 10px wide; the corner is anchored at `(w-150, h-38)`.
pub fn mini_button_at(x: f32, y: f32, w: f32, h: f32) -> Option<Mini> {
    let by = h - 16.0; // (h-38) + 22
    if !(by..by + 10.0).contains(&y) {
        return None;
    }
    let bx0 = w - 150.0 + 3.0;
    MINI.iter()
        .enumerate()
        .find(|(i, _)| {
            let bx = bx0 + *i as f32 * 10.0;
            (bx..bx + 10.0).contains(&x)
        })
        .map(|(_, &m)| m)
}

/// What's under the cursor in the playlist window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Close,
    TitleBar,
    /// Bottom-right resize grip.
    Resize,
    /// A bottom-right mini transport button.
    Mini(Mini),
    /// A visible row offset (0..`visible_rows`); caller adds `scroll`.
    Row(usize),
    /// The right-edge scrollbar (click/drag to scroll the list).
    ScrollThumb,
}

// --- Right-edge scrollbar (PLAYLIST_SCROLL_HANDLE) ---

const SCROLL_W: f32 = 8.0;
const SCROLL_H: f32 = 18.0;

/// Left x of the scrollbar thumb (Webamp `right: 7px`, handle 8px wide).
fn scroll_x(w: f32) -> f32 {
    w - 15.0
}

/// `(top, bottom)` y of the scrollbar travel area (the track-list height).
fn scroll_track(h: f32) -> (f32, f32) {
    (TITLEBAR_H, TITLEBAR_H + list_h(h))
}

/// Largest scroll offset: rows that don't fit, `0` when everything fits.
pub fn max_scroll(h: f32, n: usize) -> usize {
    n.saturating_sub(visible_rows(h))
}

/// Top y of the scrollbar thumb for the given scroll offset.
fn scroll_thumb_y(h: f32, scroll: usize, n: usize) -> f32 {
    let (top, bottom) = scroll_track(h);
    let travel = (bottom - top - SCROLL_H).max(0.0);
    let ms = max_scroll(h, n);
    let f = if ms > 0 {
        scroll as f32 / ms as f32
    } else {
        0.0
    };
    top + f * travel
}

/// Map a cursor y on the scrollbar to a scroll offset (thumb centered on cursor).
pub fn scroll_from_y(y: f32, h: f32, n: usize) -> usize {
    let (top, bottom) = scroll_track(h);
    let travel = (bottom - top - SCROLL_H).max(1.0);
    let f = ((y - top - SCROLL_H / 2.0) / travel).clamp(0.0, 1.0);
    (f * max_scroll(h, n) as f32).round() as usize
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

/// Menu buttons are the same 22x18 as the flyout items they open: they are
/// painted into the bottom corner sprites of `PLEDIT.BMP`, and these boxes are
/// measured off those pixels (base-2.91: raised button faces at sprite-local
/// x 16/45/74/103 and y 10, each with a 2px bevel around them).
const MENU_BTN_H: f32 = 18.0;
const FLY_W: f32 = 22.0;
const FLY_H: f32 = 18.0;

/// Top y of the bottom menu-button row, for a window of height `h`. The bottom
/// corner sprites are 38px tall and drawn at `h - 38`; the buttons sit 8px into
/// them.
fn menu_btn_y(h: f32) -> f32 {
    h - 30.0
}

/// Left x of menu button `b` (and its flyout column) for a window of width `w`.
/// ADD/REM/SEL/MISC cluster at the bottom-left, 29px apart; LIST sits at
/// sprite-local x 106 of the 150-wide bottom-right corner, which is drawn at
/// `w - 150`.
fn menu_btn_x(b: PlButton, w: f32) -> f32 {
    match b {
        PlButton::Add => 14.0,
        PlButton::Remove => 43.0,
        PlButton::Select => 72.0,
        PlButton::Misc => 101.0,
        PlButton::List => w - 44.0,
    }
}

/// Top y of flyout item `i` (0 = topmost), stacked above the menu button.
fn flyout_y(i: usize, h: f32) -> f32 {
    menu_btn_y(h) - (FLYOUT_LEN - i) as f32 * FLY_H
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

/// Which bottom menu button is under `(x, y)`, if any, for a window of size `(w, h)`.
pub fn menu_button_at(x: f32, y: f32, w: f32, h: f32) -> Option<PlButton> {
    let by = menu_btn_y(h);
    if !(by..by + MENU_BTN_H).contains(&y) {
        return None;
    }
    MENU_BUTTONS
        .iter()
        .copied()
        .find(|&b| (menu_btn_x(b, w)..menu_btn_x(b, w) + FLY_W).contains(&x))
}

/// Which flyout item of the open menu `b` is under `(x, y)`, if any.
pub fn flyout_item_at(b: PlButton, x: f32, y: f32, w: f32, h: f32) -> Option<usize> {
    let bx = menu_btn_x(b, w);
    if !(bx..bx + FLY_W).contains(&x) {
        return None;
    }
    (0..FLYOUT_LEN).find(|&i| (flyout_y(i, h)..flyout_y(i, h) + FLY_H).contains(&y))
}

/// Per-frame playlist render state.
#[derive(Debug, Clone, Copy)]
pub struct Ui<'a> {
    pub titles: &'a [String],
    pub current: Option<usize>,
    /// Per-track selection flags (parallel to `titles`).
    pub selected: &'a [bool],
    /// Per-track durations in seconds (parallel to `titles`; `None` if unknown).
    pub durations: &'a [Option<f64>],
    /// Total running time of the whole playlist, in seconds.
    pub total_secs: f64,
    pub scroll: usize,
    /// Whether the scrollbar thumb is currently grabbed (drawn selected).
    pub scrolling: bool,
    pub colors: Colors,
}

/// Format seconds as `M:SS` (or `H:MM:SS` past an hour) — for the running
/// total and the shade-mode time readout.
pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}

/// Format seconds as `M:SS` with *total* minutes — Winamp's per-row duration
/// style, where an 84-minute mix reads `84:07`, not `1:24:07`.
fn fmt_time_mins(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Window height when the playlist is shaded (collapsed to its title bar).
pub const SHADE_H: f32 = TITLEBAR_H;

/// Sprites for the shaded (collapsed) playlist: the title-bar row tiled to width
/// `w`, with a mini-display (current track title at left, time at right) like
/// Winamp. With no current track it falls back to the centered title piece. The
/// close-button graphic is baked into the top-right corner.
pub fn shade_sprites(w: f32, title: &str, time_secs: f64, colors: &Colors) -> Vec<Sprite<'static>> {
    let mut out = Vec::new();
    tile_h(&mut out, "PLAYLIST_TOP_TILE_SELECTED", 0.0, w, 0.0);
    push(&mut out, "PLAYLIST_TOP_LEFT_SELECTED", 0.0, 0.0);
    if title.is_empty() {
        push(
            &mut out,
            "PLAYLIST_TITLE_BAR_SELECTED",
            (w - 100.0) / 2.0,
            0.0,
        );
    } else {
        // Current track time at the right (before the corner), title at the left.
        let time = fmt_time(time_secs);
        let adv = GLYPH_W;
        let time_w = time.len() as f32 * adv;
        let time_x = w - 27.0 - time_w;
        push_text(&mut out, &time, time_x, 6.0, time_w, colors.current);
        push_text(
            &mut out,
            title,
            5.0,
            6.0,
            (time_x - 9.0).max(0.0),
            colors.normal,
        );
    }
    push(
        &mut out,
        "PLAYLIST_TOP_RIGHT_CORNER_SELECTED",
        w - 25.0,
        0.0,
    );
    out
}

/// Hit-test the shaded playlist title bar: close button, else a title-bar drag.
pub fn shade_hit_test(x: f32, y: f32, w: f32) -> Option<Hit> {
    let r = close_rect(w);
    if x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3 {
        Some(Hit::Close)
    } else {
        Some(Hit::TitleBar)
    }
}

/// What (if anything) is under `(x, y)` in a window of size `(w, h)`.
pub fn hit_test(x: f32, y: f32, w: f32, h: f32) -> Option<Hit> {
    let in_rect = |r: (f32, f32, f32, f32)| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
    if in_rect(close_rect(w)) {
        return Some(Hit::Close);
    }
    if in_rect(grip_rect(w, h)) {
        return Some(Hit::Resize);
    }
    if let Some(m) = mini_button_at(x, y, w, h) {
        return Some(Hit::Mini(m));
    }
    // Right-edge scrollbar column (above the bottom bar).
    let (st, sb) = scroll_track(h);
    if (scroll_x(w) - 1.0..scroll_x(w) + SCROLL_W + 1.0).contains(&x) && (st..sb).contains(&y) {
        return Some(Hit::ScrollThumb);
    }
    if y < TITLEBAR_H {
        return Some(Hit::TitleBar);
    }
    let (lx, ly, lw, lh) = (LEFT_W, TITLEBAR_H, w - LEFT_W - RIGHT_W, list_h(h));
    if (lx..lx + lw).contains(&x) && (ly..ly + lh).contains(&y) {
        return Some(Hit::Row(((y - ly) / ROW_H) as usize));
    }
    None
}

/// The sprites composing the playlist window at size `(w, h)`. `open_menu` (and
/// the hovered item) draw the bottom-button flyout on top.
pub fn frame_sprites(
    ui: &Ui,
    w: f32,
    h: f32,
    open_menu: Option<PlButton>,
    menu_hover: Option<usize>,
) -> Vec<Sprite<'static>> {
    let mut out = Vec::new();
    let (lx, ly, lw, lh) = (LEFT_W, TITLEBAR_H, w - LEFT_W - RIGHT_W, list_h(h));

    // List background fill.
    out.push(Sprite::fill([lx, ly, lw, lh], ui.colors.normal_bg));

    chrome(&mut out, w, h);

    // Right-edge scrollbar thumb (position reflects the scroll offset).
    let handle = if ui.scrolling {
        "PLAYLIST_SCROLL_HANDLE_SELECTED"
    } else {
        "PLAYLIST_SCROLL_HANDLE"
    };
    push(
        &mut out,
        handle,
        scroll_x(w),
        scroll_thumb_y(h, ui.scroll, ui.titles.len()),
    );

    // Track rows: "N. title" left-aligned, duration right-aligned. Numbers are
    // zero-padded to the playlist's widest index ("01." with 10–99 tracks,
    // "001." with 100+) so the title column stays aligned.
    let adv = GLYPH_W;
    let num_w = ui.titles.len().max(1).to_string().len();
    for row in 0..visible_rows(h) {
        let idx = ui.scroll + row;
        let Some(title) = ui.titles.get(idx) else {
            break;
        };
        let y = ly + row as f32 * ROW_H;
        if ui.selected.get(idx).copied().unwrap_or(false) {
            out.push(Sprite::fill([lx, y, lw, ROW_H], ui.colors.selected_bg));
        }
        let tint = if ui.current == Some(idx) {
            ui.colors.current
        } else {
            ui.colors.normal
        };
        // Right-aligned duration (e.g. "3:45"); reserve its width from the title.
        let dur = ui.durations.get(idx).copied().flatten();
        let dur_str = dur.map(fmt_time_mins);
        let dur_w = dur_str.as_ref().map_or(0.0, |s| s.len() as f32 * adv + 4.0);
        let row_label = format!("{:0num_w$}. {title}", idx + 1);
        push_text(&mut out, &row_label, lx + 2.0, y, lw - 4.0 - dur_w, tint);
        if let Some(s) = dur_str {
            let dx = lx + lw - 2.0 - s.len() as f32 * adv;
            push_text(&mut out, &s, dx, y, dur_w, tint);
        }
    }

    // Total running time in the bottom-right corner box (local 7,10 in the
    // 150-wide bottom-right corner, drawn at x = w-150).
    if ui.total_secs > 0.0 {
        let total = fmt_time(ui.total_secs);
        push_text(
            &mut out,
            &total,
            w - 150.0 + 7.0,
            h - 28.0,
            60.0,
            ui.colors.normal,
        );
    }

    // Open flyout (3 stacked sub-buttons above the clicked menu button).
    if let Some(b) = open_menu {
        let bx = menu_btn_x(b, w);
        for i in 0..FLYOUT_LEN {
            let (normal, selected) = flyout_sprite(b, i);
            let name = if menu_hover == Some(i) {
                selected
            } else {
                normal
            };
            push(&mut out, name, bx, flyout_y(i, h));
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
    let advance = GLYPH_W;
    let max_chars = (max_w / advance) as usize;
    for (i, ch) in text.chars().take(max_chars).enumerate() {
        let (gx, gy, gw, gh) = skin::font::glyph(ch);
        out.push(Sprite {
            sheet: skin::font::SHEET,
            src: [gx as f32, gy as f32, gw as f32, gh as f32],
            dst: [x + i as f32 * advance, y, GLYPH_W, GLYPH_H],
            tint,
        });
    }
}

/// Push the tiled window chrome (active/selected variants) for size `(w, h)`.
fn chrome(out: &mut Vec<Sprite<'static>>, w: f32, h: f32) {
    let list_bottom = TITLEBAR_H + list_h(h);
    // Title bar: corners + tiled fill + centered title piece.
    tile_h(out, "PLAYLIST_TOP_TILE_SELECTED", 0.0, w, 0.0);
    push(out, "PLAYLIST_TOP_LEFT_SELECTED", 0.0, 0.0);
    push(out, "PLAYLIST_TITLE_BAR_SELECTED", (w - 100.0) / 2.0, 0.0);
    push(out, "PLAYLIST_TOP_RIGHT_CORNER_SELECTED", w - 25.0, 0.0);

    // Side edges.
    tile_v(out, "PLAYLIST_LEFT_TILE", 0.0, TITLEBAR_H, list_bottom);
    tile_v(
        out,
        "PLAYLIST_RIGHT_TILE",
        w - RIGHT_W,
        TITLEBAR_H,
        list_bottom,
    );

    // Bottom bar: fixed corners (125 + 150 = 275 at min width) with the bottom
    // tile filling the gap when the window is wider.
    let by = h - BOTTOM_H;
    push(out, "PLAYLIST_BOTTOM_LEFT_CORNER", 0.0, by);
    tile_h(out, "PLAYLIST_BOTTOM_TILE", 125.0, w - 150.0, by);
    push(out, "PLAYLIST_BOTTOM_RIGHT_CORNER", w - 150.0, by);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The bottom menu buttons, as measured in `PLEDIT.BMP` (base-2.91): each
    /// raised button is 22x18 and sits 8px into the 38px-tall bottom corner
    /// sprite. The hit boxes used to be 3-9px left of, and 8px below, the pixels
    /// the user sees, so clicks near MISC in particular went nowhere.
    #[test]
    fn menu_buttons_match_the_painted_pixels() {
        let (w, h) = (MIN_W, MIN_H);
        for (b, x0) in [
            (PlButton::Add, 14.0),
            (PlButton::Remove, 43.0),
            (PlButton::Select, 72.0),
            (PlButton::Misc, 101.0),
            (PlButton::List, w - 44.0),
        ] {
            let y0 = h - 30.0;
            for (x, y) in [
                (x0, y0),                             // top-left corner
                (x0 + FLY_W / 2.0, y0 + FLY_H / 2.0), // center
                (x0 + FLY_W - 1.0, y0 + FLY_H - 1.0), // bottom-right corner
            ] {
                assert_eq!(menu_button_at(x, y, w, h), Some(b), "({x}, {y})");
            }
            assert_ne!(menu_button_at(x0 - 1.0, y0, w, h), Some(b), "left of {b:?}");
            assert_eq!(menu_button_at(x0, y0 - 1.0, w, h), None, "above {b:?}");
            assert_eq!(menu_button_at(x0, y0 + FLY_H, w, h), None, "below {b:?}");
        }
    }

    /// A flyout stacks directly on top of its button, in the same column.
    #[test]
    fn flyout_sits_on_top_of_its_button() {
        let (w, h) = (MIN_W, 200.0);
        for b in MENU_BUTTONS {
            let x = menu_btn_x(b, w) + 1.0;
            // The bottom item's lower edge touches the button's top edge.
            assert_eq!(flyout_y(FLYOUT_LEN - 1, h) + FLY_H, menu_btn_y(h));
            for i in 0..FLYOUT_LEN {
                let y = flyout_y(i, h) + FLY_H / 2.0;
                assert_eq!(flyout_item_at(b, x, y, w, h), Some(i));
            }
            assert_eq!(flyout_item_at(b, x, menu_btn_y(h) + 1.0, w, h), None);
        }
    }
}
