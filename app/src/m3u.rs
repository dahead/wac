//! Extended M3U playlists (`#EXTM3U` / `#EXTINF`), read and written portably.
//!
//! The wrinkle this module exists for is path portability. A playlist written
//! on Windows holds `C:\music\a.mp3`; one written on Linux holds
//! `/music/a.mp3`. [`std::path::Path::is_absolute`] only recognises its *own*
//! platform's form — Windows reports `/music/a.mp3` as relative and Unix
//! reports `C:\music\a.mp3` as relative — so resolving entries with it against
//! the playlist's directory turns every foreign entry into nonsense like
//! `/home/dh/lists/C:\music\a.mp3` instead of a clean miss.
//!
//! So: [`render`] prefers paths *relative to the playlist file*, which makes a
//! list that travels with its music portable across machines and platforms,
//! and [`parse`] recognises absolute paths in either platform's form.

use std::path::{Path, PathBuf};

use crate::playlist_model::Track;

/// Serialize `tracks` to `#EXTM3U` text, to be saved at `playlist_path`.
///
/// A track under the playlist's own directory is written relative to it (with
/// `/` separators, which both platforms accept); anything else keeps its
/// absolute native path.
pub(crate) fn render(tracks: &[Track], playlist_path: &Path) -> String {
    let base = playlist_path.parent();
    let mut text = String::from("#EXTM3U\n");
    for t in tracks {
        let entry = base
            .and_then(|b| relative_to(&t.path, b))
            .unwrap_or_else(|| t.path.display().to_string());
        text.push_str(&format!("#EXTINF:-1,{}\n{entry}\n", t.title));
    }
    text
}

/// Parse `#EXTM3U` text into track paths, resolving relative entries against
/// `base` (the directory holding the playlist file).
pub(crate) fn parse(text: &str, base: Option<&Path>) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let p = PathBuf::from(l);
            if is_absolute_any(l) {
                p
            } else {
                base.map_or(p, |b| b.join(from_portable(l)))
            }
        })
        .collect()
}

/// Whether `s` is absolute on *any* platform, so a foreign entry is left alone
/// rather than joined onto the playlist's directory.
///
/// Covers Unix (`/music/a.mp3`), Windows drive paths (`C:\music\a.mp3` and
/// `C:/music/a.mp3`), and UNC / verbatim prefixes (`\\server\share`).
fn is_absolute_any(s: &str) -> bool {
    if Path::new(s).is_absolute() || s.starts_with('/') || s.starts_with('\\') {
        return true;
    }
    let mut c = s.chars();
    matches!((c.next(), c.next(), c.next()), (Some(d), Some(':'), Some('\\' | '/')) if d.is_ascii_alphabetic())
}

/// `path` expressed relative to `base` with `/` separators, or `None` when it
/// does not sit under `base` (in which case the caller keeps it absolute).
fn relative_to(path: &Path, base: &Path) -> Option<String> {
    let rel = path.strip_prefix(base).ok()?;
    let mut out = String::new();
    for (i, part) in rel.components().enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(&part.as_os_str().to_string_lossy());
    }
    (!out.is_empty()).then_some(out)
}

/// Turn a relative entry's separators into this platform's, so a list written
/// on one OS resolves on the other. [`render`] always emits `/`, but Winamp and
/// other Windows writers emit `\`, which Unix would otherwise read as part of a
/// filename. The cost is that a Unix file whose name genuinely contains a
/// backslash is unreachable from a playlist — vanishingly rare next to the
/// number of Windows-authored `.m3u`s in the wild.
fn from_portable(s: &str) -> PathBuf {
    if std::path::MAIN_SEPARATOR == '/' {
        PathBuf::from(s.replace('\\', "/"))
    } else {
        PathBuf::from(s.replace('/', "\\"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, title: &str) -> Track {
        Track {
            path: PathBuf::from(path),
            title: title.into(),
            duration: None,
            artist: None,
            title_tag: None,
            album: None,
        }
    }

    #[test]
    fn absolute_forms_of_both_platforms_are_recognised() {
        for s in [
            "/music/a.mp3",
            r"C:\music\a.mp3",
            "C:/music/a.mp3",
            r"\\server\share\a.mp3",
            "/",
        ] {
            assert!(is_absolute_any(s), "{s} should be absolute");
        }
        for s in ["a.mp3", "sub/a.mp3", r"sub\a.mp3", "", "C:", "CD:/a.mp3"] {
            assert!(!is_absolute_any(s), "{s} should be relative");
        }
    }

    /// The bug this module was written for: a foreign absolute path must not be
    /// joined onto the playlist's directory.
    #[test]
    fn foreign_absolute_paths_are_not_joined_to_the_base() {
        let base = PathBuf::from("/home/dh/lists");
        let got = parse("#EXTM3U\nC:\\music\\a.mp3\n", Some(&base));
        assert_eq!(got, vec![PathBuf::from(r"C:\music\a.mp3")]);

        let base = PathBuf::from(r"C:\lists");
        let got = parse("#EXTM3U\n/music/a.mp3\n", Some(&base));
        assert_eq!(got, vec![PathBuf::from("/music/a.mp3")]);
    }

    #[test]
    fn relative_entries_resolve_against_the_playlist_dir() {
        let base = PathBuf::from("/home/dh/lists");
        let got = parse("#EXTM3U\n#EXTINF:-1,A\nsub/a.mp3\n", Some(&base));
        assert_eq!(got, vec![base.join("sub").join("a.mp3")]);
    }

    /// Winamp itself writes relative entries with `\`; they must resolve on
    /// Unix too, not be read as one long filename.
    #[test]
    fn winamp_style_backslash_relative_entries_resolve() {
        let base = PathBuf::from("/home/dh/lists");
        let got = parse("#EXTM3U\nsub\\a.mp3\n", Some(&base));
        assert_eq!(got, vec![base.join("sub").join("a.mp3")]);
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let got = parse("#EXTM3U\n\n#EXTINF:-1,A\n/music/a.mp3\n\n", None);
        assert_eq!(got, vec![PathBuf::from("/music/a.mp3")]);
    }

    #[test]
    fn tracks_under_the_playlist_dir_are_written_relative() {
        let list = PathBuf::from("/music/list.m3u");
        let text = render(&[track("/music/sub/a.mp3", "A")], &list);
        assert!(text.contains("\nsub/a.mp3\n"), "{text}");
    }

    #[test]
    fn tracks_outside_the_playlist_dir_stay_absolute() {
        let list = PathBuf::from("/music/list.m3u");
        let text = render(&[track("/other/a.mp3", "A")], &list);
        assert!(text.contains("\n/other/a.mp3\n"), "{text}");
    }

    #[test]
    fn a_relative_save_round_trips_through_load() {
        let list = PathBuf::from("/music/list.m3u");
        let tracks = [track("/music/sub/a.mp3", "A"), track("/other/b.mp3", "B")];
        let got = parse(&render(&tracks, &list), list.parent());
        assert_eq!(
            got,
            vec![
                PathBuf::from("/music/sub/a.mp3"),
                PathBuf::from("/other/b.mp3")
            ]
        );
    }
}
