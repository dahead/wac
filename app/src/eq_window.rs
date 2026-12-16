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
const AUTO: (f32, f32, f32, f32) = (40.0, 18.0, 32.0, 12.0);
const PRESETS: (f32, f32, f32, f32) = (217.0, 18.0, 44.0, 12.0);
const CLOSE: (f32, f32, f32, f32) = (264.0, 3.0, 9.0, 9.0);

/// The response-curve graph area (classic Winamp: 113×19 at (86, 17)), between
/// the title-bar buttons and the slider row.
const GRAPH: (f32, f32, f32, f32) = (86.0, 17.0, 113.0, 19.0);

/// What's under the cursor in the EQ window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    On,
    Auto,
    Presets,
    Close,
    /// Toggle shade (collapsed) mode — the restore button in the shade bar.
    Shade,
    /// Slider index (0 = preamp, 1..=10 = bands).
    Slider(usize),
    /// Shade-bar mini volume slider.
    ShadeVolume,
    /// Shade-bar mini balance slider.
    ShadeBalance,
    /// The response-curve graph: click/drag draws the band gains freehand.
    Graph,
}

/// Window height when the EQ is shaded (collapsed to its title bar).
pub const SHADE_H: f32 = 14.0;
const SHADE_RESTORE: (f32, f32, f32, f32) = (254.0, 3.0, 9.0, 9.0);
const SHADE_CLOSE: (f32, f32, f32, f32) = (264.0, 3.0, 9.0, 9.0);

/// EQ shade-bar mini volume + balance sliders (classic Winamp / Webamp
/// `#equalizer-volume` and `#equalizer-balance`). The grooves are drawn into
/// the shade background bitmap; we draw a 3px thumb and register a slightly
/// taller click region for easy grabbing.
const SHADE_VOL: (f32, f32, f32, f32) = (61.0, 3.0, 97.0, 9.0);
const SHADE_BAL: (f32, f32, f32, f32) = (164.0, 3.0, 43.0, 9.0);
const SHADE_THUMB_W: f32 = 3.0;
const SHADE_THUMB_Y: f32 = 4.0;

/// Map a cursor x to a volume in [0, 1] on the shade volume slider.
pub fn shade_volume_from_x(x: f32) -> f32 {
    ((x - SHADE_VOL.0) / (SHADE_VOL.2 - SHADE_THUMB_W)).clamp(0.0, 1.0)
}

/// Map a cursor x to a balance in [-1, 1] on the shade balance slider.
pub fn shade_balance_from_x(x: f32) -> f32 {
    let f = ((x - SHADE_BAL.0) / (SHADE_BAL.2 - SHADE_THUMB_W)).clamp(0.0, 1.0);
    f * 2.0 - 1.0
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
    /// Auto-load a preset per track (clutter `AUTO`); lights the button.
    pub auto: bool,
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
    if in_rect(x, y, AUTO) {
        return Some(Hit::Auto);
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
    if in_rect(x, y, GRAPH) {
        return Some(Hit::Graph);
    }
    None
}

/// Sprites for the shaded (collapsed) EQ window: the shade background (which
/// includes the volume/balance grooves), the two mini-slider thumbs at the
/// current `volume` (0..1) and `balance` (-1..1), and the restore/close buttons.
pub fn shade_sprites(volume: f32, balance: f32) -> Vec<render::Sprite<'static>> {
    let mut out = Vec::new();
    push(&mut out, "EQ_SHADE_BACKGROUND_SELECTED", 0.0, 0.0);

    // Volume thumb: LEFT/CENTER/RIGHT variant at the extremes, else centered.
    let v = volume.clamp(0.0, 1.0);
    let vx = SHADE_VOL.0 + v * (SHADE_VOL.2 - SHADE_THUMB_W);
    let vthumb = if v <= 0.0 {
        "EQ_SHADE_VOLUME_SLIDER_LEFT"
    } else if v >= 1.0 {
        "EQ_SHADE_VOLUME_SLIDER_RIGHT"
    } else {
        "EQ_SHADE_VOLUME_SLIDER_CENTER"
    };
    push(&mut out, vthumb, vx, SHADE_THUMB_Y);

    // Balance thumb (centered groove; thumb at the balance fraction).
    let bf = ((balance.clamp(-1.0, 1.0)) + 1.0) / 2.0;
    let bx = SHADE_BAL.0 + bf * (SHADE_BAL.2 - SHADE_THUMB_W);
    let bthumb = if bf <= 0.0 {
        "EQ_SHADE_BALANCE_SLIDER_LEFT"
    } else if bf >= 1.0 {
        "EQ_SHADE_BALANCE_SLIDER_RIGHT"
    } else {
        "EQ_SHADE_BALANCE_SLIDER_CENTER"
    };
    push(&mut out, bthumb, bx, SHADE_THUMB_Y);

    push(
        &mut out,
        "EQ_MAXIMIZE_BUTTON_ACTIVE",
        SHADE_RESTORE.0,
        SHADE_RESTORE.1,
    );
    push(&mut out, "EQ_CLOSE_BUTTON", SHADE_CLOSE.0, SHADE_CLOSE.1);
    out
}

/// Hit-test the shaded EQ title bar. `None` means a title-bar drag.
pub fn shade_hit_test(x: f32, y: f32) -> Option<Hit> {
    if in_rect(x, y, SHADE_CLOSE) {
        Some(Hit::Close)
    } else if in_rect(x, y, SHADE_RESTORE) {
        Some(Hit::Shade)
    } else if in_rect(x, y, SHADE_VOL) {
        Some(Hit::ShadeVolume)
    } else if in_rect(x, y, SHADE_BAL) {
        Some(Hit::ShadeBalance)
    } else {
        None
    }
}

/// Map a cursor y (over a slider) to a gain in dB, centering the thumb on the cursor.
pub fn gain_from_y(y: f32) -> f32 {
    let thumb_top = y - THUMB_H / 2.0;
    let f = ((thumb_top - TRACK_Y) / TRACK_TRAVEL).clamp(0.0, 1.0);
    GAIN_RANGE - f * 2.0 * GAIN_RANGE
}

/// How far one wheel notch moves an EQ slider, in dB.
pub const GAIN_STEP_DB: f32 = 1.0;

/// The gain after moving a slider by `steps` [`GAIN_STEP_DB`]s (positive =
/// boost), kept within ±[`GAIN_RANGE`].
pub fn nudge_gain(db: f32, steps: f32) -> f32 {
    (db + steps * GAIN_STEP_DB).clamp(-GAIN_RANGE, GAIN_RANGE)
}

/// Map a cursor x over the response graph to a band index (0..=9). The 113px
/// graph is split into 10 equal columns, one per band.
pub fn graph_band_from_x(x: f32) -> usize {
    let f = ((x - GRAPH.0) / GRAPH.2).clamp(0.0, 0.999);
    (f * 10.0) as usize
}

/// Map a cursor y over the response graph to a gain in dB (top = +RANGE,
/// bottom = -RANGE).
pub fn graph_gain_from_y(y: f32) -> f32 {
    let f = ((y - GRAPH.1) / GRAPH.3).clamp(0.0, 1.0);
    GAIN_RANGE - f * 2.0 * GAIN_RANGE
}

/// The sprites composing the EQ window for the current state.
///
/// `graph_colors` is the skin's top→bottom line gradient
/// ([`skin::Skin::eq_graph_colors`]); an empty slice falls back to a flat green.
pub fn frame_sprites(ui: &Ui, graph_colors: &[[f32; 4]]) -> Vec<render::Sprite<'static>> {
    let mut out = Vec::with_capacity(SLIDERS + GRAPH.2 as usize + 8);

    push(&mut out, "EQ_WINDOW_BACKGROUND", 0.0, 0.0);
    push(&mut out, "EQ_TITLE_BAR_SELECTED", 0.0, 0.0);

    push_graph(&mut out, ui, graph_colors);

    let on_sprite = if ui.enabled {
        "EQ_ON_BUTTON_SELECTED"
    } else {
        "EQ_ON_BUTTON"
    };
    push(&mut out, on_sprite, ON.0, ON.1);
    let auto_sprite = if ui.auto {
        "EQ_AUTO_BUTTON_SELECTED"
    } else {
        "EQ_AUTO_BUTTON"
    };
    push(&mut out, auto_sprite, AUTO.0, AUTO.1);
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
        push_slider_well(&mut out, i, f);
        let thumb = if ui.dragging == Some(i) {
            "EQ_SLIDER_THUMB_SELECTED"
        } else {
            "EQ_SLIDER_THUMB"
        };
        push(&mut out, thumb, slider_x(i), TRACK_Y + f * TRACK_TRAVEL);
    }
    out
}

/// Draw slider `i`'s track well behind its thumb.
///
/// The skin's `EQ_SLIDER_BACKGROUND` sheet holds 28 well frames (14 columns × 2
/// rows, each 15×63 with a 65-px vertical stride) that show the colored spline
/// line at successive heights. The frame is picked from the slider position `f`
/// (0 = top/+12 dB, 1 = bottom/−12 dB) so the line meets the thumb — matching
/// Winamp, where every band (and the preamp) sits in such a well. Without this
/// the thumbs float on the bare background.
fn push_slider_well(out: &mut Vec<render::Sprite<'static>>, i: usize, f: f32) {
    let Some((file, bg)) = skin::find_sprite("EQ_SLIDER_BACKGROUND") else {
        return;
    };
    const TILE_W: f32 = 15.0;
    const TILE_H: f32 = 63.0;
    const STRIDE_Y: f32 = 65.0;
    // Frame 0 is bottom (−12 dB), 27 is top (+12 dB); laid out 14 per row.
    let num = (((1.0 - f) * 27.0).round() as i32).clamp(0, 27);
    let sx = bg.x as f32 + (num % 14) as f32 * TILE_W;
    let sy = bg.y as f32 + (num / 14) as f32 * STRIDE_Y;
    out.push(render::Sprite::new(
        file,
        [sx, sy, TILE_W, TILE_H],
        [slider_x(i), TRACK_Y, TILE_W, TILE_H],
    ));
}

/// Draw the EQ response curve (and preamp line) into the graph area.
///
/// The 10 band gains are linearly interpolated across the graph's width and
/// mapped to vertical rows (top = +[`GAIN_RANGE`], bottom = −[`GAIN_RANGE`]).
/// Each column is colored by its row from `colors` (Winamp's gradient), and
/// consecutive columns are joined vertically so the line stays continuous.
fn push_graph(out: &mut Vec<render::Sprite<'static>>, ui: &Ui, colors: &[[f32; 4]]) {
    let (gx, gy, gw, gh) = GRAPH;
    let cols = gw as usize;
    let rows = gh as i32;
    let color_at = |row: i32| -> [f32; 4] {
        if colors.is_empty() {
            return [0.0, 0.8, 0.2, 1.0]; // flat green fallback
        }
        let idx = (row.clamp(0, rows - 1) as usize) * colors.len() / rows.max(1) as usize;
        colors[idx.min(colors.len() - 1)]
    };
    // Map a column [0, cols) to an interpolated band gain (dB).
    let gain_at = |col: usize| -> f32 {
        let t = if cols > 1 {
            col as f32 / (cols - 1) as f32
        } else {
            0.0
        };
        let pos = t * (BANDS_LAST as f32);
        let i = pos.floor() as usize;
        let frac = pos - i as f32;
        let a = ui.gains_db[i.min(BANDS_LAST)];
        let b = ui.gains_db[(i + 1).min(BANDS_LAST)];
        a + (b - a) * frac
    };
    let row_for = |db: f32| -> i32 {
        let f = ((GAIN_RANGE - db) / (2.0 * GAIN_RANGE)).clamp(0.0, 1.0);
        (f * (rows - 1) as f32).round() as i32
    };

    // Preamp reference line across the graph (skin sprite if present).
    let preamp_row = row_for(ui.preamp_db);
    if skin::find_sprite("EQ_PREAMP_LINE").is_some() {
        push(out, "EQ_PREAMP_LINE", gx, gy + preamp_row as f32);
    }

    let mut prev: Option<i32> = None;
    for col in 0..cols {
        let row = row_for(gain_at(col));
        let (lo, hi) = match prev {
            Some(p) => (p.min(row), p.max(row)),
            None => (row, row),
        };
        for r in lo..=hi {
            out.push(render::Sprite::fill(
                [gx + col as f32, gy + r as f32, 1.0, 1.0],
                color_at(r),
            ));
        }
        prev = Some(row);
    }
}

/// Index of the last EQ band (the gain arrays are `[f32; 10]`).
const BANDS_LAST: usize = 9;

fn push(out: &mut Vec<render::Sprite<'static>>, name: &str, x: f32, y: f32) {
    if let Some((file, s)) = skin::find_sprite(name) {
        out.push(render::Sprite::new(
            file,
            [s.x as f32, s.y as f32, s.width as f32, s.height as f32],
            [x, y, s.width as f32, s.height as f32],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_nudge_steps_and_stays_in_range() {
        assert!((nudge_gain(0.0, 1.0) - GAIN_STEP_DB).abs() < 1e-6);
        assert!((nudge_gain(3.0, -0.5) - 2.5).abs() < 1e-6);
        assert_eq!(nudge_gain(GAIN_RANGE - 0.5, 1.0), GAIN_RANGE);
        assert_eq!(nudge_gain(-GAIN_RANGE, -1.0), -GAIN_RANGE);
    }

    #[test]
    fn graph_x_maps_across_the_ten_bands() {
        assert_eq!(graph_band_from_x(GRAPH.0), 0);
        assert_eq!(graph_band_from_x(GRAPH.0 + GRAPH.2 - 0.1), 9);
        assert_eq!(graph_band_from_x(GRAPH.0 - 50.0), 0); // clamps left
        assert_eq!(graph_band_from_x(GRAPH.0 + GRAPH.2 + 50.0), 9); // clamps right
        // Middle of the graph lands on a middle band.
        let mid = graph_band_from_x(GRAPH.0 + GRAPH.2 / 2.0);
        assert!((4..=5).contains(&mid));
    }

    #[test]
    fn graph_y_maps_top_to_max_bottom_to_min() {
        assert!((graph_gain_from_y(GRAPH.1) - GAIN_RANGE).abs() < 1e-3);
        assert!((graph_gain_from_y(GRAPH.1 + GRAPH.3) + GAIN_RANGE).abs() < 1e-3);
        assert!(graph_gain_from_y(GRAPH.1 + GRAPH.3 / 2.0).abs() < 1e-3);
    }
}
