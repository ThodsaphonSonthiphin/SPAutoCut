//! Decode an Annex-B H.265 file to raw planar YUV in the stream's own format (Y, then Cb, then Cr
//! — G, B, R for RGB streams — cropped, one byte a sample when luma and chroma are 8-bit, else two
//! little-endian bytes; monochrome writes luma only), the layout the HM reference decoder writes:
//! `cargo run --release -p filmcraft-hevc --example hevcdec -- in.hevc out.yuv`
//!
//! The file is fed one access unit at a time, as a demuxer would, so streams longer than the
//! decoder's per-call picture cap decode too.

use filmcraft_hevc::Decoder;

/// Split Annex B data into access units: a new unit starts at a VPS / SPS / PPS / AUD / prefix
/// SEI or at a first slice segment after a unit that already has a slice.
fn access_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((if i > 0 && data[i - 1] == 0 { i - 1 } else { i }, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let (mut units, mut start, mut seen_vcl) = (Vec::new(), 0usize, false);
    for &(sc, payload) in &starts {
        if payload + 2 >= data.len() {
            continue;
        }
        let t = (data[payload] >> 1) & 0x3f;
        let first_slice = t < 32 && data[payload + 2] & 0x80 != 0;
        if seen_vcl && (matches!(t, 32..=35 | 39) || first_slice) {
            units.push(&data[start..sc]);
            start = sc;
            seen_vcl = false;
        }
        seen_vcl |= t < 32;
    }
    if start < data.len() {
        units.push(&data[start..]);
    }
    units
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: hevcdec <in.hevc> [out.yuv]");
        std::process::exit(2);
    }
    let data = std::fs::read(&args[1]).expect("read input");
    let t0 = std::time::Instant::now();
    // HEVC_THREADS=n sets the thread count, HEVC_LOOPS=k decodes the file k times (benchmarking).
    let threads = std::env::var("HEVC_THREADS").ok().and_then(|s| s.parse().ok()).unwrap_or(0usize);
    let loops = std::env::var("HEVC_LOOPS").ok().and_then(|s| s.parse().ok()).unwrap_or(1usize);
    let units = access_units(&data);
    let mut pics = Vec::new();
    for _ in 0..loops {
        let mut dec = if threads > 0 { Decoder::with_threads(threads) } else { Decoder::new() };
        // HEVC_DRAFT=1: draft mode (non-reference pictures skip deblocking and SAO).
        dec.set_draft(std::env::var_os("HEVC_DRAFT").is_some());
        pics.clear();
        for (i, au) in units.iter().enumerate() {
            match dec.decode(au, i as i64) {
                Ok(p) => pics.extend(p),
                Err(e) => {
                    eprintln!("decode: access unit {i}: {e:?}");
                    std::process::exit(1);
                }
            }
        }
        pics.extend(dec.flush());
        if let Some(e) = dec.take_error() {
            eprintln!("decode: at the end: {e:?}");
            std::process::exit(1);
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    eprintln!("{} pictures in {:.3}s ({:.1} fps)", pics.len(), secs, pics.len() as f64 / secs);
    if let Some(out) = args.get(2) {
        let mut buf = Vec::new();
        for p in &pics {
            buf.extend(p.y.to_le_bytes());
            buf.extend(p.u.to_le_bytes());
            buf.extend(p.v.to_le_bytes());
        }
        std::fs::write(out, buf).expect("write output");
    }
}
