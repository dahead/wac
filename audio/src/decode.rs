//! Audio decoding via symphonia (mp3, flac, ogg/vorbis, opus, mp4/aac/alac,
//! wav, aiff, …), yielding interleaved `f32` frames.

use std::fs::File;
use std::path::Path;
use std::sync::OnceLock;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as Sym;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTag};
use symphonia::core::units::Time;

use crate::channels::{ChannelRole, canonical_roles, roles_from};
use crate::opus::OpusDecoder;

/// symphonia's decoders plus our own, built once.
///
/// The only addition is Opus, which symphonia has no decoder for; its OGG
/// demuxer reads the stream fine, so registering a decoder is all `.opus`
/// playback needs.
fn codecs() -> &'static CodecRegistry {
    static REGISTRY: OnceLock<CodecRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder::<OpusDecoder>();
        registry
    })
}

/// Errors from opening/decoding a file.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("no audio track in file")]
    NoAudioTrack,
    #[error("symphonia: {0}")]
    Symphonia(#[from] Sym),
}

/// A streaming MP3 decoder over one file.
pub struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    /// Source sample rate (Hz).
    pub sample_rate: u32,
    /// Source channel count.
    pub channels: usize,
    /// What each source channel is, in decoded buffer order — taken from the
    /// file's own channel mask where it has one. Drives the downmix, so that
    /// folding 5.1 to stereo keeps the centre instead of dropping it.
    pub channel_roles: Vec<ChannelRole>,
    /// Total duration in seconds (0.0 if unknown).
    pub total_secs: f64,
    /// Average bitrate in kbps (from file size / duration; 0 if unknown).
    pub bitrate_kbps: u32,
    /// Smoothed instantaneous bitrate (kbps), updated per decoded packet. On VBR
    /// files this tracks the local rate instead of the constant file average.
    live_kbps: f32,
    /// ReplayGain track/album gains in dB from the file's tags (`None` when
    /// untagged) — read during open so playback needs no second probe pass.
    pub rg_track_db: Option<f32>,
    pub rg_album_db: Option<f32>,
    /// Reused interleaved decode scratch buffer.
    buf: Vec<f32>,
}

impl Decoder {
    /// Open and prepare a decoder for `path`.
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let (mut format, file_bytes) = open_format(path)?;
        let (rg_track_db, rg_album_db) = replaygain_from(format.as_mut());

        let track = format
            .default_track(TrackType::Audio)
            .or_else(|| {
                format
                    .tracks()
                    .iter()
                    .find(|t| matches!(t.codec_params, Some(CodecParameters::Audio(_))))
            })
            .ok_or(DecodeError::NoAudioTrack)?;
        let track_id = track.id;

        let Some(CodecParameters::Audio(params)) = &track.codec_params else {
            return Err(DecodeError::NoAudioTrack);
        };
        let sample_rate = params.sample_rate.unwrap_or(44_100);
        let channels = params
            .channels
            .as_ref()
            .map(|c| c.count())
            .unwrap_or(2)
            .max(1);
        // Prefer the file's own layout; a track with no channel set at all
        // only tells us a count, so assume the canonical order for it.
        let channel_roles = params
            .channels
            .as_ref()
            .map(roles_from)
            .unwrap_or_else(|| canonical_roles(channels));
        let total_secs = track
            .num_frames
            .map(|n| n as f64 / sample_rate as f64)
            .unwrap_or(0.0);
        // Average bitrate from file size / duration (good enough for the readout).
        let bitrate_kbps = if total_secs > 0.0 {
            (file_bytes as f64 * 8.0 / total_secs / 1000.0).round() as u32
        } else {
            0
        };

        let decoder = codecs().make_audio_decoder(params, &AudioDecoderOptions::default())?;

        Ok(Self {
            format,
            decoder,
            track_id,
            sample_rate,
            channels,
            channel_roles,
            total_secs,
            bitrate_kbps,
            live_kbps: bitrate_kbps as f32,
            rg_track_db,
            rg_album_db,
            buf: Vec::new(),
        })
    }

    /// Current (smoothed) bitrate in kbps. Equals the average on CBR files and
    /// tracks the local rate on VBR files.
    pub fn live_kbps(&self) -> u32 {
        self.live_kbps.round() as u32
    }

    /// Fold the just-decoded packet (`packet_bytes` of compressed data, now in
    /// `self.buf`) into the smoothed live bitrate.
    fn update_live_kbps(&mut self, packet_bytes: usize) {
        let frames = self.buf.len() / self.channels.max(1);
        if frames == 0 || self.sample_rate == 0 {
            return;
        }
        let secs = frames as f64 / self.sample_rate as f64;
        let inst = (packet_bytes as f64 * 8.0 / secs / 1000.0) as f32;
        // Light EMA so the readout tracks VBR without flickering frame-to-frame.
        self.live_kbps += 0.1 * (inst - self.live_kbps);
    }

    /// Decode the next non-empty chunk of interleaved `f32` samples, or `None` at
    /// end of stream. Bad packets are skipped.
    pub fn next_chunk(&mut self) -> Option<&[f32]> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return None,
                Err(Sym::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return None;
                }
                Err(_) => return None,
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let packet_bytes = packet.data.len();
            // Encoder delay and padding, in frames. Opus always has a pre-skip
            // (~6.5 ms of decoder warm-up at the head of every file); MP4/AAC
            // and LAME-tagged MP3 carry their own gapless trims here.
            let (trim_start, trim_end) = (
                packet.trim_start.get() as usize,
                packet.trim_end.get() as usize,
            );
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    self.buf.clear();
                    decoded.copy_to_vec_interleaved::<f32>(&mut self.buf);
                    self.trim(trim_start, trim_end);
                    if self.buf.is_empty() {
                        continue;
                    }
                    self.update_live_kbps(packet_bytes);
                    return Some(&self.buf);
                }
                // A decode error on one packet is recoverable; skip it.
                Err(Sym::DecodeError(_)) => continue,
                Err(_) => return None,
            }
        }
    }

    /// Drop `start` frames from the head of the decoded buffer and `end` from
    /// its tail — the encoder delay and padding the container asks to be
    /// discarded. Without it every Opus track starts with the decoder's
    /// warm-up, which is audible at a gapless transition.
    fn trim(&mut self, start: usize, end: usize) {
        if start == 0 && end == 0 {
            return;
        }
        let ch = self.channels.max(1);
        let frames = self.buf.len() / ch;
        let head = start.min(frames);
        let tail = frames.saturating_sub(end).max(head);
        self.buf.truncate(tail * ch);
        self.buf.drain(..head * ch);
    }

    /// Seek to `secs` from the start (best-effort).
    pub fn seek(&mut self, secs: f64) {
        let secs = secs.max(0.0);
        if let Some(time) = Time::try_new(secs.trunc() as i64, (secs.fract() * 1e9) as u32) {
            let _ = self.format.seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            );
            self.decoder.reset();
        }
    }
}

/// Open and probe `path`, returning the format reader and the file size in bytes.
fn open_format(path: &Path) -> Result<(Box<dyn FormatReader>, u64), DecodeError> {
    let file = File::open(path)?;
    let file_bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let format = symphonia::default::get_probe().probe(
        &hint,
        mss,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;
    Ok((format, file_bytes))
}

/// Display metadata read from a file header (no decoding): duration plus the
/// common tags shown in the UI.
#[derive(Debug, Default, Clone)]
pub struct TrackMeta {
    /// Duration in seconds (from the header), if known.
    pub duration: Option<f64>,
    /// The file's own sample rate, from the header — what the output stage has
    /// to match to avoid resampling it.
    pub sample_rate: Option<u32>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

/// Read `path`'s duration, sample rate and display tags without decoding audio.
/// Returns defaults if the file can't be opened or probed.
pub fn read_meta(path: &Path) -> TrackMeta {
    let Ok((mut format, _)) = open_format(path) else {
        return TrackMeta::default();
    };
    let (duration, sample_rate) =
        format
            .default_track(TrackType::Audio)
            .map_or((None, None), |t| {
                let Some(CodecParameters::Audio(p)) = &t.codec_params else {
                    return (None, None);
                };
                let rate = p.sample_rate;
                let duration = rate.and_then(|r| t.num_frames.map(|n| n as f64 / r as f64));
                (duration, rate)
            });
    let (title, artist, album) = read_display_tags(format.as_mut());
    TrackMeta {
        duration,
        sample_rate,
        title,
        artist,
        album,
    }
}

/// Pull title / artist / album from the latest metadata revision (id3v2/id3v1,
/// Vorbis comments, MP4 atoms, …), if present.
fn read_display_tags(
    format: &mut dyn FormatReader,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut meta = format.metadata();
    let Some(rev) = meta.skip_to_latest() else {
        return (None, None, None);
    };
    let (mut title, mut artist, mut album_artist, mut album) = (None, None, None, None);
    for tag in &rev.media.tags {
        match &tag.std {
            Some(StandardTag::TrackTitle(s)) if title.is_none() => title = Some(s.to_string()),
            Some(StandardTag::Artist(s)) if artist.is_none() => artist = Some(s.to_string()),
            Some(StandardTag::AlbumArtist(s)) if album_artist.is_none() => {
                album_artist = Some(s.to_string());
            }
            Some(StandardTag::Album(s)) if album.is_none() => album = Some(s.to_string()),
            _ => {}
        }
    }
    // Fall back to the album artist when a track-level artist is absent.
    (title, artist.or(album_artist), album)
}

/// Read the ReplayGain *track* and *album* gains (in dB) from an opened
/// format's tags, if present (`REPLAYGAIN_TRACK_GAIN` / `REPLAYGAIN_ALBUM_GAIN`,
/// e.g. "−6.48 dB"). Each is `None` when its tag is absent. Called by
/// [`Decoder::open`] on the reader it already holds, so loading a track only
/// probes the file once.
fn replaygain_from(format: &mut dyn FormatReader) -> (Option<f32>, Option<f32>) {
    let mut meta = format.metadata();
    let Some(rev) = meta.skip_to_latest() else {
        return (None, None);
    };
    let (mut track, mut album) = (None, None);
    for tag in &rev.media.tags {
        let key = &tag.raw.key;
        if track.is_none() && key.eq_ignore_ascii_case("REPLAYGAIN_TRACK_GAIN") {
            track = parse_gain_db(&tag.raw.value.to_string());
        } else if album.is_none() && key.eq_ignore_ascii_case("REPLAYGAIN_ALBUM_GAIN") {
            album = parse_gain_db(&tag.raw.value.to_string());
        }
    }
    (track, album)
}

/// Parse a ReplayGain value like "−6.48 dB" into its numeric dB part.
fn parse_gain_db(s: &str) -> Option<f32> {
    s.split_whitespace().next()?.parse::<f32>().ok()
}

/// Summary of a fully-decoded file, for testing/verification.
#[derive(Debug, Clone, Copy)]
pub struct DecodeStats {
    pub sample_rate: u32,
    pub channels: usize,
    /// Total decoded frames (samples per channel).
    pub frames: u64,
    /// Decoded duration in seconds (from frame count).
    pub decoded_secs: f64,
    /// Peak absolute sample amplitude seen.
    pub peak: f32,
}

/// Read a file's duration in seconds from its header only (no decoding), or
/// `None` if it can't be determined. Cheap enough to call when adding tracks.
pub fn duration_secs(path: &Path) -> Option<f64> {
    let secs = Decoder::open(path).ok()?.total_secs;
    (secs > 0.0).then_some(secs)
}

/// Fully decode `path` and report statistics (no playback).
pub fn probe(path: &Path) -> Result<DecodeStats, DecodeError> {
    let mut dec = Decoder::open(path)?;
    let (sample_rate, channels) = (dec.sample_rate, dec.channels);
    let mut frames: u64 = 0;
    let mut peak = 0.0f32;
    while let Some(chunk) = dec.next_chunk() {
        frames += (chunk.len() / channels) as u64;
        for &s in chunk {
            peak = peak.max(s.abs());
        }
    }
    Ok(DecodeStats {
        sample_rate,
        channels,
        frames,
        decoded_secs: frames as f64 / sample_rate as f64,
        peak,
    })
}

#[cfg(test)]
mod tests {
    use super::{Decoder, parse_gain_db};
    use std::path::Path;

    #[test]
    fn parse_replaygain_value() {
        assert_eq!(parse_gain_db("-6.48 dB"), Some(-6.48));
        assert_eq!(parse_gain_db("3.21 dB"), Some(3.21));
        assert_eq!(parse_gain_db("+1.5 dB"), Some(1.5));
        assert_eq!(parse_gain_db(""), None);
        assert_eq!(parse_gain_db("loud"), None);
    }

    /// Three seconds of the demo track, encoded to Opus (`testdata/demo.opus`,
    /// from `assets/demo.mp3`). symphonia ships no Opus decoder, so this is the
    /// check that ours is registered and that a real file — OGG pages, pre-skip
    /// and all — opens and plays.
    #[test]
    fn an_opus_file_opens_and_decodes_to_its_declared_length() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/demo.opus");
        let mut dec = Decoder::open(&path).expect("open demo.opus");
        assert_eq!(dec.sample_rate, 48_000, "libopus always decodes at 48 kHz");
        assert_eq!(dec.channels, 2);

        let (channels, declared) = (dec.channels, dec.total_secs);
        let (mut frames, mut peak) = (0usize, 0.0f32);
        while let Some(chunk) = dec.next_chunk() {
            frames += chunk.len() / channels;
            peak = chunk.iter().fold(peak, |m, s| m.max(s.abs()));
        }
        assert!(peak > 0.1, "decoded silence (peak {peak}), not audio");
        // Exactly the declared length, because the encoder delay at the head
        // and the padding at the tail are trimmed away. Measured without the
        // trim this file decodes 648 frames longer, 13 ms that a gapless
        // transition would play as a stutter.
        assert_eq!(frames, (declared * 48_000.0).round() as usize);
    }
}
