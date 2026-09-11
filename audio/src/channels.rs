//! Source channel positions, and how they fold down to the output.
//!
//! The output device tells us only a channel *count*, but a source can be
//! anything from mono to 7.1. Folding one onto the other needs to know which
//! source channel is which: taking the first `n` channels of a 5.1 stream keeps
//! front L/R and silently discards the centre — where, in most mixes, the lead
//! vocal and dialogue live.
//!
//! Symphonia reports the real layout as a [`Position`] bitmask, so the roles
//! here come from the file whenever it carries one. Containers that describe
//! channels only by count fall back to [`canonical_roles`].

use symphonia::core::audio::{Channels, Position};

/// A source channel's speaker position, reduced to what a stereo/mono downmix
/// needs. Positions that fold down identically share a variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChannelRole {
    /// Front left/right: the downmix's full-level channels.
    FrontLeft,
    FrontRight,
    /// Front centre — folded into both outputs at −3 dB (ITU-R BS.775).
    Center,
    /// Side or rear left/right — folded into their own side at −3 dB.
    SurroundLeft,
    SurroundRight,
    /// Rear/top centre — folded into both outputs at −6 dB.
    SurroundCenter,
    /// Height channels, folded into their own side at −6 dB.
    HeightLeft,
    HeightRight,
    /// LFE, and any channel with no meaningful stereo position (ambisonic
    /// components, discrete auxiliary tracks). Dropped rather than guessed at:
    /// the LFE is mastered ~10 dB hot and would only add rumble.
    Dropped,
}

impl ChannelRole {
    /// Downmix contribution to `(left, right)`, before normalisation.
    fn stereo_coeffs(self) -> (f32, f32) {
        // −3 dB, the BS.775 coefficient for centre and surround.
        const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
        match self {
            Self::FrontLeft => (1.0, 0.0),
            Self::FrontRight => (0.0, 1.0),
            Self::Center => (H, H),
            Self::SurroundLeft => (H, 0.0),
            Self::SurroundRight => (0.0, H),
            Self::SurroundCenter => (0.5, 0.5),
            Self::HeightLeft => (0.5, 0.0),
            Self::HeightRight => (0.0, 0.5),
            Self::Dropped => (0.0, 0.0),
        }
    }
}

/// The role of a single speaker position.
fn role_of(pos: Position) -> ChannelRole {
    use ChannelRole as R;
    match pos {
        Position::FRONT_LEFT => R::FrontLeft,
        Position::FRONT_RIGHT => R::FrontRight,
        Position::FRONT_CENTER => R::Center,
        Position::LFE1 | Position::LFE2 => R::Dropped,
        // Side and rear fold identically; so do the front-of-centre and wide
        // pairs, which are front-adjacent but not the primary L/R.
        Position::REAR_LEFT
        | Position::SIDE_LEFT
        | Position::FRONT_LEFT_CENTER
        | Position::FRONT_LEFT_WIDE => R::SurroundLeft,
        Position::REAR_RIGHT
        | Position::SIDE_RIGHT
        | Position::FRONT_RIGHT_CENTER
        | Position::FRONT_RIGHT_WIDE => R::SurroundRight,
        Position::REAR_CENTER
        | Position::TOP_CENTER
        | Position::TOP_FRONT_CENTER
        | Position::TOP_REAR_CENTER
        | Position::BOTTOM_FRONT_CENTER => R::SurroundCenter,
        Position::TOP_FRONT_LEFT
        | Position::TOP_SIDE_LEFT
        | Position::TOP_REAR_LEFT
        | Position::BOTTOM_FRONT_LEFT => R::HeightLeft,
        Position::TOP_FRONT_RIGHT
        | Position::TOP_SIDE_RIGHT
        | Position::TOP_REAR_RIGHT
        | Position::BOTTOM_FRONT_RIGHT => R::HeightRight,
        _ => ChannelRole::Dropped,
    }
}

/// Channel roles assumed from a bare channel count, in the order FLAC and
/// WAVEFORMATEXTENSIBLE use. Only reached when the container describes its
/// channels by count alone; a file carrying a real mask uses that instead.
pub(crate) fn canonical_roles(count: usize) -> Vec<ChannelRole> {
    use ChannelRole::*;
    let roles: &[ChannelRole] = match count {
        1 => &[Center],
        2 => &[FrontLeft, FrontRight],
        3 => &[FrontLeft, FrontRight, Center],
        4 => &[FrontLeft, FrontRight, SurroundLeft, SurroundRight],
        5 => &[FrontLeft, FrontRight, Center, SurroundLeft, SurroundRight],
        6 => &[
            FrontLeft,
            FrontRight,
            Center,
            Dropped, // LFE
            SurroundLeft,
            SurroundRight,
        ],
        7 => &[
            FrontLeft,
            FrontRight,
            Center,
            Dropped, // LFE
            SurroundCenter,
            SurroundLeft,
            SurroundRight,
        ],
        8 => &[
            FrontLeft,
            FrontRight,
            Center,
            Dropped, // LFE
            SurroundLeft,
            SurroundRight,
            SurroundLeft,
            SurroundRight,
        ],
        // Beyond 7.1 there is no order worth guessing at.
        _ => return Vec::new(),
    };
    roles.to_vec()
}

/// Channel roles for a symphonia channel set, in decoded buffer order. Empty
/// when the layout is neither positioned nor a count we have an order for —
/// the caller then falls back to a positional copy.
pub(crate) fn roles_from(channels: &Channels) -> Vec<ChannelRole> {
    match channels {
        // `Position` bits are in canonical buffer order, which is the order
        // symphonia interleaves them in.
        Channels::Positioned(mask) => mask.iter().map(role_of).collect(),
        other => canonical_roles(other.count()),
    }
}

/// Which output channels a mono source plays from: the front pair.
///
/// The alternative — every channel, which is what this used to do — puts a mono
/// recording in the surrounds and the LFE as well, so a voice arrives from
/// behind the listener and through a subwoofer that is mastered ~10 dB hot.
/// Centre-only is the other defensible answer, but a centre speaker is the one
/// a desktop 5.1 set is most likely to be missing.
///
/// cpal reports the device as a bare channel *count*, so the layout is the
/// canonical order [`canonical_roles`] assumes; a count with no order worth
/// guessing at falls back to the first one or two channels, which is the front
/// pair in every layout we know of.
pub(crate) fn front_channels(out_channels: usize) -> Vec<usize> {
    let fronts: Vec<usize> = canonical_roles(out_channels)
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, ChannelRole::FrontLeft | ChannelRole::FrontRight))
        .map(|(i, _)| i)
        .collect();
    if fronts.is_empty() {
        (0..out_channels.min(2)).collect()
    } else {
        fronts
    }
}

/// A downmix matrix: `rows[out_channel][in_channel]`.
pub(crate) type MixRows = Vec<Vec<f32>>;

/// Build the matrix folding `roles` onto `out_channels` (1 or 2).
///
/// Every coefficient is divided by the largest row sum, so a full-scale input
/// on every channel at once still lands at full scale — the downmix can never
/// clip. Both rows share one divisor, so the stereo image doesn't skew on an
/// asymmetric layout. The price is level: 5.1 folds down ~7.7 dB below a stereo
/// file, which ReplayGain (when enabled) evens back out.
pub(crate) fn downmix_rows(roles: &[ChannelRole], out_channels: usize) -> Option<MixRows> {
    if roles.is_empty() || out_channels == 0 || out_channels > 2 {
        return None;
    }
    let (mut lo, mut ro): (Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new());
    for r in roles {
        let (l, r) = r.stereo_coeffs();
        lo.push(l);
        ro.push(r);
    }
    let mut rows = if out_channels == 1 {
        // Mono: sum the two stereo rows into one.
        vec![lo.iter().zip(&ro).map(|(l, r)| l + r).collect::<Vec<f32>>()]
    } else {
        vec![lo, ro]
    };
    let peak = rows
        .iter()
        .map(|row| row.iter().sum::<f32>())
        .fold(1.0f32, f32::max);
    for row in &mut rows {
        for c in row.iter_mut() {
            *c /= peak;
        }
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::{
        ChannelRole::*, canonical_roles, downmix_rows, front_channels, role_of, roles_from,
    };
    use symphonia::core::audio::{Channels, Position};

    #[test]
    fn a_positioned_mask_yields_roles_in_buffer_order() {
        let mask = Position::FRONT_LEFT
            | Position::FRONT_RIGHT
            | Position::FRONT_CENTER
            | Position::LFE1
            | Position::REAR_LEFT
            | Position::REAR_RIGHT;
        assert_eq!(
            roles_from(&Channels::Positioned(mask)),
            vec![
                FrontLeft,
                FrontRight,
                Center,
                Dropped,
                SurroundLeft,
                SurroundRight
            ]
        );
    }

    #[test]
    fn a_sparse_mask_is_read_by_position_not_by_count() {
        // 3 channels, but they are L / C / Rs — not the canonical L / R / C.
        let mask = Position::FRONT_LEFT | Position::FRONT_CENTER | Position::SIDE_RIGHT;
        assert_eq!(
            roles_from(&Channels::Positioned(mask)),
            vec![FrontLeft, Center, SurroundRight]
        );
    }

    #[test]
    fn a_count_only_layout_falls_back_to_canonical_order() {
        assert_eq!(
            roles_from(&Channels::Discrete(6)),
            canonical_roles(6),
            "no mask: assume the FLAC/WAVE order"
        );
    }

    #[test]
    fn lfe_is_dropped() {
        assert_eq!(role_of(Position::LFE1), Dropped);
        assert_eq!(role_of(Position::LFE2), Dropped);
    }

    #[test]
    fn the_centre_channel_reaches_both_outputs() {
        // The whole point of the matrix: a 5.1 centre must not vanish.
        let rows = downmix_rows(&canonical_roles(6), 2).unwrap();
        assert!(rows[0][2] > 0.0, "centre must feed the left output");
        assert!(rows[1][2] > 0.0, "centre must feed the right output");
        assert_eq!(rows[0][3], 0.0, "LFE must not");
    }

    #[test]
    fn the_downmix_cannot_clip() {
        // Every layout, with every source channel pinned at full scale, must
        // still land inside [-1, 1].
        for n in 2..=8 {
            let rows = downmix_rows(&canonical_roles(n), 2).unwrap();
            for row in &rows {
                let sum: f32 = row.iter().sum();
                assert!(sum <= 1.0 + 1e-6, "{n} channels sum to {sum}");
            }
        }
    }

    #[test]
    fn the_stereo_image_stays_centred() {
        // One divisor for both rows, so a symmetric layout stays symmetric.
        let rows = downmix_rows(&canonical_roles(6), 2).unwrap();
        assert!(
            (rows[0][0] - rows[1][1]).abs() < 1e-6,
            "L and R levels differ"
        );
        assert!((rows[0][2] - rows[1][2]).abs() < 1e-6, "centre is off-axis");
    }

    #[test]
    fn stereo_is_untouched() {
        let rows = downmix_rows(&canonical_roles(2), 2).unwrap();
        assert_eq!(rows, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
    }

    #[test]
    fn stereo_to_mono_averages() {
        let rows = downmix_rows(&canonical_roles(2), 1).unwrap();
        assert_eq!(rows, vec![vec![0.5, 0.5]]);
    }

    #[test]
    fn an_unknown_layout_has_no_matrix() {
        assert!(downmix_rows(&[], 2).is_none());
        assert!(downmix_rows(&canonical_roles(2), 6).is_none());
    }

    #[test]
    fn mono_plays_from_the_front_pair_only() {
        assert_eq!(front_channels(2), vec![0, 1]);
        // 5.1: channels 2 (centre), 3 (LFE) and 4/5 (surrounds) stay silent.
        assert_eq!(front_channels(6), vec![0, 1]);
        // 3.0 puts the centre last, so the pair is still 0/1.
        assert_eq!(front_channels(3), vec![0, 1]);
    }

    #[test]
    fn a_layout_with_no_known_order_falls_back_to_the_first_channels() {
        assert_eq!(front_channels(1), vec![0]);
        assert_eq!(front_channels(12), vec![0, 1]);
        assert!(front_channels(0).is_empty());
    }
}
