use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use crate::playlist_model::Track;

/// Number of selectable title-format presets (see [`format_title`]).
pub(crate) const TITLE_FORMATS: u8 = 4;

/// Process-wide active title format index, so the free `track_from` constructor
/// formats new tracks with the user's choice without threading it through every
/// call site. Set from config at startup and on change (then existing tracks are
/// reformatted via `App::apply_title_format`).
static TITLE_FORMAT: AtomicU8 = AtomicU8::new(0);

/// Set the active title format (index `< TITLE_FORMATS`).
pub(crate) fn set_title_format(f: u8) {
    TITLE_FORMAT.store(f.min(TITLE_FORMATS - 1), Ordering::Relaxed);
}
/// The active title format index.
pub(crate) fn title_format() -> u8 {
    TITLE_FORMAT.load(Ordering::Relaxed)
}

/// Short display name of a title-format preset (for the settings panel).
pub(crate) fn title_format_name(f: u8) -> &'static str {
    match f {
        0 => "ARTIST-TITLE",
        1 => "TITLE",
        2 => "ARTIST-TITLE[ALBUM]",
        _ => "FILENAME",
    }
}

/// Build the display title for `fmt` from a track's raw tags + path. The
/// filename (stem) is the fallback whenever the needed tags are absent.
pub(crate) fn format_title(
    fmt: u8,
    artist: Option<&str>,
    title: Option<&str>,
    album: Option<&str>,
    path: &Path,
) -> String {
    let file = || {
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("?")
            .to_string()
    };
    let artist_title = || match (artist, title) {
        (Some(a), Some(t)) => format!("{a} - {t}"),
        (_, Some(t)) => t.to_string(),
        _ => file(),
    };
    match fmt {
        1 => title.map(str::to_string).unwrap_or_else(file),
        2 => match album {
            Some(al) => format!("{} [{al}]", artist_title()),
            None => artist_title(),
        },
        3 => file(),
        _ => artist_title(),
    }
}

/// Audio file extensions we attempt to decode (covers the symphonia codecs and
/// containers enabled in the `audio` crate). Used to filter directory scans.
pub(crate) const AUDIO_EXTS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "wav", "wave", "aiff", "aif", "aifc", "caf",
    "mka", "mp1", "mp2", "mpa",
];

/// Convert a light-on-dark font BMP into a white alpha mask: glyph pixels become
/// white with alpha = luminance, the dark background becomes transparent. This
/// makes the font tintable to any color.
pub(crate) fn font_alpha_mask(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for px in out.chunks_exact_mut(4) {
        let lum = px[0].max(px[1]).max(px[2]);
        px[0] = 255;
        px[1] = 255;
        px[2] = 255;
        px[3] = lum;
    }
    out
}

/// Whether `path` has a known audio extension (case-insensitive).
pub(crate) fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Turn a track path into a [`Track`], reading tags + duration from its header.
/// The display title uses the active [`title_format`]; raw tags are retained on
/// the `Track` so the title can be reformatted later without re-reading the file.
pub(crate) fn track_from(path: PathBuf) -> Track {
    let meta = audio::read_meta(&path);
    let duration = meta.duration;
    let title = format_title(
        title_format(),
        meta.artist.as_deref(),
        meta.title.as_deref(),
        meta.album.as_deref(),
        &path,
    );
    Track {
        path,
        title,
        duration,
        artist: meta.artist,
        title_tag: meta.title,
        album: meta.album,
    }
}

/// Locate the bundled `demo.mp3`: next to the executable (the packaged layout),
/// else `assets/demo.mp3` relative to the working dir (for `cargo run`).
pub(crate) fn find_demo() -> Option<PathBuf> {
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let exe_demo = dir.join("demo.mp3");
        if exe_demo.is_file() {
            return Some(exe_demo);
        }
    }
    let dev_demo = PathBuf::from("assets/demo.mp3");
    dev_demo.is_file().then_some(dev_demo)
}

/// Expand `--play` paths into tracks: files are added directly; directories
/// contribute their audio files (recursively, sorted).
pub(crate) fn collect_tracks(paths: &[PathBuf]) -> Vec<Track> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut files = Vec::new();
            collect_audio_recursive(p, &mut files);
            files.sort();
            out.extend(files.into_iter().map(track_from));
        } else {
            out.push(track_from(p.clone()));
        }
    }
    out
}

/// Walk `dir` depth-first, appending audio files. Skips symlinks to avoid cycles.
pub(crate) fn collect_audio_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_audio_recursive(&path, out);
        } else if is_audio_path(&path) {
            out.push(path);
        }
    }
}

/// All `.wsz` skins in the same directory as `current` (sorted), for hot-swap.
pub(crate) fn discover_skins(current: &Path) -> Vec<PathBuf> {
    let dir = current.parent().unwrap_or_else(|| Path::new("."));
    let mut skins: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wsz")))
        .collect();
    skins.sort();
    skins
}

/// Upload a skin's BMPs into a renderer. The bitmap font goes in as a white
/// alpha mask so text can be tinted; everything else is uploaded as-is.
pub(crate) fn upload_skin_textures(renderer: &mut render::Renderer, skin: &skin::Skin) {
    for (file, bmp) in &skin.bitmaps {
        if *file == skin::font::SHEET {
            renderer.upload_texture(file, &font_alpha_mask(&bmp.rgba), bmp.width, bmp.height);
        } else {
            renderer.upload_texture(file, &bmp.rgba, bmp.width, bmp.height);
        }
    }
}
