use std::f32::consts::FRAC_PI_2;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use crate::engine::DspInit;
use crate::eq;

use crate::decode;
use crate::resample;
use crate::shared::{Command, RELAXED, Shared};

/// The user plugin directory: `%APPDATA%\wac\plugins` on Windows, else
/// `~/.config/wac/plugins/` (honoring `XDG_CONFIG_HOME`).
#[cfg(windows)]
fn plugin_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wac")
        .join("plugins")
}

#[cfg(not(windows))]
fn plugin_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"));
    base.join("wac").join("plugins")
}

/// Linear ReplayGain multiplier from a dB value, clamped to ±~12 dB.
fn rg_linear(db: f32) -> f32 {
    10.0f32.powf(db / 20.0).clamp(0.1, 4.0)
}

/// Equal-power crossfade gains at normalized position `t` in `[0, 1]`:
/// `(out, in)`. Their squares sum to 1, so total power is constant.
fn xfade_gains(t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    ((t * FRAC_PI_2).cos(), (t * FRAC_PI_2).sin())
}

/// One decoded source feeding the mixer: a decoder + resampler, its own
/// ReplayGain tags, and a small buffer of resampled interleaved output awaiting
/// mix.
struct InputFeed {
    dec: decode::Decoder,
    res: resample::Resampler,
    /// This track's ReplayGain track/album gains in dB (`None` when untagged);
    /// applied per-feed so a crossfade normalizes each track independently.
    rg_track_db: Option<f32>,
    rg_album_db: Option<f32>,
    /// Decoder returned end-of-stream.
    eof: bool,
    /// Resampled interleaved output not yet consumed by the mixer. A `Vec` with
    /// a read cursor rather than a `VecDeque`: every produced sample crosses
    /// this buffer twice, and filling and draining it by whole slices instead of
    /// element by element measures ~10x cheaper (see `bench_pending_buffer`).
    pending: Vec<f32>,
    /// How much of `pending` the mixer has already taken.
    head: usize,
}

/// Per-feed ReplayGain multiplier for `mode` (0=off,1=track,2=album) + `preamp`
/// dB. Falls back to the other tag if the requested one is absent; `1.0` when
/// off or fully untagged. Clamped to ±~12 dB by [`rg_linear`].
fn feed_rg_gain(track: Option<f32>, album: Option<f32>, mode: u32, preamp: f32) -> f32 {
    let base = match mode {
        1 => track.or(album),
        2 => album.or(track),
        _ => return 1.0,
    };
    match base {
        Some(db) => rg_linear(db + preamp),
        None => rg_linear(preamp), // untagged: preamp only (1.0 at 0 dB)
    }
}

impl InputFeed {
    /// Open `path` and publish nothing (the caller decides timeline flips).
    fn open(path: &Path, out_rate: u32, out_ch: usize) -> Option<Self> {
        let dec = match decode::Decoder::open(path) {
            Ok(d) => d,
            Err(e) => {
                tracing::error!(path = %path.display(), error = %e, "failed to open track");
                return None;
            }
        };
        let res = resample::Resampler::new(dec.sample_rate, out_rate, out_ch, &dec.channel_roles);
        let (rg_track_db, rg_album_db) = (dec.rg_track_db, dec.rg_album_db);
        tracing::info!(path = %path.display(), rate = dec.sample_rate,
            channels = dec.channels, layout = ?dec.channel_roles, secs = dec.total_secs,
            rg_track_db = ?rg_track_db, rg_album_db = ?rg_album_db, "loaded track");
        Some(Self {
            dec,
            res,
            rg_track_db,
            rg_album_db,
            eof: false,
            pending: Vec::new(),
            head: 0,
        })
    }

    /// Top up `pending` to at least `want` interleaved samples (or until EOF).
    fn fill_to(&mut self, want: usize, tmp: &mut Vec<f32>) {
        // Retire what the mixer already took, once per top-up. Wholly consumed
        // (the single-feed case) this is a `clear`; mid-crossfade it moves the
        // unread remainder once, not once per sample.
        if self.head > 0 {
            self.pending.drain(..self.head);
            self.head = 0;
        }
        let in_ch = self.dec.channels;
        while self.pending.len() < want && !self.eof {
            match self.dec.next_chunk() {
                Some(chunk) => {
                    tmp.clear();
                    self.res.process(chunk, in_ch, tmp);
                    self.pending.extend_from_slice(tmp);
                }
                None => {
                    self.eof = true;
                    // Flush the resampler so the track's final sub-block tail
                    // isn't dropped (matters for gapless transitions).
                    tmp.clear();
                    self.res.flush(tmp);
                    self.pending.extend_from_slice(tmp);
                }
            }
        }
    }

    /// Interleaved samples the mixer has not taken yet.
    fn unread(&self) -> &[f32] {
        &self.pending[self.head..]
    }

    /// Frames currently buffered.
    fn frames(&self, out_ch: usize) -> usize {
        self.unread().len() / out_ch
    }

    /// EOF reached and nothing left to emit.
    fn drained(&self) -> bool {
        self.eof && self.head >= self.pending.len()
    }

    /// Reset to play from `secs` (re-seek + fresh resampler + clear pending).
    fn restart_at(&mut self, secs: f64, out_rate: u32, out_ch: usize) {
        self.dec.seek(secs);
        self.res = resample::Resampler::new(
            self.dec.sample_rate,
            out_rate,
            out_ch,
            &self.dec.channel_roles,
        );
        self.pending.clear();
        self.head = 0;
        self.eof = false;
    }
}

/// A deferred state transition: the controller keeps draining (so the master
/// fade-out can ring down the buffered tail) until the gain reaches zero, then
/// finalizes the pause/stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    Pause,
    Stop,
}

/// An in-progress crossfade (equal-power). `out_entry` is the outgoing feed's
/// gain at fade start — `1.0` normally, or the carried gain when a rapid skip
/// collapsed a previous fade so the outgoing continues smoothly.
struct Crossfade {
    total: u64,
    pos: u64,
    out_entry: f32,
}

/// Publish a feed's metadata + reset the play timeline (no buffer clear). Used
/// for gapless/crossfade flips and hard loads alike (hard load also clears).
fn publish_track(shared: &Shared, feed: &InputFeed) {
    shared.set_total_secs(feed.dec.total_secs);
    shared.track_rate.store(feed.dec.sample_rate, RELAXED);
    shared.track_kbps.store(feed.dec.bitrate_kbps, RELAXED);
    shared.played_frames.store(0, RELAXED);
    shared.decode_done.store(false, RELAXED);
}

/// Begin (or, mid-fade, retarget) a crossfade into `b`. Flips the timeline to
/// `b` immediately (Winamp shows the incoming track's time at fade start).
/// `bump_advance` is set for *automatic* advances so the UI syncs its current
/// index; manual transitions leave the index to the app.
fn start_crossfade(
    shared: &Shared,
    primary: &mut Option<InputFeed>,
    incoming: &mut Option<InputFeed>,
    xfade: &mut Option<Crossfade>,
    b: InputFeed,
    total: u64,
    bump_advance: bool,
) {
    // Collapse-to-2: if already crossfading, drop the oldest (A) and promote the
    // current incoming to primary, carrying its present gain so it continues
    // without a jump.
    let out_entry = match (xfade.as_ref(), incoming.take()) {
        (Some(xf), Some(prev_incoming)) => {
            let t = (xf.pos as f32 / xf.total.max(1) as f32).min(1.0);
            *primary = Some(prev_incoming);
            (t * FRAC_PI_2).sin().clamp(0.0, 1.0)
        }
        _ => 1.0,
    };
    *incoming = Some(b);
    *xfade = Some(Crossfade {
        total: total.max(1),
        pos: 0,
        out_entry,
    });
    if let Some(inc) = incoming.as_ref() {
        publish_track(shared, inc);
    }
    if bump_advance {
        shared.advance_count.fetch_add(1, RELAXED);
    }
}

/// Mix one block of the crossfade into the output buffer, advancing the
/// envelope by the frames produced.
#[allow(clippy::too_many_arguments)]
fn produce_crossfade(
    shared: &Shared,
    primary: &mut InputFeed,
    incoming: &mut InputFeed,
    xf: &mut Crossfade,
    eq: &mut eq::Eq,
    dsp: &mut dsp::DspHost,
    scratch: &mut Vec<f32>,
    tmp: &mut Vec<f32>,
    out_rate: u32,
    out_ch: usize,
    block: usize,
    rg_mode: u32,
    rg_preamp: f32,
) {
    primary.fill_to(block, tmp);
    incoming.fill_to(block, tmp);
    let fa = primary.frames(out_ch);
    let fb = incoming.frames(out_ch);
    // Emit only frames both live feeds can supply (keeps them aligned); once a
    // feed hits EOF its missing frames are zero-padded.
    let n = match (!primary.eof, !incoming.eof) {
        (true, true) => fa.min(fb),
        (true, false) => fa,
        (false, true) => fb,
        (false, false) => fa.max(fb),
    };
    if n == 0 {
        return;
    }
    let rg_a = feed_rg_gain(primary.rg_track_db, primary.rg_album_db, rg_mode, rg_preamp);
    let rg_b = feed_rg_gain(
        incoming.rg_track_db,
        incoming.rg_album_db,
        rg_mode,
        rg_preamp,
    );
    scratch.clear();
    scratch.reserve(n * out_ch);
    // Read both feeds through their cursors; a feed that has run dry (EOF)
    // is zero-padded via `unwrap_or`.
    let want = n * out_ch;
    let take_a = want.min(primary.unread().len());
    let take_b = want.min(incoming.unread().len());
    {
        let a = &primary.unread()[..take_a];
        let b = &incoming.unread()[..take_b];
        for f in 0..n {
            let t = (xf.pos + f as u64) as f32 / xf.total as f32;
            let (cos_t, g_in) = xfade_gains(t);
            let g_out = xf.out_entry * cos_t;
            for c in 0..out_ch {
                let i = f * out_ch + c;
                let sa = a.get(i).copied().unwrap_or(0.0);
                let sb = b.get(i).copied().unwrap_or(0.0);
                scratch.push(sa * g_out * rg_a + sb * g_in * rg_b);
            }
        }
    }
    primary.head += take_a;
    incoming.head += take_b;
    xf.pos += n as u64;
    eq.process(scratch);
    dsp.process(scratch, out_rate, out_ch);
    shared.push_output(scratch);
}

/// Decoder/controller thread: services commands, drives one or two input feeds,
/// mixes crossfades, and keeps the output buffer topped up.
pub(crate) fn decoder_thread(rx: Receiver<Command>, shared: Arc<Shared>, dsp_init: Vec<DspInit>) {
    let out_rate = shared.out_rate;
    let out_ch = shared.out_channels;
    // Produce in ~50 ms blocks so commands (pause/seek) stay responsive and
    // crossfade envelopes stay fine-grained. The buffer depth is configurable
    // (`shared.buffer_frames`) and read each loop so changes apply live.
    let block = (out_rate as usize / 20).max(1) * out_ch;

    let mut primary: Option<InputFeed> = None;
    let mut incoming: Option<InputFeed> = None;
    let mut xfade: Option<Crossfade> = None;
    // Next track queued for an automatic transition (set by Command::Enqueue).
    let mut next_path: Option<PathBuf> = None;
    let mut pending = Pending::None;
    let mut eq = eq::Eq::new(out_rate, out_ch);
    let mut scratch: Vec<f32> = Vec::new();
    let mut tmp: Vec<f32> = Vec::new();

    // Build the DSP chain: built-in plugins + any external `.so`s, then publish.
    // All start disabled; the user toggles them in the DSP plugins window.
    let mut dsp = dsp::DspHost::new();
    dsp.add(Box::new(dsp::Gain::default()));
    dsp.add(Box::new(dsp::BassBoost::new()));
    dsp.add(Box::new(dsp::TrebleBoost::new()));
    dsp.add(Box::new(dsp::Overdrive::default()));
    dsp.add(Box::new(dsp::Bitcrusher::default()));
    dsp.add(Box::new(dsp::Echo::new()));
    dsp.add(Box::new(dsp::Chorus::new()));
    dsp.add(Box::new(dsp::Flanger::new()));
    dsp.add(Box::new(dsp::Phaser::new()));
    dsp.add(Box::new(dsp::Reverb::default()));
    dsp.add(Box::new(dsp::Compressor::new()));
    dsp.add(Box::new(dsp::Limiter::new()));
    dsp.add(Box::new(dsp::NoiseGate::new()));
    dsp.add(Box::new(dsp::StereoWidener::default()));
    dsp.add(Box::new(dsp::VocalRemover::new()));
    dsp.add(Box::new(dsp::Mono::new()));
    dsp.load_dir(&plugin_dir());
    // Restore the saved chain: reorder plugins into the saved order (by name),
    // then apply each one's enabled flag and parameter values. Names not present
    // (e.g. an external plugin that's gone) are skipped; new plugins not in the
    // saved state drift to the end, disabled.
    for (target, init) in dsp_init.iter().enumerate() {
        let names = dsp.list();
        if let Some(cur) = (target..names.len()).find(|&j| names[j].0 == init.name)
            && cur != target
        {
            dsp.swap(target, cur);
        }
    }
    {
        let names = dsp.list();
        for init in &dsp_init {
            if let Some(idx) = names.iter().position(|(n, _)| *n == init.name) {
                dsp.set_enabled(idx, init.enabled);
                for (pi, &val) in init.params.iter().enumerate() {
                    dsp.set_param(idx, pi, val);
                }
            }
        }
    }
    *shared.dsp_list.lock().unwrap() = dsp.list();
    *shared.dsp_params.lock().unwrap() = dsp.all_params();

    // Throttle the bitrate readout (otherwise it updates every decoded packet).
    let mut next_kbps_at = Instant::now();
    // Dropout reporting: the realtime callback only bumps atomics, so this
    // thread turns them into log lines (rate-limited — a run of bad callbacks
    // must not become a run of log writes).
    let mut last_underruns = 0u64;
    let mut next_underrun_log_at = Instant::now();
    // The other half of the dropout picture, which the underrun counters are
    // blind to: a callback that ran late. A callback that is not running cannot
    // report a short drain, so the output stage times itself instead.
    let mut last_late = 0u64;
    let mut next_late_log_at = Instant::now();
    // Same shape for the clip guard: it clamps silently in the callback, so the
    // only way anyone learns the signal is too hot is this log line.
    let mut last_clipped = 0u64;
    let mut next_clip_log_at = Instant::now();
    // A command received by the blocking wait at the bottom of the loop, fed
    // back into the drain below so all commands run through one handler.
    let mut queued: Option<Command> = None;

    loop {
        // Drain pending commands.
        loop {
            let cmd = match queued.take() {
                Some(c) => c,
                None => match rx.try_recv() {
                    Ok(c) => c,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                },
            };
            match cmd {
                // Enqueue owns the controller-local `next_path` slot.
                Command::Enqueue(p) => next_path = p,
                Command::Play => {
                    if primary.is_some() {
                        // Flip the audio gate; `was_active` distinguishes a fresh
                        // start (fade from silence) from resuming a pause-fade
                        // already mid-ring-down (ramp up from the current gain).
                        let was_active = shared.active.swap(true, RELAXED);
                        pending = Pending::None;
                        let fi = shared.fade_in_frames.load(RELAXED);
                        if fi > 0 {
                            if !was_active {
                                shared.set_master_gain(0.0);
                            }
                            shared.set_master_ramp(1.0, fi);
                        } else {
                            shared.set_master_gain(1.0);
                            shared.set_master_ramp(1.0, 0);
                        }
                    }
                }
                Command::Pause => {
                    let fo = shared.fade_out_pause_frames.load(RELAXED);
                    if fo > 0 && shared.active.load(RELAXED) && shared.master_gain() > 0.0 {
                        // Fade out, then finalize the pause once silent.
                        shared.set_master_ramp(0.0, fo);
                        pending = Pending::Pause;
                    } else {
                        shared.active.store(false, RELAXED);
                        shared.set_master_gain(0.0); // so the next play fades in
                        pending = Pending::None;
                    }
                }
                Command::Stop => {
                    let fo = shared.fade_out_stop_frames.load(RELAXED);
                    if fo > 0 && shared.active.load(RELAXED) && shared.master_gain() > 0.0 {
                        shared.set_master_ramp(0.0, fo);
                        pending = Pending::Stop;
                    } else {
                        shared.active.store(false, RELAXED);
                        shared.decode_done.store(false, RELAXED);
                        shared.clear_output();
                        shared.played_frames.store(0, RELAXED);
                        shared.set_master_gain(0.0);
                        incoming = None;
                        xfade = None;
                        pending = Pending::None;
                        if let Some(p) = primary.as_mut() {
                            p.restart_at(0.0, out_rate, out_ch);
                        }
                    }
                }
                Command::Seek(secs) => {
                    // A seek aborts any crossfade and applies to the current
                    // track. A pause that is still fading out is finalized
                    // *first* (the user paused — seeking must not resume
                    // playback); otherwise play continues at full gain (we
                    // don't fade on seek).
                    incoming = None;
                    xfade = None;
                    if pending == Pending::Pause {
                        shared.active.store(false, RELAXED);
                        shared.set_master_gain(0.0);
                    } else {
                        shared.set_master_gain(1.0);
                        shared.set_master_ramp(1.0, 0);
                    }
                    pending = Pending::None;
                    if let Some(p) = primary.as_mut() {
                        p.restart_at(secs, out_rate, out_ch);
                        shared.clear_output();
                        shared
                            .played_frames
                            .store((secs.max(0.0) * out_rate as f64) as u64, RELAXED);
                    }
                }
                // A user-initiated play. Crossfade if already playing and enabled,
                // else a hard load (clear + restart).
                Command::Load(path) => {
                    let active = shared.active.load(RELAXED);
                    // Manual changes use their own crossfade length (0 = off);
                    // auto advances (handled below) use `crossfade_frames`.
                    let manual_frames = shared.crossfade_manual_frames.load(RELAXED) as u64;
                    pending = Pending::None;
                    if active && manual_frames > 0 && primary.is_some() {
                        if let Some(b) = InputFeed::open(&path, out_rate, out_ch) {
                            start_crossfade(
                                &shared,
                                &mut primary,
                                &mut incoming,
                                &mut xfade,
                                b,
                                manual_frames,
                                false,
                            );
                        }
                    } else if let Some(b) = InputFeed::open(&path, out_rate, out_ch) {
                        // Hard cut: drop the buffered tail and start clean. Reset
                        // the master gain to 0 so the following Play fades in (a
                        // crisp skip with just the short fade-in, no overlap).
                        shared.clear_output();
                        publish_track(&shared, &b);
                        shared.set_master_gain(0.0);
                        primary = Some(b);
                        incoming = None;
                        xfade = None;
                    }
                }
                Command::DspEnable(i, on) => {
                    dsp.set_enabled(i, on);
                    *shared.dsp_list.lock().unwrap() = dsp.list();
                }
                Command::DspSwap(a, b) => {
                    dsp.swap(a, b);
                    *shared.dsp_list.lock().unwrap() = dsp.list();
                    *shared.dsp_params.lock().unwrap() = dsp.all_params();
                }
                Command::DspParam(plugin, param, value) => {
                    dsp.set_param(plugin, param, value);
                    if let Some(slot) = shared.dsp_params.lock().unwrap().get_mut(plugin) {
                        *slot = dsp.params(plugin);
                    }
                }
            }
        }

        // Reload EQ settings if they changed.
        if shared.eq_dirty.swap(false, RELAXED) {
            eq.set_enabled(shared.eq_enabled.load(RELAXED));
            eq.set_preamp_db(f32::from_bits(shared.eq_preamp_bits.load(RELAXED)));
            let gains: [f32; eq::BANDS] =
                std::array::from_fn(|i| f32::from_bits(shared.eq_gains[i].load(RELAXED)));
            eq.set_gains(&gains);
        }

        let now = Instant::now();

        // Surface dropouts counted by the output callback. Rate-limited the
        // same way as the clip report below, and for the same reason: an
        // unchanged count between two polls is the normal state between
        // callbacks, not a quiet spell, so it must not reopen the window.
        let underruns = shared.underruns.load(RELAXED);
        if underruns != last_underruns && now >= next_underrun_log_at {
            tracing::warn!(
                total = underruns,
                since_last = underruns - last_underruns,
                silent_frames = shared.underrun_frames.load(RELAXED),
                buffer_ms = shared.buffer_frames.load(RELAXED) * 1000 / out_rate.max(1),
                "output underrun: the ring starved and the device got silence"
            );
            last_underruns = underruns;
            next_underrun_log_at = now + Duration::from_secs(1);
        }

        // Surface callbacks that missed their deadline, on the same rate limit
        // and for the same reason. `work_peak` is here to separate the two ways
        // a gap grows: our own fill being slow (work close to the period) from
        // the thread not being scheduled (work small, gap large) — only the
        // second is what realtime thread priority would fix.
        let late = shared.late_callbacks.load(RELAXED);
        if late != last_late && now >= next_late_log_at {
            let ms = |us: u64| format!("{:.2}ms", us as f64 / 1000.0);
            tracing::warn!(
                total = late,
                since_last = late - last_late,
                of_callbacks = shared.callbacks.load(RELAXED),
                period = ms(shared.callback_period_us.load(RELAXED)),
                gap_peak = ms(shared.callback_gap_peak_us.load(RELAXED)),
                work_peak = ms(shared.callback_work_peak_us.load(RELAXED)),
                lead_min = match shared.callback_lead_min_us.load(RELAXED) {
                    u64::MAX => "unreported".to_string(),
                    us => ms(us),
                },
                "output callback ran late: a whole period passed with the device unfed"
            );
            last_late = late;
            next_late_log_at = now + Duration::from_secs(1);
        }

        // Surface clipping the output stage had to clamp. No "quiet again"
        // reset of the window: this loop polls faster than the callback fires,
        // so an unchanged count is the normal state between callbacks, not a
        // quiet spell — resetting on it defeats the rate limit entirely. After a
        // genuinely quiet stretch the deadline is long past, so the next burst
        // still reports immediately.
        let clipped = shared.clipped_frames.load(RELAXED);
        if clipped != last_clipped && now >= next_clip_log_at {
            let peak = shared.clip_peak();
            tracing::warn!(
                total_frames = clipped,
                since_last = clipped - last_clipped,
                peak = format!("{peak:.2}x"),
                peak_db = format!("{:+.1}dB", 20.0 * peak.max(1e-9).log10()),
                "output clipped: the signal exceeded full scale and was clamped"
            );
            last_clipped = clipped;
            next_clip_log_at = now + Duration::from_secs(1);
        }

        // Finalize a pending fade-out once the master gain has rung down (or the
        // buffer underran, so it can't ring down any further).
        if pending != Pending::None
            && (shared.master_gain() <= 0.0005 || shared.output_buffered() == 0)
        {
            shared.active.store(false, RELAXED);
            shared.set_master_gain(0.0);
            if pending == Pending::Stop {
                shared.decode_done.store(false, RELAXED);
                shared.clear_output();
                shared.played_frames.store(0, RELAXED);
                incoming = None;
                xfade = None;
                if let Some(p) = primary.as_mut() {
                    p.restart_at(0.0, out_rate, out_ch);
                }
            }
            pending = Pending::None;
        }

        let active = shared.active.load(RELAXED);
        let buffered = shared.output_buffered();
        let crossfade_frames = shared.crossfade_frames.load(RELAXED) as u64;
        let rg_mode = shared.replaygain_mode.load(RELAXED);
        let rg_preamp = f32::from_bits(shared.replaygain_preamp_bits.load(RELAXED));
        // Configured buffer depth (frames→interleaved samples), floored at one
        // block so it can never starve the producer.
        let target = ((shared.buffer_frames.load(RELAXED) as usize) * out_ch).max(block);

        if !(active && primary.is_some() && buffered < target) {
            // Nothing to produce: block on the channel instead of busy-polling.
            // A command wakes this immediately whatever the timeout, so the
            // timeout only governs how often the buffer level is re-examined.
            let timeout = if pending != Pending::None {
                // A fade is ringing down; the master gain has to be watched
                // finely or the stop/pause lands visibly late.
                Duration::from_millis(3)
            } else if active {
                // Playing and topped up. The device drains the ring at a known
                // rate, so compute when it will next want more instead of
                // waking ~330 times a second to look at a buffer that is still
                // full. Half the target is the low-water mark — below that the
                // producer should be awake — and 50 ms (one production block)
                // is the ceiling, so top-ups stay regular at any buffer depth.
                let headroom = buffered.saturating_sub(target / 2) / out_ch;
                let ms = headroom as u64 * 1000 / out_rate.max(1) as u64;
                Duration::from_millis(ms.clamp(3, 50))
            } else {
                // Stopped or paused: only a command changes anything.
                Duration::from_millis(50)
            };
            match rx.recv_timeout(timeout) {
                Ok(c) => queued = Some(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }

        // Auto-crossfade trigger: near the end of the primary with a queued next.
        if pending == Pending::None
            && xfade.is_none()
            && crossfade_frames > 0
            && next_path.is_some()
        {
            let p = primary.as_ref().unwrap();
            let total_frames = (p.dec.total_secs * out_rate as f64) as u64;
            let played = shared.played_frames.load(RELAXED);
            let remaining = total_frames.saturating_sub(played);
            if total_frames > 0 && remaining > 0 && remaining <= crossfade_frames {
                let np = next_path.take().unwrap();
                if let Some(b) = InputFeed::open(&np, out_rate, out_ch) {
                    let total = crossfade_frames.min(remaining).max(1);
                    start_crossfade(
                        &shared,
                        &mut primary,
                        &mut incoming,
                        &mut xfade,
                        b,
                        total,
                        true,
                    );
                }
            }
        }

        // Throttled live-bitrate readout. During a crossfade the *incoming*
        // feed owns the timeline (publish_track flipped to it at fade start),
        // so read from it — the readout used to freeze for the fade's duration.
        if now >= next_kbps_at {
            let feed = if xfade.is_some() {
                incoming.as_ref()
            } else {
                primary.as_ref()
            };
            if let Some(p) = feed {
                shared.track_kbps.store(p.dec.live_kbps(), RELAXED);
                next_kbps_at = now + Duration::from_millis(700);
            }
        }

        if xfade.is_some() {
            produce_crossfade(
                &shared,
                primary.as_mut().unwrap(),
                incoming.as_mut().unwrap(),
                xfade.as_mut().unwrap(),
                &mut eq,
                &mut dsp,
                &mut scratch,
                &mut tmp,
                out_rate,
                out_ch,
                block,
                rg_mode,
                rg_preamp,
            );
            let xf = xfade.as_ref().unwrap();
            let done = xf.pos >= xf.total
                || primary.as_ref().unwrap().drained()
                || incoming.as_ref().unwrap().drained();
            if done {
                // Promote the incoming feed; drop the outgoing tail.
                primary = incoming.take();
                xfade = None;
            }
            continue;
        }

        // Single feed: produce a block; on EOF, gaplessly flow into the queued
        // next track (or finish).
        let (produced, eof) = {
            let p = primary.as_mut().unwrap();
            p.fill_to(block, &mut tmp);
            if p.unread().is_empty() {
                (false, p.eof)
            } else {
                scratch.clear();
                scratch.extend_from_slice(p.unread());
                p.head = p.pending.len();
                let rg = feed_rg_gain(p.rg_track_db, p.rg_album_db, rg_mode, rg_preamp);
                if rg != 1.0 {
                    for s in scratch.iter_mut() {
                        *s *= rg;
                    }
                }
                eq.process(&mut scratch);
                dsp.process(&mut scratch, out_rate, out_ch);
                shared.push_output(&mut scratch);
                (true, false)
            }
        };
        if !produced && eof && pending == Pending::None {
            let nxt = next_path
                .take()
                .and_then(|np| InputFeed::open(&np, out_rate, out_ch));
            if let Some(b) = nxt {
                // Gapless: flow into the queued track without clearing the tail.
                publish_track(&shared, &b);
                primary = Some(b);
                shared.advance_count.fetch_add(1, RELAXED);
            } else {
                shared.decode_done.store(true, RELAXED);
                primary = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Crossfade, InputFeed, feed_rg_gain, produce_crossfade, rg_linear, xfade_gains};
    use crate::shared::{RELAXED, Shared};

    fn demo() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/demo.mp3")
    }

    // The crossfade mixer reads both feeds through a cursor into a shared
    // buffer rather than draining them. Cursor arithmetic is the kind of thing
    // that silently repeats or skips a few hundred samples per block and still
    // sounds roughly right, so this checks the bookkeeping rather than the
    // sound: every frame the fade claims to have advanced must be a frame that
    // was actually taken from each feed, exactly once.
    #[test]
    fn a_crossfade_consumes_each_feed_once_and_only_once() {
        let (out_rate, out_ch, block) = (44_100u32, 2usize, 4096usize);
        let shared = Shared::new(out_rate, out_ch);
        shared.active.store(true, RELAXED);
        let mut a = InputFeed::open(&demo(), out_rate, out_ch).expect("open demo");
        let mut b = InputFeed::open(&demo(), out_rate, out_ch).expect("open demo");
        let mut eq = crate::eq::Eq::new(out_rate, out_ch);
        let mut dsp = dsp::DspHost::new();
        let mut scratch = Vec::new();
        let mut tmp = Vec::new();
        let mut xf = Crossfade {
            total: out_rate as u64, // a 1-second fade
            pos: 0,
            out_entry: 1.0,
        };

        let mut taken_a = 0usize;
        let mut taken_b = 0usize;
        for _ in 0..12 {
            let buffered = shared.output_buffered();
            produce_crossfade(
                &shared,
                &mut a,
                &mut b,
                &mut xf,
                &mut eq,
                &mut dsp,
                &mut scratch,
                &mut tmp,
                out_rate,
                out_ch,
                block,
                0,
                0.0,
            );
            // `produce_crossfade` tops both feeds up first, and that retires
            // the previous call's consumed head and zeroes the cursor — so
            // after the call each cursor is exactly what this call took.
            let pushed = shared.output_buffered() - buffered;
            if pushed == 0 {
                break;
            }
            taken_a += a.head;
            taken_b += b.head;
            assert_eq!(
                pushed % out_ch,
                0,
                "the mixer emitted a partial frame, so the channels have slipped"
            );
        }
        assert!(xf.pos > 0, "the fade never advanced");
        let frames = xf.pos as usize * out_ch;
        assert_eq!(taken_a, frames, "outgoing feed: consumed != faded");
        assert_eq!(taken_b, frames, "incoming feed: consumed != faded");
    }

    #[test]
    fn rg_mode_selects_and_falls_back() {
        // Off → unity regardless of tags.
        assert_eq!(feed_rg_gain(Some(-6.0), Some(-3.0), 0, 0.0), 1.0);
        // Track mode uses track gain; album mode uses album gain.
        assert_eq!(
            feed_rg_gain(Some(-6.0), Some(-3.0), 1, 0.0),
            rg_linear(-6.0)
        );
        assert_eq!(
            feed_rg_gain(Some(-6.0), Some(-3.0), 2, 0.0),
            rg_linear(-3.0)
        );
        // Missing requested tag falls back to the other.
        assert_eq!(feed_rg_gain(None, Some(-3.0), 1, 0.0), rg_linear(-3.0));
        assert_eq!(feed_rg_gain(Some(-6.0), None, 2, 0.0), rg_linear(-6.0));
        // Fully untagged → preamp only (unity at 0 dB).
        assert_eq!(feed_rg_gain(None, None, 1, 0.0), 1.0);
        // Preamp adds to the selected gain.
        assert_eq!(feed_rg_gain(Some(-6.0), None, 1, 3.0), rg_linear(-3.0));
    }

    #[test]
    fn xfade_is_constant_power() {
        // out² + in² ≈ 1 across the fade (equal-power), and endpoints are clean.
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            let (o, n) = xfade_gains(t);
            assert!((o * o + n * n - 1.0).abs() < 1e-5, "t={t}: {o}²+{n}²≠1");
        }
        assert_eq!(xfade_gains(0.0), (1.0, 0.0)); // start: only outgoing
        let (o, n) = xfade_gains(1.0);
        assert!(o.abs() < 1e-6 && (n - 1.0).abs() < 1e-6); // end: only incoming
    }

    #[test]
    fn xfade_gains_clamp_out_of_range() {
        assert_eq!(xfade_gains(-0.5), (1.0, 0.0));
        let (o, n) = xfade_gains(1.5);
        assert!(o.abs() < 1e-6 && (n - 1.0).abs() < 1e-6);
    }

    #[test]
    fn replaygain_is_bounded() {
        assert!((rg_linear(0.0) - 1.0).abs() < 1e-6);
        assert_eq!(rg_linear(-100.0), 0.1); // clamped floor
        assert_eq!(rg_linear(100.0), 4.0); // clamped ceiling
        assert!(rg_linear(-6.0) < 1.0 && rg_linear(6.0) > 1.0);
    }
}
