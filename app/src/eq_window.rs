//! Equalizer-window layout: EQMAIN.BMP background, ON/close buttons, and the 11
//! vertical sliders (preamp + 10 bands), in classic Winamp EQ coordinates.
//!
//! Slider index 0 is the preamp; indices 1..=10 are the bands. Gains are in dB,
//! mapped onto a fixed ± [`GAIN_RANGE`] travel.

/// Title-bar height; clicks above this (off any control) start a window drag.
/// (The EQ window shares the main window's 275×116 canvas size.)
pub const TITLEBAR_H: f32 = 14.0;

/// Number of sliders (preamp + 10 bands).
pub const SLIDERS: usize = 11;
/// Gain extent in dB (top = +RANGE, bottom = -RANGE).
pub const GAIN_RANGE: f32 = 12.0;

const PREAMP_X: f32 = 21.0;
const BAND_X0: f32 = 78.0;
const BAND_DX: f32 = 18.0;
const TRACK_Y: f32 = 38.0;
const TRACK_TRAVEL: f32 = 50.0;
const THUMB_W: f32 = 11.0;
const THUMB_H: f32 = 11.0;

const ON: (f32, f32, f32, f32) = (14.0, 18.0, 26.0, 12.0);
const PRESETS: (f32, f32, f32, f32) = (217.0, 18.0, 44.0, 12.0);
const CLOSE: (f32, f32, f32, f32) = (264.0, 3.0, 9.0, 9.0);

/// What's under the cursor in the EQ window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    On,
    Presets,
    Close,
    /// Slider index (0 = preamp, 1..=10 = bands).
    Slider(usize),
}

/// The classic Winamp 10-band EQ presets (band gains in dB, low→high). Applied
/// values are clamped to ±[`GAIN_RANGE`]. Bands: 60, 170, 310, 600, 1k, 3k, 6k,
/// 12k, 14k, 16k Hz.
pub const PRESET_TABLE: &[(&str, [f32; 10])] = &[
    ("Flat", [0.0; 10]),
    (
        "Classical",
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -7.0, -7.0, -7.0, -9.0],
    ),
    ("Club", [0.0, 0.0, 8.0, 6.0, 6.0, 6.0, 3.0, 0.0, 0.0, 0.0]),
    (
        "Dance",
        [9.0, 7.0, 2.0, 0.0, 0.0, -6.0, -7.0, -7.0, 0.0, 0.0],
    ),
    (
        "Full Bass",
        [-8.0, 9.0, 9.0, 5.0, 1.0, -4.0, -8.0, -10.0, -11.0, -11.0],
    ),
    (
        "Full Bass & Treble",
        [7.0, 5.0, 0.0, -7.0, -5.0, 1.0, 8.0, 11.0, 11.0, 12.0],
    ),
    (
        "Full Treble",
        [-9.0, -9.0, -9.0, -4.0, 2.0, 11.0, 12.0, 12.0, 12.0, 12.0],
    ),
    (
        "Headphones",
        [4.0, 11.0, 5.0, -3.0, -2.0, 1.0, 5.0, 9.0, 12.0, 12.0],
    ),
    (
        "Large Hall",
        [10.0, 10.0, 5.0, 5.0, 0.0, -4.0, -4.0, -4.0, 0.0, 0.0],
    ),
    ("Live", [-5.0, 0.0, 4.0, 5.0, 6.0, 6.0, 5.0, 3.0, 3.0, 3.0]),
    ("Party", [7.0, 7.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 7.0, 7.0]),
    (
        "Pop",
        [-1.0, 4.0, 7.0, 8.0, 5.0, 0.0, -2.0, -2.0, -1.0, -1.0],
    ),
    (
        "Reggae",
        [0.0, 0.0, 0.0, -5.0, 0.0, 6.0, 6.0, 0.0, 0.0, 0.0],
    ),
    (
        "Rock",
        [8.0, 4.0, -5.0, -8.0, -3.0, 4.0, 8.0, 11.0, 11.0, 11.0],
    ),
    (
        "Ska",
        [-2.0, -4.0, -4.0, 0.0, 4.0, 5.0, 8.0, 9.0, 11.0, 9.0],
    ),
    (
        "Soft",
        [4.0, 1.0, 0.0, -2.0, 0.0, 4.0, 8.0, 9.0, 11.0, 12.0],
    ),
    (
        "Soft Rock",
        [4.0, 4.0, 2.0, 0.0, -4.0, -5.0, -3.0, 0.0, 4.0, 8.0],
    ),
    (
        "Techno",
        [8.0, 5.0, 0.0, -5.0, -4.0, 0.0, 8.0, 10.0, 11.0, 10.0],
    ),
];

/// Per-frame EQ-window render state.
#[derive(Debug, Clone, Copy)]
pub struct Ui {
    pub enabled: bool,
    pub preamp_db: f32,
    pub gains_db: [f32; 10],
    /// Slider currently being dragged (drawn with the selected thumb).
    pub dragging: Option<usize>,
    /// Whether the presets dropdown is open (draws the button selected).
    pub presets_open: bool,
}

/// X position of slider `i`'s thumb.
fn slider_x(i: usize) -> f32 {
    if i == 0 {
        PREAMP_X
    } else {
        BAND_X0 + (i - 1) as f32 * BAND_DX
    }
}

/// Gain (dB) of slider `i` in the given UI state.
fn slider_gain(ui: &Ui, i: usize) -> f32 {
    if i == 0 {
        ui.preamp_db
    } else {
        ui.gains_db[i - 1]
    }
}

fn in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

/// What (if anything) is under the given canvas-space point.
pub fn hit_test(x: f32, y: f32) -> Option<Hit> {
    if in_rect(x, y, CLOSE) {
        return Some(Hit::Close);
    }
    if in_rect(x, y, ON) {
        return Some(Hit::On);
    }
    if in_rect(x, y, PRESETS) {
        return Some(Hit::Presets);
    }
    for i in 0..SLIDERS {
        let sx = slider_x(i);
        if in_rect(x, y, (sx, TRACK_Y, THUMB_W, TRACK_TRAVEL + THUMB_H)) {
            return Some(Hit::Slider(i));
        }
    }
    None
}

/// Map a cursor y (over a slider) to a gain in dB, centering the thumb on the cursor.
pub fn gain_from_y(y: f32) -> f32 {
    let thumb_top = y - THUMB_H / 2.0;
    let f = ((thumb_top - TRACK_Y) / TRACK_TRAVEL).clamp(0.0, 1.0);
    GAIN_RANGE - f * 2.0 * GAIN_RANGE
}

/// The sprites composing the EQ window for the current state.
pub fn frame_sprites(ui: &Ui) -> Vec<render::Sprite<'static>> {
    let mut out = Vec::with_capacity(SLIDERS + 4);

    push(&mut out, "EQ_WINDOW_BACKGROUND", 0.0, 0.0);
    push(&mut out, "EQ_TITLE_BAR_SELECTED", 0.0, 0.0);

    let on_sprite = if ui.enabled {
        "EQ_ON_BUTTON_SELECTED"
    } else {
        "EQ_ON_BUTTON"
    };
    push(&mut out, on_sprite, ON.0, ON.1);
    let presets_sprite = if ui.presets_open {
        "EQ_PRESETS_BUTTON_SELECTED"
    } else {
        "EQ_PRESETS_BUTTON"
    };
    push(&mut out, presets_sprite, PRESETS.0, PRESETS.1);
    push(&mut out, "EQ_CLOSE_BUTTON", CLOSE.0, CLOSE.1);

    for i in 0..SLIDERS {
        let db = slider_gain(ui, i).clamp(-GAIN_RANGE, GAIN_RANGE);
        let f = (GAIN_RANGE - db) / (2.0 * GAIN_RANGE);
        let thumb = if ui.dragging == Some(i) {
            "EQ_SLIDER_THUMB_SELECTED"
        } else {
            "EQ_SLIDER_THUMB"
        };
        push(&mut out, thumb, slider_x(i), TRACK_Y + f * TRACK_TRAVEL);
    }
    out
}

fn push(out: &mut Vec<render::Sprite<'static>>, name: &str, x: f32, y: f32) {
    if let Some((file, s)) = skin::find_sprite(name) {
        out.push(render::Sprite::new(
            file,
            [s.x as f32, s.y as f32, s.width as f32, s.height as f32],
            [x, y, s.width as f32, s.height as f32],
        ));
    }
}
