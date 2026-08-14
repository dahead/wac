//! A small self-drawn context menu: a panel of text rows with a hover highlight,
//! rendered with the bitmap font + tinted fills and clamped to the window canvas.

use render::Sprite;

const ROW_H: f32 = 9.0;
/// Tighter row height for long lists (e.g. EQ presets) that must fit a window.
const ROW_H_COMPACT: f32 = 6.0;
const PAD_X: f32 = 4.0;
const PAD_Y: f32 = 2.0;

const BG: [f32; 4] = [0.10, 0.11, 0.15, 0.96];
const HOVER: [f32; 4] = [0.0, 0.0, 0.78, 1.0];
const TEXT: [f32; 4] = [0.90, 0.91, 0.96, 1.0];
const TEXT_DIM: [f32; 4] = [0.45, 0.45, 0.50, 1.0];

/// One menu entry: a label, the action it triggers, and whether it's selectable.
#[derive(Debug, Clone, Copy)]
pub struct Item<A> {
    pub label: &'static str,
    pub action: A,
    pub enabled: bool,
}

/// An open context menu positioned in canvas space.
#[derive(Debug)]
pub struct Menu<A> {
    items: Vec<Item<A>>,
    x: f32,
    y: f32,
    w: f32,
    row_h: f32,
    hovered: Option<usize>,
}

impl<A: Copy> Menu<A> {
    /// Open a menu at `(px, py)`, clamped to fit within `canvas`.
    pub fn new(px: f32, py: f32, items: Vec<Item<A>>, canvas: (f32, f32)) -> Self {
        // Fall back to the compact row height when the list wouldn't fit the
        // canvas at full height (e.g. the main options menu in the 116px
        // window).
        let row_h = if items.len() as f32 * ROW_H + 2.0 * PAD_Y > canvas.1 {
            ROW_H_COMPACT
        } else {
            ROW_H
        };
        Self::build(px, py, items, canvas, row_h)
    }

    /// Like [`Menu::new`] but with a tighter row height, so a long list still
    /// fits a short window (used for the EQ preset dropdown).
    pub fn compact(px: f32, py: f32, items: Vec<Item<A>>, canvas: (f32, f32)) -> Self {
        Self::build(px, py, items, canvas, ROW_H_COMPACT)
    }

    fn build(px: f32, py: f32, items: Vec<Item<A>>, canvas: (f32, f32), row_h: f32) -> Self {
        let cw = skin::font::CHAR_W as f32;
        let longest = items
            .iter()
            .map(|i| i.label.chars().count())
            .max()
            .unwrap_or(4);
        let w = longest as f32 * cw + 2.0 * PAD_X;
        let h = items.len() as f32 * row_h + 2.0 * PAD_Y;
        let x = (px).min(canvas.0 - w).max(0.0);
        let y = (py).min(canvas.1 - h).max(0.0);
        Self {
            items,
            x,
            y,
            w,
            row_h,
            hovered: None,
        }
    }

    fn height(&self) -> f32 {
        self.items.len() as f32 * self.row_h + 2.0 * PAD_Y
    }

    /// Row index under `(px, py)`, if any.
    fn row_at(&self, px: f32, py: f32) -> Option<usize> {
        if px < self.x || px >= self.x + self.w {
            return None;
        }
        let r = ((py - (self.y + PAD_Y)) / self.row_h).floor();
        if r < 0.0 {
            return None;
        }
        let i = r as usize;
        (i < self.items.len()).then_some(i)
    }

    /// Update the hovered row from the cursor.
    pub fn hover(&mut self, px: f32, py: f32) {
        self.hovered = self.row_at(px, py);
    }

    /// The action under `(px, py)`, if it's an enabled item.
    pub fn action_at(&self, px: f32, py: f32) -> Option<A> {
        self.row_at(px, py)
            .filter(|&i| self.items[i].enabled)
            .map(|i| self.items[i].action)
    }

    /// Move the keyboard selection by `delta` rows (wrapping), skipping
    /// disabled items. The selection shares the mouse-hover highlight.
    pub fn move_sel(&mut self, delta: i32) {
        let n = self.items.len() as i32;
        if n == 0 {
            return;
        }
        // No selection yet: Down starts at the top row, Up at the bottom.
        let mut i = self
            .hovered
            .map_or(if delta > 0 { -1 } else { 0 }, |i| i as i32);
        for _ in 0..n {
            i = (i + delta).rem_euclid(n);
            if self.items[i as usize].enabled {
                self.hovered = Some(i as usize);
                return;
            }
        }
    }

    /// The action of the selected (highlighted) row, if it's enabled.
    pub fn selected_action(&self) -> Option<A> {
        self.hovered
            .filter(|&i| self.items[i].enabled)
            .map(|i| self.items[i].action)
    }

    /// Sprites for the menu (panel, hover bar, labels).
    pub fn sprites(&self) -> Vec<Sprite<'static>> {
        let mut out = vec![Sprite::fill([self.x, self.y, self.w, self.height()], BG)];
        for (i, item) in self.items.iter().enumerate() {
            let ry = self.y + PAD_Y + i as f32 * self.row_h;
            if self.hovered == Some(i) && item.enabled {
                out.push(Sprite::fill([self.x, ry, self.w, self.row_h], HOVER));
            }
            let tint = if item.enabled { TEXT } else { TEXT_DIM };
            push_text(&mut out, item.label, self.x + PAD_X, ry + 1.0, tint);
        }
        out
    }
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
