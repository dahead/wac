//! Main-window layout: which sprites compose the window and where the clickable
//! buttons sit, in classic Winamp 2.x coordinates (skin pixel space, 275×116).
//!
//! Sprite *source* rects come from the skin's tables (`skin::find_sprite`); the
//! *destination* positions here are the fixed main-window layout.

use skin::Skin;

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

/// Static background layers, drawn bottom-up before the buttons.
const BACKGROUND: &[(&str, f32, f32)] = &[
    ("MAIN_WINDOW_BACKGROUND", 0.0, 0.0),
    ("MAIN_TITLE_BAR_SELECTED", 0.0, 0.0),
];

/// Width/height of a sprite from its source rect, or `None` if unknown.
fn sprite_size(name: &str) -> Option<(f32, f32)> {
    skin::find_sprite(name).map(|(_, s)| (s.width as f32, s.height as f32))
}

/// Which button (if any) is under the given canvas-space point.
pub fn hit_test(x: f32, y: f32) -> Option<Action> {
    BUTTONS
        .iter()
        .find(|b| {
            sprite_size(b.normal)
                .map(|(w, h)| x >= b.x && x < b.x + w && y >= b.y && y < b.y + h)
                .unwrap_or(false)
        })
        .map(|b| b.action)
}

/// The sprites composing the current frame, given which button is held down.
pub fn frame_sprites(skin: &Skin, pressed: Option<Action>) -> Vec<render::Sprite<'static>> {
    let _ = skin; // sprite presence is validated by the renderer's texture map
    let mut out = Vec::with_capacity(BACKGROUND.len() + BUTTONS.len());
    for (name, x, y) in BACKGROUND {
        push_sprite(&mut out, name, *x, *y);
    }
    for b in BUTTONS {
        let name = if pressed == Some(b.action) {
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
        out.push(render::Sprite {
            sheet: file,
            src: [s.x as f32, s.y as f32, s.width as f32, s.height as f32],
            dst: [x, y, s.width as f32, s.height as f32],
        });
    }
}
