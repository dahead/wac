//! Main-window layout: which sprites compose the window and where the clickable
//! buttons sit, in classic Winamp 2.x coordinates (skin pixel space, 275×116).
//!
//! Sprite *source* rects come from the skin's tables (`skin::find_sprite`); the
//! *destination* positions here are the fixed main-window layout.

/// Logical skin-space canvas dimensions of the main window.
pub const CANVAS_W: f32 = 275.0;
pub const CANVAS_H: f32 = 116.0;
/// Title-bar height; clicks above this (off any button) start a window drag.
pub const TITLEBAR_H: f32 = 14.0;

/// A user action emitted when a button is clicked. Wired to audio in later phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Previous,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
    Options,
    Minimize,
    Shade,
    Close,
}

struct ButtonDef {
    action: Action,
    x: f32,
    y: f32,
    /// Sprite shown normally and when pressed.
    normal: &'static str,
    active: &'static str,
}

/// The clickable buttons. Sizes are taken from each sprite's source rect.
const BUTTONS: &[ButtonDef] = &[
    // Transport row (CBUTTONS), y = 88.
    ButtonDef {
        action: Action::Previous,
        x: 16.0,
        y: 88.0,
        normal: "MAIN_PREVIOUS_BUTTON",
        active: "MAIN_PREVIOUS_BUTTON_ACTIVE",
    },
    ButtonDef {
        action: Action::Play,
        x: 39.0,
        y: 88.0,
        normal: "MAIN_PLAY_BUTTON",
        active: "MAIN_PLAY_BUTTON_ACTIVE",
    },
    ButtonDef {
        action: Action::Pause,
        x: 62.0,
        y: 88.0,
        normal: "MAIN_PAUSE_BUTTON",
        active: "MAIN_PAUSE_BUTTON_ACTIVE",
    },
    ButtonDef {
        action: Action::Stop,
        x: 85.0,
        y: 88.0,
        normal: "MAIN_STOP_BUTTON",
        active: "MAIN_STOP_BUTTON_ACTIVE",
    },
    ButtonDef {
        action: Action::Next,
        x: 108.0,
        y: 88.0,
        normal: "MAIN_NEXT_BUTTON",
        active: "MAIN_NEXT_BUTTON_ACTIVE",
    },
    ButtonDef {
        action: Action::Eject,
        x: 136.0,
        y: 89.0,
        normal: "MAIN_EJECT_BUTTON",
        active: "MAIN_EJECT_BUTTON_ACTIVE",
    },
    // Title-bar buttons, y = 3.
    ButtonDef {
        action: Action::Options,
        x: 6.0,
        y: 3.0,
        normal: "MAIN_OPTIONS_BUTTON",
        active: "MAIN_OPTIONS_BUTTON_DEPRESSED",
    },
    ButtonDef {
        action: Action::Minimize,
        x: 244.0,
        y: 3.0,
        normal: "MAIN_MINIMIZE_BUTTON",
        active: "MAIN_MINIMIZE_BUTTON_DEPRESSED",
    },
    ButtonDef {
        action: Action::Shade,
        x: 254.0,
        y: 3.0,
        normal: "MAIN_SHADE_BUTTON",
        active: "MAIN_SHADE_BUTTON_DEPRESSED",
    },
    ButtonDef {
        action: Action::Close,
        x: 264.0,
        y: 3.0,
        normal: "MAIN_CLOSE_BUTTON",
        active: "MAIN_CLOSE_BUTTON_DEPRESSED",
    },
];

// --- Sliders (volume + position), in classic Winamp main-window coordinates ---

/// Volume slider track (the colored level background is 28 stacked 15px frames).
pub const VOLUME_X: f32 = 107.0;
pub const VOLUME_Y: f32 = 57.0;
pub const VOLUME_W: f32 = 68.0;
const VOLUME_FRAME_H: f32 = 15.0;
const VOLUME_FRAMES: f32 = 28.0;
const VOLUME_THUMB_W: f32 = 14.0;

/// Position bar track.
pub const POSBAR_X: f32 = 16.0;
pub const POSBAR_Y: f32 = 72.0;
pub const POSBAR_W: f32 = 248.0;
const POSBAR_H: f32 = 10.0;
const POSBAR_THUMB_W: f32 = 29.0;

/// Visualizer area (the classic Winamp analyzer/scope window).
pub const VIS_X: f32 = 24.0;
pub const VIS_Y: f32 = 43.0;
pub const VIS_W: f32 = 76.0;
pub const VIS_H: f32 = 16.0;
/// Number of spectrum-analyzer bars.
pub const VIS_BARS: usize = 19;

/// What's under the cursor: a button, a slider track, or the visualizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Button(Action),
    Volume,
    Position,
    Visualizer,
}

/// Visualizer display mode (clicking the vis area cycles through these).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VizMode {
    #[default]
    Spectrum,
    Scope,
    Off,
}

impl VizMode {
    /// Next mode in the cycle.
    pub fn next(self) -> Self {
        match self {
            VizMode::Spectrum => VizMode::Scope,
            VizMode::Scope => VizMode::Off,
            VizMode::Off => VizMode::Spectrum,
        }
    }
}

/// Per-frame UI state used to compose the window.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ui {
    /// Button currently held down (drawn depressed).
    pub pressed: Option<Action>,
    /// Output volume in `[0, 1]`.
    pub volume: f32,
    /// Play position fraction in `[0, 1]`.
    pub position: f32,
    /// Whether a track is loaded (gates the position thumb).
    pub has_track: bool,
    pub dragging_volume: bool,
    pub dragging_position: bool,
}

fn in_rect(x: f32, y: f32, rx: f32, ry: f32, rw: f32, rh: f32) -> bool {
    x >= rx && x < rx + rw && y >= ry && y < ry + rh
}

/// What (if anything) is under the given canvas-space point.
pub fn hit_test(x: f32, y: f32) -> Option<Hit> {
    if let Some(b) = BUTTONS.iter().find(|b| {
        skin::find_sprite(b.normal)
            .map(|(_, s)| in_rect(x, y, b.x, b.y, s.width as f32, s.height as f32))
            .unwrap_or(false)
    }) {
        return Some(Hit::Button(b.action));
    }
    if in_rect(x, y, VOLUME_X, VOLUME_Y, VOLUME_W, VOLUME_FRAME_H) {
        return Some(Hit::Volume);
    }
    if in_rect(x, y, POSBAR_X, POSBAR_Y, POSBAR_W, POSBAR_H) {
        return Some(Hit::Position);
    }
    if in_rect(x, y, VIS_X, VIS_Y, VIS_W, VIS_H) {
        return Some(Hit::Visualizer);
    }
    None
}

/// Map a cursor x to a volume value in `[0, 1]`.
pub fn volume_from_x(x: f32) -> f32 {
    ((x - VOLUME_X) / VOLUME_W).clamp(0.0, 1.0)
}

/// Map a cursor x to a position fraction in `[0, 1]`.
pub fn position_from_x(x: f32) -> f32 {
    ((x - POSBAR_X) / POSBAR_W).clamp(0.0, 1.0)
}

/// The sprites composing the current frame.
pub fn frame_sprites(ui: &Ui) -> Vec<render::Sprite<'static>> {
    let mut out = Vec::with_capacity(BUTTONS.len() + 6);

    push_sprite(&mut out, "MAIN_WINDOW_BACKGROUND", 0.0, 0.0);
    push_sprite(&mut out, "MAIN_TITLE_BAR_SELECTED", 0.0, 0.0);

    // Volume: pick the level frame from the stacked background, then the thumb.
    let frame = (ui.volume.clamp(0.0, 1.0) * (VOLUME_FRAMES - 1.0)).round();
    if let Some((file, base)) = skin::find_sprite("MAIN_VOLUME_BACKGROUND") {
        out.push(render::Sprite::new(
            file,
            [
                base.x as f32,
                base.y as f32 + frame * VOLUME_FRAME_H,
                VOLUME_W,
                VOLUME_FRAME_H,
            ],
            [VOLUME_X, VOLUME_Y, VOLUME_W, VOLUME_FRAME_H],
        ));
    }
    let vthumb = if ui.dragging_volume {
        "MAIN_VOLUME_THUMB_SELECTED"
    } else {
        "MAIN_VOLUME_THUMB"
    };
    let vx = VOLUME_X + ui.volume.clamp(0.0, 1.0) * (VOLUME_W - VOLUME_THUMB_W);
    push_sprite(&mut out, vthumb, vx, VOLUME_Y + 1.0);

    // Position bar background + thumb.
    push_sprite(
        &mut out,
        "MAIN_POSITION_SLIDER_BACKGROUND",
        POSBAR_X,
        POSBAR_Y,
    );
    if ui.has_track {
        let pthumb = if ui.dragging_position {
            "MAIN_POSITION_SLIDER_THUMB_SELECTED"
        } else {
            "MAIN_POSITION_SLIDER_THUMB"
        };
        let px = POSBAR_X + ui.position.clamp(0.0, 1.0) * (POSBAR_W - POSBAR_THUMB_W);
        push_sprite(&mut out, pthumb, px, POSBAR_Y);
    }

    for b in BUTTONS {
        let name = if ui.pressed == Some(b.action) {
            b.active
        } else {
            b.normal
        };
        push_sprite(&mut out, name, b.x, b.y);
    }
    out
}

fn push_sprite(out: &mut Vec<render::Sprite<'static>>, name: &str, x: f32, y: f32) {
    if let Some((file, s)) = skin::find_sprite(name) {
        out.push(render::Sprite::new(
            file,
            [s.x as f32, s.y as f32, s.width as f32, s.height as f32],
            [x, y, s.width as f32, s.height as f32],
        ));
    }
}

/// Append visualizer sprites for the current mode/data over the vis area.
///
/// `bars` are spectrum heights in `[0, 1]`; `scope` are samples in `[-1, 1]`
/// (one per horizontal pixel); `viscolor` is the 24-entry palette.
pub fn visualizer_sprites(
    out: &mut Vec<render::Sprite<'static>>,
    mode: VizMode,
    bars: &[f32],
    scope: &[f32],
    viscolor: &[[u8; 3]],
) {
    let col = |i: usize| -> [f32; 4] {
        let c = viscolor.get(i).copied().unwrap_or([0, 0, 0]);
        [
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            1.0,
        ]
    };

    // Background (palette index 0).
    out.push(render::Sprite::fill([VIS_X, VIS_Y, VIS_W, VIS_H], col(0)));
    let h = VIS_H as i32;

    match mode {
        VizMode::Off => {}
        VizMode::Spectrum => {
            let n = bars.len().max(1);
            let slot = VIS_W / n as f32;
            let bar_w = (slot - 1.0).max(1.0);
            for (b, &v) in bars.iter().enumerate() {
                let px = (v.clamp(0.0, 1.0) * VIS_H).round() as i32;
                let x = VIS_X + b as f32 * slot;
                for row in 0..px {
                    // `top_row` 0 = top of the area → red; 15 = bottom → green.
                    let top_row = (h - 1 - row).clamp(0, 15) as usize;
                    let y = VIS_Y + (h - 1 - row) as f32;
                    out.push(render::Sprite::fill([x, y, bar_w, 1.0], col(2 + top_row)));
                }
            }
        }
        VizMode::Scope => {
            let mid = VIS_H / 2.0;
            for (i, &s) in scope.iter().take(VIS_W as usize).enumerate() {
                let y = VIS_Y + mid - s.clamp(-1.0, 1.0) * (mid - 1.0);
                out.push(render::Sprite::fill(
                    [VIS_X + i as f32, y, 1.0, 1.0],
                    col(18),
                ));
            }
        }
    }
}
