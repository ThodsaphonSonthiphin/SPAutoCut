//! Synthesising E-AC-3 test streams (feature `synth`, not used by the app).
//!
//! No free encoder writes dependent substreams, so tests build 7.1 programmes from two
//! independent syncframes: a 3/2 + LFE core and a four-channel frame rewritten here as the
//! dependent substream that carries the surrounds.

use crate::program::crc16;
use crate::{Bits, Decoder, Error, Result, parse_header};

/// Bits of the syncframe header and bsi up to `compre`: syncword 16, strmtyp 2, substreamid 3,
/// frmsiz 11, fscod 2, numblkscod 2, acmod 3, lfeon 1, bsid 5, dialnorm 5.
const COMPRE_AT: usize = 50;
/// Where `frmsiz` starts and how wide it is.
const FRMSIZ: (usize, usize) = (21, 11);
/// `encinfo` and `crc2` at the end of every syncframe.
const ERRORCHECK_BITS: usize = 17;

/// `frame`, an independent six-block E-AC-3 syncframe (not 1+1), rewritten as dependent
/// substream 0 with the explicit channel map `chanmap` and `compre` set (which marks the last
/// dependent substream of a programme): the fields only independent substreams carry
/// (`convexpstr`, `convsnroffste`) are removed, the frame grows to the next whole word and its
/// CRC is recomputed. The audio is unchanged.
pub fn dependent_from_independent(frame: &[u8], chanmap: u16) -> Result<Vec<u8>> {
    let h = parse_header(frame)?;
    if !h.is_eac3() || h.strmtyp != 0 || h.substreamid != 0 || h.blocks != 6 || h.acmod == 0 {
        return Err(Error::Unsupported("synth: needs an independent six-block E-AC-3 syncframe that is not 1+1".into()));
    }
    let frame = frame.get(..h.frame_bytes).ok_or(Error::Invalid("truncated syncframe"))?;
    let mut r = Bits::new(frame);
    Decoder::new().decode_eac3_bits(&mut r, frame, h)?;
    if r.marks.iter().any(|&(_, _, independent_only)| !independent_only) {
        return Err(Error::Unsupported("synth: block start information depends on the frame size".into()));
    }
    let bit = |i: usize| frame.get(i / 8).is_some_and(|b| b >> (7 - i % 8) & 1 == 1);
    let end = (frame.len() * 8).saturating_sub(ERRORCHECK_BITS);
    let mut out: Vec<bool> = (0..COMPRE_AT).map(bit).collect();
    // strmtyp 1: dependent
    out[16] = false;
    out[17] = true;
    out.push(true); // compre
    let mut from = COMPRE_AT + 1;
    if bit(COMPRE_AT) {
        out.extend((from..from + 8).map(bit));
        from += 8;
    } else {
        out.extend([false; 8]); // compr 0
    }
    out.push(true); // chanmape
    out.extend((0..16).rev().map(|k| chanmap >> k & 1 == 1));
    let mut skip: Vec<(usize, usize)> = r.marks.iter().map(|&(at, len, _)| (at, len)).collect();
    skip.sort_unstable();
    if skip.first().is_some_and(|&(at, _)| at < from) {
        return Err(Error::Invalid("synth: field before the audio frame"));
    }
    let mut skip = skip.into_iter().peekable();
    let mut i = from;
    while i < end {
        if let Some(&(at, len)) = skip.peek()
            && at == i
        {
            i += len;
            skip.next();
            continue;
        }
        out.push(bit(i));
        i += 1;
    }
    let words = (out.len() + ERRORCHECK_BITS).div_ceil(16);
    if words > 1 << FRMSIZ.1 {
        return Err(Error::Invalid("synth: dependent syncframe too long"));
    }
    out.resize(words * 16, false);
    for k in 0..FRMSIZ.1 {
        out[FRMSIZ.0 + k] = (words - 1) >> (FRMSIZ.1 - 1 - k) & 1 == 1;
    }
    let mut bytes: Vec<u8> = out.chunks(8).map(|b| b.iter().fold(0u8, |v, &x| v << 1 | u8::from(x))).collect();
    reseal(&mut bytes);
    Ok(bytes)
}

/// Recompute the `crc2` word that ends the E-AC-3 syncframe `frame` (after editing its bits).
pub fn reseal(frame: &mut [u8]) {
    let n = frame.len();
    if n < 4 {
        return;
    }
    let crc = crc16(&frame[2..n - 2]);
    frame[n - 2..].copy_from_slice(&crc.to_be_bytes());
}
