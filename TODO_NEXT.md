# TODO next — Visualizer polish + keyboard menu navigation

Planned 2026-06-08, to pick up next session. Three items remain from the ROADMAP "minor loose
ends"; the rest of that list was already implemented (EQ/PL toggle buttons reopen via
`App::toggle_window`, balance slider fully wired, playlist scrollbar thumb draggable, EQ AUTO
per-track presets done in commit `a6e6b5b`). EQ/prefs window context-menus + submenus are
**deferred** (need a UX decision on the open-trigger, since menus are GUI-button-driven, not
right-click).

## 1. Oscilloscope line interpolation

`visualizer_sprites` in `app/src/main_window.rs` (`VizMode::Scope` arm, ~871-880) plots one 1×1
`Sprite::fill` per sample. Replace with a **connected line**: for each column `i`, fill the vertical
span between the previous sample's y and the current sample's y (height = `|y_prev − y_cur| + 1`),
matching Winamp's continuous trace. Keep the `col(18)` color and existing `mid`/clamp math; only the
plotting loop changes. Factor the per-column span calc so it's unit-testable.

## 2. Spectrum peak-hold dots

Per-bar peak that rises to the bar height and decays each frame:
- **State:** `viz_peaks: Vec<f32>` on `App` (`app/src/main.rs`), init empty.
- **Update:** in the viz loop (`app/src/app_main.rs:158-173`, by `self.analyzer.compute(&samples, VIS_BARS)`),
  resize to bar count and `peak = bar.max(peak - DECAY)` (small per-frame `DECAY`; loop ~20 fps).
- **Draw:** add a `peaks: &[f32]` param to `visualizer_sprites`; in the `VizMode::Spectrum` arm
  (~856-870), after the bar loop, draw a 1px cap per bar at the peak height using `col(23)`
  (viscolor index 23 = canonical analyzer-peak color). Pass `&self.viz_peaks` at the call site.

## 3. Keyboard navigation for menus

Menus still **open** by GUI button click (unchanged); add ↑/↓/Enter/Esc to drive an open menu.

**`app/src/menu.rs`** — reuse `hovered: Option<usize>` as the keyboard cursor (the hover highlight in
`sprites()` line 103 already renders it). Add:
- `move_sel(&mut self, delta: i32)` — move `hovered` ±1, skipping `!enabled`, wrapping; from `None`,
  `+1` → first enabled, `-1` → last enabled.
- `selected_action(&self) -> Option<A>` — `hovered` row's action if enabled.

**Per-window key interception** — when a window's menu is open, capture `KeyboardInput` (Pressed)
and `return` so global shortcuts don't fire:
- **Main Options** (`self.menu`): add a `KeyboardInput` arm inside the existing `if self.menu.is_some()`
  block in `App::main_event` (`app/src/app_main.rs:419-450`). Enter → `self.invoke(action, event_loop)`.
- **EQ presets** (`self.eq_menu`): same pattern near the `eq_menu` hover/click block in
  `app/src/app_eq.rs` (~250-270). Enter → apply selected preset via the existing dispatch.
- **Playlist flyouts** (`self.pl_menu_open: Option<PlButton>` + `self.pl_menu_hover: Option<usize>`):
  not a `Menu<A>` — navigate the index directly in the flyout-open block of `app/src/app_playlist.rs`
  (~261-285): Up/Down adjust `pl_menu_hover` in `0..FLYOUT_LEN`, Enter →
  `self.playlist_flyout(open, hover, event_loop)`, Escape → clear `pl_menu_open`.

`NamedKey::{ArrowUp,ArrowDown,Enter,Escape}` — `NamedKey` already imported in these files.

## Files touched
- `app/src/main_window.rs` — scope line; peak dots + `peaks` param on `visualizer_sprites`.
- `app/src/main.rs` — `viz_peaks: Vec<f32>` on `App`.
- `app/src/app_main.rs` — peak update + pass `&self.viz_peaks`; keyboard arm in Options-menu block.
- `app/src/menu.rs` — `move_sel` + `selected_action`.
- `app/src/app_eq.rs` — keyboard arm for `eq_menu`.
- `app/src/app_playlist.rs` — keyboard arm for the flyout index.

## Verification
1. **Unit tests (headless, primary):**
   - `main_window.rs`: feed `visualizer_sprites` a known scope buffer (ramp/step) → assert connected
     vertical spans, not isolated dots. Feed known bars + peaks → assert a peak cap at the expected
     y per bar using `col(23)`.
   - `menu.rs`: a `Menu` with disabled rows → assert `move_sel` wraps/skips disabled and
     `selected_action` returns the right action (`None` on disabled/`None`).
2. `cargo test`, `cargo clippy --all-targets`; match local rustfmt style (no blanket `cargo fmt`).
3. **Visual smoke (Hyprland):** `cargo run -p app`, play a track — continuous scope line; bars show
   falling peak caps. Open Options / EQ PRESETS / a playlist flyout; drive each with ↑/↓/Enter/Esc.
4. `cargo run -p app -- --shot /tmp/main.png` still renders a clean main frame (viz flat without
   audio, expected).

## Commit (prefs: on `main`, explicit paths, `--no-gpg-sign`)
Two commits: `feat(viz): connected oscilloscope line + spectrum peak-hold dots` and
`feat(menu): keyboard navigation for option/preset/flyout menus`. Also refresh the stale
`ROADMAP.md` Phase 7 / Conjure deferral notes for items now done.
