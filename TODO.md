# TODO

Known bugs and follow-up work, deferred for the future.

## Bugs

- **macOS: `Ctrl+D` double-size hotkey does nothing.** The double-size toggle works on Linux but
  the `Ctrl+D` shortcut is not picked up on macOS. (Toggling double size from the settings panel
  still works.)

## Platform testing

- **Windows: the whole app is untested.** It builds (see `scripts/build.ps1`), but no feature has
  been exercised on Windows yet. Needs a full pass: audio (WASAPI), rendering (DX12/Vulkan), config
  path (`%APPDATA%\wac`), `.dll` plugin loading, and the UI/menus.
- **macOS: ran well.** General usage is good; recursive directory adding to the playlist was
  implemented and works on macOS.

## Future features

- ~~**Remember window positions / visibility.**~~ **Done** (2026-06-04): which windows are open is
  persisted and restored (first run = Winamp layout, no DSP); per-OS outer positions are saved/restored
  on Windows/macOS/X11. Wayland still can't restore absolute coordinates (forbidden) — visibility is
  portable, coordinates are not.
- **App icon for the binary.** Ship a proper application/window icon (on macOS the binary currently
  shows the generic terminal icon).
- **Autostart as an option.** Optional launch-on-login: Windows registry `Run` key, Linux systemd
  user unit / XDG autostart, macOS LaunchAgent.

## Code organization

**Split source files over 500 LOC into smaller per-concern modules.** Purely structural — no behavior
change. Sizes below are from `wc -l` at the time of writing. Tackle `main.rs` first; the rest are
lower priority.

> **Exclude `skin/src/sprites.rs` (~1585 LOC).** It's *generated* by `skin/tools/gen_sprites.py`
> (see `CLAUDE.md`); a hand-split would be overwritten on the next regen.

> **Visibility caveat for `impl App` splits:** an inherent method becomes private to the module its
> `impl` block lives in. When the `impl App` is spread across files, any method called from another
> file must be `pub(crate)` (or `pub(super)`), or the build fails with privacy errors. Bump
> visibility as you move methods.

### `app/src/main.rs` — ~3994 LOC (highest priority)

One ~2200-LOC `impl App` plus many free functions. Extract free items first, then carve `impl App`
into per-window blocks (each file gets its own `impl App { … }`):

- `view.rs` — `View` struct + impl; `is_wayland`, `positioning_supported`, `view_rect`;
  `FIRST_RUN_*_POS`, `DOCK_TOLERANCE`.
- `playlist_model.rs` — `Track`, `Playlist` (struct + impl + its unit tests), `reindex`.
- `cli.rs` — `Args`, `Args::parse`, `parse_action`, `env_flag`.
- `shots.rs` — headless debug tools: `do_probe`, `do_selftest`, `save_screenshot`,
  `save_eq_screenshot`, `save_pl_screenshot`, `save_prefs_screenshot`, `save_settings_screenshot`.
- `tracks.rs` — `track_from`, `is_audio_path`, `collect_tracks`, `collect_audio_recursive`,
  `find_demo`, `discover_skins`, `font_alpha_mask`, `upload_skin_textures`, `AUDIO_EXTS`.
- `app_main.rs` — `main_ui`, `main_display_state`, `redraw_main`, `activate`, `handle_key`,
  `jump_key`/`jump_match`/`update_jump_match`, `main_event`, `toggle_shade`, `apply_main_region_mask`,
  `open_menu`, `invoke`.
- `app_eq.rs` — `eq_ui`, `redraw_eq`, `toggle_eq_shade`, `open_eq_presets`, `eq_preset_action`,
  `apply_eq_preset`, `apply_eq_gains`, `load_eq_preset_file`, `save_eq_preset_file`, `set_eq_slider`,
  `draw_eq_graph`, `eq_event`, `auto_apply_eq_preset`.
- `app_playlist.rs` — `redraw_pl`, `toggle_pl_shade`, `track_at_row`, `pl_event`, `reorder`,
  `play_index`, `save_playlist`, `load_playlist`, `advance`, `next_index`, `enqueue_next`,
  `new_pl_view`, `playlist_flyout`.
- `app_prefs.rs` — `redraw_prefs`, `close_prefs`, `begin_param_step`, `step_param`, `prefs_event`.
- `app_settings.rs` — `redraw_settings`, `apply_setting`, `settings_event`.
- `app_windows.rs` — `toggle_window`, `restore_positions`, `apply_always_on_top`, `window_level`,
  `handle_dock_move`, `move_docked_group`, `snap_secondary`, `toggle_double_size`, `ui_scale`.
- `main.rs` keeps: `main()`, the `App`/`Startup` defs (or move to `app_state.rs`), `App::new`,
  `save_config`/`dsp_state`, `load_skin`/`cycle_skin`, `impl ApplicationHandler for App`,
  `init_tracing`, and the `mod` declarations.

### `render/src/lib.rs` — ~1334 LOC

- `gpu.rs` — `Gpu`, the `GPU` `OnceLock` + init, `Pipelines`, `create_bind_group_layout`,
  `create_pipeline`, `create_mask_pipeline`, `build_pipeline`, `create_mask_layout`, `create_sampler`.
- `capture.rs` — `capture_offscreen`, `capture_offscreen_masked`.
- `batch.rs` — `Vertex`, `build_quads`, `blit_quad`, `Uploader`, `begin_clear_pass`, `SceneTarget`,
  `TextureEntry`.
- `shader.wgsl` — move the `SHADER` WGSL out via `include_str!`.
- `lib.rs` keeps `Sprite`, `Renderer` (+ `render`/`resize`), public re-exports, `WHITE`/`NO_TINT`.

### `audio/src/lib.rs` — ~778 LOC

- `engine.rs` — the `AudioEngine` impl (public command API), `AudioError`, `DspInit`.
- `stream.rs` — `build_stream`, `fill`, `plugin_dir`.
- `thread.rs` — `decoder_thread`, `open_track`, `handle_command`.
- `shared.rs` — `Shared`, `Command`, `RELAXED`.
- `lib.rs` keeps the `mod` declarations + public re-exports.

### `app/src/main_window.rs` — ~882 LOC

- `main_window/shade.rs` — `SHADE_*` consts, `shade_sprites`, `shade_hit_test`, `shade_position_from_x`.
- `main_window/display.rs` — `Display`, `display_sprites`, the time/number/marquee bitmap-font drawing.
- `main_window/mod.rs` — `Action`, `Hit`, `Ui`, `VizMode`, the button/toggle/clutter tables,
  `hit_test`, `frame_sprites`, the `*_from_x` slider mappings.

### `app/src/playlist_window.rs` — ~536 LOC (borderline, lowest priority)

- `playlist_window/render.rs` — `frame_sprites`, `chrome`, `tile_h`, `tile_v`, `push`, `push_text`,
  `shade_sprites`; keep layout/hit-test, `Colors`, `Mini`, `PlButton`, and the scroll math in the
  parent file.
