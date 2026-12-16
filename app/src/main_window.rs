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
    // Latching toggles (SHUFREP).
    Shuffle,
    Repeat,
    EqToggle,
    PlToggle,
}

/// The clutter-bar buttons (the O/A/I/D/V strip on the left edge).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClutterButton {
    /// Options menu.
    O,
    /// Always-on-top toggle.
    A,
    /// Track/file info.
    I,
    /// Double-size toggle.
    D,
    /// Visualizer options (here: cycle the visualizer mode).
    V,
}

/// Clutter-bar geometry: bar at (10, 22), 8×43 (Webamp `#clutter-bar`). Each
/// entry is `(button, top_y, height)` in window space.
const CLUTTER_X: f32 = 10.0;
const CLUTTER_W: f32 = 8.0;
const CLUTTER_BUTTONS: &[(ClutterButton, f32, f32)] = &[
    (ClutterButton::O, 25.0, 8.0),
    (ClutterButton::A, 33.0, 7.0),
    (ClutterButton::I, 40.0, 7.0),
    (ClutterButton::D, 47.0, 8.0),
    (ClutterButton::V, 55.0, 7.0),
];

/// The `_SELECTED` sprite for a clutter-bar button (its lit letter).
fn clutter_sprite(b: ClutterButton) -> &'static str {
    match b {
        ClutterButton::O => "MAIN_CLUTTER_BAR_BUTTON_O_SELECTED",
        ClutterButton::A => "MAIN_CLUTTER_BAR_BUTTON_A_SELECTED",
        ClutterButton::I => "MAIN_CLUTTER_BAR_BUTTON_I_SELECTED",
        ClutterButton::D => "MAIN_CLUTTER_BAR_BUTTON_D_SELECTED",
        ClutterButton::V => "MAIN_CLUTTER_BAR_BUTTON_V_SELECTED",
    }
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

/// Latching toggle buttons (shuffle/repeat/eq/playlist). Each has four sprite
/// variants for the (off/on) × (released/pressed) states, so they depress like
/// the transport buttons while held.
struct ToggleDef {
    action: Action,
    x: f32,
    y: f32,
    off: &'static str,
    off_pressed: &'static str,
    on: &'static str,
    on_pressed: &'static str,
}

const TOGGLES: &[ToggleDef] = &[
    ToggleDef {
        action: Action::Shuffle,
        x: 164.0,
        y: 89.0,
        off: "MAIN_SHUFFLE_BUTTON",
        off_pressed: "MAIN_SHUFFLE_BUTTON_DEPRESSED",
        on: "MAIN_SHUFFLE_BUTTON_SELECTED",
        on_pressed: "MAIN_SHUFFLE_BUTTON_SELECTED_DEPRESSED",
    },
    ToggleDef {
        action: Action::Repeat,
        x: 210.0,
        y: 89.0,
        off: "MAIN_REPEAT_BUTTON",
        off_pressed: "MAIN_REPEAT_BUTTON_DEPRESSED",
        on: "MAIN_REPEAT_BUTTON_SELECTED",
        on_pressed: "MAIN_REPEAT_BUTTON_SELECTED_DEPRESSED",
    },
    ToggleDef {
        action: Action::EqToggle,
        x: 219.0,
        y: 58.0,
        off: "MAIN_EQ_BUTTON",
        off_pressed: "MAIN_EQ_BUTTON_DEPRESSED",
        on: "MAIN_EQ_BUTTON_SELECTED",
        on_pressed: "MAIN_EQ_BUTTON_DEPRESSED_SELECTED",
    },
    ToggleDef {
        action: Action::PlToggle,
        x: 242.0,
        y: 58.0,
        off: "MAIN_PLAYLIST_BUTTON",
        off_pressed: "MAIN_PLAYLIST_BUTTON_DEPRESSED",
        on: "MAIN_PLAYLIST_BUTTON_SELECTED",
        on_pressed: "MAIN_PLAYLIST_BUTTON_DEPRESSED_SELECTED",
    },
];

// --- Sliders (volume + position), in classic Winamp main-window coordinates ---

/// Volume slider track: 28 level frames stacked on a 15px stride, but each
/// frame's graphic is only 14px tall (row 15 of every stride is a separator).
pub const VOLUME_X: f32 = 107.0;
pub const VOLUME_Y: f32 = 57.0;
pub const VOLUME_W: f32 = 68.0;
/// Vertical distance between successive level frames in the sheet.
const VOLUME_FRAME_STRIDE: f32 = 15.0;
/// Drawn height of one frame (excludes the 1px inter-frame separator row).
const VOLUME_TRACK_H: f32 = 14.0;
const VOLUME_FRAMES: f32 = 28.0;
const VOLUME_THUMB_W: f32 = 14.0;

/// Balance slider track (Webamp `#balance`): 38px wide with 28 stacked frames
/// (15px stride) like the volume slider; the center frame is "balanced".
pub const BALANCE_X: f32 = 177.0;
pub const BALANCE_Y: f32 = 57.0;
pub const BALANCE_W: f32 = 38.0;
const BALANCE_TRACK_H: f32 = 14.0;
const BALANCE_FRAME_STRIDE: f32 = 15.0;
const BALANCE_FRAMES: f32 = 28.0;
const BALANCE_THUMB_W: f32 = 14.0;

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

/// Winamp "about" logo hotspot (bottom-right of the main window). Standard
/// Winamp 2.x layout rect (Webamp `main-window.css` `#about`); the same on every
/// skin, since they all share the 275×116 main layout. Clicking it opens the
/// settings panel.
pub const LOGO_X: f32 = 253.0;
pub const LOGO_Y: f32 = 91.0;
pub const LOGO_W: f32 = 13.0;
pub const LOGO_H: f32 = 15.0;

/// What's under the cursor: a button, a slider track, the visualizer, the time,
/// or the scrolling song title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Button(Action),
    Volume,
    Balance,
    Position,
    Visualizer,
    TimeDisplay,
    Title,
    /// The Winamp logo in the bottom-right corner (opens the settings panel).
    Logo,
    /// A clutter-bar button (O/A/I/D/V on the left edge).
    Clutter(ClutterButton),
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
    /// Stereo balance in `[-1, 1]` (0 = centered).
    pub balance: f32,
    /// Play position fraction in `[0, 1]`.
    pub position: f32,
    /// Whether a track is loaded (gates the position thumb).
    pub has_track: bool,
    pub dragging_volume: bool,
    pub dragging_balance: bool,
    pub dragging_position: bool,
    // Latched toggle states.
    pub shuffle: bool,
    pub repeat: bool,
    pub eq_on: bool,
    pub pl_on: bool,
    /// Clutter-bar button held down (drawn lit).
    pub clutter_pressed: Option<ClutterButton>,
    /// Always-on-top is active (lights the clutter-bar `A`).
    pub always_on_top: bool,
    /// Double-size is active (lights the clutter-bar `D`).
    pub double_size: bool,
}

/// On/off state for toggle `action`, given the UI state.
fn toggle_on(ui: &Ui, action: Action) -> bool {
    match action {
        Action::Shuffle => ui.shuffle,
        Action::Repeat => ui.repeat,
        Action::EqToggle => ui.eq_on,
        Action::PlToggle => ui.pl_on,
        _ => false,
    }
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
    if let Some(t) = TOGGLES.iter().find(|t| {
        skin::find_sprite(t.off)
            .map(|(_, s)| in_rect(x, y, t.x, t.y, s.width as f32, s.height as f32))
            .unwrap_or(false)
    }) {
        return Some(Hit::Button(t.action));
    }
    if in_rect(x, y, VOLUME_X, VOLUME_Y, VOLUME_W, VOLUME_TRACK_H) {
        return Some(Hit::Volume);
    }
    if in_rect(x, y, BALANCE_X, BALANCE_Y, BALANCE_W, BALANCE_TRACK_H) {
        return Some(Hit::Balance);
    }
    if in_rect(x, y, POSBAR_X, POSBAR_Y, POSBAR_W, POSBAR_H) {
        return Some(Hit::Position);
    }
    if in_rect(x, y, VIS_X, VIS_Y, VIS_W, VIS_H) {
        return Some(Hit::Visualizer);
    }
    // Time display (click to toggle elapsed/remaining).
    if in_rect(x, y, 36.0, TIME_Y, 63.0, 13.0) {
        return Some(Hit::TimeDisplay);
    }
    // Song-title area (click/drag to scrub the marquee).
    if in_rect(x, y, TITLE_X, TITLE_Y - 1.0, TITLE_W, 9.0) {
        return Some(Hit::Title);
    }
    // Winamp logo (bottom-right): opens the settings panel.
    if in_rect(x, y, LOGO_X, LOGO_Y, LOGO_W, LOGO_H) {
        return Some(Hit::Logo);
    }
    // Clutter bar (left edge): O/A/I/D/V.
    for &(b, ty, bh) in CLUTTER_BUTTONS {
        if in_rect(x, y, CLUTTER_X, ty, CLUTTER_W, bh) {
            return Some(Hit::Clutter(b));
        }
    }
    None
}

/// How far one arrow-key press or one wheel notch moves the volume slider.
pub const VOLUME_STEP: f32 = 0.05;

/// The volume after moving the slider by `steps` [`VOLUME_STEP`]s (negative =
/// quieter), kept within `[0, 1]`.
pub fn nudge_volume(volume: f32, steps: f32) -> f32 {
    (volume + steps * VOLUME_STEP).clamp(0.0, 1.0)
}

/// How far one wheel notch moves the balance slider (a tenth of one side).
pub const BALANCE_STEP: f32 = 0.1;

/// The balance after moving the slider by `steps` [`BALANCE_STEP`]s (positive =
/// toward the right channel), kept within `[-1, 1]`. Landing next to the middle
/// snaps to exactly centered, so touchpad fractions can't leave it off by a hair.
pub fn nudge_balance(balance: f32, steps: f32) -> f32 {
    let b = (balance + steps * BALANCE_STEP).clamp(-1.0, 1.0);
    if b.abs() < BALANCE_STEP / 10.0 {
        0.0
    } else {
        b
    }
}

/// Map a cursor x to a volume value in `[0, 1]`.
pub fn volume_from_x(x: f32) -> f32 {
    ((x - VOLUME_X) / VOLUME_W).clamp(0.0, 1.0)
}

/// Map a cursor x to a balance value in `[-1, 1]` (0 = centered). A small detent
/// near the middle makes it easy to re-center, like Winamp.
pub fn balance_from_x(x: f32) -> f32 {
    let b = (((x - BALANCE_X) / BALANCE_W).clamp(0.0, 1.0) * 2.0 - 1.0).clamp(-1.0, 1.0);
    if b.abs() < 0.12 { 0.0 } else { b }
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

    // Clutter bar (left edge): background, plus a lit letter for any held or
    // active (always-on-top / double-size) button.
    push_sprite(&mut out, "MAIN_CLUTTER_BAR_BACKGROUND", CLUTTER_X, 22.0);
    for &(b, ty, _) in CLUTTER_BUTTONS {
        let lit = ui.clutter_pressed == Some(b)
            || (b == ClutterButton::A && ui.always_on_top)
            || (b == ClutterButton::D && ui.double_size);
        if lit {
            push_sprite(&mut out, clutter_sprite(b), CLUTTER_X, ty);
        }
    }

    // Volume: pick the level frame from the stacked background, then the thumb.
    let frame = (ui.volume.clamp(0.0, 1.0) * (VOLUME_FRAMES - 1.0)).round();
    if let Some((file, base)) = skin::find_sprite("MAIN_VOLUME_BACKGROUND") {
        out.push(render::Sprite::new(
            file,
            [
                base.x as f32,
                base.y as f32 + frame * VOLUME_FRAME_STRIDE,
                VOLUME_W,
                VOLUME_TRACK_H,
            ],
            [VOLUME_X, VOLUME_Y, VOLUME_W, VOLUME_TRACK_H],
        ));
    }
    let vthumb = if ui.dragging_volume {
        "MAIN_VOLUME_THUMB_SELECTED"
    } else {
        "MAIN_VOLUME_THUMB"
    };
    let vx = VOLUME_X + ui.volume.clamp(0.0, 1.0) * (VOLUME_W - VOLUME_THUMB_W);
    push_sprite(&mut out, vthumb, vx, VOLUME_Y + 1.0);

    // Balance: the |value| picks the fill frame (center = balanced); the thumb x
    // shows the side.
    let bframe = (ui.balance.abs().clamp(0.0, 1.0) * (BALANCE_FRAMES - 1.0)).round();
    if let Some((file, base)) = skin::find_sprite("MAIN_BALANCE_BACKGROUND") {
        out.push(render::Sprite::new(
            file,
            [
                base.x as f32,
                base.y as f32 + bframe * BALANCE_FRAME_STRIDE,
                BALANCE_W,
                BALANCE_TRACK_H,
            ],
            [BALANCE_X, BALANCE_Y, BALANCE_W, BALANCE_TRACK_H],
        ));
    }
    let bthumb = if ui.dragging_balance {
        "MAIN_BALANCE_THUMB_ACTIVE"
    } else {
        "MAIN_BALANCE_THUMB"
    };
    let bx = BALANCE_X + (ui.balance.clamp(-1.0, 1.0) + 1.0) / 2.0 * (BALANCE_W - BALANCE_THUMB_W);
    push_sprite(&mut out, bthumb, bx, BALANCE_Y + 1.0);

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

    // Latching toggle buttons (shuffle/repeat/eq/playlist): pick the variant for
    // the latched state, and the depressed version while the button is held.
    for t in TOGGLES {
        let name = match (toggle_on(ui, t.action), ui.pressed == Some(t.action)) {
            (false, false) => t.off,
            (false, true) => t.off_pressed,
            (true, false) => t.on,
            (true, true) => t.on_pressed,
        };
        push_sprite(&mut out, name, t.x, t.y);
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

// --- Shade mode (collapsed 275×14 title bar) ---

/// Window height when shaded.
pub const SHADE_H: f32 = 14.0;
const SHADE_CLOSE: (f32, f32, f32, f32) = (264.0, 3.0, 9.0, 9.0);
const SHADE_TOGGLE: (f32, f32, f32, f32) = (254.0, 3.0, 9.0, 9.0);

/// Shade-bar mini-display layout (within the 275×14 bar). Coordinates match
/// classic Winamp 2.x / Webamp's `#main-window.shade`: the title scrolls at the
/// left, then the mini-time, the embedded transport buttons (drawn into the
/// shade background bitmap — we only register their click regions), and a 17px
/// mini seek bar, before the restore/close buttons.
const SHADE_TITLE_X: f32 = 9.0;
const SHADE_TITLE_Y: f32 = 4.0;
const SHADE_TITLE_W: f32 = 108.0;
const SHADE_TIME_X: f32 = 127.0;
const SHADE_TIME_Y: f32 = 4.0;
const SHADE_TIME_W: f32 = 40.0;

/// Embedded mini transport buttons `(left, top, width, height)`.
const SHADE_PREV: (f32, f32, f32, f32) = (169.0, 2.0, 7.0, 10.0);
const SHADE_PLAY: (f32, f32, f32, f32) = (176.0, 2.0, 10.0, 10.0);
const SHADE_PAUSE: (f32, f32, f32, f32) = (186.0, 2.0, 9.0, 10.0);
const SHADE_STOP: (f32, f32, f32, f32) = (195.0, 2.0, 9.0, 10.0);
const SHADE_NEXT: (f32, f32, f32, f32) = (204.0, 2.0, 10.0, 10.0);
const SHADE_EJECT: (f32, f32, f32, f32) = (215.0, 2.0, 10.0, 10.0);

/// Mini seek bar: 17px-wide groove at (226, 4) with a 3px thumb (travel 14px).
const SHADE_POS_X: f32 = 226.0;
const SHADE_POS_Y: f32 = 4.0;
const SHADE_POS_W: f32 = 17.0;
const SHADE_POS_THUMB_W: f32 = 3.0;

/// Sprites for the shade (collapsed) main window: title bar (with the transport
/// buttons baked in), a mini title marquee + M:SS time readout, the mini seek
/// bar, and the restore/close buttons.
pub fn shade_sprites(d: &Display) -> Vec<render::Sprite<'static>> {
    let mut out = Vec::new();
    push_sprite(&mut out, "MAIN_SHADE_BACKGROUND_SELECTED", 0.0, 0.0);

    // Mini song-title marquee (small text font, tinted like the main display,
    // fading in when the song changes).
    push_marquee(
        &mut out,
        d.title,
        d.marquee_px,
        title_tint(d),
        SHADE_TITLE_X,
        SHADE_TITLE_Y,
        SHADE_TITLE_W,
    );

    // Mini time readout "M:SS" (small font), with an optional leading minus.
    let secs = d.time_secs.min(99 * 60 + 59);
    let time = if d.time_negative {
        format!("-{}:{:02}", secs / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    };
    push_text(
        &mut out,
        &time,
        SHADE_TIME_X,
        SHADE_TIME_Y,
        SHADE_TIME_W,
        d.title_color,
    );

    // Mini seek bar: groove, then the thumb at the playback fraction.
    push_sprite(
        &mut out,
        "MAIN_SHADE_POSITION_BACKGROUND",
        SHADE_POS_X,
        SHADE_POS_Y,
    );
    if d.has_track {
        let travel = SHADE_POS_W - SHADE_POS_THUMB_W;
        let tx = SHADE_POS_X + d.position.clamp(0.0, 1.0) * travel;
        push_sprite(&mut out, "MAIN_SHADE_POSITION_THUMB", tx, SHADE_POS_Y);
    }

    push_sprite(
        &mut out,
        "MAIN_SHADE_BUTTON",
        SHADE_TOGGLE.0,
        SHADE_TOGGLE.1,
    );
    push_sprite(&mut out, "MAIN_CLOSE_BUTTON", SHADE_CLOSE.0, SHADE_CLOSE.1);
    out
}

/// Hit-test the shade-mode title bar. `None` means a title-bar drag.
pub fn shade_hit_test(x: f32, y: f32) -> Option<Hit> {
    let r = |t: (f32, f32, f32, f32)| in_rect(x, y, t.0, t.1, t.2, t.3);
    if r(SHADE_CLOSE) {
        Some(Hit::Button(Action::Close))
    } else if r(SHADE_TOGGLE) {
        Some(Hit::Button(Action::Shade))
    } else if r(SHADE_PREV) {
        Some(Hit::Button(Action::Previous))
    } else if r(SHADE_PLAY) {
        Some(Hit::Button(Action::Play))
    } else if r(SHADE_PAUSE) {
        Some(Hit::Button(Action::Pause))
    } else if r(SHADE_STOP) {
        Some(Hit::Button(Action::Stop))
    } else if r(SHADE_NEXT) {
        Some(Hit::Button(Action::Next))
    } else if r(SHADE_EJECT) {
        Some(Hit::Button(Action::Eject))
    } else if in_rect(x, y, SHADE_POS_X, SHADE_POS_Y, SHADE_POS_W, SHADE_POS_H) {
        Some(Hit::Position)
    } else {
        None
    }
}

/// Vertical hit slack for the 7px-tall mini seek bar (a little taller than the
/// groove so it's easy to grab).
const SHADE_POS_H: f32 = 9.0;

/// Map a cursor x to a playback fraction on the shade-mode mini seek bar.
pub fn shade_position_from_x(x: f32) -> f32 {
    let travel = SHADE_POS_W - SHADE_POS_THUMB_W;
    ((x - SHADE_POS_X) / travel).clamp(0.0, 1.0)
}

// --- Main display (song title, time, indicators) ---

/// Time-display digit X positions (MM:SS); colon gap is baked into the skin.
const TIME_X: [f32; 4] = [48.0, 60.0, 78.0, 90.0];
const TIME_Y: f32 = 26.0;
const PLAY_INDICATOR: (f32, f32) = (26.0, 28.0);
/// Work/busy indicator: a 3px-wide strip just left of the play indicator
/// (Webamp `#work-indicator` @ 24,28, width 3). The working vs. not-working
/// sprites are the same artwork shifted 3px, so we show a 3px slice.
const WORK_INDICATOR: (f32, f32) = (24.0, 28.0);
/// Song-title marquee area.
const TITLE_X: f32 = 111.0;
const TITLE_Y: f32 = 24.0;
const TITLE_W: f32 = 153.0;
const MONO: (f32, f32) = (212.0, 41.0);
const STEREO: (f32, f32) = (239.0, 41.0);
/// Minus sign (remaining-time mode) and the small kbps/kHz number positions.
/// The dash is 1px tall, so it sits at the vertical middle of the 13px digit cell.
const TIME_MINUS: (f32, f32) = (36.0, TIME_Y + 6.0);
const KBPS_X: f32 = 111.0;
const KHZ_X: f32 = 156.0;
const RATE_Y: f32 = 43.0;

/// Transport state shown by the main display indicator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Playing,
    Paused,
    Stopped,
}

/// Dynamic main-display content.
#[derive(Debug, Clone, Copy)]
pub struct Display<'a> {
    pub title: &'a str,
    /// Tint for the title/number text (the font is a tintable mask).
    pub title_color: [f32; 4],
    /// Title fade-in alpha in `[0, 1]` (1 = fully shown; ramps up on change).
    pub title_alpha: f32,
    /// Horizontal marquee scroll offset in pixels.
    pub marquee_px: f32,
    /// Seconds shown in the time display.
    pub time_secs: u32,
    /// Whether to prefix the time with a minus (remaining-time mode).
    pub time_negative: bool,
    pub state: PlayState,
    pub stereo: bool,
    /// Whether the player is "working" (e.g. seeking) — lights the work indicator.
    pub working: bool,
    /// Bitrate (kbps) and source sample rate (Hz); 0 hides the readout.
    pub bitrate_kbps: u32,
    pub sample_rate_hz: u32,
    /// Playback position in [0, 1], for the shade-mode mini seek bar.
    pub position: f32,
    /// Whether a track with a known duration is loaded (shows the seek thumb).
    pub has_track: bool,
}

/// Append the main-display elements (play indicator, time, mono/stereo, title).
pub fn display_sprites(out: &mut Vec<render::Sprite<'static>>, d: &Display) {
    // Work/busy indicator: a 3px slice of the (not-)working sprite at the far left.
    let work = if d.working {
        "MAIN_WORKING_INDICATOR"
    } else {
        "MAIN_NOT_WORKING_INDICATOR"
    };
    if let Some((file, s)) = skin::find_sprite(work) {
        out.push(render::Sprite::new(
            file,
            [s.x as f32, s.y as f32, 3.0, s.height as f32],
            [WORK_INDICATOR.0, WORK_INDICATOR.1, 3.0, s.height as f32],
        ));
    }

    // Play/pause/stop indicator.
    let ind = match d.state {
        PlayState::Playing => "MAIN_PLAYING_INDICATOR",
        PlayState::Paused => "MAIN_PAUSED_INDICATOR",
        PlayState::Stopped => "MAIN_STOPPED_INDICATOR",
    };
    push_sprite(out, ind, PLAY_INDICATOR.0, PLAY_INDICATOR.1);

    // Time MM:SS (clamped to 99:59), with optional leading minus.
    let secs = d.time_secs.min(99 * 60 + 59);
    let (m, s) = (secs / 60, secs % 60);
    if d.time_negative {
        push_sprite(out, "MINUS_SIGN", TIME_MINUS.0, TIME_MINUS.1);
    }
    let digits = [m / 10, m % 10, s / 10, s % 10];
    for (i, &n) in digits.iter().enumerate() {
        push_sprite(out, DIGIT[n as usize], TIME_X[i], TIME_Y);
    }

    // Bitrate / sample-rate readouts (small font, tinted like the title).
    if d.bitrate_kbps > 0 {
        push_number(out, d.bitrate_kbps, KBPS_X, RATE_Y, d.title_color);
    }
    if d.sample_rate_hz > 0 {
        push_number(out, d.sample_rate_hz / 1000, KHZ_X, RATE_Y, d.title_color);
    }

    // Mono/stereo (the active one highlighted).
    let (mono, stereo) = if d.stereo {
        ("MAIN_MONO", "MAIN_STEREO_SELECTED")
    } else {
        ("MAIN_MONO_SELECTED", "MAIN_STEREO")
    };
    push_sprite(out, mono, MONO.0, MONO.1);
    push_sprite(out, stereo, STEREO.0, STEREO.1);

    // Song title (marquee, tinted; clipped to the title area; fades in when
    // the song changes).
    push_marquee(
        out,
        d.title,
        d.marquee_px,
        title_tint(d),
        TITLE_X,
        TITLE_Y,
        TITLE_W,
    );
}

/// The title tint with the fade-in alpha folded in.
fn title_tint(d: &Display) -> [f32; 4] {
    let c = d.title_color;
    [c[0], c[1], c[2], c[3] * d.title_alpha]
}

/// Draw a small (bitmap-font) integer left-aligned at `(x, y)`, tinted.
fn push_number(out: &mut Vec<render::Sprite<'static>>, n: u32, x: f32, y: f32, tint: [f32; 4]) {
    let adv = skin::font::CHAR_W as f32;
    for (i, ch) in n.to_string().chars().enumerate() {
        let (gx, gy, gw, gh) = skin::font::glyph(ch);
        out.push(render::Sprite {
            sheet: skin::font::SHEET,
            src: [gx as f32, gy as f32, gw as f32, gh as f32],
            dst: [x + i as f32 * adv, y, gw as f32, gh as f32],
            tint,
        });
    }
}

const DIGIT: [&str; 10] = [
    "DIGIT_0", "DIGIT_1", "DIGIT_2", "DIGIT_3", "DIGIT_4", "DIGIT_5", "DIGIT_6", "DIGIT_7",
    "DIGIT_8", "DIGIT_9",
];

/// Draw the title text in a `w`-wide area at `(x, y)`, scrolling if it overflows.
fn push_marquee(
    out: &mut Vec<render::Sprite<'static>>,
    title: &str,
    offset_px: f32,
    tint: [f32; 4],
    x0: f32,
    y0: f32,
    w: f32,
) {
    let adv = skin::font::CHAR_W as f32;
    let text_w = title.chars().count() as f32 * adv;
    if text_w <= w {
        push_text(out, title, x0, y0, w, tint);
        return;
    }
    // Scroll: two copies of "title<gap>" so it wraps seamlessly.
    let gap = "     ";
    let period_chars = title.chars().count() + gap.chars().count();
    let period_px = period_chars as f32 * adv;
    let off = offset_px.rem_euclid(period_px);
    // Two chained "title<gap>" passes — no per-frame String allocation (this
    // runs every repaint while a long title scrolls).
    let cycle = || title.chars().chain(gap.chars());
    for (i, ch) in cycle().chain(cycle()).enumerate() {
        let x = x0 + i as f32 * adv - off;
        // Hard-clip at glyph boundaries to the title area.
        if x < x0 - adv || x >= x0 + w {
            continue;
        }
        let (gx, gy, gw, gh) = skin::font::glyph(ch);
        out.push(render::Sprite {
            sheet: skin::font::SHEET,
            src: [gx as f32, gy as f32, gw as f32, gh as f32],
            dst: [x, y0, gw as f32, gh as f32],
            tint,
        });
    }
}

/// Append a left-aligned font string clipped to `max_w` (tinted).
fn push_text(
    out: &mut Vec<render::Sprite<'static>>,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    tint: [f32; 4],
) {
    let adv = skin::font::CHAR_W as f32;
    let max_chars = (max_w / adv) as usize;
    for (i, ch) in text.chars().take(max_chars).enumerate() {
        let (gx, gy, gw, gh) = skin::font::glyph(ch);
        out.push(render::Sprite {
            sheet: skin::font::SHEET,
            src: [gx as f32, gy as f32, gw as f32, gh as f32],
            dst: [x + i as f32 * adv, y, gw as f32, gh as f32],
            tint,
        });
    }
}

/// Append visualizer sprites for the current mode/data over the vis area.
///
/// `bars` are spectrum heights in `[0, 1]`; `peaks` are the per-bar peak-hold
/// levels in `[0, 1]` (empty to disable the caps); `scope` are samples in
/// `[-1, 1]` (one per horizontal pixel); `viscolor` is the 24-entry palette.
pub fn visualizer_sprites(
    out: &mut Vec<render::Sprite<'static>>,
    mode: VizMode,
    bars: &[f32],
    peaks: &[f32],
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
            // Peak-hold caps (viscolor index 23), one 1px row per bar.
            for (b, &p) in peaks.iter().take(n).enumerate() {
                let px = (p.clamp(0.0, 1.0) * VIS_H).round() as i32;
                if px <= 0 {
                    continue;
                }
                let x = VIS_X + b as f32 * slot;
                let y = VIS_Y + (h - px) as f32;
                out.push(render::Sprite::fill([x, y, bar_w, 1.0], col(23)));
            }
        }
        VizMode::Scope => {
            let mid = VIS_H / 2.0;
            // Connect consecutive samples with a vertical span so the trace
            // is a continuous line, not one isolated dot per column.
            let mut prev_y: Option<f32> = None;
            for (i, &s) in scope.iter().take(VIS_W as usize).enumerate() {
                let y = mid - s.clamp(-1.0, 1.0) * (mid - 1.0);
                let top = prev_y.map_or(y, |p| p.min(y));
                let span = prev_y.map_or(1.0, |p| (p - y).abs() + 1.0);
                out.push(render::Sprite::fill(
                    [VIS_X + i as f32, VIS_Y + top, 1.0, span],
                    col(18),
                ));
                prev_y = Some(y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_nudge_steps_and_stays_in_range() {
        assert!((nudge_volume(0.5, 1.0) - 0.55).abs() < 1e-6);
        assert!((nudge_volume(0.5, -2.0) - 0.4).abs() < 1e-6);
        assert_eq!(nudge_volume(0.98, 1.0), 1.0);
        assert_eq!(nudge_volume(0.02, -1.0), 0.0);
    }

    #[test]
    fn balance_nudge_steps_snaps_to_center_and_stays_in_range() {
        assert!((nudge_balance(0.0, 1.0) - 0.1).abs() < 1e-6);
        assert!((nudge_balance(0.0, -2.0) + 0.2).abs() < 1e-6);
        assert_eq!(nudge_balance(0.3, -3.0), 0.0);
        assert_eq!(nudge_balance(0.95, 1.0), 1.0);
        assert_eq!(nudge_balance(-0.95, -1.0), -1.0);
    }

    #[test]
    fn the_balance_slider_is_hit_across_its_width() {
        let y = BALANCE_Y + 1.0;
        assert_eq!(hit_test(BALANCE_X + 1.0, y), Some(Hit::Balance));
        assert_eq!(hit_test(BALANCE_X + BALANCE_W - 1.0, y), Some(Hit::Balance));
    }

    #[test]
    fn the_volume_slider_is_hit_across_its_width() {
        let y = VOLUME_Y + 1.0;
        assert_eq!(hit_test(VOLUME_X + 1.0, y), Some(Hit::Volume));
        assert_eq!(hit_test(VOLUME_X + VOLUME_W - 1.0, y), Some(Hit::Volume));
    }

    const VISCOLOR: [[u8; 3]; 24] = [[0, 0, 0]; 24];

    #[test]
    fn scope_spans_connect_consecutive_samples() {
        let mut out = Vec::new();
        // Full swing: sample 0 at the top, sample 1 at the bottom.
        visualizer_sprites(&mut out, VizMode::Scope, &[], &[], &[1.0, -1.0], &VISCOLOR);
        // Background + one sprite per sample.
        assert_eq!(out.len(), 3);
        let mid = VIS_H / 2.0;
        // First column: a single pixel at the sample's own y.
        assert_eq!(out[1].dst, [VIS_X, VIS_Y + 1.0, 1.0, 1.0]);
        // Second column: a span covering the whole gap down to the new y.
        let bottom = mid + (mid - 1.0);
        assert_eq!(out[2].dst, [VIS_X + 1.0, VIS_Y + 1.0, 1.0, bottom]);
    }

    #[test]
    fn spectrum_peak_cap_sits_at_peak_height() {
        let mut out = Vec::new();
        visualizer_sprites(&mut out, VizMode::Spectrum, &[0.5], &[1.0], &[], &VISCOLOR);
        // The last sprite is the cap: 1px row at the very top of the area.
        let cap = out.last().unwrap();
        assert_eq!(cap.dst[1], VIS_Y);
        assert_eq!(cap.dst[3], 1.0);
        // A zero peak draws no cap.
        let before = out.len();
        visualizer_sprites(&mut out, VizMode::Spectrum, &[0.0], &[0.0], &[], &VISCOLOR);
        // Only the background sprite was added.
        assert_eq!(out.len(), before + 1);
    }
}
