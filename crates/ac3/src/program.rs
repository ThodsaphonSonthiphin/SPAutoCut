//! Complete six-block E-AC-3 7.1 programmes (ATSC A/52 Annex E: independent and dependent substreams).
//!
//! [`Decoder`] decodes independent substream 0 and skips dependent substreams, so a 7.1 programme
//! plays as its 5.1 core. [`ProgrammeDecoder`] instead takes one whole 1536-sample access unit:
//! independent substream 0 carrying 3/2 + LFE, followed by the dependent substream 0 that carries
//! the programme's four surround channels. It returns full-range PCM (no dynamic range words: the
//! core's describe its own downmix) and refuses every other topology, so a caller can fall back
//! to the core.

use crate::{Bits, Decoded, Decoder, Error, Header, Result, eac3, parse_header};

/// Largest access unit: two syncframes of at most 4096 bytes (2048 words, the `frmsiz` limit).
pub const MAX_ACCESS_UNIT: usize = 8192;

/// The explicit channel map of the dependent substream this decoder assembles (Annex E
/// `chanmap`, bit 15 first): Ls, Rs and the Lrs/Rrs pair.
const SURROUND_MAP: u16 = 0x1A00;

/// A decoded 7.1 programme.
#[derive(Clone, Debug)]
pub struct ProgrammeFrame {
    /// Samples per second, shared by both substreams.
    pub sample_rate: u32,
    /// Eight channels of 1536 samples, in WAV order: L, R, C, LFE, Lrs, Rrs (back), Ls, Rs (side).
    pub channels: Vec<Vec<f32>>,
}

/// A decoder of complete E-AC-3 7.1 access units.
///
/// The independent 3/2 + LFE substream is followed by one four-channel dependent substream whose
/// explicit map is Ls, Rs, Lrs, Rrs. Its first pair replaces the independent substream's
/// surrounds (which hold their downmix); its second pair adds the back speakers. Any other
/// topology, and any error, returns `Err` and resets the overlap of both substreams, so a partial
/// programme is never published.
pub struct ProgrammeDecoder {
    independent: Decoder,
    dependent: Decoder,
    /// Sample rate, acmod and LFE of the last access unit decoded: a change restarts the overlap.
    topology: Option<(u32, u8, bool)>,
}

impl Default for ProgrammeDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ProgrammeDecoder {
    /// A decoder with empty overlap and full-range output.
    pub fn new() -> Self {
        let mut independent = Decoder::new();
        independent.apply_dynamic_range = false;
        let mut dependent = Decoder::new();
        dependent.apply_dynamic_range = false;
        Self { independent, dependent, topology: None }
    }

    /// Forget the overlap (before decoding from another position).
    pub fn reset(&mut self) {
        self.independent.reset();
        self.dependent.reset();
        self.topology = None;
    }

    /// Whether `access_unit` is one complete 7.1 programme that decodes.
    pub fn accepts(access_unit: &[u8]) -> bool {
        Self::new().decode(access_unit).is_ok()
    }

    /// Decode one access unit: the independent syncframe and its dependent syncframe, nothing
    /// before, between or after them.
    pub fn decode(&mut self, access_unit: &[u8]) -> Result<ProgrammeFrame> {
        let result = self.decode_inner(access_unit);
        if result.is_err() {
            self.reset();
        }
        result
    }

    fn decode_inner(&mut self, au: &[u8]) -> Result<ProgrammeFrame> {
        let (primary, dependent) = validate(au)?;
        let topology = (primary.sample_rate, primary.acmod, primary.lfeon);
        if self.topology != Some(topology) {
            self.reset();
        }
        let core = au.get(..primary.frame_bytes).ok_or(Error::Invalid("truncated programme syncframe"))?;
        let rest = au.get(primary.frame_bytes..).ok_or(Error::Invalid("truncated programme syncframe"))?;
        let Decoded { channels, .. } = self.independent.decode_eac3_substream(core, primary)?;
        let more = self.dependent.decode_eac3_substream(rest, dependent)?.channels;
        let channels = assemble_7_1(channels, more)?;
        self.topology = Some(topology);
        Ok(ProgrammeFrame { sample_rate: primary.sample_rate, channels })
    }
}

/// The two syncframes of a 7.1 access unit, checked before any audio is decoded: both CRCs, the
/// frame bounds, the substream types and ids, matching rates and block counts, the core's 3/2 +
/// LFE, and the dependent substream's channel map.
fn validate(au: &[u8]) -> Result<(Header, Header)> {
    if au.len() > MAX_ACCESS_UNIT {
        return Err(Error::Invalid("programme access unit exceeds two syncframes"));
    }
    let first = checked_frame(au)?;
    if first.strmtyp != 0 || first.substreamid != 0 {
        return Err(Error::Unsupported("programme must start with independent substream zero".into()));
    }
    let remainder = au.get(first.frame_bytes..).unwrap_or_default();
    if remainder.is_empty() {
        return Err(Error::Invalid("programme has no dependent substream"));
    }
    let second = checked_frame(remainder)?;
    if second.frame_bytes != remainder.len() {
        return Err(Error::Unsupported("more than one dependent substream".into()));
    }
    if second.strmtyp != 1 || second.substreamid != 0 {
        return Err(Error::Invalid("expected dependent substream zero"));
    }
    if second.sample_rate != first.sample_rate || second.blocks != first.blocks {
        return Err(Error::Invalid("dependent rate or block count differs from independent"));
    }
    if first.acmod != 7 || !first.lfeon || !matches!(second.acmod, 5 | 6) || second.lfeon {
        return Err(Error::Unsupported("dependent topology is not the supported 7.1 programme".into()));
    }
    let mut bits = Bits::new(remainder);
    let bsi = eac3::read_bsi(&mut bits)?;
    if bits.overrun() {
        return Err(Error::Invalid("truncated dependent bit stream information"));
    }
    if !bsi.compre {
        return Err(Error::Invalid("last dependent substream must signal compre"));
    }
    if bsi.chanmap != Some(SURROUND_MAP) {
        return Err(Error::Unsupported("dependent channel map must be Ls Rs Lrs Rrs".into()));
    }
    Ok((first, second))
}

/// The header of the full-rate six-block E-AC-3 syncframe at the start of `bytes`, whose CRC holds.
fn checked_frame(bytes: &[u8]) -> Result<Header> {
    let h = parse_header(bytes)?;
    if !h.is_eac3() || h.bsid != 16 || h.blocks != 6 || !matches!(h.sample_rate, 32_000 | 44_100 | 48_000) {
        return Err(Error::Unsupported("programme decoder requires full-rate six-block E-AC-3 bsid 16".into()));
    }
    let frame = bytes.get(..h.frame_bytes).ok_or(Error::Invalid("truncated programme syncframe"))?;
    if crc16(frame.get(2..).unwrap_or_default()) != 0 {
        return Err(Error::Invalid("programme syncframe CRC mismatch"));
    }
    Ok(h)
}

/// CRC of `bytes` with the generator x^16 + x^15 + x^2 + 1 (`crc2`, Annex E): over a whole syncframe
/// after its syncword, crc2 included, it is zero.
pub(crate) fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in bytes {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
        }
    }
    crc
}

/// The core (L R C LFE Ls Rs, its surrounds a downmix) and the dependent channels (coded order
/// Ls Rs Lrs Rrs) as 7.1 in WAV order: L R C LFE Lrs Rrs Ls Rs.
fn assemble_7_1(mut primary: Vec<Vec<f32>>, mut dependent: Vec<Vec<f32>>) -> Result<Vec<Vec<f32>>> {
    if primary.len() != 6 || dependent.len() != 4 || primary.iter().chain(&dependent).any(|c| c.len() != 1536) {
        return Err(Error::Invalid("decoded programme dimensions differ from signalled channels"));
    }
    primary.truncate(4);
    let back = dependent.split_off(2);
    primary.extend(back);
    primary.extend(dependent);
    Ok(primary)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-built envelopes: valid bsi and CRC, no audio blocks.
    const PRIMARY: [u8; 32] = [
        0x0b, 0x77, 0x00, 0x0f, 0x3f, 0x87, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x71, 0x87,
    ];
    const DEPENDENT: [u8; 32] = [
        0x0b, 0x77, 0x40, 0x0f, 0x3c, 0x87, 0xe0, 0x11, 0xa0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x39, 0x93,
    ];

    #[test]
    fn a_core_without_its_dependent_substream_is_refused_before_audio_decode() {
        assert_eq!(validate(&PRIMARY).err(), Some(Error::Invalid("programme has no dependent substream")));
        let mut decoder = ProgrammeDecoder::new();
        assert!(decoder.decode(&PRIMARY).is_err());
        assert!(decoder.topology.is_none());
    }

    #[test]
    fn validates_dependency_order_frame_bounds_and_crc() {
        let mut au = PRIMARY.to_vec();
        au.extend_from_slice(&DEPENDENT);
        assert!(validate(&au).is_ok());
        assert!(validate(&DEPENDENT).is_err());
        assert!(validate(&au[..63]).is_err());
        au.push(0);
        assert!(validate(&au).is_err());
        au.pop();
        au[55] ^= 1;
        assert!(validate(&au).is_err());
        let mut duplicate = PRIMARY.to_vec();
        duplicate.extend_from_slice(&PRIMARY);
        assert!(validate(&duplicate).is_err());
        assert!(validate(&vec![0; MAX_ACCESS_UNIT + 1]).is_err());
    }

    fn changed_dependent(bit: usize, width: usize, value: u16) -> Vec<u8> {
        let mut frame = DEPENDENT;
        for i in 0..width {
            let at = bit + i;
            let mask = 1 << (7 - at % 8);
            frame[at / 8] = (frame[at / 8] & !mask) | if value & (1 << (width - 1 - i)) != 0 { mask } else { 0 };
        }
        let crc = crc16(&frame[2..30]);
        frame[30..].copy_from_slice(&crc.to_be_bytes());
        let mut au = PRIMARY.to_vec();
        au.extend_from_slice(&frame);
        au
    }

    #[test]
    fn rejects_crc_valid_but_inconsistent_programme_descriptions() {
        // bit offsets of the dependent envelope's bsi fields
        let wrong_map = changed_dependent(60, 16, 0x1800);
        assert_eq!(validate(&wrong_map).err(), Some(Error::Unsupported("dependent channel map must be Ls Rs Lrs Rrs".into())));
        let missing_last_marker = changed_dependent(50, 1, 0);
        assert_eq!(validate(&missing_last_marker).err(), Some(Error::Invalid("last dependent substream must signal compre")));
        let wrong_rate = changed_dependent(32, 2, 2);
        assert_eq!(validate(&wrong_rate).err(), Some(Error::Invalid("dependent rate or block count differs from independent")));
        let short_frame = changed_dependent(34, 2, 0);
        assert_eq!(validate(&short_frame).err(), Some(Error::Unsupported("programme decoder requires full-rate six-block E-AC-3 bsid 16".into())));
        // the envelope's crc2 holds, and the CRC of a whole syncframe is zero
        assert_eq!(crc16(&DEPENDENT[2..]), 0);
    }

    #[test]
    fn corrupt_envelopes_and_truncations_never_panic_or_publish_partial_pcm() {
        let mut original = PRIMARY.to_vec();
        original.extend_from_slice(&DEPENDENT);
        for length in 0..original.len() {
            let result = std::panic::catch_unwind(|| ProgrammeDecoder::new().decode(&original[..length]));
            assert!(matches!(result, Ok(Err(_))), "truncated length {length}");
        }
        for bit in 0..original.len() * 8 {
            let mut corrupt = original.clone();
            corrupt[bit / 8] ^= 1 << (bit % 8);
            let result = std::panic::catch_unwind(|| ProgrammeDecoder::new().decode(&corrupt));
            assert!(matches!(result, Ok(Err(_))), "corrupt bit {bit}");
        }
    }

    #[test]
    fn dependent_replaces_the_downmixed_surrounds_and_adds_the_backs() {
        let primary = (0..6).map(|c| vec![c as f32; 1536]).collect();
        let dependent = (10..14).map(|c| vec![c as f32; 1536]).collect();
        let result = assemble_7_1(primary, dependent).unwrap();
        assert_eq!(result.iter().map(|c| c[0]).collect::<Vec<_>>(), [0., 1., 2., 3., 12., 13., 10., 11.]);
    }

    #[test]
    fn incomplete_programme_never_produces_partial_channels() {
        assert!(assemble_7_1(vec![vec![0.; 1536]; 6], vec![vec![0.; 1535]; 4]).is_err());
        let mut decoder = ProgrammeDecoder::new();
        decoder.topology = Some((48_000, 7, true));
        assert!(decoder.decode(&[0; MAX_ACCESS_UNIT + 1]).is_err());
        assert!(decoder.topology.is_none());
    }
}
