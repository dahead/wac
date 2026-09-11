//! Opus decoding, through libopus.
//!
//! `symphonia` ships no Opus decoder, so `.opus` files did not open at all —
//! everything else about them is already there, including the OGG demuxer's
//! Opus mapping, which reads `OpusHead`, sets the channel layout and works out
//! each packet's duration and its pre-skip trim. Only the codec was missing,
//! and symphonia takes a [`CodecRegistry`](symphonia::core::codecs::registry::CodecRegistry)
//! of decoders, so this is registered alongside the built-in ones rather than
//! bolted on as a second decoder backend.
//!
//! libopus is the reference implementation and decodes at a fixed 48 kHz; the
//! resampler takes it from there like any other rate.

use symphonia::core::audio::{
    AsGenericAudioBufferRef, AudioBuffer, AudioSpec, Channels, GenericAudioBufferRef, Position,
};
use symphonia::core::codecs::CodecInfo;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{
    AudioCodecParameters, AudioDecoder, AudioDecoderOptions, FinalizeResult,
};
use symphonia::core::codecs::registry::{RegisterableAudioDecoder, SupportedAudioCodec};
use symphonia::core::errors::{Result, decode_error, unsupported_error};
use symphonia::core::packet::PacketRef;

/// libopus always decodes to 48 kHz, whatever the source material was.
const RATE: u32 = 48_000;

/// The largest packet Opus defines: 120 ms, which is 5760 frames at 48 kHz.
const MAX_FRAMES: usize = 5_760;

/// `OpusHead`'s output gain field: a signed Q7.8 dB value at byte 16.
const GAIN_OFFSET: usize = 16;

/// libopus' decoder state, carrying the `Sync` symphonia's trait asks for.
///
/// `opus::Decoder` is `Send` but not `Sync` — it holds a raw pointer to the C
/// state. Every one of its methods takes `&mut self`, so a shared reference
/// cannot reach that state at all, which is precisely what `Sync` promises.
struct SyncDecoder(::opus::Decoder);

// SAFETY: see above — the wrapped state is unreachable through a `&SyncDecoder`,
// and the decoder is only ever driven from the decoder thread in any case.
unsafe impl Sync for SyncDecoder {}

/// An Opus decoder: one libopus decoder plus the buffers symphonia hands back.
pub(crate) struct OpusDecoder {
    params: AudioCodecParameters,
    dec: SyncDecoder,
    /// Decoded output, planar, as symphonia wants it.
    buf: AudioBuffer<f32>,
    /// libopus writes interleaved, so it lands here first.
    pcm: Vec<f32>,
    channels: usize,
    /// `OpusHead`'s output gain as a linear factor (1.0 when the header asks
    /// for no change, which is the common case).
    gain: f32,
}

impl OpusDecoder {
    fn try_new(params: &AudioCodecParameters, _opts: &AudioDecoderOptions) -> Result<Self> {
        let layout = params.channels.clone().unwrap_or(STEREO);
        let channels = layout.count();
        let mode = match channels {
            1 => ::opus::Channels::Mono,
            2 => ::opus::Channels::Stereo,
            // Beyond stereo, Opus is a set of multiplexed streams that needs
            // libopus' multistream API — a different decoder, not a wider one.
            _ => return unsupported_error("opus: more than two channels"),
        };
        let Ok(dec) = ::opus::Decoder::new(RATE, mode) else {
            return unsupported_error("opus: libopus rejected the stream");
        };

        Ok(Self {
            params: params.clone(),
            dec: SyncDecoder(dec),
            buf: AudioBuffer::new(AudioSpec::new(RATE, layout), MAX_FRAMES),
            pcm: vec![0.0; MAX_FRAMES * channels],
            channels,
            gain: header_gain(params.extra_data.as_deref()),
        })
    }

    fn decode_inner(&mut self, packet: &PacketRef<'_>) -> Result<()> {
        if packet.data.is_empty() {
            // libopus reads an empty packet as "this one was lost" and invents
            // a whole output buffer's worth of concealment to cover it — 120 ms
            // of it here. Nothing is ever lost on this path: an OGG page either
            // arrives whole or the demuxer skips it. So an empty packet is a
            // broken packet, and inventing audio for it is the wrong answer.
            return decode_error("opus: empty packet");
        }
        // `false` = decode this packet, not the forward error correction it may
        // carry for a *previous* lost one, for the same reason.
        let Ok(frames) = self.dec.0.decode_float(packet.data, &mut self.pcm, false) else {
            return decode_error("opus: libopus rejected the packet");
        };

        self.buf.clear();
        let (pcm, channels, gain) = (&self.pcm, self.channels, self.gain);
        self.buf.render_with(Some(frames), |f, planes| {
            for (c, plane) in planes.iter_mut().enumerate() {
                plane[f] = gain * pcm[f * channels + c];
            }
            Ok(())
        })?;
        Ok(())
    }
}

impl AudioDecoder for OpusDecoder {
    fn reset(&mut self) {
        // After a seek the next packet is discontinuous; libopus has to forget
        // the overlap it would otherwise cross-fade into it.
        let _ = self.dec.0.reset_state();
    }

    fn codec_info(&self) -> &CodecInfo {
        &Self::supported_codecs()[0].info
    }

    fn codec_params(&self) -> &AudioCodecParameters {
        &self.params
    }

    fn decode_ref(&mut self, packet: &PacketRef<'_>) -> Result<GenericAudioBufferRef<'_>> {
        match self.decode_inner(packet) {
            Ok(()) => Ok(self.buf.as_generic_audio_buffer_ref()),
            Err(e) => {
                // A failed decode must leave nothing behind: the caller is
                // allowed to keep going with the next packet.
                self.buf.clear();
                Err(e)
            }
        }
    }

    fn finalize(&mut self) -> FinalizeResult {
        FinalizeResult::default()
    }

    fn last_decoded(&self) -> GenericAudioBufferRef<'_> {
        self.buf.as_generic_audio_buffer_ref()
    }
}

impl RegisterableAudioDecoder for OpusDecoder {
    fn try_registry_new(
        params: &AudioCodecParameters,
        opts: &AudioDecoderOptions,
    ) -> Result<Box<dyn AudioDecoder>> {
        Ok(Box::new(Self::try_new(params, opts)?))
    }

    fn supported_codecs() -> &'static [SupportedAudioCodec] {
        &[SupportedAudioCodec {
            id: CODEC_ID_OPUS,
            info: CodecInfo {
                short_name: "opus",
                long_name: "Opus",
                profiles: &[],
            },
        }]
    }
}

/// Stereo, for a stream whose header did not say.
const STEREO: Channels = Channels::Positioned(Position::FRONT_LEFT.union(Position::FRONT_RIGHT));

/// The output gain `OpusHead` asks for, as a linear factor.
///
/// RFC 7845 requires players to apply it; symphonia's OGG mapping reads past
/// the field without keeping it. It is 0 dB on almost every file, and carries
/// the whole album's level on files normalised by `opusenc --gain`.
fn header_gain(extra_data: Option<&[u8]>) -> f32 {
    let Some(head) = extra_data else {
        return 1.0;
    };
    let Some(bytes) = head.get(GAIN_OFFSET..GAIN_OFFSET + 2) else {
        return 1.0;
    };
    let q7_8 = i16::from_le_bytes([bytes[0], bytes[1]]);
    if q7_8 == 0 {
        return 1.0;
    }
    10.0f32.powf(f32::from(q7_8) / 256.0 / 20.0)
}

#[cfg(test)]
mod tests {
    use super::{MAX_FRAMES, OpusDecoder, RATE, STEREO, header_gain};
    use symphonia::core::audio::{Audio, GenericAudioBufferRef};
    use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
    use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
    use symphonia::core::packet::Packet;
    use symphonia::core::units::{Duration, Timestamp};

    /// Codec parameters as the OGG mapping produces them for a stereo stream.
    fn stereo_params() -> AudioCodecParameters {
        let mut params = AudioCodecParameters::new();
        params
            .for_codec(CODEC_ID_OPUS)
            .with_sample_rate(RATE)
            .with_channels(STEREO);
        params
    }

    /// One 20 ms stereo packet of a 1 kHz tone, encoded by libopus.
    fn tone_packet() -> Vec<u8> {
        let frames = RATE as usize / 50;
        let mut enc =
            ::opus::Encoder::new(RATE, ::opus::Channels::Stereo, ::opus::Application::Audio)
                .expect("libopus encoder");
        let pcm: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let t = i as f32 / RATE as f32;
                let s = 0.5 * (std::f32::consts::TAU * 1000.0 * t).sin();
                [s, s]
            })
            .collect();
        enc.encode_vec_float(&pcm, 4_000).expect("encode")
    }

    fn decode(dec: &mut OpusDecoder, data: &[u8]) -> Vec<f32> {
        let packet = Packet::new(0, Timestamp::ZERO, Duration::new(960), data);
        let GenericAudioBufferRef::F32(buf) = dec.decode(&packet).expect("decode") else {
            panic!("opus decodes to f32");
        };
        let mut out = Vec::new();
        buf.copy_to_vec_interleaved(&mut out);
        out
    }

    // The decoder is fed something known to be present rather than a file that
    // may or may not carry signal: libopus encodes the tone, libopus decodes
    // it, and silence coming back would mean the path is broken.
    #[test]
    fn a_tone_survives_the_round_trip() {
        let mut dec = OpusDecoder::try_new(&stereo_params(), &AudioDecoderOptions::default())
            .expect("decoder");
        let out = decode(&mut dec, &tone_packet());
        assert_eq!(out.len(), 960 * 2, "one 20 ms stereo packet");
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.1, "decoded silence (peak {peak}), not a tone");
        assert!(peak <= 1.0, "decoded past full scale (peak {peak})");
    }

    #[test]
    fn a_corrupt_packet_is_an_error_and_leaves_no_samples() {
        let mut dec = OpusDecoder::try_new(&stereo_params(), &AudioDecoderOptions::default())
            .expect("decoder");
        let packet = Packet::new(0, Timestamp::ZERO, Duration::new(960), &[0xff; 8][..]);
        assert!(dec.decode(&packet).is_err());
        assert_eq!(dec.last_decoded().frames(), 0, "stale audio left behind");
        // And the decoder still works afterwards — a bad packet is skipped, not
        // the end of the track.
        assert_eq!(decode(&mut dec, &tone_packet()).len(), 960 * 2);
    }

    // Measured, not assumed: an empty packet puts libopus into packet-loss
    // concealment, where it invents as many frames as the output buffer holds —
    // 120 ms of them here, from a packet that carried nothing.
    #[test]
    fn an_empty_packet_is_rejected_rather_than_concealed() {
        let mut dec = OpusDecoder::try_new(&stereo_params(), &AudioDecoderOptions::default())
            .expect("decoder");
        let packet = Packet::new(0, Timestamp::ZERO, Duration::new(960), &[][..]);
        assert!(dec.decode(&packet).is_err());
        assert_eq!(dec.last_decoded().frames(), 0);
    }

    #[test]
    fn the_largest_packet_opus_defines_fits_the_buffer() {
        let mut dec = OpusDecoder::try_new(&stereo_params(), &AudioDecoderOptions::default())
            .expect("decoder");
        // 120 ms of silence: the DTX/CNG packet shape, decoded in full.
        let mut enc =
            ::opus::Encoder::new(RATE, ::opus::Channels::Stereo, ::opus::Application::Audio)
                .expect("libopus encoder");
        let pcm = vec![0.0f32; MAX_FRAMES * 2];
        let data = enc.encode_vec_float(&pcm, 4_000).expect("encode");
        assert_eq!(decode(&mut dec, &data).len(), MAX_FRAMES * 2);
    }

    #[test]
    fn the_header_output_gain_is_applied() {
        // No header, and a 0 dB header, both mean "leave it alone".
        assert_eq!(header_gain(None), 1.0);
        assert_eq!(header_gain(Some(&[0; 19])), 1.0);
        // −6 dB in Q7.8 at byte 16.
        let mut head = [0u8; 19];
        head[16..18].copy_from_slice(&(-6i16 * 256).to_le_bytes());
        assert!((header_gain(Some(&head)) - 0.5012).abs() < 1e-3);
    }
}
