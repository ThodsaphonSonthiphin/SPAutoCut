//! The de-reverberation lab: dry speech put in image-method rooms (RT60 0.3, 0.6 and 0.9 s, one
//! microphone and a phone-like pair 14 cm apart, pink noise 25 dB down, −26 dBFS), then de-reverberated by
//! the spectral DeReverb effect, WPE, DeepFilterNet 3 and WPE then DeepFilterNet; measured
//! against the dry speech. The numbers in `crates/audio-dsp/README.md` ("De-reverberation (WPE)")
//! come from here.
//!
//! ```text
//! # every method on every room; writes 16 kHz mono WAVs of channel 1 for the recognisers
//! dereverb_lab run <models dir> <out dir> <name>=<dry.wav>…
//! # WPE settings, one at a time around the defaults (WPE alone, no model needed)
//! dereverb_lab grid <out dir> <name>=<dry.wav>…
//! # character error rates from `transcribe` output (`[cpu] <file> […]: <text>` lines)
//! dereverb_lab score <transcripts.txt> <name>=<script.txt>…
//! # WPE on a recording as it is (16 kHz mono copies of before and after, and the time taken)
//! dereverb_lab file <in.wav> <out dir>
//! ```
//!
//! Measures (each the mean over the microphones):
//! - **SI-SDR** against the dry speech through the direct path alone, and through the direct
//!   path and the reflections of the first 50 ms (what WPE's delay keeps);
//! - **tail/burst**: the energy where the dry speech is silent (50 dB under its loud frames)
//!   60–300 ms after it spoke, against the energy where it speaks, 20 ms frames;
//! - **C50 and DRR of the effective response**: the response from the dry speech to the output,
//!   estimated by Welch cross-spectra (2.7 s Hann frames, half overlapping), then its clarity
//!   (the first 50 ms after its peak against the next second) and direct-to-reverberant ratio
//!   (±2.5 ms around the peak against the rest of that span).

use std::path::{Path, PathBuf};
use std::time::Instant;

use filmcraft_audio_dsp::AudioEffect;
use filmcraft_audio_dsp::effects::voice::{VoiceModel, process_offline};
use filmcraft_audio_dsp::room::{Room, convolve};
use filmcraft_audio_dsp::wpe::{WpeParams, dereverberate};

const RATE: u32 = 48_000;
const RT60S: [f64; 3] = [0.3, 0.6, 0.9];
const SNR_DB: f64 = 25.0;
/// The reverberant speech's level, dBFS RMS.
const LEVEL_DBFS: f64 = -26.0;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("grid") => grid(&args[1..]),
        Some("score") => score(&args[1..]),
        Some("file") => file(&args[1..]),
        Some("probe") => probe(&args[1..]),
        Some("resplit") => resplit(&args[1..]),
        _ => Err("usage: dereverb_lab run|grid|score|file … (see the source)".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

// ------------------------------------------------------------------------------ WAV in and out

fn read_wav(path: &Path) -> Result<(Vec<Vec<f32>>, u32), String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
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
            if fmt == 0xFFFE && body.len() >= 26 {
                fmt = u16::from_le_bytes([body[24], body[25]]);
            }
        }
        if id == b"data" {
            let x: Vec<f32> = match (fmt, bits) {
                (3, 32) => body.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect(),
                (1, 16) => body.as_chunks::<2>().0.iter().map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0).collect(),
                (1, 24) => body.as_chunks::<3>().0.iter().map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0).collect(),
                _ => return Err(format!("{}: 16/24-bit or float WAV only", path.display())),
            };
            let ch = ch as usize;
            let planar = (0..ch).map(|c| x.iter().skip(c).step_by(ch).copied().collect()).collect();
            return Ok((planar, rate));
        }
        i += 8 + n + (n & 1);
    }
    Err(format!("{}: no data", path.display()))
}

fn write_wav(path: &Path, x: &[f32], rate: u32) -> Result<(), String> {
    let data = (x.len() * 4) as u32;
    let mut w = Vec::with_capacity(44 + x.len() * 4);
    for part in [&b"RIFF"[..], &(36 + data).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &3u16.to_le_bytes(), &1u16.to_le_bytes()] {
        w.extend_from_slice(part);
    }
    for part in [&rate.to_le_bytes()[..], &(rate * 4).to_le_bytes(), &4u16.to_le_bytes(), &32u16.to_le_bytes(), b"data", &data.to_le_bytes()] {
        w.extend_from_slice(part);
    }
    for v in x {
        w.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, w).map_err(|e| format!("{}: {e}", path.display()))
}

fn mono_at(path: &Path, rate: u32) -> Result<Vec<f32>, String> {
    let (ch, r) = read_wav(path)?;
    let n = ch.iter().map(Vec::len).min().unwrap_or(0);
    let mono: Vec<f32> = (0..n).map(|i| ch.iter().map(|c| c[i]).sum::<f32>() / ch.len().max(1) as f32).collect();
    Ok(if r == rate { mono } else { filmcraft_audio_dsp::resample::resample_sinc(&mono, r, rate) })
}

fn named(args: &[String]) -> Result<Vec<(String, PathBuf)>, String> {
    args.iter().map(|a| a.split_once('=').map(|(n, p)| (n.to_string(), PathBuf::from(p))).ok_or_else(|| format!("{a}: want <name>=<file>"))).collect()
}

// ------------------------------------------------------------------------------------ the rooms

struct Condition {
    rt60: f64,
    mics: usize,
    wet: Vec<Vec<f32>>,
    direct: Vec<Vec<f32>>,
    early: Vec<Vec<f32>>,
    /// The response's true C50 and DRR (first microphone).
    c50: f64,
    /// The reverberant input's scores (filled once).
    base: Option<Scores>,
    drr: f64,
    measured_rt60: f64,
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 / 16_777_216.0) * 2.0 - 1.0
    }
}

/// Pink noise (Kellet's economy filter on white noise), unit RMS.
fn pink(n: usize, seed: u64) -> Vec<f32> {
    let mut rng = Rng(seed | 1);
    let (mut b0, mut b1, mut b2) = (0f32, 0f32, 0f32);
    let mut v: Vec<f32> = (0..n)
        .map(|_| {
            let w = rng.next();
            b0 = 0.99765 * b0 + w * 0.099_046;
            b1 = 0.963 * b1 + w * 0.296_516_4;
            b2 = 0.57 * b2 + w * 1.052_691_3;
            b0 + b1 + b2 + w * 0.1848
        })
        .collect();
    let rms = (v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / n.max(1) as f64).sqrt() as f32;
    v.iter_mut().for_each(|x| *x /= rms.max(1e-9));
    v
}

fn power(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len().max(1) as f64
}

fn conditions(dry: &[f32]) -> Result<Vec<Condition>, String> {
    let mut out = Vec::new();
    for rt60 in RT60S {
        for mics in [1usize, 2] {
            let (mut wet, mut direct, mut early) = (Vec::new(), Vec::new(), Vec::new());
            let (mut c50, mut drr, mut measured) = (0.0, 0.0, 0.0);
            for m in 0..mics {
                let room = Room { size: [6.0, 4.5, 3.0], source: [2.0, 2.2, 1.5], mic: [3.4 + 0.14 * m as f64, 2.6, 1.4], rt60 };
                let rir = room.impulse_response(RATE, rt60 * 1.3).ok_or("room")?;
                if m == 0 {
                    c50 = filmcraft_audio_dsp::room::c50_db(&rir.samples, rir.direct_at, RATE);
                    drr = filmcraft_audio_dsp::room::drr_db(&rir.samples, rir.direct_at, RATE);
                    measured = filmcraft_audio_dsp::room::schroeder_rt60(&rir.samples, RATE).unwrap_or(f64::NAN);
                }
                let cut = (rir.direct_at + 0.05 * f64::from(RATE)) as usize;
                let early_h: Vec<f32> = rir.samples.iter().enumerate().map(|(i, v)| if i < cut { *v } else { 0.0 }).collect();
                let len = dry.len();
                let fit = |mut v: Vec<f32>| {
                    v.resize(len, 0.0);
                    v
                };
                let mut w = fit(convolve(dry, &rir.samples));
                let noise = pink(len, 1000 + m as u64 + (rt60 * 10.0) as u64);
                let g = (power(&w) / 10f64.powf(SNR_DB / 10.0)).sqrt() as f32;
                w.iter_mut().zip(&noise).for_each(|(s, n)| *s += g * n);
                wet.push(w);
                direct.push(fit(convolve(dry, &rir.direct)));
                early.push(fit(convolve(dry, &early_h)));
            }
            // at a phone's level: −26 dBFS RMS on the first microphone (a room's 1/(4πr) leaves the
            // raw sum ~25 dB under the dry speech, where DeepFilterNet 3 hears only silence)
            let g = (10f64.powf(LEVEL_DBFS / 20.0) / power(&wet[0]).max(1e-30).sqrt()) as f32;
            wet.iter_mut().for_each(|w| w.iter_mut().for_each(|v| *v *= g));
            out.push(Condition { rt60, mics, wet, direct, early, c50, drr, measured_rt60: measured, base: None });
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------- the measures

fn si_sdr(est: &[f32], reference: &[f32]) -> f64 {
    let n = est.len().min(reference.len());
    let (mut dot, mut rr) = (0.0f64, 0.0f64);
    for i in 0..n {
        dot += f64::from(est[i]) * f64::from(reference[i]);
        rr += f64::from(reference[i]).powi(2);
    }
    let a = dot / rr.max(1e-30);
    let (mut s, mut e) = (0.0f64, 0.0f64);
    for i in 0..n {
        let t = a * f64::from(reference[i]);
        s += t * t;
        e += (f64::from(est[i]) - t).powi(2);
    }
    10.0 * (s.max(1e-30) / e.max(1e-30)).log10()
}

/// Tail-to-burst energy ratio (dB), frames from the direct-path reference.
fn tail_to_burst(out: &[f32], reference: &[f32]) -> f64 {
    let f = (RATE / 50) as usize;
    let frames = out.len().min(reference.len()) / f;
    let e = |v: &[f32], k: usize| v[k * f..(k + 1) * f].iter().map(|x| f64::from(*x).powi(2)).sum::<f64>();
    let re: Vec<f64> = (0..frames).map(|k| e(reference, k)).collect();
    let mut sorted = re.clone();
    sorted.sort_by(f64::total_cmp);
    let loud = sorted.get(sorted.len() * 95 / 100).copied().unwrap_or(0.0);
    let (mut tail, mut nt, mut burst, mut nb) = (0.0f64, 0usize, 0.0f64, 0usize);
    let mut since = usize::MAX;
    for k in 0..frames {
        if re[k] >= loud * 10f64.powf(-2.5) {
            burst += e(out, k);
            nb += 1;
            since = 0;
        } else {
            since = since.saturating_add(1);
            // 60–300 ms after the speech: the late tail (what WPE's delay leaves out is earlier)
            if re[k] < loud * 1e-5 && (3..=15).contains(&since) {
                tail += e(out, k);
                nt += 1;
            }
        }
    }
    10.0 * ((tail / nt.max(1) as f64).max(1e-30) / (burst / nb.max(1) as f64).max(1e-30)).log10()
}

/// The response from `x` to `y` by Welch cross-spectra; (C50, DRR) of it.
fn effective_response(x: &[f32], y: &[f32]) -> (f64, f64) {
    let n = 1usize << 17;
    let hop = n / 2;
    let fft = filmcraft_audio_dsp::fft::Fft::new(n);
    let win: Vec<f32> = (0..n).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32).collect();
    let len = x.len().min(y.len());
    let mut sxy = vec![[0f64; 2]; n];
    let mut sxx = vec![0f64; n];
    let (mut xr, mut xi, mut yr, mut yi) = (vec![0f32; n], vec![0f32; n], vec![0f32; n], vec![0f32; n]);
    let mut at = 0;
    while at + n <= len.max(n) {
        for i in 0..n {
            xr[i] = x.get(at + i).copied().unwrap_or(0.0) * win[i];
            yr[i] = y.get(at + i).copied().unwrap_or(0.0) * win[i];
        }
        xi.fill(0.0);
        yi.fill(0.0);
        fft.forward(&mut xr, &mut xi);
        fft.forward(&mut yr, &mut yi);
        for k in 0..n {
            let (a, b, c, d) = (f64::from(yr[k]), f64::from(yi[k]), f64::from(xr[k]), f64::from(xi[k]));
            sxy[k][0] += a * c + b * d;
            sxy[k][1] += b * c - a * d;
            sxx[k] += c * c + d * d;
        }
        at += hop;
        if at + n > len {
            break;
        }
    }
    let floor = sxx.iter().sum::<f64>() / n as f64 * 1e-6;
    for k in 0..n {
        let d = sxx[k].max(floor);
        xr[k] = (sxy[k][0] / d) as f32;
        xi[k] = (sxy[k][1] / d) as f32;
    }
    fft.inverse(&mut xr, &mut xi);
    let h: Vec<f64> = xr.iter().map(|v| f64::from(*v) / n as f64).collect();
    // the peak within the first 100 ms (the direct sound)
    let search = (0.1 * f64::from(RATE)) as usize;
    let peak = (0..search).max_by(|a, b| h[*a].abs().total_cmp(&h[*b].abs())).unwrap_or(0);
    let ms = |m: f64| (m * f64::from(RATE) / 1000.0) as usize;
    let e = |a: usize, b: usize| h[a.min(n)..b.min(n)].iter().map(|v| v * v).sum::<f64>();
    let start = peak.saturating_sub(ms(2.5));
    let early = e(start, peak + ms(50.0));
    let late = e(peak + ms(50.0), peak + ms(1050.0));
    let direct = e(start, peak + ms(2.5));
    let rest = e(peak + ms(2.5), peak + ms(1050.0));
    (10.0 * (early / late.max(1e-30)).log10(), 10.0 * (direct / rest.max(1e-30)).log10())
}

#[derive(Default, Clone, Copy)]
struct Scores {
    direct: f64,
    early: f64,
    tail: f64,
    c50: f64,
    drr: f64,
}

fn scores(out: &[Vec<f32>], c: &Condition, dry: &[f32]) -> Scores {
    let k = out.len().max(1) as f64;
    let mut s = Scores::default();
    for (m, o) in out.iter().enumerate() {
        s.direct += si_sdr(o, &c.direct[m]) / k;
        s.early += si_sdr(o, &c.early[m]) / k;
        s.tail += tail_to_burst(o, &c.direct[m]) / k;
        let (c50, drr) = effective_response(dry, o);
        s.c50 += c50 / k;
        s.drr += drr / k;
    }
    s
}

// ------------------------------------------------------------------------------------ methods

fn spectral(x: &[Vec<f32>], amount: f32, rt60: f32) -> Vec<Vec<f32>> {
    let mut fx = filmcraft_audio_dsp::effects::DeReverb::new(RATE as f32, x.len());
    fx.set_param("amount", amount);
    fx.set_param("rt60", rt60);
    fx.reset();
    let mut y = x.to_vec();
    process_offline(&mut fx, &mut y);
    y
}

/// DeepFilterNet 3 on each channel alone (the effect runs a pair from their mean spectrum).
fn isolate_each(x: &[Vec<f32>], model: &std::sync::Arc<dyn VoiceModel>) -> Vec<Vec<f32>> {
    x.iter().flat_map(|c| isolate(std::slice::from_ref(c), model)).collect()
}

fn isolate(x: &[Vec<f32>], model: &std::sync::Arc<dyn VoiceModel>) -> Vec<Vec<f32>> {
    let mut fx = filmcraft_audio_dsp::effects::VoiceIsolation::with_model(RATE as f32, x.len(), Some(model.clone()));
    fx.set_param("intensity", 80.0);
    fx.reset();
    let mut y = x.to_vec();
    process_offline(&mut fx, &mut y);
    y
}

fn wpe(x: &[Vec<f32>], p: &WpeParams) -> Result<Vec<Vec<f32>>, String> {
    let refs: Vec<&[f32]> = x.iter().map(Vec::as_slice).collect();
    dereverberate(&refs, RATE, p).map_err(|e| e.to_string())
}

fn to16k(x: &[f32]) -> Vec<f32> {
    filmcraft_audio_dsp::resample::resample_sinc(x, RATE, 16_000)
}

/// Where to cut speech for the recognisers (they stop early on long clips): at the middles of
/// the dry speech's pauses (at least 150 ms of 30 ms frames 30 dB under its loudest), the first
/// pause after each piece reaches 5 s; samples at `rate`.
fn cuts_at(dry: &[f32], rate: u32) -> Vec<usize> {
    let f = (rate as usize) * 3 / 100;
    let e: Vec<f64> = dry.chunks(f).map(|c| c.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>()).collect();
    let loud = e.iter().copied().fold(0.0, f64::max);
    let mut out = Vec::new();
    let (mut run, mut last) = (0usize, 0usize);
    for (k, v) in e.iter().enumerate() {
        if *v < loud * 1e-3 {
            run += 1;
        } else {
            let at = (k - run / 2) * f;
            if run >= 5 && k > run && at >= last + 5 * rate as usize {
                out.push(at);
                last = at;
            }
            run = 0;
        }
    }
    out
}

fn cuts(dry: &[f32]) -> Vec<usize> {
    cuts_at(dry, RATE)
}

/// `resplit <run dir> <name>`: the whole 16 kHz files `<name>-*.00.wav` of a run that made one
/// piece each, cut again at the pauses of `<name>-dry.00.wav` (into `<name>-….NN.wav`).
fn resplit(args: &[String]) -> Result<(), String> {
    let (Some(dir), Some(name)) = (args.first(), args.get(1)) else { return Err("resplit <run dir> <name>".into()) };
    let dir = PathBuf::from(dir);
    let (dry, rate) = read_wav(&dir.join(format!("{name}-dry.00.wav")))?;
    let at = cuts_at(dry.first().map_or(&[][..], Vec::as_slice), rate);
    let mut n = 0;
    for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let Some(file) = path.file_name().and_then(|f| f.to_str()).map(str::to_string) else { continue };
        let Some(stem) = file.strip_suffix(".00.wav").filter(|s| s.starts_with(&format!("{name}-"))) else { continue };
        let (x, r) = read_wav(&path)?;
        let x = x.into_iter().next().unwrap_or_default();
        let mut bounds = vec![0usize];
        bounds.extend(at.iter().copied().filter(|c| *c > 0 && *c < x.len()));
        bounds.push(x.len());
        for (k, w) in bounds.windows(2).enumerate() {
            write_wav(&dir.join(format!("{stem}.{k:02}.wav")), &x[w[0]..w[1]], r)?;
        }
        n += 1;
    }
    println!("{n} files cut into {} pieces each", at.len() + 1);
    Ok(())
}

/// `x` (48 kHz) at 16 kHz in pieces cut at `at`: `<stem>.00.wav`, `<stem>.01.wav`…
fn write_pieces(dir: &Path, stem: &str, x: &[f32], at: &[usize]) -> Result<(), String> {
    let mut bounds = vec![0usize];
    bounds.extend(at.iter().copied().filter(|c| *c > 0 && *c < x.len()));
    bounds.push(x.len());
    for (k, w) in bounds.windows(2).enumerate() {
        write_wav(&dir.join(format!("{stem}.{k:02}.wav")), &to16k(&x[w[0]..w[1]]), 16_000)?;
    }
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    let (Some(models), Some(out)) = (args.first(), args.get(1)) else { return Err("run <models dir> <out dir> <name>=<dry.wav>…".into()) };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let model: std::sync::Arc<dyn VoiceModel> = std::sync::Arc::new(filmcraft_voice::load(Path::new(models)).map_err(|e| e.to_string())?);
    let p = WpeParams::for_rate(RATE);
    let mut report = String::from("speech\tRT60\tmics\tmethod\tSI-SDR direct\tSI-SDR early\ttail/burst\tC50 eff\tDRR eff\tseconds\n");
    for (name, path) in named(&args[2..])? {
        let dry = mono_at(&path, RATE)?;
        let secs = dry.len() as f64 / f64::from(RATE);
        let at = cuts(&dry);
        write_pieces(&out, &format!("{name}-dry"), &dry, &at)?;
        for c in conditions(&dry)? {
            println!(
                "{name}: RT60 {} s (measured {:.2} s), {} mic(s), C50 {:.1} dB, DRR {:.1} dB, {secs:.0} s of speech",
                c.rt60, c.measured_rt60, c.mics, c.c50, c.drr
            );
            let t = |f: &mut dyn FnMut() -> Result<Vec<Vec<f32>>, String>| -> Result<(Vec<Vec<f32>>, f64), String> {
                let t0 = Instant::now();
                let y = f()?;
                Ok((y, t0.elapsed().as_secs_f64()))
            };
            let mut methods: Vec<(&str, Vec<Vec<f32>>, f64)> = vec![("reverberant", c.wet.clone(), 0.0)];
            let (y, s) = t(&mut || Ok(spectral(&c.wet, 50.0, 0.8)))?;
            methods.push(("spectral (default 50 %)", y, s));
            let (y, s) = t(&mut || Ok(spectral(&c.wet, 100.0, c.rt60 as f32)))?;
            methods.push(("spectral (100 %, RT60 given)", y, s));
            let (y, s) = t(&mut || wpe(&c.wet, &p))?;
            let w = y.clone();
            methods.push(("WPE", y, s));
            let (y, s) = t(&mut || Ok(isolate(&c.wet, &model)))?;
            methods.push(("DeepFilterNet 3", y, s));
            let (y, s2) = t(&mut || Ok(isolate(&w, &model)))?;
            let ws = methods.iter().find(|m| m.0 == "WPE").map_or(0.0, |m| m.2);
            methods.push(("WPE then DeepFilterNet 3", y, ws + s2));
            if c.mics > 1 {
                let (y, s) = t(&mut || Ok(isolate_each(&c.wet, &model)))?;
                methods.push(("DeepFilterNet 3 (each channel)", y, s));
                let (y, s2) = t(&mut || Ok(isolate_each(&w, &model)))?;
                methods.push(("WPE then DeepFilterNet 3 (each channel)", y, ws + s2));
            }
            for (m, y, s) in &methods {
                let sc = scores(y, &c, &dry);
                println!(
                    "  {m:<30} SI-SDR {:6.2} / {:6.2} dB  tail/burst {:6.1} dB  C50 {:5.1} dB  DRR {:5.1} dB  {:.2} s",
                    sc.direct, sc.early, sc.tail, sc.c50, sc.drr, s
                );
                report.push_str(&format!(
                    "{name}\t{}\t{}\t{m}\t{:.2}\t{:.2}\t{:.1}\t{:.1}\t{:.1}\t{:.3}\n",
                    c.rt60, c.mics, sc.direct, sc.early, sc.tail, sc.c50, sc.drr, s
                ));
                let slug: String = m.chars().map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_lowercase() } else { '_' }).collect();
                write_pieces(&out, &format!("{name}-rt{:02}-{}ch-{slug}", (c.rt60 * 10.0).round() as u32, c.mics), &y[0], &at)?;
            }
        }
    }
    std::fs::write(out.join("report.tsv"), report).map_err(|e| e.to_string())?;
    Ok(())
}

fn grid(args: &[String]) -> Result<(), String> {
    let Some(out) = args.first() else { return Err("grid <out dir> <name>=<dry.wav>…".into()) };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let base = WpeParams::for_rate(RATE);
    let mut variants: Vec<(String, WpeParams)> = vec![("default".into(), base)];
    let mut add = |label: String, f: &dyn Fn(&mut WpeParams)| {
        let mut p = base;
        f(&mut p);
        variants.push((label, p));
    };
    for frame in [512usize, 2048] {
        add(format!("frame {frame}"), &|p| {
            p.frame = frame;
            p.hop = frame / 4;
        });
    }
    add("hop frame/2".into(), &|p| p.hop = p.frame / 2);
    for taps in [5usize, 16, 24, 32] {
        add(format!("taps {taps}"), &|p| p.taps = taps);
    }
    for delay in [1usize, 2, 4, 6] {
        add(format!("delay {delay}"), &|p| p.delay = delay);
    }
    for it in [1usize, 2, 5] {
        add(format!("iterations {it}"), &|p| p.iterations = it);
    }
    for ctx in [0usize, 1, 2, 4] {
        add(format!("context {ctx}"), &|p| p.context = ctx);
    }
    for floor in [1e-6f32, 1e-2] {
        add(format!("floor {floor:e}"), &|p| p.floor = floor);
    }
    for block in [10.0f64, 60.0] {
        add(format!("block {block} s"), &|p| p.block_seconds = block);
    }
    // `<name>=<dry.wav>` arguments, then optional settings to try instead of the list above:
    // `frame=2048,hop=512,taps=20,delay=2,context=1,iterations=3,floor=1e-4,block=30`
    let (files, specs): (Vec<String>, Vec<String>) = args[1..].iter().cloned().partition(|a| a.contains(".wav"));
    if !specs.is_empty() {
        variants.clear();
        for spec in &specs {
            let mut p = base;
            for kv in spec.split(',') {
                let (k, v) = kv.split_once('=').ok_or_else(|| format!("{kv}: want key=value"))?;
                let n = |v: &str| v.parse::<f64>().map_err(|e| format!("{kv}: {e}"));
                match k {
                    "frame" => p.frame = n(v)? as usize,
                    "hop" => p.hop = n(v)? as usize,
                    "taps" => p.taps = n(v)? as usize,
                    "delay" => p.delay = n(v)? as usize,
                    "context" => p.context = n(v)? as usize,
                    "iterations" => p.iterations = n(v)? as usize,
                    "floor" => p.floor = n(v)? as f32,
                    "block" => p.block_seconds = n(v)?,
                    _ => return Err(format!("{k}: unknown setting")),
                }
            }
            variants.push((spec.clone(), p));
        }
    }
    let speech: Vec<(String, Vec<f32>)> = named(&files)?.into_iter().map(|(n, p)| mono_at(&p, RATE).map(|x| (n, x))).collect::<Result<_, _>>()?;
    let mut conds: Vec<(String, Vec<f32>, Vec<Condition>)> = speech.into_iter().map(|(n, x)| conditions(&x).map(|c| (n, x, c))).collect::<Result<_, _>>()?;
    for (_, dry, cs) in &mut conds {
        for c in cs.iter_mut() {
            c.base = Some(scores(&c.wet, c, dry));
        }
    }
    let mut report = String::from("variant\tRT60\tmics\tSI-SDR direct\tSI-SDR early\ttail/burst\tC50 eff\tgain direct\tgain early\tgain tail\treal time\n");
    for (label, p) in &variants {
        for rt60 in RT60S {
            for mics in [1usize, 2] {
                let (mut acc, mut gain, mut secs, mut audio, mut k) = (Scores::default(), Scores::default(), 0.0, 0.0, 0.0);
                for (_, dry, cs) in &conds {
                    let Some(c) = cs.iter().find(|c| c.rt60 == rt60 && c.mics == mics) else { continue };
                    let t0 = Instant::now();
                    let y = wpe(&c.wet, p)?;
                    secs += t0.elapsed().as_secs_f64();
                    audio += dry.len() as f64 / f64::from(RATE);
                    let s = scores(&y, c, dry);
                    let b = c.base.unwrap_or_else(|| scores(&c.wet, c, dry));
                    acc.direct += s.direct;
                    acc.early += s.early;
                    acc.tail += s.tail;
                    acc.c50 += s.c50;
                    gain.direct += s.direct - b.direct;
                    gain.early += s.early - b.early;
                    gain.tail += s.tail - b.tail;
                    k += 1.0;
                }
                let k = f64::max(k, 1.0);
                let line = format!(
                    "{label}\t{rt60}\t{mics}\t{:.2}\t{:.2}\t{:.1}\t{:.1}\t{:+.2}\t{:+.2}\t{:+.1}\t{:.0}×",
                    acc.direct / k,
                    acc.early / k,
                    acc.tail / k,
                    acc.c50 / k,
                    gain.direct / k,
                    gain.early / k,
                    gain.tail / k,
                    audio / secs.max(1e-9)
                );
                println!("{line}");
                report.push_str(&line);
                report.push('\n');
            }
        }
    }
    std::fs::write(out.join("grid.tsv"), report).map_err(|e| e.to_string())?;
    Ok(())
}

/// Lower case, letters and digits of any script, single spaces.
fn normalise(s: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut space = true;
    for ch in s.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() || ('\u{0D00}'..='\u{0D7F}').contains(&ch) {
            out.push(ch);
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    while out.last() == Some(&' ') {
        out.pop();
    }
    out
}

fn edit_distance(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn score(args: &[String]) -> Result<(), String> {
    let Some(log) = args.first() else { return Err("score <transcripts.txt> <name>=<script.txt>…".into()) };
    let text = std::fs::read_to_string(log).map_err(|e| e.to_string())?;
    let scripts: Vec<(String, Vec<char>)> = named(&args[1..])?
        .into_iter()
        .map(|(n, p)| std::fs::read_to_string(&p).map(|s| (n, normalise(&s))).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    // [cpu] /path/to/en-rt06-1ch-wpe.03.wav [en 1.23s]: text — pieces joined in order
    let mut pieces: std::collections::BTreeMap<String, Vec<(String, String)>> = std::collections::BTreeMap::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix('[').and_then(|l| l.split_once("] ")).map(|(_, r)| r) else { continue };
        let Some((path, hyp)) = rest.split_once(" [") else { continue };
        let Some((_, hyp)) = hyp.split_once("]: ") else { continue };
        let file = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let (stem, piece) = file.rsplit_once('.').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).unwrap_or((file, "00"));
        pieces.entry(stem.to_string()).or_default().push((piece.to_string(), hyp.to_string()));
    }
    for (stem, mut hyps) in pieces {
        let Some((name, script)) = scripts.iter().find(|(n, _)| stem.starts_with(&format!("{n}-"))) else { continue };
        hyps.sort();
        let joined: Vec<String> = hyps.into_iter().map(|(_, h)| h).collect();
        let h = normalise(&joined.join(" "));
        let cer = edit_distance(script, &h) as f64 / script.len().max(1) as f64;
        println!("{name}\t{}\t{:.3}", &stem[name.len() + 1..], cer);
    }
    Ok(())
}

fn file(args: &[String]) -> Result<(), String> {
    let (Some(input), Some(out)) = (args.first(), args.get(1)) else { return Err("file <in.wav> <out dir>".into()) };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let (ch, rate) = read_wav(Path::new(input))?;
    let x: Vec<Vec<f32>> = ch.iter().map(|c| if rate == RATE { c.clone() } else { filmcraft_audio_dsp::resample::resample_sinc(c, rate, RATE) }).collect();
    let secs = x.first().map_or(0, Vec::len) as f64 / f64::from(RATE);
    let p = WpeParams::for_rate(RATE);
    let t0 = Instant::now();
    let y = wpe(&x, &p)?;
    let s = t0.elapsed().as_secs_f64();
    let stem = Path::new(input).file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
    write_wav(&out.join(format!("{stem}-before.wav")), &to16k(&x[0]), 16_000)?;
    write_wav(&out.join(format!("{stem}-wpe.wav")), &to16k(&y[0]), 16_000)?;
    let removed = 10.0 * (power(&x[0]) / power(&y[0]).max(1e-30)).log10();
    println!("{stem}: {} channel(s), {secs:.1} s in {s:.2} s ({:.0}× real time); {removed:.1} dB of energy removed", x.len(), secs / s.max(1e-9));
    Ok(())
}

/// DeepFilterNet 3 after WPE on one channel, every way round (a probe for a lab finding).
fn probe(args: &[String]) -> Result<(), String> {
    let (Some(models), Some(wav)) = (args.first(), args.get(1)) else { return Err("probe <models dir> <dry.wav>".into()) };
    let model: std::sync::Arc<dyn VoiceModel> = std::sync::Arc::new(filmcraft_voice::load(Path::new(models)).map_err(|e| e.to_string())?);
    let dry = mono_at(Path::new(wav), RATE)?;
    let cs = conditions(&dry)?;
    let Some(c) = cs.iter().find(|c| c.rt60 == 0.6 && c.mics == 2) else { return Err("no condition".into()) };
    let p = WpeParams::for_rate(RATE);
    let stereo = wpe(&c.wet, &p)?;
    let mono = wpe(&c.wet[..1], &p)?;
    let rms = |x: &[f32]| 10.0 * power(x).max(1e-30).log10();
    let show = |name: &str, x: &[f32]| {
        let y = isolate(&[x.to_vec()], &model);
        println!(
            "{name:<28} in {:6.1} dB  out {:6.1} dB  SI-SDR in {:6.2} out {:6.2}",
            rms(x),
            rms(&y[0]),
            si_sdr(x, &c.direct[0]),
            si_sdr(&y[0], &c.direct[0])
        );
    };
    show("wet", &c.wet[0]);
    show("WPE mono", &mono[0]);
    show("WPE stereo, channel 1", &stereo[0]);
    let scaled: Vec<f32> = stereo[0].iter().map(|v| v * 1.5).collect();
    show("WPE stereo ×1.5", &scaled);
    let half: Vec<f32> = c.wet[0].iter().map(|v| v * 0.6).collect();
    show("wet ×0.6", &half);
    let avg: Vec<f32> = stereo[0].iter().zip(&mono[0]).map(|(a, b)| 0.5 * (a + b)).collect();
    show("WPE stereo/mono mean", &avg);
    Ok(())
}
