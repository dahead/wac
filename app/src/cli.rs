use std::path::PathBuf;

use crate::main_window::Action;

/// Command-line arguments.
pub(crate) struct Args {
    /// Skin path, if given on the CLI (overrides the saved config).
    pub(crate) skin: Option<PathBuf>,
    /// `--play <mp3|dir>` (repeatable): tracks/directories for the playlist; the
    /// first track auto-plays on launch.
    pub(crate) play: Vec<PathBuf>,
    /// `--shot <png>`: render one main-window frame to a PNG and exit.
    pub(crate) shot: Option<PathBuf>,
    /// `--shot-eq <png>`: render one EQ-window frame to a PNG and exit.
    pub(crate) shot_eq: Option<PathBuf>,
    /// `--shot-pl <png>`: render one playlist-window frame to a PNG and exit.
    pub(crate) shot_pl: Option<PathBuf>,
    /// `--shot-prefs <png>`: render one prefs-window frame to a PNG and exit.
    pub(crate) shot_prefs: Option<PathBuf>,
    /// `--shot-settings <png>`: render the settings panel to a PNG and exit.
    pub(crate) shot_settings: Option<PathBuf>,
    /// `--shot-shade <png>`: render the shade-mode title bar to a PNG and exit.
    pub(crate) shot_shade: Option<PathBuf>,
    /// `--shot-eq-shade <png>`: render the EQ shade-mode bar to a PNG and exit.
    pub(crate) shot_eq_shade: Option<PathBuf>,
    /// `--press <button>`: which button to draw depressed in the shot.
    pub(crate) press: Option<Action>,
    /// `--probe <mp3>`: decode-only stats, then exit.
    pub(crate) probe: Option<PathBuf>,
    /// `--selftest <mp3>`: run the engine briefly, then exit.
    pub(crate) selftest: Option<PathBuf>,
}

impl Args {
    pub(crate) fn parse() -> Self {
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let mut skin = None;
        let mut play = Vec::new();
        let mut shot = None;
        let mut shot_eq = None;
        let mut shot_pl = None;
        let mut shot_prefs = None;
        let mut shot_settings = None;
        let mut shot_shade = None;
        let mut shot_eq_shade = None;
        let mut press = None;
        let mut probe = None;
        let mut selftest = None;
        let mut i = 0;
        let take = |i: &mut usize| {
            let v = raw.get(*i + 1).map(PathBuf::from);
            *i += 2;
            v
        };
        while i < raw.len() {
            match raw[i].as_str() {
                "--play" => {
                    if let Some(p) = take(&mut i) {
                        play.push(p);
                    }
                }
                "--shot" => shot = take(&mut i),
                "--shot-eq" => shot_eq = take(&mut i),
                "--shot-pl" => shot_pl = take(&mut i),
                "--shot-prefs" => shot_prefs = take(&mut i),
                "--shot-settings" => shot_settings = take(&mut i),
                "--shot-shade" => shot_shade = take(&mut i),
                "--shot-eq-shade" => shot_eq_shade = take(&mut i),
                "--probe" => probe = take(&mut i),
                "--selftest" => selftest = take(&mut i),
                "--press" => {
                    press = raw.get(i + 1).and_then(|s| parse_action(s));
                    i += 2;
                }
                other => {
                    skin.get_or_insert_with(|| PathBuf::from(other));
                    i += 1;
                }
            }
        }
        Self {
            skin,
            play,
            shot,
            shot_eq,
            shot_pl,
            shot_prefs,
            shot_settings,
            shot_shade,
            shot_eq_shade,
            press,
            probe,
            selftest,
        }
    }
}

/// Map a button name to an [`Action`] (for `--press`).
pub(crate) fn parse_action(name: &str) -> Option<Action> {
    Some(match name.to_ascii_lowercase().as_str() {
        "previous" | "prev" => Action::Previous,
        "play" => Action::Play,
        "pause" => Action::Pause,
        "stop" => Action::Stop,
        "next" => Action::Next,
        "eject" => Action::Eject,
        "close" => Action::Close,
        "shuffle" => Action::Shuffle,
        "repeat" => Action::Repeat,
        "eq" => Action::EqToggle,
        "playlist" | "pl" => Action::PlToggle,
        _ => return None,
    })
}

/// True if the named environment variable is set (used for `WAC_*` debug flags).
pub(crate) fn env_flag(key: &str) -> bool {
    std::env::var_os(key).is_some()
}
