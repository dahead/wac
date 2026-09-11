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
/// Left edge of the value column. Set from the longest label — "FADE OUT
/// (PAUSE)", 16 characters — plus a space, rather than left at the 132.0 it sat
/// at before: the slack is worth more to the value column, where sound-server
/// sink descriptions run past thirty characters.
const VALUE_X: f32 = PAD_X + 18.0 * skin::font::CHAR_W as f32;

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
    ReplayGainPreamp,
    ClipGuard,
    Dither,
    Crossfade,
    CrossfadeManual,
    FadeIn,
    FadeOutStop,
    FadeOutPause,
    Buffer,
    Output,
    Exclusive,
    SourceRate,
    TitleFmt,
    WindowSnap,
    EnqueueFiles,
    SingleInstance,
    Shuffle,
    Repeat,
    Viz,
    VisPlugin,
    TimeMode,
    DoubleSize,
    Skin,
    Dsp,
}

const ROWS: [Setting; 27] = [
    Setting::Volume,
    Setting::Eq,
    Setting::ReplayGain,
    Setting::ReplayGainPreamp,
    Setting::ClipGuard,
    Setting::Dither,
    Setting::Crossfade,
    Setting::CrossfadeManual,
    Setting::FadeIn,
    Setting::FadeOutStop,
    Setting::FadeOutPause,
    Setting::Buffer,
    Setting::Output,
    Setting::Exclusive,
    Setting::SourceRate,
    Setting::TitleFmt,
    Setting::WindowSnap,
    Setting::EnqueueFiles,
    Setting::SingleInstance,
    Setting::Shuffle,
    Setting::Repeat,
    Setting::Viz,
    Setting::VisPlugin,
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
    CycleReplayGain,
    ReplayGainPreampDown,
    ReplayGainPreampUp,
    ToggleClipGuard,
    ToggleDither,
    CrossfadeDown,
    CrossfadeUp,
    CrossfadeManualDown,
    CrossfadeManualUp,
    FadeInDown,
    FadeInUp,
    FadeOutStopDown,
    FadeOutStopUp,
    FadeOutPauseDown,
    FadeOutPauseUp,
    BufferDown,
    BufferUp,
    OutputPrev,
    OutputNext,
    ToggleExclusive,
    ToggleSourceRate,
    CycleTitleFmt,
    ToggleWindowSnap,
    ToggleEnqueueFiles,
    ToggleSingleInstance,
    ToggleShuffle,
    ToggleRepeat,
    CycleViz,
    CycleVisPlugin,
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
    /// ReplayGain mode label ("OFF" / "TRACK" / "ALBUM").
    pub replaygain: &'a str,
    /// ReplayGain preamp in dB.
    pub replaygain_preamp: f32,
    /// Output clip guard (clamp to full scale before the device).
    pub clip_guard: bool,
    /// TPDF dither on the integer output path.
    pub dither: bool,
    pub shuffle: bool,
    pub repeat: bool,
    /// Visualizer mode label ("SPECTRUM" / "SCOPE" / "OFF").
    pub viz: &'a str,
    /// Active vis-plugin short name ("AVS" / "MILKDROP"; "NONE" if none loaded).
    pub vis_plugin: &'a str,
    /// Time display mode (remaining vs elapsed).
    pub remaining: bool,
    /// Double-size (2×) window mode.
    pub double_size: bool,
    /// Crossfade length in seconds (0 = off ⇒ gapless).
    pub crossfade_secs: f64,
    /// Manual-skip crossfade length in seconds (0 = off ⇒ hard-cut).
    pub crossfade_manual_secs: f64,
    /// Whole-output fade lengths in seconds (0 = off).
    pub fade_in_secs: f64,
    pub fade_out_stop_secs: f64,
    pub fade_out_pause_secs: f64,
    /// Output buffer depth in milliseconds.
    pub output_buffer_ms: u32,
    /// The selected output, as the picker offers it: the sound server's name
    /// for the sink ("Composite USB-Device Analog Stereo"), or "SYSTEM DEFAULT".
    /// This is the *selection*, not whatever the engine managed to open — the
    /// two differ exactly when `output_open` is false.
    pub output_device: &'a str,
    /// Whether that selection is actually playing. False marks the row, so a
    /// device that is busy or gone says so instead of silently reading as fine.
    pub output_open: bool,
    /// Offer the raw sound cards for bit-perfect output, alongside the sinks.
    pub exclusive: bool,
    /// Active title-format preset name to display.
    pub title_format: &'a str,
    /// Window snap/dock enabled.
    pub window_snap: bool,
    /// Enqueue (append) opened files instead of replace+play.
    pub enqueue_by_default: bool,
    /// Reopen the device at each track's own sample rate.
    pub follow_source_rate: bool,
    /// Single-instance mode (forward a second launch to the running instance).
    pub single_instance: bool,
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

/// Right edge of the value column (where the `+` stepper is pinned).
const VALUE_R: f32 = W - PAD_X;

/// A − / + stepper row: left half of the value column is `down`, right is `up`.
/// The `−`/`+` glyphs are drawn at the column edges (see `frame_sprites`), so
/// they sit cleanly either side of this midpoint.
fn split_value(x: f32, down: Action, up: Action) -> Action {
    let mid = (VALUE_X + VALUE_R) / 2.0;
    if x < mid { down } else { up }
}

/// Whether a setting is a − / + stepper (vs. a toggle/cycle).
fn is_stepper(s: Setting) -> bool {
    matches!(
        s,
        Setting::Volume
            | Setting::ReplayGainPreamp
            | Setting::Crossfade
            | Setting::CrossfadeManual
            | Setting::FadeIn
            | Setting::FadeOutStop
            | Setting::FadeOutPause
            | Setting::Buffer
            | Setting::Output
    )
}

/// The value column fits this many characters.
const VALUE_CHARS: usize = ((VALUE_R - VALUE_X) / skin::font::CHAR_W as f32) as usize;

/// …and this many on a stepper row, where the `−` and `+` glyphs hold a
/// character at each edge (see [`frame_sprites`]). Every other stepper value is
/// a number and nowhere near this, but a device name will run straight through
/// the `+` without it.
const STEPPER_CHARS: usize = VALUE_CHARS - 2;

/// The OUTPUT row's value: the selected device, marked when it is not playing.
///
/// The marker is the row's whole job when something is wrong. The picker's
/// selection stands even if the device refuses to open — that is deliberate,
/// so the choice can be stepped away from again — which means the row would
/// otherwise name a device that is silent and look no different from one that
/// is working.
///
/// The name is cut to fit, but never so far that the marker is lost: a busy
/// device with an unreadably long name is still better than a readable name
/// with no hint that nothing is coming out of it.
fn output_value(device: &str, open: bool) -> String {
    const MARK: &str = " (BUSY)";
    let room = if open {
        STEPPER_CHARS
    } else {
        STEPPER_CHARS.saturating_sub(MARK.chars().count())
    };
    let name = elide(device, room);
    if open { name } else { format!("{name}{MARK}") }
}

/// Shorten `s` to `max` characters by dropping the **middle**, not the end.
///
/// Which end is kept matters here. Sink descriptions put the card first and the
/// profile last — "Composite USB-Device Analog Stereo" beside "Composite
/// USB-Device Digital Stereo" — so cutting the tail is precisely the cut that
/// makes two different outputs read the same, in a picker whose whole job is
/// telling them apart.
fn elide(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    const SEP: &str = "..";
    let Some(room) = max.checked_sub(SEP.chars().count()) else {
        return chars.into_iter().take(max).collect();
    };
    // The tail carries the distinguishing half, so it gets the odd character.
    let head = room / 2;
    let tail = room - head;
    let mut out: String = chars[..head].iter().collect();
    out.push_str(SEP);
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// Format a fade length as a stepper value ("OFF" at 0).
fn secs_value(secs: f64) -> String {
    if secs <= 0.0 {
        "OFF".to_string()
    } else {
        format!("{secs:.1}s")
    }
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
        // These split the value column into a − (left) and + (right) half.
        Setting::Volume => split_value(x, Action::VolumeDown, Action::VolumeUp),
        Setting::Eq => Action::ToggleEq,
        Setting::ReplayGain => Action::CycleReplayGain,
        Setting::ReplayGainPreamp => {
            split_value(x, Action::ReplayGainPreampDown, Action::ReplayGainPreampUp)
        }
        Setting::ClipGuard => Action::ToggleClipGuard,
        Setting::Dither => Action::ToggleDither,
        Setting::Crossfade => split_value(x, Action::CrossfadeDown, Action::CrossfadeUp),
        Setting::CrossfadeManual => {
            split_value(x, Action::CrossfadeManualDown, Action::CrossfadeManualUp)
        }
        Setting::FadeIn => split_value(x, Action::FadeInDown, Action::FadeInUp),
        Setting::FadeOutStop => split_value(x, Action::FadeOutStopDown, Action::FadeOutStopUp),
        Setting::FadeOutPause => split_value(x, Action::FadeOutPauseDown, Action::FadeOutPauseUp),
        Setting::Buffer => split_value(x, Action::BufferDown, Action::BufferUp),
        Setting::Output => split_value(x, Action::OutputPrev, Action::OutputNext),
        Setting::Exclusive => Action::ToggleExclusive,
        Setting::SourceRate => Action::ToggleSourceRate,
        Setting::TitleFmt => Action::CycleTitleFmt,
        Setting::WindowSnap => Action::ToggleWindowSnap,
        Setting::EnqueueFiles => Action::ToggleEnqueueFiles,
        Setting::SingleInstance => Action::ToggleSingleInstance,
        Setting::Shuffle => Action::ToggleShuffle,
        Setting::Repeat => Action::ToggleRepeat,
        Setting::Viz => Action::CycleViz,
        Setting::VisPlugin => Action::CycleVisPlugin,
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
            format!("{}%", (ui.volume.clamp(0.0, 1.0) * 100.0).round() as u32),
        ),
        Setting::Eq => ("EQUALIZER", on(ui.eq_on)),
        Setting::ReplayGain => ("REPLAY GAIN", ui.replaygain.to_string()),
        Setting::ReplayGainPreamp => ("RG PREAMP", format!("{:+.1}dB", ui.replaygain_preamp)),
        Setting::ClipGuard => ("CLIP GUARD", on(ui.clip_guard)),
        Setting::Dither => ("DITHER", on(ui.dither)),
        Setting::Crossfade => ("CROSSFADE", secs_value(ui.crossfade_secs)),
        Setting::CrossfadeManual => ("XFADE ON SKIP", secs_value(ui.crossfade_manual_secs)),
        Setting::FadeIn => ("FADE IN", secs_value(ui.fade_in_secs)),
        Setting::FadeOutStop => ("FADE OUT (STOP)", secs_value(ui.fade_out_stop_secs)),
        Setting::FadeOutPause => ("FADE OUT (PAUSE)", secs_value(ui.fade_out_pause_secs)),
        Setting::Buffer => ("BUFFER", format!("{}ms", ui.output_buffer_ms)),
        Setting::Output => ("OUTPUT", output_value(ui.output_device, ui.output_open)),
        Setting::Exclusive => ("EXCLUSIVE", on(ui.exclusive)),
        Setting::TitleFmt => ("TITLE FMT", ui.title_format.to_string()),
        Setting::WindowSnap => ("WINDOW SNAP", on(ui.window_snap)),
        Setting::EnqueueFiles => ("ENQUEUE FILES", on(ui.enqueue_by_default)),
        Setting::SourceRate => ("SOURCE RATE", on(ui.follow_source_rate)),
        Setting::SingleInstance => ("SINGLE INSTANCE", on(ui.single_instance)),
        Setting::Shuffle => ("SHUFFLE", on(ui.shuffle)),
        Setting::Repeat => ("REPEAT", on(ui.repeat)),
        Setting::Viz => ("VISUALIZER", ui.viz.to_string()),
        Setting::VisPlugin => ("VIS PLUGIN", ui.vis_plugin.to_string()),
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
        if is_stepper(s) {
            // `−` at the left edge, value centered, `+` at the right edge — so
            // the two hit zones (split at the column midpoint) line up visually.
            let cw = skin::font::CHAR_W as f32;
            push_text(&mut out, "-", VALUE_X, y + 2.0, VALUE);
            push_text(&mut out, "+", VALUE_R - cw, y + 2.0, VALUE);
            let inner_l = VALUE_X + cw;
            let inner_r = VALUE_R - cw;
            let vw = value.chars().count() as f32 * cw;
            let vx = (inner_l + inner_r - vw) / 2.0;
            push_text(&mut out, &value, vx, y + 2.0, VALUE);
        } else {
            push_text(&mut out, &value, VALUE_X, y + 2.0, VALUE);
        }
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

#[cfg(test)]
mod tests {
    use super::{ROWS, STEPPER_CHARS, Setting, elide, output_value};

    #[test]
    fn a_busy_device_keeps_its_marker_however_long_the_name() {
        // The value column is narrow and sink descriptions are not. Cutting the
        // name is fine; cutting the marker would turn "silent" into "fine".
        let long = "Composite USB-Device Analog Stereo (Nubert nuPro X-3000)";
        let v = output_value(long, false);
        assert!(v.ends_with("(BUSY)"), "{v:?}");
        assert!(
            v.chars().count() <= STEPPER_CHARS,
            "{v:?} is {} chars",
            v.chars().count()
        );
    }

    #[test]
    fn two_profiles_of_one_card_stay_distinguishable() {
        // The picker's whole job. These differ only in their last two words,
        // which is exactly where a plain truncation cuts.
        let a = output_value("Composite USB-Device Analog Stereo", true);
        let b = output_value("Composite USB-Device Digital Stereo", true);
        assert_ne!(a, b, "two different outputs read identically: {a:?}");
        assert!(a.chars().count() <= STEPPER_CHARS);
        assert!(b.chars().count() <= STEPPER_CHARS);
    }

    #[test]
    fn a_name_that_fits_is_left_alone() {
        assert_eq!(elide("Speakers", STEPPER_CHARS), "Speakers");
    }

    #[test]
    fn a_working_device_is_not_marked() {
        let v = output_value("Composite USB-Device Analog Stereo", true);
        assert!(!v.contains("BUSY"), "{v:?}");
        assert!(v.chars().count() <= STEPPER_CHARS);
    }

    #[test]
    fn the_output_row_steps_both_ways() {
        // Left half of the value column steps back, right half forward. The
        // picker is unusable one-way once the list runs past a handful.
        let row = ROWS
            .iter()
            .position(|s| *s == Setting::Output)
            .expect("the output row is in the list");
        let y = super::row_y(row) + 2.0;
        let mid = (super::VALUE_X + super::VALUE_R) / 2.0;
        assert_eq!(
            super::hit_test(mid - 4.0, y),
            Some(super::Action::OutputPrev)
        );
        assert_eq!(
            super::hit_test(mid + 4.0, y),
            Some(super::Action::OutputNext)
        );
    }
}
