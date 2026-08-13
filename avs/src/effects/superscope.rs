//! Superscope (`r_sscope`) — the flagship EEL-driven render effect. Runs
//! `init`/`frame`/`beat` once per frame and `point` once per scope point,
//! plotting the resulting `(x, y)` with the script-chosen colour (or the
//! cycling palette when the script leaves `red`/`green`/`blue` alone).

use vis_api::{VIS_POINTS, VisData};

use crate::eel::{Context, Program, VarRef};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, rgb};

pub struct Superscope {
    ctx: Context,
    init: Program,
    frame: Program,
    beat: Program,
    point: Program,
    init_done: bool,
    v_n: VarRef,
    v_b: VarRef,
    v_x: VarRef,
    v_y: VarRef,
    v_i: VarRef,
    v_v: VarRef,
    v_w: VarRef,
    v_h: VarRef,
    v_red: VarRef,
    v_green: VarRef,
    v_blue: VarRef,
    v_skip: VarRef,
    v_drawmode: VarRef,
    v_linesize: VarRef,
    /// Cycling palette (already `0x00RRGGBB`); empty ⇒ white.
    colors: Vec<u32>,
    color_pos: f64,
    /// Source select from the AVS `which_ch` field.
    which_ch: i32,
    /// Default draw mode when the script doesn't set `drawmode` (lines vs dots).
    default_lines: bool,
}

impl std::fmt::Debug for Superscope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Superscope").finish_non_exhaustive()
    }
}

impl Superscope {
    /// Build from the four code blocks (point/frame/beat/init).
    pub fn new(point: &str, frame: &str, beat: &str, init: &str) -> Result<Self, String> {
        let mut ctx = Context::new();
        // Pre-register the documented variables so they share registers across blocks.
        let v_n = ctx.var("n");
        let v_b = ctx.var("b");
        let v_x = ctx.var("x");
        let v_y = ctx.var("y");
        let v_i = ctx.var("i");
        let v_v = ctx.var("v");
        let v_w = ctx.var("w");
        let v_h = ctx.var("h");
        let v_red = ctx.var("red");
        let v_green = ctx.var("green");
        let v_blue = ctx.var("blue");
        let v_skip = ctx.var("skip");
        let v_drawmode = ctx.var("drawmode");
        let v_linesize = ctx.var("linesize");
        ctx.var("t");
        let init = ctx.compile(init)?;
        let frame = ctx.compile(frame)?;
        let beat = ctx.compile(beat)?;
        let point = ctx.compile(point)?;
        Ok(Self {
            ctx,
            init,
            frame,
            beat,
            point,
            init_done: false,
            v_n,
            v_b,
            v_x,
            v_y,
            v_i,
            v_v,
            v_w,
            v_h,
            v_red,
            v_green,
            v_blue,
            v_skip,
            v_drawmode,
            v_linesize,
            colors: vec![0x00FF_FFFF],
            color_pos: 0.0,
            which_ch: 2,
            default_lines: true,
        })
    }

    /// Build from a parsed `.avs` Superscope config.
    #[allow(clippy::too_many_arguments)]
    pub fn from_config(
        point: &str,
        frame: &str,
        beat: &str,
        init: &str,
        colors: Vec<u32>,
        which_ch: i32,
        mode: i32,
    ) -> Result<Self, String> {
        let mut s = Self::new(point, frame, beat, init)?;
        if !colors.is_empty() {
            s.colors = colors;
        }
        s.which_ch = which_ch;
        // mode bit 1 selects lines; bit 0 dot. (AVS draws lines by default.)
        s.default_lines = mode != 0;
        Ok(s)
    }

    /// A reasonable default scope (the classic spiral waveform). Time-driven, so
    /// it spins even on silence — kept for tests; the idle default now uses
    /// [`audio_oscilloscope`](Self::audio_oscilloscope).
    pub fn default_scope() -> Self {
        Self::new(
            "d=i+v*0.2; r=t+i*12.566; x=cos(r)*d; y=sin(r)*d; red=1; green=0.6; blue=0.2; drawmode=1",
            "t=t-0.05",
            "",
            "n=256",
        )
        .expect("default scope compiles")
    }

    /// The idle-default scope: a centre-channel waveform line that is flat when
    /// silent and only animates with the signal (no time-driven motion). Pairs
    /// with a FadeOut for trails in [`crate::engine::AvsEngine::default_preset`].
    pub fn audio_oscilloscope() -> Self {
        Self::from_config(
            "x=i*2-1; y=v*0.7",
            "",
            "",
            "n=512",
            vec![0x0040_FF60, 0x0000_C0FF],
            2, // centre waveform
            1, // lines
        )
        .expect("audio oscilloscope compiles")
    }

    /// Current palette colour, cycling over the list (~one colour/64 frames).
    fn palette_color(&mut self) -> u32 {
        if self.colors.len() < 2 {
            return *self.colors.first().unwrap_or(&0x00FF_FFFF);
        }
        let n = self.colors.len();
        let span = 64.0;
        self.color_pos = (self.color_pos + 1.0) % (span * n as f64);
        let f = self.color_pos / span;
        let i = f as usize % n;
        let j = (i + 1) % n;
        let t = f.fract();
        lerp_rgb(self.colors[i], self.colors[j], t)
    }

    /// Sample value `v` at fractional buffer position `pos` for the configured
    /// source/channel, linearly interpolating between adjacent samples. Both
    /// sources map through `yr/128 - 1` exactly as the original does — spectrum
    /// spans `-1..1` too, not `0..1`.
    fn source_value(&self, data: &VisData, pos: f64) -> f64 {
        let spectrum = (self.which_ch & 4) != 0;
        let ch = (self.which_ch & 3) as usize;
        let i0 = (pos as usize).min(VIS_POINTS - 1);
        let i1 = (i0 + 1).min(VIS_POINTS - 1);
        let t = pos - i0 as f64;
        let arr = if spectrum {
            &data.spectrum
        } else {
            &data.waveform
        };
        let pick = |idx: usize| -> f64 {
            match ch {
                0 => arr[0][idx] as f64,
                1 => arr[1][idx] as f64,
                _ => (arr[0][idx] as f64 + arr[1][idx] as f64) * 0.5,
            }
        };
        let yr = pick(i0) * (1.0 - t) + pick(i1) * t;
        yr / 128.0 - 1.0
    }
}

#[inline]
fn lerp_rgb(a: u32, b: u32, t: f64) -> u32 {
    let mix = |sa: u32, sb: u32| -> u8 { (sa as f64 + (sb as f64 - sa as f64) * t) as u8 };
    let (ar, ag, ab) = ((a >> 16) & 255, (a >> 8) & 255, a & 255);
    let (br, bg, bb) = ((b >> 16) & 255, (b >> 8) & 255, b & 255);
    rgb(mix(ar, br), mix(ag, bg), mix(ab, bb))
}

#[inline]
fn chan_u8(c: f64) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0) as u8
}

impl Effect for Superscope {
    fn name(&self) -> &str {
        "Superscope"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let data: &VisData = f.data;
        // Seed every script variable *before* running any code block — frame
        // and beat code may override colour/drawmode, as in the original.
        self.ctx.set(self.v_w, fb.w as f64);
        self.ctx.set(self.v_h, fb.h as f64);
        self.ctx.set(self.v_b, if f.is_beat { 1.0 } else { 0.0 });
        let base = self.palette_color();
        let (br, bg, bb) = ((base >> 16) & 255, (base >> 8) & 255, base & 255);
        self.ctx.set(self.v_red, br as f64 / 255.0);
        self.ctx.set(self.v_green, bg as f64 / 255.0);
        self.ctx.set(self.v_blue, bb as f64 / 255.0);
        self.ctx.set(self.v_skip, 0.0);
        self.ctx.set(self.v_linesize, fb.line_width as f64);
        self.ctx
            .set(self.v_drawmode, if self.default_lines { 1.0 } else { 0.0 });

        if !self.init_done {
            // The original resets `n` to 100 before running init.
            self.ctx.set(self.v_n, 100.0);
            self.ctx.exec(&self.init, data);
            self.init_done = true;
        }
        self.ctx.exec(&self.frame, data);
        if f.is_beat {
            self.ctx.exec(&self.beat, data);
        }

        let n = (self.ctx.get(self.v_n).max(0.0) as usize).min(128 * 1024);
        // Draw with the global render mode (set by a Set Render Mode effect;
        // Replace when no preset ever set one, as in the original).
        let blend = fb.blend_mode;
        let mut prev: Option<(i32, i32)> = None;
        for k in 0..n {
            let i = if n > 1 {
                k as f64 / (n as f64 - 1.0)
            } else {
                0.0
            };
            let v = self.source_value(data, k as f64 * VIS_POINTS as f64 / n as f64);
            self.ctx.set(self.v_i, i);
            self.ctx.set(self.v_v, v);
            self.ctx.set(self.v_skip, 0.0);
            self.ctx.exec(&self.point, data);

            let x = self.ctx.get(self.v_x);
            let y = self.ctx.get(self.v_y);
            let color = rgb(
                chan_u8(self.ctx.get(self.v_red)),
                chan_u8(self.ctx.get(self.v_green)),
                chan_u8(self.ctx.get(self.v_blue)),
            );
            let px = ((x + 1.0) * 0.5 * fb.w as f64) as i32;
            let py = ((y + 1.0) * 0.5 * fb.h as f64) as i32;
            if self.ctx.get(self.v_skip) < 0.00001 {
                if self.ctx.get(self.v_drawmode) < 0.00001 {
                    fb.plot(px, py, color, blend);
                } else if let Some((qx, qy)) = prev {
                    // Line mode draws nothing for the very first point.
                    let lw = (self.ctx.get(self.v_linesize) + 0.5).clamp(1.0, 255.0) as u8;
                    fb.line_w(qx, qy, px, py, color, blend, lw);
                }
            }
            prev = Some((px, py));
        }
        RenderOut::NoSwap
    }
}
