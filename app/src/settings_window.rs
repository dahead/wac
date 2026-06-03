//! A plain (non-skinned) settings panel, in the spirit of Winamp's Preferences.
//!
//! Unlike the other windows this one is *not* drawn from skin sprites: it's a
//! dark panel with bitmap-font rows of "LABEL .... VALUE". Clicking a row
//! toggles/cycles its setting (the volume row splits into − / + halves).

use render::Sprite;

/// Panel size in skin pixels.
pub const W: f32 = 248.0;
const TITLE_H: f32 = 16.0;
const ROW_H: f32 = 14.0;
const PAD_X: f32 = 6.0;
/// Left edge of the value column.
const VALUE_X: f32 = 132.0;

const BG: [f32; 4] = [0.08, 0.09, 0.13, 1.0];
const TITLE_BG: [f32; 4] = [0.16, 0.17, 0.24, 1.0];
const ROW_ALT: [f32; 4] = [0.11, 0.12, 0.17, 1.0];
const TEXT: [f32; 4] = [0.90, 0.91, 0.96, 1.0];
const VALUE: [f32; 4] = [0.45, 0.85, 0.45, 1.0];
const CLOSE_BG: [f32; 4] = [0.55, 0.18, 0.18, 1.0];

/// The settings rows, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Volume,
    Eq,
    ReplayGain,
    Shuffle,
    Repeat,
    Viz,
    TimeMode,
    DoubleSize,
    Skin,
    Dsp,
}

const ROWS: [Setting; 10] = [
    Setting::Volume,
    Setting::Eq,
    Setting::ReplayGain,
    Setting::Shuffle,
    Setting::Repeat,
    Setting::Viz,
    Setting::TimeMode,
    Setting::DoubleSize,
    Setting::Skin,
    Setting::Dsp,
];

/// Total panel height (title + all rows).
pub const H: f32 = TITLE_H + ROWS.len() as f32 * ROW_H + 4.0;

/// What a click on the panel does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    VolumeDown,
    VolumeUp,
    ToggleEq,
    ToggleReplayGain,
    ToggleShuffle,
    ToggleRepeat,
    CycleViz,
    ToggleTime,
    ToggleDoubleSize,
    CycleSkin,
    OpenDsp,
    Close,
}

/// Current values to display.
#[derive(Debug, Clone, Copy)]
pub struct Ui<'a> {
    pub volume: f32,
    pub eq_on: bool,
    pub replaygain: bool,
    pub shuffle: bool,
    pub repeat: bool,
    /// Visualizer mode label ("SPECTRUM" / "SCOPE" / "OFF").
    pub viz: &'a str,
    /// Time display mode (remaining vs elapsed).
    pub remaining: bool,
    /// Double-size (2×) window mode.
    pub double_size: bool,
    /// Current skin name.
    pub skin: &'a str,
}

fn close_rect() -> (f32, f32, f32, f32) {
    (W - 13.0, 3.0, 10.0, 10.0)
}

fn row_y(i: usize) -> f32 {
    TITLE_H + 2.0 + i as f32 * ROW_H
}

fn in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

/// What (if anything) a click at `(x, y)` triggers.
pub fn hit_test(x: f32, y: f32) -> Option<Action> {
    if in_rect(x, y, close_rect()) {
        return Some(Action::Close);
    }
    if y < TITLE_H {
        return None; // title bar (drag handled by caller)
    }
    let row = ((y - (TITLE_H + 2.0)) / ROW_H).floor();
    if row < 0.0 {
        return None;
    }
    let i = row as usize;
    let setting = *ROWS.get(i)?;
    Some(match setting {
        // Volume splits the value column into a − (left) and + (right) half.
        Setting::Volume => {
            let mid = (VALUE_X + (W - PAD_X)) / 2.0;
            if x < mid {
                Action::VolumeDown
            } else {
                Action::VolumeUp
            }
        }
        Setting::Eq => Action::ToggleEq,
        Setting::ReplayGain => Action::ToggleReplayGain,
        Setting::Shuffle => Action::ToggleShuffle,
        Setting::Repeat => Action::ToggleRepeat,
        Setting::Viz => Action::CycleViz,
        Setting::TimeMode => Action::ToggleTime,
        Setting::DoubleSize => Action::ToggleDoubleSize,
        Setting::Skin => Action::CycleSkin,
        Setting::Dsp => Action::OpenDsp,
    })
}

/// Label and value strings for a row, given the UI state.
fn row_text(s: Setting, ui: &Ui) -> (&'static str, String) {
    let on = |b: bool| {
        if b {
            "ON".to_string()
        } else {
            "OFF".to_string()
        }
    };
    match s {
        Setting::Volume => (
            "VOLUME",
            format!(
                "-   {}%   +",
                (ui.volume.clamp(0.0, 1.0) * 100.0).round() as u32
            ),
        ),
        Setting::Eq => ("EQUALIZER", on(ui.eq_on)),
        Setting::ReplayGain => ("REPLAY GAIN", on(ui.replaygain)),
        Setting::Shuffle => ("SHUFFLE", on(ui.shuffle)),
        Setting::Repeat => ("REPEAT", on(ui.repeat)),
        Setting::Viz => ("VISUALIZER", ui.viz.to_string()),
        Setting::TimeMode => (
            "TIME DISPLAY",
            if ui.remaining { "REMAINING" } else { "ELAPSED" }.to_string(),
        ),
        Setting::DoubleSize => ("DOUBLE SIZE", on(ui.double_size)),
        Setting::Skin => ("SKIN", ui.skin.to_string()),
        Setting::Dsp => ("DSP PLUGINS", "OPEN".to_string()),
    }
}

/// The sprites composing the settings panel.
pub fn frame_sprites(ui: &Ui) -> Vec<Sprite<'static>> {
    let mut out = vec![Sprite::fill([0.0, 0.0, W, H], BG)];

    // Title bar + close button.
    out.push(Sprite::fill([0.0, 0.0, W, TITLE_H], TITLE_BG));
    push_text(&mut out, "WAC SETTINGS", PAD_X, 5.0, TEXT);
    let c = close_rect();
    out.push(Sprite::fill([c.0, c.1, c.2, c.3], CLOSE_BG));
    push_text(&mut out, "X", c.0 + 3.0, c.1 + 2.0, TEXT);

    // Rows: alternating background, label left, value right.
    for (i, &s) in ROWS.iter().enumerate() {
        let y = row_y(i);
        if i % 2 == 1 {
            out.push(Sprite::fill([0.0, y - 2.0, W, ROW_H], ROW_ALT));
        }
        let (label, value) = row_text(s, ui);
        push_text(&mut out, label, PAD_X, y + 2.0, TEXT);
        push_text(&mut out, &value, VALUE_X, y + 2.0, VALUE);
    }
    out
}

fn push_text(out: &mut Vec<Sprite<'static>>, text: &str, x: f32, y: f32, tint: [f32; 4]) {
    let adv = skin::font::CHAR_W as f32;
    for (i, ch) in text.chars().enumerate() {
        let (gx, gy, gw, gh) = skin::font::glyph(ch);
        out.push(Sprite {
            sheet: skin::font::SHEET,
            src: [gx as f32, gy as f32, gw as f32, gh as f32],
            dst: [x + i as f32 * adv, y, gw as f32, gh as f32],
            tint,
        });
    }
}
