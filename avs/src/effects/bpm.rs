//! **Custom BPM** (`r_bpm`): doesn't draw — it rewrites the beat flag for the
//! effects after it in the same list, via [`Effect::beat_override`] (the
//! original's `SET_BEAT`/`CLR_BEAT` render-return flags). Three modes:
//! arbitrary (a fixed millisecond metronome replacing real beats), skip (pass
//! every Nth beat), and invert. "Skip first" swallows the first N beats after
//! load in every mode.

use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

/// Custom BPM (`r_bpm`).
#[derive(Debug)]
pub struct CustomBpm {
    pub enabled: bool,
    /// Fixed metronome: a beat every `arb_val` ms, real beats suppressed.
    pub arbitrary: bool,
    /// Pass only every `skip_val + 1`th real beat.
    pub skip: bool,
    /// Beat on quiet frames, quiet on beats.
    pub invert: bool,
    /// Metronome interval in milliseconds.
    pub arb_val: i32,
    /// Number of beats skipped between passed beats.
    pub skip_val: i32,
    /// Swallow this many beats after load before doing anything.
    pub skipfirst: i32,
    count: i32,
    skip_count: i32,
    /// The metronome's last tick, in ms of [`Frame::time`] (`GetTickCount`
    /// in the original; `None` until the first frame arms it).
    arb_last_ms: Option<f64>,
    out: Option<bool>,
}

impl Default for CustomBpm {
    fn default() -> Self {
        // The original's constructor defaults: 120 BPM metronome.
        Self {
            enabled: true,
            arbitrary: true,
            skip: false,
            invert: false,
            arb_val: 500,
            skip_val: 1,
            skipfirst: 0,
            count: 0,
            skip_count: 0,
            arb_last_ms: None,
            out: None,
        }
    }
}

impl CustomBpm {
    pub fn from_config(cfg: &[u8]) -> Self {
        let mut vals = super::cfg_ints(cfg);
        let mut next = |d: i32| vals.next().unwrap_or(d);
        Self {
            enabled: next(1) != 0,
            arbitrary: next(1) != 0,
            skip: next(0) != 0,
            invert: next(0) != 0,
            arb_val: next(500),
            skip_val: next(1),
            skipfirst: next(0),
            ..Self::default()
        }
    }

    fn compute(&mut self, f: &Frame) -> Option<bool> {
        if !self.enabled {
            return None;
        }
        if f.is_beat {
            self.count += 1;
        }
        if self.skipfirst != 0 && self.count <= self.skipfirst {
            return if f.is_beat { Some(false) } else { None };
        }
        if self.arbitrary {
            let now = f.time * 1000.0;
            let last = *self.arb_last_ms.get_or_insert(now);
            if now > last + self.arb_val as f64 {
                self.arb_last_ms = Some(now);
                return Some(true);
            }
            return Some(false);
        }
        if self.skip {
            if f.is_beat {
                self.skip_count += 1;
                if self.skip_count > self.skip_val {
                    self.skip_count = 0;
                    return Some(true);
                }
            }
            return Some(false);
        }
        if self.invert {
            return Some(!f.is_beat);
        }
        None
    }
}

impl Effect for CustomBpm {
    fn name(&self) -> &str {
        "Custom BPM"
    }

    fn render(&mut self, f: &Frame, _fb: &mut Framebuffer) -> RenderOut {
        self.out = self.compute(f);
        RenderOut::NoSwap
    }

    fn beat_override(&self) -> Option<bool> {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vis_api::VisData;

    fn feed(e: &mut CustomBpm, beat: bool, time: f64) -> Option<bool> {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: beat,
            frame: 0,
            time,
        };
        e.render(&f, &mut Framebuffer::new(4, 4));
        e.beat_override()
    }

    #[test]
    fn invert_flips_the_beat() {
        let mut e = CustomBpm {
            arbitrary: false,
            invert: true,
            ..CustomBpm::default()
        };
        assert_eq!(feed(&mut e, true, 0.0), Some(false));
        assert_eq!(feed(&mut e, false, 0.1), Some(true));
    }

    #[test]
    fn skip_passes_every_second_beat() {
        let mut e = CustomBpm {
            arbitrary: false,
            skip: true,
            skip_val: 1,
            ..CustomBpm::default()
        };
        assert_eq!(feed(&mut e, true, 0.0), Some(false)); // skipped
        assert_eq!(feed(&mut e, false, 0.1), Some(false));
        assert_eq!(feed(&mut e, true, 0.2), Some(true)); // passed
        assert_eq!(feed(&mut e, true, 0.3), Some(false)); // skipped again
    }

    #[test]
    fn arbitrary_ticks_on_the_interval() {
        let mut e = CustomBpm {
            arb_val: 500,
            ..CustomBpm::default()
        };
        assert_eq!(feed(&mut e, true, 0.0), Some(false)); // arms the timer
        assert_eq!(feed(&mut e, true, 0.3), Some(false)); // real beats suppressed
        assert_eq!(feed(&mut e, false, 0.6), Some(true)); // 600ms > 500ms tick
        assert_eq!(feed(&mut e, false, 0.7), Some(false)); // timer rearmed
    }

    #[test]
    fn skipfirst_swallows_early_beats() {
        let mut e = CustomBpm {
            arbitrary: false,
            invert: true,
            skipfirst: 2,
            ..CustomBpm::default()
        };
        assert_eq!(feed(&mut e, true, 0.0), Some(false)); // beat 1 swallowed
        assert_eq!(feed(&mut e, false, 0.1), None); // no beat: hands off
        assert_eq!(feed(&mut e, true, 0.2), Some(false)); // beat 2 swallowed
        assert_eq!(feed(&mut e, false, 0.3), None); // count must *exceed* skipfirst
        assert_eq!(feed(&mut e, true, 0.4), Some(false)); // beat 3: inverting now
        assert_eq!(feed(&mut e, false, 0.5), Some(true)); // quiet frame → beat
    }

    #[test]
    fn override_reaches_later_siblings_in_a_list() {
        use crate::effect::EffectList;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};

        struct Probe(Arc<AtomicU32>);
        impl Effect for Probe {
            fn name(&self) -> &str {
                "probe"
            }
            fn render(&mut self, f: &Frame, _fb: &mut Framebuffer) -> RenderOut {
                if f.is_beat {
                    self.0.fetch_add(1, Ordering::Relaxed);
                }
                RenderOut::NoSwap
            }
        }

        let beats_seen = Arc::new(AtomicU32::new(0));
        let mut list = EffectList::new();
        list.push(Box::new(CustomBpm {
            arbitrary: false,
            invert: true,
            ..CustomBpm::default()
        }));
        list.push(Box::new(Probe(beats_seen.clone())));

        let data = VisData::default();
        let mut fb = Framebuffer::new(4, 4);
        for (beat, time) in [(true, 0.0), (false, 0.1), (true, 0.2)] {
            let f = Frame {
                data: &data,
                is_beat: beat,
                frame: 0,
                time,
            };
            list.render(&f, &mut fb);
        }
        // Inverted: only the one quiet frame reads as a beat downstream.
        assert_eq!(beats_seen.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn disabled_never_overrides() {
        let mut e = CustomBpm {
            enabled: false,
            ..CustomBpm::default()
        };
        assert_eq!(feed(&mut e, true, 0.0), None);
        assert_eq!(feed(&mut e, false, 0.6), None);
    }
}
