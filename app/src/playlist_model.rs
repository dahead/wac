use std::path::PathBuf;

/// One playlist entry.
pub(crate) struct Track {
    pub(crate) path: PathBuf,
    /// Display title, computed from the raw tags below per the active title
    /// format (see `tracks::format_title`); recomputed when the format changes.
    pub(crate) title: String,
    /// Track length in seconds (from the file header), if known.
    pub(crate) duration: Option<f64>,
    /// Raw tags, kept so the display title can be reformatted without re-reading
    /// the file when the title format changes.
    pub(crate) artist: Option<String>,
    pub(crate) title_tag: Option<String>,
    pub(crate) album: Option<String>,
}

/// The playback queue and its selection/scroll state.
#[derive(Default)]
pub(crate) struct Playlist {
    pub(crate) tracks: Vec<Track>,
    /// Index of the currently-playing track.
    pub(crate) current: Option<usize>,
    /// Set of selected (highlighted) row indices.
    pub(crate) selected: std::collections::BTreeSet<usize>,
    /// Anchor row for shift-click range selection.
    pub(crate) anchor: Option<usize>,
    /// First visible row.
    pub(crate) scroll: usize,
}

impl Playlist {
    pub(crate) fn titles(&self) -> Vec<String> {
        self.tracks.iter().map(|t| t.title.clone()).collect()
    }

    /// Per-track durations in seconds (parallel to `tracks`).
    pub(crate) fn durations(&self) -> Vec<Option<f64>> {
        self.tracks.iter().map(|t| t.duration).collect()
    }

    /// Total running time of all tracks with a known duration, in seconds.
    pub(crate) fn total_secs(&self) -> f64 {
        self.tracks.iter().filter_map(|t| t.duration).sum()
    }

    /// Per-track selection flags (length = `tracks.len()`), for rendering.
    pub(crate) fn selection_flags(&self) -> Vec<bool> {
        (0..self.tracks.len())
            .map(|i| self.selected.contains(&i))
            .collect()
    }

    /// Replace the selection with just row `i` (plain click).
    pub(crate) fn select_only(&mut self, i: usize) {
        self.selected.clear();
        self.selected.insert(i);
        self.anchor = Some(i);
    }

    /// Toggle row `i` in the selection (ctrl-click).
    pub(crate) fn select_toggle(&mut self, i: usize) {
        if !self.selected.remove(&i) {
            self.selected.insert(i);
        }
        self.anchor = Some(i);
    }

    /// Select the range from the anchor to `i` inclusive (shift-click).
    pub(crate) fn select_range(&mut self, i: usize) {
        let a = self.anchor.unwrap_or(i);
        let (lo, hi) = (a.min(i), a.max(i));
        self.selected.clear();
        self.selected.extend(lo..=hi);
    }

    pub(crate) fn select_all(&mut self) {
        self.selected = (0..self.tracks.len()).collect();
    }

    pub(crate) fn select_none(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    pub(crate) fn invert_selection(&mut self) {
        self.selected = (0..self.tracks.len())
            .filter(|i| !self.selected.contains(i))
            .collect();
    }

    /// Keep only rows where `keep[i]`, remapping current/selection/anchor/scroll.
    pub(crate) fn retain_by(&mut self, keep: &[bool]) {
        let mut new_index = vec![None; keep.len()];
        let mut n = 0;
        for (i, &k) in keep.iter().enumerate() {
            if k {
                new_index[i] = Some(n);
                n += 1;
            }
        }
        let mut idx = 0;
        self.tracks.retain(|_| {
            let k = keep[idx];
            idx += 1;
            k
        });
        self.current = self.current.and_then(|c| new_index[c]);
        self.selected = self.selected.iter().filter_map(|&i| new_index[i]).collect();
        self.anchor = self.anchor.and_then(|a| new_index[a]);
        let len = self.tracks.len();
        if len == 0 {
            self.scroll = 0;
        } else if self.scroll >= len {
            self.scroll = len - 1;
        }
    }

    /// Remove the selected rows.
    pub(crate) fn remove_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        let keep: Vec<bool> = (0..self.tracks.len())
            .map(|i| !self.selected.contains(&i))
            .collect();
        self.retain_by(&keep);
    }

    /// Crop to the selection (remove everything *not* selected).
    pub(crate) fn crop_to_selection(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        let keep: Vec<bool> = (0..self.tracks.len())
            .map(|i| self.selected.contains(&i))
            .collect();
        self.retain_by(&keep);
    }

    pub(crate) fn clear(&mut self) {
        self.tracks.clear();
        self.current = None;
        self.selected.clear();
        self.anchor = None;
        self.scroll = 0;
    }

    /// Sort the tracks by a key derived from each track, keeping current/selection
    /// pointing at the same tracks.
    pub(crate) fn sort_by_key<K: Ord>(&mut self, key: impl Fn(&Track) -> K) {
        let mut order: Vec<usize> = (0..self.tracks.len()).collect();
        order.sort_by(|&a, &b| key(&self.tracks[a]).cmp(&key(&self.tracks[b])));
        // new_pos[old_index] = new_index.
        let mut new_pos = vec![0usize; order.len()];
        for (new_idx, &old_idx) in order.iter().enumerate() {
            new_pos[old_idx] = new_idx;
        }
        let mut taken: Vec<Option<Track>> = self.tracks.drain(..).map(Some).collect();
        self.tracks = order
            .iter()
            .map(|&old| taken[old].take().unwrap())
            .collect();
        self.current = self.current.map(|c| new_pos[c]);
        self.selected = self.selected.iter().map(|&i| new_pos[i]).collect();
        self.anchor = self.anchor.map(|a| new_pos[a]);
    }

    /// Scroll so that `i` is visible, given `rows` visible rows.
    pub(crate) fn ensure_visible(&mut self, i: usize, rows: usize) {
        if i < self.scroll {
            self.scroll = i;
        } else if rows > 0 && i >= self.scroll + rows {
            self.scroll = i + 1 - rows;
        }
    }
}

/// Compute the new index of item `c` after moving item `from` to position `to`.
pub(crate) fn reindex(c: usize, from: usize, to: usize) -> usize {
    if c == from {
        to
    } else if from < to && c > from && c <= to {
        c - 1
    } else if from > to && c >= to && c < from {
        c + 1
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Build a playlist from titles, with a current index and selected rows.
    fn pl(titles: &[&str], current: Option<usize>, selected: &[usize]) -> Playlist {
        Playlist {
            tracks: titles
                .iter()
                .map(|t| Track {
                    path: PathBuf::from(format!("/m/{t}.mp3")),
                    title: t.to_string(),
                    duration: None,
                    artist: None,
                    title_tag: None,
                    album: None,
                })
                .collect(),
            current,
            selected: selected.iter().copied().collect(),
            anchor: None,
            scroll: 0,
        }
    }

    fn titles(p: &Playlist) -> Vec<String> {
        p.tracks.iter().map(|t| t.title.clone()).collect()
    }

    #[test]
    fn remove_selected_drops_rows_and_remaps_current() {
        // Remove rows 1 and 3 of [a b c d e], current = c (2).
        let mut p = pl(&["a", "b", "c", "d", "e"], Some(2), &[1, 3]);
        p.remove_selected();
        assert_eq!(titles(&p), ["a", "c", "e"]);
        assert_eq!(p.current, Some(1)); // c moved from index 2 → 1
        assert!(p.selected.is_empty());
    }

    #[test]
    fn crop_keeps_only_selected() {
        // Keep rows 1 and 3 of [a b c d e], current = b (1).
        let mut p = pl(&["a", "b", "c", "d", "e"], Some(1), &[1, 3]);
        p.crop_to_selection();
        assert_eq!(titles(&p), ["b", "d"]);
        assert_eq!(p.current, Some(0)); // b kept, now at 0
        assert_eq!(p.selected, [0, 1].into_iter().collect());
    }

    #[test]
    fn invert_selection_flips_membership() {
        let mut p = pl(&["a", "b", "c", "d"], None, &[0, 2]);
        p.invert_selection();
        assert_eq!(p.selected, [1, 3].into_iter().collect());
    }

    #[test]
    fn sort_by_title_keeps_current_and_selection_on_their_tracks() {
        // [d b a c], current = "a" (2), selected = {"d"(0), "a"(2)}.
        let mut p = pl(&["d", "b", "a", "c"], Some(2), &[0, 2]);
        p.sort_by_key(|t| t.title.clone());
        assert_eq!(titles(&p), ["a", "b", "c", "d"]);
        assert_eq!(p.current, Some(0)); // "a" now at 0
        assert_eq!(p.selected, [0, 3].into_iter().collect()); // "a"→0, "d"→3
    }

    #[test]
    fn select_range_covers_anchor_to_target() {
        let mut p = pl(&["a", "b", "c", "d", "e"], None, &[]);
        p.select_only(1); // anchor = 1
        p.select_range(3);
        assert_eq!(p.selected, [1, 2, 3].into_iter().collect());
    }

    #[test]
    fn reindex_tracks_the_moved_and_shifted_items() {
        // Move item 0 → 3 in a 5-list: 0 lands at 3; 1,2,3 shift down one.
        assert_eq!(reindex(0, 0, 3), 3);
        assert_eq!(reindex(1, 0, 3), 0);
        assert_eq!(reindex(3, 0, 3), 2);
        assert_eq!(reindex(4, 0, 3), 4); // outside the moved range
        // Move item 4 → 1: 4 lands at 1; 1,2,3 shift up one.
        assert_eq!(reindex(4, 4, 1), 1);
        assert_eq!(reindex(1, 4, 1), 2);
        assert_eq!(reindex(0, 4, 1), 0);
    }
}
