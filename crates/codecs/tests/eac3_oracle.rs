//! E-AC-3 (Dolby Digital Plus) audio in MP4, Matroska and MPEG-TS against ffmpeg: ffmpeg encodes
//! and muxes the files and decodes them as the oracle. Zero-bit mantissas carry decoder-specific
//! dither (A/52 §7.3.4), so the criterion is SNR against ffmpeg's decode, sample-aligned.

mod common;

use common::*;

const STEREO: &str = "aevalsrc=exprs=0.3*sin(2*PI*441*t)+0.1*sin(2*PI*3100*t)|0.25*sin(2*PI*660*t)+0.1*sin(2*PI*(500+4000*t)*t):s=48000";
const SURROUND: &str =
    "aevalsrc=exprs=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*400*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*60*t)|0.2*sin(2*PI*700*t)|0.2*sin(2*PI*800*t):s=48000:c=5.1";

/// Worst channel SNR (dB) of `ours` (planar) against ffmpeg's interleaved `want`, with ours
/// shifted by `lag` samples, over the samples both cover past the first 1000.
fn snr(ours: &[Vec<f32>], want: &[f32], ch: usize, lag: i64) -> f64 {
    let n = want.len() / ch;
    (0..ch)
        .map(|c| {
            let (mut sig, mut err) = (0f64, 0f64);
            for i in 1000..n - 1000 {
                let Some(&a) = ours[c].get((i as i64 + lag) as usize) else { continue };
                let (a, b) = (a as f64, want[i * ch + c] as f64);
                sig += b * b;
                err += (a - b) * (a - b);
            }
            10.0 * (sig / err.max(1e-30)).log10()
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn eac3_in_mp4_matroska_and_transport_streams() {
    let ff = filmcraft_testkit::require_ffmpeg!();
    let cases: [(&str, &str, u32, &[&str]); 4] = [
        ("eac3_51.mp4", SURROUND, 6, &["-b:a", "384k"]),
        ("eac3_51.mkv", SURROUND, 6, &["-b:a", "384k"]),
        ("eac3_stereo.mov", STEREO, 2, &["-b:a", "192k"]),
        ("eac3_stereo.ts", STEREO, 2, &["-b:a", "192k"]),
    ];
    for (name, input, channels, enc) in cases {
        let args: Vec<&str> = ["-f", "lavfi", "-i", input, "-t", "2", "-c:a", "eac3"].into_iter().chain(enc.iter().copied()).collect();
        let f = fixture(&ff, name, &args).unwrap_or_else(|| panic!("could not write {name}"));
        let src = filmcraft_codecs::open_bytes(name, bytes(&f)).unwrap();
        let a = src.info().audio().cloned().unwrap();
        assert_eq!((a.sample_rate, a.channels), (48_000, channels), "{name}: {}", a.codec);
        let want = ffmpeg_audio_f32(&ff, &f, &[]);
        let ch = channels as usize;
        let n = want.len() / ch;
        // MPEG-TS audio starts at its first PTS relative to the presentation start
        let start = match name.ends_with(".ts") {
            true => filmcraft_codecs::MpegSource::open(name, bytes(&f)).unwrap().audio_extent().map_or(0, |e| e.0),
            false => 0,
        };
        let ours = src.audio(start, n, 48_000).unwrap().channels;
        assert_eq!(ours.len(), ch, "{name}");
        // Matroska stores the encoder's 256-sample priming as CodecDelay, which we trim exactly
        // (checked to the sample against the encoded signal in `matroska_audio_oracle`). Whether
        // ffmpeg's CLI trims it too depends on its version (9.x does; 2023-24 builds keep the
        // priming samples), so for .mkv its decode may start 256 samples earlier than ours.
        // Elsewhere the samples line up exactly, whatever the version.
        let lags: Vec<i64> = match name.ends_with(".mkv") {
            true => (-32..=32).chain(-256 - 32..=-256 + 32).collect(),
            false => (-32..=32).collect(),
        };
        let (worst, lag) = lags.into_iter().map(|lag| (snr(&ours, &want, ch, lag), lag)).fold((f64::MIN, 0), |a, b| if b.0 > a.0 { b } else { a });
        let ok = if name.ends_with(".mkv") { lag == 0 || lag == -256 } else { lag == 0 };
        assert!(ok, "{name}: decode is {lag} samples off ffmpeg's");
        // a window read on a fresh source (random access) gives the same samples
        let fresh = filmcraft_codecs::open_bytes(name, bytes(&f)).unwrap();
        let at = n / 3;
        let win = fresh.audio(start + at as i64, 4800, 48_000).unwrap().channels;
        let mut seek_err = 0f32;
        for c in 0..ch {
            for (k, v) in win[c].iter().enumerate() {
                seek_err = seek_err.max((v - ours[c][at + k]).abs());
            }
        }
        println!(
            "{name}: {} ({} Hz, {ch} ch), worst channel SNR vs ffmpeg {worst:.1} dB (lag {lag}), random access max diff {seek_err:.1e}",
            a.codec, a.sample_rate
        );
        assert!(worst >= 50.0, "{name}: SNR {worst:.1} dB");
        assert!(seek_err <= 1e-6, "{name}: random-access audio differs by {seek_err}");
    }
}

/// Tones of a synthesised 7.1 programme, one per channel in WAV order (L R C LFE Lrs Rrs Ls Rs).
const TONES_71: [f64; 8] = [300.0, 400.0, 500.0, 60.0, 1100.0, 1200.0, 900.0, 1000.0];

/// The syncframes of a raw AC-3 / E-AC-3 stream.
fn syncframes(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut p = 0;
    while let Some(h) = data.get(p..).and_then(|b| filmcraft_ac3::parse_header(b).ok()) {
        let Some(f) = data.get(p..p + h.frame_bytes) else { break };
        out.push(f);
        p += h.frame_bytes;
    }
    out
}

/// One second of a 7.1 E-AC-3 programme as access units. ffmpeg's encoder writes no dependent
/// substreams, so each unit is ffmpeg's 3/2 + LFE syncframe followed by its four-channel
/// syncframe rewritten as the dependent substream carrying Ls Rs Lrs Rrs.
fn units_7_1(ff: &std::path::Path) -> Vec<Vec<u8>> {
    let tones = |fs: &[f64], amp: f64| fs.iter().map(|f| format!("{amp}*sin(2*PI*{f}*t)")).collect::<Vec<_>>().join("|");
    let core_in = format!("aevalsrc=exprs={}:s=48000:c=5.1(side)", tones(&[300.0, 400.0, 500.0, 60.0, 700.0, 800.0], 0.3));
    let surround_in = format!("aevalsrc=exprs={}:s=48000:c=quad", tones(&[900.0, 1000.0, 1100.0, 1200.0], 0.2));
    let core = fixture(ff, "eac3_71_core.eac3", &["-f", "lavfi", "-i", &core_in, "-t", "1", "-c:a", "eac3", "-b:a", "448k", "-f", "eac3"]).unwrap();
    let surrounds =
        fixture(ff, "eac3_71_surrounds.eac3", &["-f", "lavfi", "-i", &surround_in, "-t", "1", "-c:a", "eac3", "-b:a", "320k", "-f", "eac3"]).unwrap();
    let (core, surrounds) = (std::fs::read(core).unwrap(), std::fs::read(surrounds).unwrap());
    syncframes(&core)
        .into_iter()
        .zip(syncframes(&surrounds))
        .map(|(c, s)| [c.to_vec(), filmcraft_ac3::synth::dependent_from_independent(s, 0x1A00).unwrap()].concat())
        .collect()
}

/// Power of `x` at `freq` Hz (Goertzel).
fn tone_power(x: &[f32], freq: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * freq / 48_000.0;
    let (mut s1, mut s2) = (0f64, 0f64);
    for &v in x {
        let s = v as f64 + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2
}

/// Each channel's own tone dominates the others' (a swapped, missing or downmixed channel fails).
fn assert_tones_in_place(name: &str, ours: &[Vec<f32>]) {
    for (ch, samples) in ours.iter().enumerate() {
        let body = &samples[4800..samples.len() - 4800];
        let own = tone_power(body, TONES_71[ch]);
        for (other, &f) in TONES_71.iter().enumerate().filter(|&(o, _)| o != ch) {
            assert!(own > 100.0 * tone_power(body, f), "{name} channel {ch}: tone of channel {other} too strong");
        }
    }
}

/// A 7.1 E-AC-3 track in Matroska and MP4 (ffmpeg's remux, which describes it as eight channels)
/// plays all eight channels in WAV order, as ffmpeg decodes them, and the same after a seek.
#[test]
fn eac3_7_1_in_mp4_and_matroska_plays_eight_channels() {
    let ff = filmcraft_testkit::require_ffmpeg!();
    let units = units_7_1(&ff);
    let raw = dir().join("eac3_71.eac3");
    std::fs::write(&raw, units.concat()).unwrap();
    for name in ["eac3_71.mkv", "eac3_71.mp4"] {
        let _ = std::fs::remove_file(dir().join(name));
        let f = fixture(&ff, name, &["-i", raw.to_str().unwrap(), "-c", "copy"]).unwrap();
        let src = filmcraft_codecs::open_bytes(name, bytes(&f)).unwrap();
        let a = src.info().audio().cloned().unwrap();
        assert_eq!((a.sample_rate, a.channels), (48_000, 8), "{name}");
        let want = ffmpeg_audio_f32(&ff, &f, &[]);
        let n = want.len() / 8;
        let ours = src.audio(0, n, 48_000).unwrap().channels;
        assert_eq!(ours.len(), 8, "{name}");
        assert_tones_in_place(name, &ours);
        let (worst, lag) = (-32..=32).map(|lag| (snr(&ours, &want, 8, lag), lag)).fold((f64::MIN, 0), |a, b| if b.0 > a.0 { b } else { a });
        println!("{name}: worst channel SNR vs ffmpeg {worst:.1} dB (lag {lag})");
        assert_eq!(lag, 0, "{name}: decode is {lag} samples off ffmpeg's");
        assert!(worst >= 50.0, "{name}: SNR {worst:.1} dB");
        let fresh = filmcraft_codecs::open_bytes(name, bytes(&f)).unwrap();
        let at = n / 3;
        let win = fresh.audio(at as i64, 4800, 48_000).unwrap().channels;
        for c in 0..8 {
            for (k, v) in win[c].iter().enumerate() {
                assert!((v - ours[c][at + k]).abs() <= 1e-6, "{name}: random access differs in channel {c}");
            }
        }
    }
}

/// An MP4 whose 7.1 E-AC-3 samples each hold three access units (more than the open-time probe
/// reads), two of which have lost their surround substream: the last unit of one sample and the
/// first of another. Every unit keeps its length and the eight-channel layout; a core-only unit
/// plays its core in place (its surrounds on the sides, the backs silent), and the next whole
/// unit has its backs again. The sample entry says two channels: `dec3` describes 7.1.
#[test]
fn eac3_7_1_units_without_their_surrounds_play_the_core_in_place() {
    use filmcraft_isobmff::{Brand, CodecConfig, FourCc, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
    let ff = filmcraft_testkit::require_ffmpeg!();
    let mut units = units_7_1(&ff);
    units.truncate(30);
    let core_only = |u: &[u8]| u[..filmcraft_ac3::parse_header(u).unwrap().frame_bytes].to_vec();
    let samples: Vec<(Vec<u8>, u32)> = units
        .chunks(3)
        .enumerate()
        .map(|(k, three)| {
            let data = three.iter().enumerate().map(|(j, u)| if [8, 15].contains(&(3 * k + j)) { core_only(u) } else { u.clone() }).collect::<Vec<_>>();
            (data.concat(), 3 * 1536)
        })
        .collect();
    assert!(samples[0].0.len() > filmcraft_ac3::MAX_ACCESS_UNIT);
    let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
    // ffmpeg's dec3 for this programme: 3/2 + LFE, one dependent substream adding a pair
    let dec3 = vec![0x0e, 0x00, 0x20, 0x0f, 0x02, 0x10];
    let entry = SampleEntry::audio(FourCc(*b"ec-3"), CodecConfig::Eac3 { dec3 }, 2, 48_000.0, 16);
    let track = w.add_track(TrackConfig::new(entry, 48_000)).unwrap();
    for (data, duration) in &samples {
        w.write_sample(track, WriteSample { data, duration: *duration, composition_offset: 0, is_sync: true }).unwrap();
    }
    let file = w.finish().unwrap().into_inner();
    let src = filmcraft_codecs::open_bytes("uneven.mp4", file.into()).unwrap();
    assert_eq!(src.info().audio().map(|a| a.channels), Some(8));
    let total = units.len() * 1536;
    let out = src.audio(0, total, 48_000).unwrap().channels;
    // the reference: every unit through one programme decoder
    let mut programme = filmcraft_ac3::ProgrammeDecoder::new();
    let mut reference = vec![Vec::new(); 8];
    for u in &units {
        for (r, c) in reference.iter_mut().zip(programme.decode(u).unwrap().channels) {
            r.extend(c);
        }
    }
    let unit = |n: usize| n * 1536..(n + 1) * 1536;
    for ch in 0..8 {
        assert_eq!(&out[ch][..unit(7).end], &reference[ch][..unit(7).end], "channel {ch} up to the first core-only unit");
        assert_eq!(&out[ch][unit(10).start..unit(14).end], &reference[ch][unit(10).start..unit(14).end], "channel {ch} once the programme runs again");
    }
    let energy = |ch: usize, n: usize| out[ch][unit(n)].iter().map(|v| v * v).sum::<f32>();
    for n in [8, 15] {
        assert!([4, 5].iter().all(|&ch| energy(ch, n) == 0.0), "unit {n}: the backs it lacks are silent");
        assert!([0, 1, 2, 6, 7].iter().all(|&ch| energy(ch, n) > 1.0), "unit {n}: its core speakers keep their places");
    }
    assert!([4, 5].iter().all(|&ch| energy(ch, 9) > 1.0 && energy(ch, 16) > 1.0), "the next whole unit has its backs again");
}
