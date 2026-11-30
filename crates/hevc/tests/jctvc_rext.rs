//! The JCT-VC range-extension (RExt) conformance streams of H.265.1, checked against the MD5 of
//! the HM reference decoder's output that each package carries.
//!
//! The streams are not in the repository (their packages are ITU-T / ISO/IEC material). Fetch the
//! 49 zips (about 73 MB) of
//! `https://www.itu.int/wftp3/av-arch/jctvc-site/bitstream_exchange/draft_conformance/RExt/`
//! and unzip each into its own folder under `<fixtures>/hevc-rext-jctvc/streams/<zip name>/`
//! (`target/fixtures` by default, see `filmcraft-testkit`); without them this test says so and
//! passes. Each package has one bitstream (`.bit` or `.bin`) and an MD5 of the decoded file:
//! `<name>.yuv` (`.gbr` for RGB streams, whose planes HM writes in coded order G, B, R), or a bare
//! hash. HM writes the cropped planes Y, Cb, Cr (luma only for 4:0:0) at one byte a sample when
//! luma and chroma are 8-bit, else two little-endian bytes: the layout of [`Picture`]'s planes.
//!
//! Every stream must match, at one thread and the default pool: 4:0:0 to 4:4:4 at 8 to 16 bits,
//! with every range-extension tool, extended precision processing and CABAC bypass alignment
//! among them.

mod common;

use filmcraft_hevc::{Decoder, Error, Picture};
use md5::{Digest, Md5};
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The reference MD5s of a package's decoded output: lines `<hash> [*]<name>.yuv|.gbr`, or a
/// file holding a bare hash.
fn reference_md5s(paths: &[PathBuf]) -> Vec<String> {
    let mut found = Vec::new();
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !name.contains("md5") {
            continue;
        }
        let text = std::fs::read_to_string(p).unwrap_or_default();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let Some(hash) = words.next().filter(|h| h.len() == 32 && h.chars().all(|c| c.is_ascii_hexdigit())) else { continue };
            match words.next().map(|n| n.trim_start_matches('*').to_lowercase()) {
                Some(n) if n.ends_with(".yuv") || n.ends_with(".gbr") => found.push(hash.to_lowercase()),
                None => found.push(hash.to_lowercase()),
                Some(_) => {}
            }
        }
    }
    found
}

fn hash_picture(md5: &mut Md5, p: &Picture) {
    md5.update(p.y.to_le_bytes());
    md5.update(p.u.to_le_bytes());
    md5.update(p.v.to_le_bytes());
}

/// MD5 of the decoded output, pictures hashed as they come out (the largest stream decodes to
/// 3.7 GB), and the picture count; or the error that stopped decoding.
fn decode_md5(bit: &Path, threads: usize) -> Result<(String, usize), Error> {
    let data = std::fs::read(bit).unwrap();
    let mut dec = if threads == 0 { Decoder::new() } else { Decoder::with_threads(threads) };
    let (mut md5, mut n) = (Md5::new(), 0usize);
    for (i, au) in common::split_access_units(&data).into_iter().enumerate() {
        for p in dec.decode(au, i as i64)? {
            hash_picture(&mut md5, &p);
            n += 1;
        }
    }
    for p in dec.flush() {
        hash_picture(&mut md5, &p);
        n += 1;
    }
    if let Some(e) = dec.take_error() {
        return Err(e);
    }
    Ok((format!("{:x}", md5.finalize()), n))
}

#[test]
fn rext_conformance_streams_match_the_reference_decoder() {
    let root = filmcraft_testkit::fixtures_dir("hevc-rext-jctvc").join("streams");
    let Ok(rd) = std::fs::read_dir(&root) else {
        eprintln!("skipped: no RExt conformance streams in {} (see this file's header)", root.display());
        return;
    };
    let mut packages: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    packages.sort();
    if packages.is_empty() {
        eprintln!("skipped: no RExt conformance streams in {}", root.display());
        return;
    }
    let (mut matched, mut failures) = (0usize, Vec::new());
    for dir in &packages {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut all = Vec::new();
        files(dir, &mut all);
        let bits: Vec<&PathBuf> =
            all.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bit") || e.eq_ignore_ascii_case("bin"))).collect();
        let [bit] = bits.as_slice() else {
            failures.push(format!("{name}: {} bitstreams in the package", bits.len()));
            continue;
        };
        let expected = reference_md5s(&all);
        if expected.is_empty() {
            failures.push(format!("{name}: no reference MD5 in the package"));
            continue;
        }
        // one thread and the default pool: the picture-level threading must not change a sample
        for threads in [1, 0] {
            match decode_md5(bit, threads) {
                Ok((md5, n)) if expected.contains(&md5) => {
                    if threads == 0 {
                        matched += 1;
                        eprintln!("ok  {name} ({n} pictures)");
                    }
                }
                Ok((md5, n)) => failures.push(format!("{name} ({threads} threads): {n} pictures, MD5 {md5}, reference {expected:?}")),
                Err(e) => failures.push(format!("{name} ({threads} threads): {e}")),
            }
        }
    }
    eprintln!("{matched} of {} streams match the reference, {} failures", packages.len(), failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
