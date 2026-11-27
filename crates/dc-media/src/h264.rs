//! Annex B inspection shared by the encoders, the decoder and the callers that packetize.
//!
//! The NAL walk and the IDR / parameter-set checks are adapted from Serein's `video_codec.rs` and `video.rs`
//! (`crates/discord-voice/src`, MIT OR Apache-2.0), reduced to H.264.

/// Largest access unit any live entry point here accepts, in bytes.
pub const MAX_ACCESS_UNIT: usize = 2 * 1024 * 1024;

/// Largest access unit accepted when decoding a local/VOD MP4 sample (1080p/4K IDR frames can exceed 2 MiB).
pub const MAX_VOD_ACCESS_UNIT: usize = 32 * 1024 * 1024;

/// NAL unit types the callers care about.
pub const NAL_IDR: u8 = 5;
pub const NAL_SPS: u8 = 7;
pub const NAL_PPS: u8 = 8;

/// The NAL units of an Annex B buffer, each without its start code. Four-byte and three-byte start codes both work and
/// the zero bytes before the next start code are trimmed. Bytes before the first start code are ignored.
pub fn nals(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at + 3 <= data.len() {
        if data[at] == 0 && data[at + 1] == 0 && data[at + 2] == 1 {
            starts.push(at + 3);
            at += 3;
        } else {
            at += 1;
        }
    }
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .map(|&next| next - 3)
        .chain(std::iter::once(data.len()))
        .collect();
    starts
        .into_iter()
        .zip(ends)
        .filter_map(move |(start, end)| {
            let mut nal = &data[start..end.max(start)];
            while let [rest @ .., 0] = nal {
                nal = rest;
            }
            (!nal.is_empty()).then_some(nal)
        })
}

/// The NAL unit type (low five bits of its first byte) of each unit in order.
pub fn nal_types(data: &[u8]) -> Vec<u8> {
    nals(data).map(|nal| nal[0] & 31).collect()
}

/// Whether the access unit holds an IDR slice, so a decoder can start from it.
pub fn is_keyframe(data: &[u8]) -> bool {
    nals(data).any(|nal| nal[0] & 31 == NAL_IDR)
}

/// Whether the access unit carries both an SPS and a PPS, so a freshly created decoder can start from it.
pub fn has_parameter_sets(data: &[u8]) -> bool {
    let mut found = 0u8;
    for nal in nals(data) {
        match nal[0] & 31 {
            NAL_SPS => found |= 1,
            NAL_PPS => found |= 2,
            _ => {}
        }
    }
    found == 3
}

/// The colour an SPS declares in its VUI (`video_signal_type`, H.264 section E.1.1): `video_full_range_flag` and,
/// when present, `colour_primaries`, `transfer_characteristics` and `matrix_coefficients` (1 is BT.709, 5 and 6 are
/// BT.601, 2 is unspecified).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSignal {
    pub full_range: bool,
    pub primaries: Option<u8>,
    pub transfer: Option<u8>,
    pub matrix: Option<u8>,
}

/// Reads an RBSP bit by bit, emulation prevention bytes removed.
struct Bits {
    data: Vec<u8>,
    at: usize,
}

impl Bits {
    fn new(escaped: &[u8]) -> Self {
        let mut data = Vec::with_capacity(escaped.len());
        let mut zeros = 0;
        for &byte in escaped {
            if zeros >= 2 && byte == 3 {
                zeros = 0;
                continue;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            data.push(byte);
        }
        Self { data, at: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = (byte >> (7 - self.at % 8)) & 1;
        self.at += 1;
        Some(u32::from(bit))
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |value, _| Some(value << 1 | self.bit()?))
    }

    fn flag(&mut self) -> Option<bool> {
        self.bit().map(|bit| bit == 1)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    fn se(&mut self) -> Option<i64> {
        let code = i64::from(self.ue()?);
        Some(if code % 2 == 1 {
            (code + 1) / 2
        } else {
            -code / 2
        })
    }
}

/// The [`VideoSignal`] of an SPS NAL unit (with its header byte). `None` when the unit is not an SPS, is cut short, or
/// declares no `video_signal_type`: a decoder then assumes its own default.
pub fn video_signal(sps: &[u8]) -> Option<VideoSignal> {
    if sps.first()? & 31 != NAL_SPS {
        return None;
    }
    let mut bits = Bits::new(&sps[1..]);
    let profile = bits.bits(8)?;
    bits.bits(16)?; // constraint flags, reserved bits, level_idc
    bits.ue()?; // seq_parameter_set_id
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        let chroma_format = bits.ue()?;
        if chroma_format == 3 {
            bits.flag()?;
        }
        bits.ue()?;
        bits.ue()?;
        bits.flag()?;
        if bits.flag()? {
            for list in 0..if chroma_format == 3 { 12 } else { 8 } {
                if bits.flag()? {
                    let size = if list < 6 { 16 } else { 64 };
                    let (mut last, mut next) = (8i64, 8i64);
                    for _ in 0..size {
                        if next != 0 {
                            next = (last + bits.se()? + 256) % 256;
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    bits.ue()?; // log2_max_frame_num_minus4
    match bits.ue()? {
        0 => {
            bits.ue()?;
        }
        1 => {
            bits.flag()?;
            bits.se()?;
            bits.se()?;
            for _ in 0..bits.ue()?.min(255) {
                bits.se()?;
            }
        }
        _ => {}
    }
    bits.ue()?; // max_num_ref_frames
    bits.flag()?;
    bits.ue()?;
    bits.ue()?;
    if !bits.flag()? {
        bits.flag()?; // mb_adaptive_frame_field_flag
    }
    bits.flag()?;
    if bits.flag()? {
        for _ in 0..4 {
            bits.ue()?;
        }
    }
    if !bits.flag()? {
        return None; // no VUI
    }
    if bits.flag()? && bits.bits(8)? == 255 {
        bits.bits(32)?; // sar_width, sar_height
    }
    if bits.flag()? {
        bits.flag()?; // overscan_appropriate_flag
    }
    if !bits.flag()? {
        return None; // no video_signal_type
    }
    bits.bits(3)?; // video_format
    let full_range = bits.flag()?;
    let (primaries, transfer, matrix) = if bits.flag()? {
        (
            Some(bits.bits(8)? as u8),
            Some(bits.bits(8)? as u8),
            Some(bits.bits(8)? as u8),
        )
    } else {
        (None, None, None)
    };
    Some(VideoSignal {
        full_range,
        primaries,
        transfer,
        matrix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_mixed_start_codes_and_trims_padding() {
        let data = [
            9, 9, // junk before the first start code
            0, 0, 0, 1, 0x67, 1, 2, // SPS
            0, 0, 1, 0x68, 3, // PPS
            0, 0, 0, 0, 1, 0x65, 4, 0, 5, 0, // IDR with an inner zero and trailing padding
        ];
        let units: Vec<&[u8]> = nals(&data).collect();
        assert_eq!(
            units,
            [&[0x67, 1, 2][..], &[0x68, 3][..], &[0x65, 4, 0, 5][..]]
        );
        assert_eq!(nal_types(&data), [7, 8, 5]);
        assert!(is_keyframe(&data));
        assert!(has_parameter_sets(&data));
    }

    #[test]
    fn inter_frames_and_partial_parameter_sets_are_not_starts() {
        let delta = [0, 0, 0, 1, 0x41, 1, 2, 3];
        assert!(!is_keyframe(&delta));
        assert!(!has_parameter_sets(&delta));
        let only_sps = [0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x65, 2];
        assert!(is_keyframe(&only_sps));
        assert!(!has_parameter_sets(&only_sps));
        assert_eq!(nals(&[]).count(), 0);
        assert_eq!(nals(&[1, 2, 3, 4]).count(), 0);
        assert_eq!(nals(&[0, 0, 1]).count(), 0);
    }

    /// Writes an SPS bit by bit, emulation prevention added.
    #[derive(Default)]
    struct Writer(Vec<bool>);

    impl Writer {
        fn bits(&mut self, value: u32, count: u32) -> &mut Self {
            for shift in (0..count).rev() {
                self.0.push(value >> shift & 1 == 1);
            }
            self
        }

        fn ue(&mut self, value: u32) -> &mut Self {
            let code = value + 1;
            let len = 32 - code.leading_zeros();
            self.bits(0, len - 1).bits(code, len)
        }

        fn nal(&mut self) -> Vec<u8> {
            self.bits(1, 1);
            while !self.0.len().is_multiple_of(8) {
                self.0.push(false);
            }
            let mut out = vec![0x67];
            let mut zeros = 0;
            for chunk in self.0.chunks(8) {
                let byte = chunk
                    .iter()
                    .fold(0u8, |byte, bit| byte << 1 | u8::from(*bit));
                if zeros >= 2 && byte <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                zeros = if byte == 0 { zeros + 1 } else { 0 };
                out.push(byte);
            }
            out
        }
    }

    /// A 1920x1080 SPS of `profile` up to its VUI flag.
    fn sps_head(profile: u32) -> Writer {
        let mut w = Writer::default();
        w.bits(profile, 8).bits(0, 8).bits(40, 8).ue(0);
        if profile == 100 {
            w.ue(1).ue(0).ue(0).bits(0, 1).bits(0, 1);
        }
        w.ue(0).ue(2).ue(1).bits(0, 1).ue(119).ue(67);
        w.bits(1, 1).bits(1, 1).bits(1, 1).ue(0).ue(0).ue(0).ue(4);
        w
    }

    #[test]
    fn the_video_signal_of_an_sps_is_read_through_its_vui() {
        // Main profile, BT.709 limited range with a colour description.
        let mut w = sps_head(77);
        w.bits(1, 1).bits(0, 1).bits(0, 1).bits(1, 1);
        w.bits(5, 3)
            .bits(0, 1)
            .bits(1, 1)
            .bits(1, 8)
            .bits(1, 8)
            .bits(1, 8);
        assert_eq!(
            video_signal(&w.nal()),
            Some(VideoSignal {
                full_range: false,
                primaries: Some(1),
                transfer: Some(1),
                matrix: Some(1),
            })
        );
        // High profile, full range without a colour description, after an aspect ratio and overscan.
        let mut w = sps_head(100);
        w.bits(1, 1).bits(1, 1).bits(255, 8).bits(1, 16).bits(1, 16);
        w.bits(1, 1)
            .bits(0, 1)
            .bits(1, 1)
            .bits(5, 3)
            .bits(1, 1)
            .bits(0, 1);
        assert_eq!(
            video_signal(&w.nal()),
            Some(VideoSignal {
                full_range: true,
                primaries: None,
                transfer: None,
                matrix: None,
            })
        );
        // No VUI, a VUI without a signal type, and units that are not an SPS.
        let mut w = sps_head(77);
        w.bits(0, 1);
        assert_eq!(video_signal(&w.nal()), None);
        let mut w = sps_head(66);
        w.bits(1, 1).bits(0, 1).bits(0, 1).bits(0, 1);
        assert_eq!(video_signal(&w.nal()), None);
        assert_eq!(video_signal(&[0x68, 0xff]), None);
        assert_eq!(video_signal(&[0x67, 77]), None);
        // Emulation prevention bytes are skipped.
        assert_eq!(
            Bits::new(&[0, 0, 3, 1, 0, 0, 3, 0]).data,
            [0, 0, 1, 0, 0, 0]
        );
    }
}
