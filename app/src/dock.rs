//! Magnetic window docking geometry (Winamp-style edge snapping).
//!
//! Pure, platform-independent math: given a window being moved and the other
//! open windows as anchors, compute the snapped position. The `set_outer_position`
//! wiring lives in `app_windows.rs` (`finish_drag` and friends) and only runs on
//! platforms that allow absolute positioning (Windows / macOS / Linux-X11 —
//! **not** Wayland, which forbids client-set positions).
//!
//! The **dragged** window is never repositioned during the drag — on Windows
//! the interactive move runs in the OS modal loop, and moving that window
//! mid-loop fights it (it sticks / can't be pulled off a snap). Its docked
//! *companions* are a different matter: they aren't in the modal loop, so they
//! follow the drag live (`move_group_live`). Magnetic snapping of a window
//! dragged alone is applied once when the drag *ends*. Snapping is per-axis and
//! idempotent — snapping an already-aligned window returns the same position —
//! so applying the result can't start a feedback loop.

/// A window rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    fn right(&self) -> i32 {
        self.x + self.w
    }
    fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

/// Snap distance in physical pixels: edges closer than this magnetically align.
pub const SNAP: i32 = 16;

/// The nearest snapped `(x, y)` for window `m` against the `anchors`, or `m`'s
/// own position if nothing is within [`SNAP`]. X and Y snap independently, each
/// to the closest candidate edge across all anchors.
pub fn snapped(m: Rect, anchors: &[Rect]) -> (i32, i32) {
    // (chosen value, distance to it). Start just past SNAP so "no snap" wins ties.
    let mut bx = (m.x, SNAP + 1);
    let mut by = (m.y, SNAP + 1);
    let consider = |best: &mut (i32, i32), value: i32, dist: i32| {
        if dist <= SNAP && dist < best.1 {
            *best = (value, dist);
        }
    };
    for a in anchors {
        // Snap X only when the windows are vertically near (same row band), and
        // snap Y only when horizontally near (same column band) — otherwise a
        // far-off window shouldn't tug this one.
        let near_vert = m.y < a.bottom() + SNAP && a.y < m.bottom() + SNAP;
        let near_horiz = m.x < a.right() + SNAP && a.x < m.right() + SNAP;
        if near_vert {
            // align left edges / right edges / dock to a's left or right side.
            consider(&mut bx, a.x, (m.x - a.x).abs());
            consider(&mut bx, a.right() - m.w, (m.right() - a.right()).abs());
            consider(&mut bx, a.right(), (m.x - a.right()).abs());
            consider(&mut bx, a.x - m.w, (m.right() - a.x).abs());
        }
        if near_horiz {
            // align top edges / bottom edges / dock above or below a.
            consider(&mut by, a.y, (m.y - a.y).abs());
            consider(&mut by, a.bottom() - m.h, (m.bottom() - a.bottom()).abs());
            consider(&mut by, a.bottom(), (m.y - a.bottom()).abs());
            consider(&mut by, a.y - m.h, (m.bottom() - a.y).abs());
        }
    }
    (bx.0, by.0)
}

/// Whether `m` is flush-docked against `a` (adjacent on a side, overlapping on
/// the perpendicular axis), within `tol` px. Used to decide which companions
/// follow the main window when it's dragged.
pub fn is_docked(m: Rect, a: Rect, tol: i32) -> bool {
    let v_overlap = m.y < a.bottom() && a.y < m.bottom();
    let h_overlap = m.x < a.right() && a.x < m.right();
    let touch_x = (m.right() - a.x).abs() <= tol || (m.x - a.right()).abs() <= tol;
    let touch_y = (m.bottom() - a.y).abs() <= tol || (m.y - a.bottom()).abs() <= tol;
    (h_overlap && touch_y) || (v_overlap && touch_x)
}

/// The windows that must move rigidly with `dragged`, as indices into `rects`.
///
/// Winamp's attachment graph is a **tree rooted at the main window**: dragging a
/// window carries the windows hanging *off* it (further from the root), never
/// the ones between it and the root. That asymmetry is what lets a docked
/// secondary window be pulled free again — without it, dragging the playlist
/// would drag its whole cluster (main window included) and nothing could ever be
/// undocked.
///
/// So: take `dragged`'s docked cluster, then subtract everything still reachable
/// from `root` without passing through `dragged`. Dragging the root itself
/// carries the entire cluster.
pub fn drag_group(rects: &[Rect], dragged: usize, root: Option<usize>, tol: i32) -> Vec<usize> {
    if dragged >= rects.len() {
        return Vec::new();
    }
    let cluster = reachable(rects, dragged, None, tol);
    let anchored = match root {
        Some(r) if r < rects.len() && r != dragged => reachable(rects, r, Some(dragged), tol),
        _ => vec![false; rects.len()],
    };
    (0..rects.len())
        .filter(|&i| i != dragged && cluster[i] && !anchored[i])
        .collect()
}

/// Flood-fill the docked-adjacency graph from `start`, optionally treating
/// `skip` as absent (so paths *through* it don't connect).
fn reachable(rects: &[Rect], start: usize, skip: Option<usize>, tol: i32) -> Vec<bool> {
    let mut seen = vec![false; rects.len()];
    seen[start] = true;
    loop {
        let mut added = false;
        for i in 0..rects.len() {
            if seen[i] || skip == Some(i) {
                continue;
            }
            let touches = (0..rects.len()).any(|j| {
                seen[j]
                    && (is_docked(rects[i], rects[j], tol) || is_docked(rects[j], rects[i], tol))
            });
            if touches {
                seen[i] = true;
                added = true;
            }
        }
        if !added {
            return seen;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Rect = Rect {
        x: 100,
        y: 100,
        w: 275,
        h: 116,
    };

    #[test]
    fn eq_near_bottom_left_snaps_flush_below() {
        // EQ dragged to just below + slightly off from the main window.
        let eq = Rect::new(104, 210, 275, 116); // ~6px right, ~6px below the gap
        let (x, y) = snapped(eq, &[MAIN]);
        assert_eq!(x, 100, "left edges align");
        assert_eq!(y, 216, "stacks flush below main (100+116)");
    }

    #[test]
    fn far_window_does_not_snap() {
        let far = Rect::new(900, 900, 275, 116);
        assert_eq!(snapped(far, &[MAIN]), (900, 900));
    }

    #[test]
    fn already_aligned_is_idempotent() {
        let docked = Rect::new(100, 216, 275, 116); // flush below, left-aligned
        assert_eq!(snapped(docked, &[MAIN]), (100, 216));
    }

    #[test]
    fn snaps_to_right_side_when_alongside() {
        // A window dragged just past main's right edge, vertically aligned.
        let side = Rect::new(378, 103, 275, 116);
        let (x, y) = snapped(side, &[MAIN]);
        assert_eq!(x, 375, "docks to main's right edge (100+275)");
        assert_eq!(y, 100, "top edges align");
    }

    /// Winamp's default stack: main, EQ flush below it, playlist below the EQ.
    fn stack() -> Vec<Rect> {
        vec![
            MAIN,                          // 0: main   y 100..216
            Rect::new(100, 216, 275, 116), // 1: eq     y 216..332
            Rect::new(100, 332, 275, 232), // 2: pl     y 332..564
        ]
    }

    #[test]
    fn dragging_main_carries_the_whole_stack() {
        assert_eq!(drag_group(&stack(), 0, Some(0), 2), vec![1, 2]);
    }

    #[test]
    fn dragging_the_eq_carries_only_what_hangs_off_it() {
        // The playlist is further from the root than the EQ, so it follows;
        // the main window anchors the other side and stays put.
        assert_eq!(drag_group(&stack(), 1, Some(0), 2), vec![2]);
    }

    #[test]
    fn dragging_the_leaf_detaches_it_alone() {
        // The regression this guards: the playlist used to take its whole
        // cluster along, so it could never be undocked.
        assert!(drag_group(&stack(), 2, Some(0), 2).is_empty());
    }

    #[test]
    fn siblings_do_not_carry_each_other() {
        // EQ below main, playlist to main's right: both are root children.
        let rects = [
            MAIN,
            Rect::new(100, 216, 275, 116),
            Rect::new(375, 100, 275, 232),
        ];
        assert!(drag_group(&rects, 1, Some(0), 2).is_empty());
        assert_eq!(drag_group(&rects, 0, Some(0), 2), vec![1, 2]);
    }

    #[test]
    fn undocked_window_drags_alone() {
        let rects = [MAIN, Rect::new(900, 900, 275, 116)];
        assert!(drag_group(&rects, 1, Some(0), 2).is_empty());
        assert!(drag_group(&rects, 0, Some(0), 2).is_empty());
    }

    #[test]
    fn first_run_stack_docks_every_window_at_double_size() {
        // The magnified stack must step by the *magnified* height (232), not by
        // the canvas height — otherwise the EQ overlaps main instead of docking.
        let step = 232;
        let rects = [
            Rect::new(120, 80, 550, 232),
            Rect::new(120, 80 + step, 550, 232),
            Rect::new(120, 80 + 2 * step, 550, 464),
        ];
        assert_eq!(drag_group(&rects, 0, Some(0), 2), vec![1, 2]);
    }

    #[test]
    fn is_docked_detects_flush_below() {
        let eq = Rect::new(100, 216, 275, 116);
        assert!(is_docked(eq, MAIN, 2));
        let floating = Rect::new(100, 400, 275, 116);
        assert!(!is_docked(floating, MAIN, 2));
    }
}
