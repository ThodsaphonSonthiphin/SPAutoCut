//! 7.1 programmes against ffmpeg. ffmpeg's E-AC-3 encoder writes the two syncframes of each
//! access unit (as independent substreams, see [`crate::synth`]) and decodes the assembled 7.1
//! stream as the reference. A unit test, so the `synth` builders need no feature.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// An ffmpeg-encoded raw E-AC-3 fixture.
struct Spec {
    name: &'static str,
    input: &'static str,
    enc: &'static [&'static str],
}

fn make(ff: &Path, s: &Spec) -> Option<PathBuf> {
    let out = filmcraft_testkit::fixtures_dir("ac3").join(format!("{}.eac3", s.name));
    filmcraft_testkit::fixtures::generate(&out, |tmp| {
        let st = Command::new(ff)
            .args(["-hide_banner", "-v", "error", "-y", "-f", "lavfi", "-i", s.input, "-t", "1"])
            .args(["-c:a", "eac3"])
            .args(s.enc)
            .args(["-f", "eac3"])
            .arg(tmp)
            .stdin(Stdio::null())
            .status();
        matches!(st, Ok(x) if x.success())
    })
}

fn frames(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut p = 0;
    while let Some(h) = data.get(p..).and_then(|b| crate::parse_header(b).ok()) {
        let Some(f) = data.get(p..p + h.frame_bytes) else { break };
        out.push(f);
        p += h.frame_bytes;
    }
    out
}

/// ffmpeg's E-AC-3 encoder writes no dependent substreams, so a 7.1 programme is built from two of
/// its streams: a 3/2 + LFE core and a four-channel stream rewritten as the dependent substream
/// carrying the surrounds ([`crate::synth`]). Each of the eight channels has its own tone.
const CORE_71: Spec = Spec {
    name: "eac3_71_core",
    input: "aevalsrc=exprs=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*400*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*60*t)|0.2*sin(2*PI*700*t)|0.2*sin(2*PI*800*t):s=48000:c=5.1(side)",
    enc: &["-b:a", "448k"],
};
/// The dependent substream's coded channels: Ls, Rs, Lrs, Rrs of the programme.
const SURROUNDS_71: Spec = Spec {
    name: "eac3_71_surrounds",
    input: "aevalsrc=exprs=0.2*sin(2*PI*900*t)|0.2*sin(2*PI*1000*t)|0.2*sin(2*PI*1100*t)|0.2*sin(2*PI*1200*t):s=48000:c=quad",
    enc: &["-b:a", "320k"],
};
/// The tone of each programme channel in WAV order (L R C LFE Lrs Rrs Ls Rs).
const TONES_71: [f64; 8] = [300.0, 400.0, 500.0, 60.0, 1100.0, 1200.0, 900.0, 1000.0];

/// The access units of a synthesised 7.1 programme, or `None` without ffmpeg's fixtures.
fn programme_units(ff: &Path) -> Option<Vec<Vec<u8>>> {
    let core = std::fs::read(make(ff, &CORE_71)?).ok()?;
    let surrounds = std::fs::read(make(ff, &SURROUNDS_71)?).ok()?;
    let units = frames(&core)
        .into_iter()
        .zip(frames(&surrounds))
        .map(|(c, s)| [c.to_vec(), crate::synth::dependent_from_independent(s, 0x1A00).unwrap()].concat())
        .collect();
    Some(units)
}

/// Power of `x` at `freq` Hz (Goertzel).
fn tone_power(x: &[f32], freq: f64, rate: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * freq / rate;
    let (mut s1, mut s2) = (0f64, 0f64);
    for &v in x {
        let s = v as f64 + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2
}

/// A 7.1 programme decodes to its eight channels, each speaker in its WAV place (its own tone
/// dominates), and matches ffmpeg's decode of the same stream.
#[test]
fn eac3_7_1_programmes_decode_all_eight_channels() {
    let ff = filmcraft_testkit::require_ffmpeg!();
    let units = programme_units(&ff).expect("7.1 fixtures");
    assert!(units.len() > 20);
    let mut dec = crate::ProgrammeDecoder::new();
    let mut ours: Vec<Vec<f32>> = vec![Vec::new(); 8];
    for u in &units {
        assert!(crate::ProgrammeDecoder::accepts(u));
        let f = dec.decode(u).unwrap();
        assert_eq!((f.sample_rate, f.channels.len()), (48_000, 8));
        for (o, c) in ours.iter_mut().zip(f.channels) {
            o.extend(c);
        }
    }
    // each channel's own tone dominates the others' (a swapped or downmixed channel fails)
    for (ch, samples) in ours.iter().enumerate() {
        let body = &samples[4800..samples.len() - 4800];
        let own = tone_power(body, TONES_71[ch], 48_000.0);
        for (other, &f) in TONES_71.iter().enumerate().filter(|&(o, _)| o != ch) {
            assert!(own > 100.0 * tone_power(body, f, 48_000.0), "channel {ch}: tone of channel {other} too strong");
        }
    }
    // the core alone still decodes as 5.1 (its surrounds hold the encoder's downmix)
    let core = crate::Decoder::new().decode(&units[3]).unwrap();
    assert_eq!(core.channels.len(), 6);
    // ffmpeg decodes the same 7.1 stream (FL FR FC LFE BL BR SL SR)
    let stream = filmcraft_testkit::fixtures_dir("ac3").join("eac3_71_synth.eac3");
    std::fs::write(&stream, units.concat()).unwrap();
    let o = Command::new(&ff).args(["-v", "error", "-i"]).arg(&stream).args(["-f", "f32le", "-"]).output().unwrap();
    let want: Vec<f32> = o.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let n = want.len() / 8;
    assert_eq!(n, ours[0].len(), "sample count");
    for (c, ch) in ours.iter().enumerate() {
        let (mut sig, mut err) = (0f64, 0f64);
        for i in 0..n {
            let (a, b) = (ch[i] as f64, want[i * 8 + c] as f64);
            sig += b * b;
            err += (a - b) * (a - b);
        }
        let snr = 10.0 * (sig / err.max(1e-30)).log10();
        println!("7.1 channel {c}: SNR vs ffmpeg {snr:.1} dB");
        assert!(snr >= 50.0, "channel {c}: SNR {snr:.1} dB");
    }
}

/// The explicit channel map, not the dependent substream's acmod, places its channels: 2/2 and
/// 3/1 both code four channels, and the programme decodes the same either way.
#[test]
fn eac3_7_1_dependent_channel_map_overrides_its_acmod() {
    let ff = filmcraft_testkit::require_ffmpeg!();
    let units = programme_units(&ff).expect("7.1 fixtures");
    let unit = &units[2];
    let core = crate::parse_header(unit).unwrap().frame_bytes;
    let mut other = unit.clone();
    let dependent = &mut other[core..];
    assert_eq!(dependent[4] >> 1 & 7, 6);
    dependent[4] = (dependent[4] & 0xF1) | (5 << 1);
    crate::synth::reseal(dependent);
    let a = crate::ProgrammeDecoder::new().decode(unit).unwrap();
    let b = crate::ProgrammeDecoder::new().decode(&other).unwrap();
    // the core is untouched; the surrounds differ only by dither (seeded from the CRC word)
    assert_eq!(a.channels[..4], b.channels[..4]);
    for ch in 4..8 {
        let sig: f64 = a.channels[ch].iter().map(|&v| (v as f64).powi(2)).sum();
        let err: f64 = a.channels[ch].iter().zip(&b.channels[ch]).map(|(&x, &y)| (x as f64 - y as f64).powi(2)).sum();
        assert!(sig > 10.0 * err.max(1e-30) * 1e3, "channel {ch} moved: {:.1} dB", 10.0 * (sig / err).log10());
    }
}

/// Damaged 7.1 access units give errors (the caller falls back to the core), never a panic, and
/// the decoder starts clean on the next good unit.
#[test]
fn damaged_eac3_7_1_programmes_never_panic() {
    let ff = filmcraft_testkit::require_ffmpeg!();
    let units = programme_units(&ff).expect("7.1 fixtures");
    let mut x = 0x71u32;
    let mut rnd = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    let mut dec = crate::ProgrammeDecoder::new();
    for u in units.iter().take(6) {
        for k in 0..200 {
            let mut m = u.clone();
            match k % 3 {
                0 => {
                    let bit = rnd() as usize % (m.len() * 8);
                    m[bit / 8] ^= 0x80 >> (bit % 8);
                }
                1 => m.truncate(rnd() as usize % m.len()),
                _ => m.extend_from_slice(&u[..rnd() as usize % u.len()]),
            }
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dec.decode(&m))).expect("no panic");
        }
    }
    // after an error the overlap is gone: the next unit decodes as on a fresh decoder
    assert!(dec.decode(&units[0][..10]).is_err());
    let fresh = crate::ProgrammeDecoder::new().decode(&units[7]).unwrap();
    assert_eq!(dec.decode(&units[7]).unwrap().channels, fresh.channels);
}
