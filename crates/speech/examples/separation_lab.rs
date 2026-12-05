//! The separation lab: SepFormer ([`filmcraft_speech::sepformer`]) on mixtures of two voices
//! built here, measured against the voices themselves. The numbers in the crate README
//! ("Separating overlapping speech: the port, measured") come from here. On the GPU it runs
//! under the machine's GPU lock.
//!
//! ```text
//! cargo run -p filmcraft-speech --features separation --release --example separation_lab -- \
//!     <model dir> <voices dir> <mode> [gpu|cpu] [window s]
//! ```
//!
//! `<voices dir>` holds mono WAVs of different voices (any rate; about 40 s each), named by
//! voice (`heart.wav`, `michael.wav`…; the README's are Kokoro voices from the TTS crate's
//! `narrate` example). Modes:
//!
//! - `overlap`: pairs of voices, 6 s each, the second starting so that a share r of them overlap
//!   (r = 0.25, 0.5, 1), three stretches of each pair, at equal level and with the second voice
//!   5 dB down: SI-SNR improvement (the best pairing of outputs and voices), one window each;
//! - `windows`: 60 s of two voices taking turns, every other change overlapping, separated whole
//!   in windows of 4 to 30 s: SI-SNR improvement over the whole length (a window whose voices
//!   come out in the wrong order costs it), how many windows were swapped and how many were a
//!   guess, and the time;
//! - `speed`: 120 s of the first pair with the default windows (past the end of the voices it is
//!   silence, which takes as long): the time and real-time factor;
//! - `band`: mixtures at the voices' own rate (24 kHz for Kokoro), separated at 8 kHz, made
//!   full-band three ways ([`filmcraft_speech::separate::Band`]): SI-SNR against the full-band
//!   voices, and of the band above 4 kHz alone;
//! - `debug`: the first pair's conversation window by window (`window s`, default 4).

use std::path::{Path, PathBuf};
use std::time::Instant;

use filmcraft_audio_dsp::resample::resample_sinc;
use filmcraft_speech::separate::{self, Band, Separator, WindowParams, si_snr, si_snr_pair};
use filmcraft_speech::sepformer::{RATE, SepFormer};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn read_wav(path: &Path) -> Res<(Vec<f32>, u32)> {
    let b = std::fs::read(path)?;
    let mut i = 12;
    let (mut fmt, mut ch, mut bits, mut rate) = (1u16, 1u16, 16u16, 16_000u32);
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let n = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        let body = b.get(i + 8..(i + 8 + n).min(b.len())).unwrap_or(&[]);
        if id == b"fmt " && body.len() >= 16 {
            fmt = u16::from_le_bytes([body[0], body[1]]);
            ch = u16::from_le_bytes([body[2], body[3]]).max(1);
            rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits = u16::from_le_bytes([body[14], body[15]]);
        }
        if id == b"data" {
            let x: Vec<f32> = match (fmt, bits) {
                (3, 32) => body.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect(),
                (_, 16) => body.as_chunks::<2>().0.iter().map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0).collect(),
                _ => return Err(format!("{}: 16-bit or float WAV only", path.display()).into()),
            };
            let ch = ch as usize;
            return Ok((x.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect(), rate));
        }
        i += 8 + n + (n & 1);
    }
    Err(format!("{}: no data", path.display()).into())
}

fn write_wav(path: &Path, x: &[f32], rate: u32) -> Res<()> {
    let data = (x.len() * 4) as u32;
    let mut w = Vec::with_capacity(44 + x.len() * 4);
    for part in [&b"RIFF"[..], &(36 + data).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &3u16.to_le_bytes(), &1u16.to_le_bytes()] {
        w.extend_from_slice(part);
    }
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 4).to_le_bytes());
    w.extend_from_slice(&4u16.to_le_bytes());
    w.extend_from_slice(&32u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for v in x {
        w.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, w)?;
    Ok(())
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// `x` at RMS `level`.
fn at_level(x: &[f32], level: f32) -> Vec<f32> {
    let r = rms(x).max(1e-9);
    x.iter().map(|v| v * level / r).collect()
}

/// `len` samples of `x` from `start` (zeros past its end).
fn cut(x: &[f32], start: usize, len: usize) -> Vec<f32> {
    let mut v: Vec<f32> = x.iter().skip(start).take(len).copied().collect();
    v.resize(len, 0.0);
    v
}

struct Voice {
    name: String,
    full: Vec<f32>,
    rate: u32,
    x8: Vec<f32>,
}

fn voices(dir: &Path) -> Res<Vec<Voice>> {
    let mut out = Vec::new();
    let mut paths: Vec<PathBuf> =
        std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e == "wav")).collect();
    paths.sort();
    for p in paths {
        let (full, rate) = read_wav(&p)?;
        let x8 = resample_sinc(&full, rate, RATE);
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        out.push(Voice { name, full, rate, x8 });
    }
    Ok(out)
}

/// The pairs measured: two of each kind (female and male voices, two female, two male), when
/// the voices are there.
fn pairs(v: &[Voice]) -> Vec<(usize, usize)> {
    let idx = |n: &str| v.iter().position(|x| x.name == n);
    let want = [("heart", "michael"), ("sarah", "puck"), ("bella", "heart"), ("sarah", "bella"), ("michael", "fenrir"), ("puck", "fenrir")];
    let found: Vec<(usize, usize)> = want.iter().filter_map(|(a, b)| Some((idx(a)?, idx(b)?))).collect();
    if found.is_empty() && v.len() >= 2 { vec![(0, 1)] } else { found }
}

fn overlap(net: &SepFormer, v: &[Voice], out: &Path) -> Res<()> {
    let sr = RATE as usize;
    let d = 6 * sr;
    println!("pair\tr\tsir\tstart\tmix A\tmix B\tSI-SNRi A\tSI-SNRi B");
    let mut sums: Vec<(f64, f64, usize, String)> = Vec::new();
    for (ia, ib) in pairs(v) {
        let (a, b) = (&v[ia], &v[ib]);
        for r in [0.25, 0.5, 1.0] {
            for sir in [0.0f32, 5.0] {
                for (k, start) in [2.0f64, 13.0, 24.0].iter().enumerate() {
                    let s0 = (start * sr as f64) as usize;
                    let off = ((1.0 - r) * d as f64) as usize;
                    let len = d + off;
                    let sa = at_level(&cut(&a.x8, s0, d), 0.05);
                    let sb = at_level(&cut(&b.x8, s0 + sr, d), 0.05 * 10f32.powf(-sir / 20.0));
                    let mut ra = sa.clone();
                    ra.resize(len, 0.0);
                    let mut rb = vec![0.0; off];
                    rb.extend(&sb);
                    let mix: Vec<f32> = ra.iter().zip(&rb).map(|(x, y)| x + y).collect();
                    let res = net.separate_windows(&[&mix])?;
                    let [x, y] = &res[0];
                    let (ea, eb, _) = si_snr_pair([x, y], [&ra, &rb]);
                    let (ma, mb) = (si_snr(&mix, &ra), si_snr(&mix, &rb));
                    println!("{}+{}\t{r}\t{sir}\t{start}\t{ma:.1}\t{mb:.1}\t{:.1}\t{:.1}", a.name, b.name, ea - ma, eb - mb);
                    sums.push((ea - ma, eb - mb, (r * 100.0) as usize, format!("{sir}")));
                    if k == 0 && sir == 0.0 {
                        let tag = format!("{}+{}_r{}", a.name, b.name, (r * 100.0) as usize);
                        write_wav(&out.join(format!("{tag}_mix.wav")), &mix, RATE)?;
                        write_wav(&out.join(format!("{tag}_1.wav")), x, RATE)?;
                        write_wav(&out.join(format!("{tag}_2.wav")), y, RATE)?;
                    }
                }
            }
        }
    }
    println!("\nmean SI-SNRi (both voices), by overlap and level of the second voice:");
    for r in [25, 50, 100] {
        for sir in ["0", "5"] {
            let s: Vec<f64> = sums.iter().filter(|x| x.2 == r && x.3 == sir).flat_map(|x| [x.0, x.1]).collect();
            if s.is_empty() {
                continue;
            }
            let mean = s.iter().sum::<f64>() / s.len() as f64;
            let mut sorted = s.clone();
            sorted.sort_by(f64::total_cmp);
            println!("r {r}% second −{sir} dB: mean {mean:.1} dB, median {:.1}, worst {:.1} ({} voices)", sorted[sorted.len() / 2], sorted[0], s.len());
        }
    }
    Ok(())
}

/// 60 s of two voices: turns of 2–5 s, every other change overlapping the turn before by 1–2 s.
fn conversation(a: &[f32], b: &[f32], secs: usize, seed: u64) -> (Vec<f32>, Vec<f32>) {
    let sr = RATE as usize;
    let len = secs * sr;
    let (mut ra, mut rb) = (vec![0f32; len], vec![0f32; len]);
    let mut s = seed;
    let mut rnd = move || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (s >> 33) as f64 / (1u64 << 31) as f64
    };
    let (mut at, mut pa, mut pb, mut who, mut n) = (0usize, 0usize, 0usize, 0, 0);
    while at < len {
        let turn = ((2.0 + 3.0 * rnd()) * sr as f64) as usize;
        let (src, dst, pos) = if who == 0 { (a, &mut ra, &mut pa) } else { (b, &mut rb, &mut pb) };
        for i in 0..turn {
            if let (Some(d), Some(v)) = (dst.get_mut(at + i), src.get(*pos + i)) {
                *d = *v;
            }
        }
        *pos += turn;
        let gap = if n % 2 == 1 { -((1.0 + rnd()) * sr as f64) } else { (0.2 + 0.4 * rnd()) * sr as f64 };
        at = (at as f64 + turn as f64 + gap).max(0.0) as usize;
        who = 1 - who;
        n += 1;
    }
    (ra, rb)
}

fn windows(net: &SepFormer, v: &[Voice]) -> Res<()> {
    println!("pair\twindow s\toverlap s\twindows\tswapped\tguessed\tSI-SNRi A\tSI-SNRi B\tseconds\tRTF");
    for (ia, ib) in pairs(v) {
        let (a, b) = (&v[ia], &v[ib]);
        let (ra, rb) = conversation(&at_level(&a.x8, 0.05), &at_level(&b.x8, 0.05), 60, ia as u64 * 31 + ib as u64);
        let mix: Vec<f32> = ra.iter().zip(&rb).map(|(x, y)| x + y).collect();
        let (ma, mb) = (si_snr(&mix, &ra), si_snr(&mix, &rb));
        for (w, o) in [(4.0, 1.0), (8.0, 2.0), (8.0, 4.0), (16.0, 4.0), (16.0, 8.0), (30.0, 6.0)] {
            let p = WindowParams { window: w, overlap: o };
            let t = Instant::now();
            let ([x, y], st) = separate::separate(net, &mix, &p, &mut |_| true)?;
            let secs = t.elapsed().as_secs_f64();
            let (ea, eb, _) = si_snr_pair([&x, &y], [&ra, &rb]);
            println!(
                "{}+{}\t{w}\t{o}\t{}\t{}\t{}\t{:.1}\t{:.1}\t{secs:.2}\t{:.3}",
                a.name,
                b.name,
                st.windows,
                st.swapped,
                st.uncertain,
                ea - ma,
                eb - mb,
                secs / 60.0
            );
        }
    }
    Ok(())
}

/// The default windows on 120 s of the first pair: the time and real-time factor.
fn speed(net: &SepFormer, v: &[Voice]) -> Res<()> {
    let Some((ia, ib)) = pairs(v).first().copied() else { return Ok(()) };
    let (a, b) = (&v[ia], &v[ib]);
    let (ra, rb) = conversation(&at_level(&a.x8, 0.05), &at_level(&b.x8, 0.05), 120, 5);
    let mix: Vec<f32> = ra.iter().zip(&rb).map(|(x, y)| x + y).collect();
    // once to warm up (kernels), then timed
    let warm = &mix[..mix.len().min(16 * RATE as usize)];
    separate::separate(net, warm, &WindowParams::default(), &mut |_| true)?;
    let t = Instant::now();
    let ([x, y], st) = separate::separate(net, &mix, &WindowParams::default(), &mut |_| true)?;
    let secs = t.elapsed().as_secs_f64();
    let (ea, eb, _) = si_snr_pair([&x, &y], [&ra, &rb]);
    let (ma, mb) = (si_snr(&mix, &ra), si_snr(&mix, &rb));
    println!(
        "{}+{} 120 s, {} windows: {secs:.2} s (real-time factor {:.3}), SI-SNRi {:.1} / {:.1} dB",
        a.name,
        b.name,
        st.windows,
        secs / 120.0,
        ea - ma,
        eb - mb
    );
    Ok(())
}

/// The part of `x` above `hz` (an STFT high-pass at `rate`).
fn above(x: &[f32], rate: u32, hz: f64) -> Vec<f32> {
    // the low band is what an 8 kHz round trip keeps; the rest is above
    let low = resample_sinc(&resample_sinc(x, rate, (2.0 * hz) as u32), (2.0 * hz) as u32, rate);
    x.iter().zip(low.iter().chain(std::iter::repeat(&0.0))).map(|(a, b)| a - b).collect()
}

fn band(net: &SepFormer, v: &[Voice]) -> Res<()> {
    println!("pair\tr\tmethod\tSI-SNR A\tSI-SNR B\tabove 4 kHz A\tabove 4 kHz B");
    let mut sums: std::collections::BTreeMap<String, (f64, f64, usize)> = Default::default();
    for (ia, ib) in pairs(v) {
        let (a, b) = (&v[ia], &v[ib]);
        if a.rate != b.rate {
            continue;
        }
        let rate = a.rate;
        let sr = rate as usize;
        let d = 6 * sr;
        for r in [0.5, 1.0] {
            let off = ((1.0 - r) * d as f64) as usize;
            let len = d + off;
            let mut ra = at_level(&cut(&a.full, 2 * sr, d), 0.05);
            ra.resize(len, 0.0);
            let mut rb = vec![0.0; off];
            rb.extend(at_level(&cut(&b.full, 3 * sr, d), 0.05));
            let mix: Vec<f32> = ra.iter().zip(&rb).map(|(x, y)| x + y).collect();
            let mix8 = resample_sinc(&mix, rate, RATE);
            let res = net.separate_windows(&[&mix8])?;
            let [x8, y8] = &res[0];
            let (ha, hb) = (above(&ra, rate, 4000.0), above(&rb, rate, 4000.0));
            for (name, band) in [("upsampled", Band::Upsampled), ("masks", Band::Masks), ("hybrid", Band::Hybrid)] {
                let [x, y] = separate::full_band(&mix, rate, [x8, y8], RATE, band);
                let (ea, eb, swapped) = si_snr_pair([&x, &y], [&ra, &rb]);
                let (xa, xb) = if swapped { (&y, &x) } else { (&x, &y) };
                let (hxa, hxb) = (above(xa, rate, 4000.0), above(xb, rate, 4000.0));
                let (sha, shb) = (si_snr(&hxa, &ha), si_snr(&hxb, &hb));
                println!("{}+{}\t{r}\t{name}\t{ea:.1}\t{eb:.1}\t{sha:.1}\t{shb:.1}", a.name, b.name);
                let e = sums.entry(name.to_string()).or_default();
                e.0 += ea + eb;
                e.1 += sha + shb;
                e.2 += 2;
            }
            let (ma, mb) = (si_snr(&mix, &ra), si_snr(&mix, &rb));
            println!("{}+{}\t{r}\tmixture\t{ma:.1}\t{mb:.1}", a.name, b.name);
        }
    }
    println!("\nmeans over the voices:");
    for (k, (s, h, n)) in sums {
        println!("{k}: SI-SNR {:.1} dB, above 4 kHz {:.1} dB", s / n.max(1) as f64, h / n.max(1) as f64);
    }
    Ok(())
}

/// Window by window on the first pair's conversation: the references' level in each window, and
/// each window's own outputs scored against them (both pairings).
fn debug(net: &SepFormer, v: &[Voice], w: f64) -> Res<()> {
    let Some((ia, ib)) = pairs(v).first().copied() else { return Ok(()) };
    let (a, b) = (&v[ia], &v[ib]);
    let (ra, rb) = conversation(&at_level(&a.x8, 0.05), &at_level(&b.x8, 0.05), 60, ia as u64 * 31 + ib as u64);
    let mix: Vec<f32> = ra.iter().zip(&rb).map(|(x, y)| x + y).collect();
    let p = WindowParams { window: w, overlap: w / 4.0 };
    let ([sx, sy], st) = separate::separate(net, &mix, &p, &mut |_| true)?;
    println!("stitched: {st:?}");
    let wins = separate::windows(mix.len(), RATE, &p);
    for r in &wins {
        let (wa, wb) = (&ra[r.clone()], &rb[r.clone()]);
        println!(
            "stitched {:.1}: 1:A {:.1} 2:B {:.1} 1:B {:.1} 2:A {:.1}",
            r.start as f64 / 8000.0,
            si_snr(&sx[r.clone()], wa),
            si_snr(&sy[r.clone()], wb),
            si_snr(&sx[r.clone()], wb),
            si_snr(&sy[r.clone()], wa)
        );
    }
    println!("window\tA dB\tB dB\tout1:A\tout2:B\tout1:B\tout2:A\tout1 dB\tout2 dB");
    let db = |x: &[f32]| 20.0 * f64::from(rms(x).max(1e-9)).log10();
    let mut prev: Option<(std::ops::Range<usize>, Vec<f32>, Vec<f32>)> = None;
    for r in wins.clone() {
        let res = net.separate_windows(&[&mix[r.clone()]])?;
        let [x, y] = &res[0];
        if let Some((pr, px, py)) = &prev {
            let ov = pr.end.saturating_sub(r.start);
            let o = r.start - pr.start;
            let d = |u: &[f32], v: &[f32]| -> f64 { u.iter().zip(v).map(|(p, q)| f64::from(p - q).powi(2)).sum() };
            let same = d(&x[..ov], &px[o..o + ov]) + d(&y[..ov], &py[o..o + ov]);
            let swap = d(&y[..ov], &px[o..o + ov]) + d(&x[..ov], &py[o..o + ov]);
            println!(
                "overlap at {:.1}: same {same:.1} swap {swap:.1}; levels new {:.0} {:.0} old {:.0} {:.0}",
                r.start as f64 / 8000.0,
                db(&x[..ov]),
                db(&y[..ov]),
                db(&px[o..o + ov]),
                db(&py[o..o + ov])
            );
        }
        prev = Some((r, x.clone(), y.clone()));
    }
    for r in wins {
        let res = net.separate_windows(&[&mix[r.clone()]])?;
        let [x, y] = &res[0];
        let (wa, wb) = (&ra[r.clone()], &rb[r.clone()]);
        println!(
            "{:.1}-{:.1}\t{:.0}\t{:.0}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.0}\t{:.0}",
            r.start as f64 / 8000.0,
            r.end as f64 / 8000.0,
            db(wa),
            db(wb),
            si_snr(x, wa),
            si_snr(y, wb),
            si_snr(x, wb),
            si_snr(y, wa),
            db(x),
            db(y)
        );
    }
    Ok(())
}

fn main() -> Res<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (Some(model), Some(vdir), Some(mode)) = (a.first(), a.get(1), a.get(2)) else {
        eprintln!("usage: separation_lab <model dir> <voices dir> <overlap|windows|band> [gpu|cpu]");
        std::process::exit(2);
    };
    let gpu = a.get(3).is_none_or(|d| d != "cpu");
    // the machine's GPU lock while the network runs there (other sessions take turns)
    let _lock = if gpu {
        Some(filmcraft_locks::acquire(filmcraft_locks::Resource::Gpu, "separation lab", std::time::Duration::from_secs(1800), &mut |e| {
            eprintln!("waiting: {e}")
        })?)
    } else {
        None
    };
    let t = Instant::now();
    let net = SepFormer::load(Path::new(model), gpu)?;
    eprintln!("loaded in {:.2} s on the {} (batch {})", t.elapsed().as_secs_f64(), if net.on_gpu() { "GPU" } else { "CPU" }, net.batch());
    let v = voices(Path::new(vdir))?;
    let out = Path::new(vdir).join("separated");
    std::fs::create_dir_all(&out)?;
    match mode.as_str() {
        "overlap" => overlap(&net, &v, &out)?,
        "windows" => windows(&net, &v)?,
        "band" => band(&net, &v)?,
        "speed" => speed(&net, &v)?,
        "debug" => debug(&net, &v, a.get(4).and_then(|s| s.parse().ok()).unwrap_or(4.0))?,
        m => return Err(format!("unknown mode {m}").into()),
    }
    Ok(())
}
