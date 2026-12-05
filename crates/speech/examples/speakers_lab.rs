//! The keep-speakers lab: two voices dealt into turns, some of them overlapping, then one kept
//! and the other silenced by [`filmcraft_speech::keep`] — as `audio.keepSpeakers` does — and
//! measured against the separate voices. The numbers in the crate README ("Keeping speakers")
//! come from here.
//!
//! ```text
//! cargo run -p filmcraft-speech --features whisper,separation --release --example speakers_lab -- \
//!     <models dir> <out dir> <a.wav> <b.wav> [overlap share 0..1 = 0.3] [seed]
//! ```
//!
//! Built with `separation` and with SepFormer in `<models dir>`, it also keeps each voice through
//! the overlaps by separating them ([`keep::separate_overlaps`], [`keep::kept_signal`]): with the
//! overlaps the finder reports, and with the true ones (what a perfect finder would give).
//!
//! Each voice (mono WAV, any rate) is cut into utterances at its pauses (energy); turns
//! alternate A, B, A… with 0.2–0.6 s between, and a share of the changes overlap the previous
//! turn by 0.5–1.5 s. With ECAPA (when downloaded) and with the cepstral stand-in, it reports
//! the labelling error rate, the overlap finder's precision and recall (10 ms frames), and for
//! keeping the main speaker and keeping each one: the kept voice's SI-SDR before and after, how
//! much of it is lost and how much of the other is left (dB). Writes the mix and each result.

use std::path::{Path, PathBuf};

use filmcraft_speech::keep::{self, Analysis, MfccEmbedder, OverlapParams};
use filmcraft_speech::speakers::{self, Embedder, Turn};
use filmcraft_speech::{SAMPLE_RATE, silero};

const SR: usize = SAMPLE_RATE as usize;

fn read_wav(path: &str) -> Result<(Vec<f32>, u32), String> {
    let b = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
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
                _ => return Err(format!("{path}: 16-bit or float WAV only")),
            };
            let ch = ch as usize;
            return Ok((x.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect(), rate));
        }
        i += 8 + n + (n & 1);
    }
    Err(format!("{path}: no data"))
}

fn to_16k(x: &[f32], rate: u32) -> Vec<f32> {
    if rate == SAMPLE_RATE {
        return x.to_vec();
    }
    let ratio = f64::from(SAMPLE_RATE) / f64::from(rate);
    let cutoff = ratio.min(1.0) * 0.95;
    let n = (x.len() as f64 * ratio) as usize;
    let taps = 24isize;
    (0..n)
        .map(|j| {
            let t = j as f64 / ratio;
            let c = t.floor() as isize;
            let mut acc = 0.0;
            for k in c - taps..=c + taps {
                let Some(v) = usize::try_from(k).ok().and_then(|k| x.get(k)) else { continue };
                let d = t - k as f64;
                let sinc = if d.abs() < 1e-9 { cutoff } else { (std::f64::consts::PI * d * cutoff).sin() / (std::f64::consts::PI * d) };
                let w = 0.5 + 0.5 * (std::f64::consts::PI * d / (taps as f64 + 1.0)).cos();
                acc += f64::from(*v) * sinc * w;
            }
            acc as f32
        })
        .collect()
}

fn write_wav(path: &Path, x: &[f32]) -> std::io::Result<()> {
    let data = (x.len() * 4) as u32;
    let mut w = Vec::with_capacity(44 + x.len() * 4);
    for part in [&b"RIFF"[..], &(36 + data).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &3u16.to_le_bytes(), &1u16.to_le_bytes()] {
        w.extend_from_slice(part);
    }
    for part in [&SAMPLE_RATE.to_le_bytes()[..], &(SAMPLE_RATE * 4).to_le_bytes(), &4u16.to_le_bytes(), &32u16.to_le_bytes(), b"data", &data.to_le_bytes()] {
        w.extend_from_slice(part);
    }
    for v in x {
        w.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, w)
}

/// Utterances: runs of 30 ms frames above −40 dB of the loudest, pauses of 0.25 s split them.
fn utterances(x: &[f32]) -> Vec<Vec<f32>> {
    let f = SR * 3 / 100;
    let e: Vec<f32> = x.chunks(f).map(|c| c.iter().map(|v| v * v).sum::<f32>() / c.len().max(1) as f32).collect();
    let loud = e.iter().copied().fold(0.0, f32::max);
    let on: Vec<bool> = e.iter().map(|v| *v > loud * 1e-4).collect();
    let mut out = Vec::new();
    let (mut start, mut quiet) = (None::<usize>, 0usize);
    for (k, a) in on.iter().enumerate() {
        match (start, a) {
            (None, true) => {
                start = Some(k);
                quiet = 0;
            }
            (Some(_), false) => quiet += 1,
            (Some(_), true) => quiet = 0,
            _ => {}
        }
        if let Some(s) = start
            && (quiet >= 8 || k + 1 == on.len())
        {
            let end = (k + 1 - quiet).max(s + 1);
            if end > s + 10 {
                out.push(x[s * f..(end * f).min(x.len())].to_vec());
            }
            start = None;
        }
    }
    out
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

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

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v).powi(2)).sum()
}

/// 10 ms frames where a voice is active (within 40 dB of its loudest).
fn active(x: &[f32]) -> Vec<bool> {
    let f = SR / 100;
    let e: Vec<f32> = x.chunks(f).map(|c| c.iter().map(|v| v * v).sum::<f32>()).collect();
    let loud = e.iter().copied().fold(0.0, f32::max);
    e.iter().map(|v| *v > loud * 1e-4).collect()
}

/// The stretches where both voices are active (10 ms frames), 16 kHz samples, at least 0.3 s.
fn both_active(aa: &[bool], ab: &[bool]) -> Vec<std::ops::Range<usize>> {
    let f = SR / 100;
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (k, (x, y)) in aa.iter().zip(ab).enumerate() {
        if *x && *y {
            match out.last_mut() {
                Some(l) if l.end + 5 * f >= k * f => l.end = (k + 1) * f,
                _ => out.push(k * f..(k + 1) * f),
            }
        }
    }
    out.retain(|r| r.len() >= 3 * SR / 10);
    out
}

/// Keep `who` (a found speaker) through the overlaps of `an` with SepFormer; prints SI-SDR.
#[cfg(feature = "separation")]
#[allow(clippy::too_many_arguments)]
fn separated(
    sep: &filmcraft_speech::sepformer::SepFormer,
    emb: &dyn Embedder,
    center: bool,
    mix: &[f32],
    an: &Analysis,
    who: usize,
    kept: &[f32],
    label: &str,
) -> Result<Vec<f32>, String> {
    let n = mix.len();
    let plan = keep::plan(an, &[who], true, 0.2);
    let keys = keep::gain_keyframes(&plan.mute, 0.0, n as f64 / SR as f64, -60.0, 0.04);
    let ovs = keep::separate_overlaps(mix, an, &[who], sep, emb, center).map_err(|e| e.to_string())?;
    let y = keep::kept_signal(mix, SAMPLE_RATE, &keys, &ovs, filmcraft_speech::separate::NETWORK_RATE, filmcraft_speech::separate::Band::Hybrid, 0.04);
    let secs: f64 = ovs.iter().map(|o| o.range.len() as f64 / SR as f64).sum();
    let margins: Vec<f32> = ovs.iter().map(|o| o.margin).collect();
    println!(
        "  keep {label} through the overlaps, separated: SI-SDR {:.1} → {:.1} dB; {} stretches, {secs:.1} s; margins {:?}",
        si_sdr(mix, &kept[..n]),
        si_sdr(&y, &kept[..n]),
        ovs.len(),
        margins.iter().map(|m| (m * 100.0).round() / 100.0).collect::<Vec<_>>()
    );
    Ok(y)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(models), Some(out), Some(a_path), Some(b_path)) = (args.first(), args.get(1), args.get(2), args.get(3)) else {
        return Err("usage: speakers_lab <models dir> <out dir> <a.wav> <b.wav> [overlap share] [seed]".into());
    };
    let share: f64 = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(0.3);
    let seed: u64 = args.get(5).and_then(|v| v.parse().ok()).unwrap_or(7);
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let load = |p: &str| read_wav(p).map(|(x, r)| to_16k(&x, r));
    let (ua, ub) = (utterances(&load(a_path)?), utterances(&load(b_path)?));
    // deal the turns
    let mut rng = Rng(seed | 1);
    let (mut sa, mut sb) = (Vec::<f32>::new(), Vec::<f32>::new());
    let mut truth: Vec<Turn> = Vec::new();
    let (mut ia, mut ib, mut at) = (0usize, 0usize, 0usize);
    let mut who = 0usize;
    while ia < ua.len() || ib < ub.len() {
        let (src, idx) = if who == 0 { (&ua, &mut ia) } else { (&ub, &mut ib) };
        let Some(u) = src.get(*idx) else {
            who ^= 1;
            continue;
        };
        *idx += 1;
        let start = if truth.is_empty() {
            SR / 2
        } else if rng.next() < share {
            at.saturating_sub(((0.5 + rng.next()) * SR as f64) as usize).max(truth.last().map_or(0, |t| t.start + SR / 2))
        } else {
            at + ((0.2 + 0.4 * rng.next()) * SR as f64) as usize
        };
        let end = start + u.len();
        for s in [&mut sa, &mut sb] {
            if s.len() < end + SR {
                s.resize(end + SR, 0.0);
            }
        }
        let dst = if who == 0 { &mut sa } else { &mut sb };
        for (d, v) in dst[start..end].iter_mut().zip(u) {
            *d += v;
        }
        truth.push(Turn { start, end, speaker: who });
        at = at.max(end);
        who ^= 1;
    }
    let n = sa.len().min(sb.len());
    let mix: Vec<f32> = (0..n).map(|i| sa[i] + sb[i]).collect();
    write_wav(&out.join("mix.wav"), &mix).map_err(|e| e.to_string())?;
    let (aa, ab) = (active(&sa[..n]), active(&sb[..n]));
    let both: usize = aa.iter().zip(&ab).filter(|(x, y)| **x && **y).count();
    let talk = |v: &[bool]| v.iter().filter(|x| **x).count() as f64 / 100.0;
    println!(
        "mix: {:.1} s; A talks {:.1} s, B {:.1} s; both at once {:.1} s ({} turns, {:.0} % of changes overlap)",
        n as f64 / SR as f64,
        talk(&aa),
        talk(&ab),
        both as f64 / 100.0,
        truth.len(),
        share * 100.0
    );
    let true_overlaps = both_active(&aa, &ab);
    #[cfg(feature = "separation")]
    let sepformer = filmcraft_speech::sepformer::load_cached(Path::new(models));
    // where two talk at once, by the separation network itself
    #[cfg(feature = "separation")]
    let sep_overlaps: Vec<std::ops::Range<usize>> = match &sepformer {
        Some(sep) => {
            let mut best = Vec::new();
            for within in [10.0f32, 15.0, 20.0] {
                let t0 = std::time::Instant::now();
                let ov = keep::overlaps_by_separation(&mix, sep.as_ref(), within).map_err(|e| e.to_string())?;
                let mut hit = vec![false; aa.len()];
                for r in &ov {
                    for f in r.start / (SR / 100)..(r.end / (SR / 100)).min(hit.len()) {
                        hit[f] = true;
                    }
                }
                let tp = (0..hit.len()).filter(|&f| hit[f] && aa[f] && ab[f]).count();
                let found = hit.iter().filter(|x| **x).count();
                println!(
                    "separation's overlaps (within {within} dB): {} found, {:.1} s; precision {:.0} %, recall {:.0} %; {:.1} s",
                    ov.len(),
                    found as f64 / 100.0,
                    100.0 * tp as f64 / found.max(1) as f64,
                    100.0 * tp as f64 / both.max(1) as f64,
                    t0.elapsed().as_secs_f64()
                );
                if within == 15.0 {
                    best = ov;
                }
            }
            best
        }
        None => Vec::new(),
    };
    let silero = filmcraft_speech::vad::load_silero(Path::new(models));
    let segs = filmcraft_speech::vad::speech_segments(&mix, silero.as_deref(), &silero::SegmentParams::default()).0;
    let mut embedders: Vec<(&str, Box<dyn Embedder>, speakers::Params)> = Vec::new();
    if let Some(m) = filmcraft_speech::ecapa::load_cached(Path::new(models)) {
        embedders.push(("ECAPA", Box::new(EcapaRef(m)), speakers::Params::default()));
    }
    embedders.push(("cepstral", Box::new(MfccEmbedder), speakers::Params { center: true, threshold: 0.0, ..Default::default() }));
    let thresholds: Vec<(f32, f32)> = vec![(0.25, 0.25), (0.3, 0.2), (0.35, 0.2), (0.4, 0.15), (0.45, 0.15), (0.5, 0.1)];
    for (name, emb, p) in &embedders {
        let t0 = std::time::Instant::now();
        let turns = speakers::turns(&mix, &segs, emb.as_ref(), p).map_err(|e| e.to_string())?;
        let der = speakers::error_rate(&truth, &turns, n, SR / 4);
        println!(
            "\n{name}: {} speakers, labelling error {:.1} % (0.25 s collar), {:.1} s",
            keep::talk_time(&turns).len(),
            der * 100.0,
            t0.elapsed().as_secs_f64()
        );
        // the overlap finder over its settings
        for &(second, margin) in &thresholds {
            let o = OverlapParams { second, margin, ..Default::default() };
            let ov = keep::overlaps(&mix, &turns, emb.as_ref(), p.center, &o).map_err(|e| e.to_string())?;
            let mut hit = vec![false; aa.len()];
            for r in &ov {
                for f in r.start / (SR / 100)..(r.end / (SR / 100)).min(hit.len()) {
                    hit[f] = true;
                }
            }
            let tp = (0..hit.len()).filter(|&f| hit[f] && aa[f] && ab[f]).count();
            let found = hit.iter().filter(|x| **x).count();
            println!(
                "  overlaps (second ≥ {second}, margin ≤ {margin}): {} found, {:.1} s; precision {:.0} %, recall {:.0} %",
                ov.len(),
                found as f64 / 100.0,
                100.0 * tp as f64 / found.max(1) as f64,
                100.0 * tp as f64 / both.max(1) as f64
            );
        }
        // the best turn-based silencing can do: the true turns (overlapping ones kept as they are)
        if name == &embedders[0].0 {
            for who in [0usize, 1] {
                let truth_an = Analysis { talk: vec![0.0; 2], turns: truth.clone(), overlaps: Vec::new() };
                let plan = keep::plan(&truth_an, &[who], true, 0.2);
                let keys = keep::gain_keyframes(&plan.mute, 0.0, n as f64 / SR as f64, -60.0, 0.04);
                let g: Vec<f32> = (0..n).map(|i| keep::gain_at(&keys, i as f64 / SR as f64)).collect();
                let (kept, oth) = if who == 0 { (&sa, &sb) } else { (&sb, &sa) };
                let y: Vec<f32> = (0..n).map(|i| g[i] * mix[i]).collect();
                let gk: Vec<f32> = (0..n).map(|i| g[i] * kept[i]).collect();
                let go: Vec<f32> = (0..n).map(|i| g[i] * oth[i]).collect();
                println!(
                    "  (true turns) keep {}: SI-SDR {:.1} → {:.1} dB; kept voice {:+.2} dB, other voice {:+.1} dB",
                    ["A", "B"][who],
                    si_sdr(&mix, &kept[..n]),
                    si_sdr(&y, &kept[..n]),
                    10.0 * (energy(&gk) / energy(&kept[..n]).max(1e-30)).log10(),
                    10.0 * (energy(&go) / energy(&oth[..n]).max(1e-30)).log10()
                );
                #[cfg(feature = "separation")]
                if let Some(sep) = &sepformer {
                    let an_true = Analysis { talk: vec![0.0; 2], turns: truth.clone(), overlaps: true_overlaps.clone() };
                    let label = format!("{} (true turns and overlaps)", ["A", "B"][who]);
                    separated(sep, emb.as_ref(), p.center, &mix, &an_true, who, kept, &label)?;
                }
            }
        }
        let o = OverlapParams::default();
        let ov = keep::overlaps(&mix, &turns, emb.as_ref(), p.center, &o).map_err(|e| e.to_string())?;
        let an = Analysis { talk: keep::talk_time(&turns), turns: turns.clone(), overlaps: ov };
        // which found speaker is A: the one most of A's truth turns land on
        let label_of = |who: usize| -> usize {
            let mut votes = vec![0usize; an.talk.len().max(1)];
            for t in truth.iter().filter(|t| t.speaker == who) {
                for h in &an.turns {
                    let o = h.end.min(t.end).saturating_sub(h.start.max(t.start));
                    if let Some(v) = votes.get_mut(h.speaker) {
                        *v += o;
                    }
                }
            }
            votes.iter().enumerate().max_by_key(|(_, v)| **v).map_or(0, |(k, _)| k)
        };
        let main = an.main().unwrap_or(0);
        for (label, keep_who, keep_overlaps) in
            [("main", None, true), ("A", Some(0usize), true), ("B", Some(1), true), ("A, overlaps silenced", Some(0), false)]
        {
            let k = keep_who.map_or(main, label_of);
            let plan = keep::plan(&an, &[k], keep_overlaps, 0.2);
            let keys = keep::gain_keyframes(&plan.mute, 0.0, n as f64 / SR as f64, -60.0, 0.04);
            let g: Vec<f32> = (0..n).map(|i| keep::gain_at(&keys, i as f64 / SR as f64)).collect();
            let truth_k = if keep_who.is_some() {
                keep_who.unwrap_or(0)
            } else if label_of(0) == main {
                0
            } else {
                1
            };
            let (kept, other) = if truth_k == 0 { (&sa, &sb) } else { (&sb, &sa) };
            let y: Vec<f32> = (0..n).map(|i| g[i] * mix[i]).collect();
            let gk: Vec<f32> = (0..n).map(|i| g[i] * kept[i]).collect();
            let go: Vec<f32> = (0..n).map(|i| g[i] * other[i]).collect();
            println!(
                "  keep {label}: SI-SDR {:.1} → {:.1} dB; kept voice {:+.2} dB, other voice {:+.1} dB; {:.1} s silenced, {} overlaps",
                si_sdr(&mix, &kept[..n]),
                si_sdr(&y, &kept[..n]),
                10.0 * (energy(&gk) / energy(&kept[..n]).max(1e-30)).log10(),
                10.0 * (energy(&go) / energy(&other[..n]).max(1e-30)).log10(),
                plan.muted,
                plan.mixed.len()
            );
            write_wav(&out.join(format!("{}-keep-{}.wav", name.to_lowercase(), label.replace([' ', ','], "-"))), &y).map_err(|e| e.to_string())?;
            #[cfg(feature = "separation")]
            if let Some(sep) = &sepformer
                && keep_overlaps
            {
                let y = separated(sep, emb.as_ref(), p.center, &mix, &an, k, kept, &format!("{label} (found overlaps)"))?;
                write_wav(&out.join(format!("{}-keep-{}-separated.wav", name.to_lowercase(), label.replace([' ', ','], "-"))), &y)
                    .map_err(|e| e.to_string())?;
                let an_true = Analysis { overlaps: true_overlaps.clone(), ..an.clone() };
                separated(sep, emb.as_ref(), p.center, &mix, &an_true, k, kept, &format!("{label} (true overlaps)"))?;
                let an_sep = Analysis { overlaps: sep_overlaps.clone(), ..an.clone() };
                let y = separated(sep, emb.as_ref(), p.center, &mix, &an_sep, k, kept, &format!("{label} (separation's overlaps)"))?;
                write_wav(&out.join(format!("{}-keep-{}-separation-overlaps.wav", name.to_lowercase(), label.replace([' ', ','], "-"))), &y)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

struct EcapaRef(std::sync::Arc<filmcraft_speech::ecapa::Ecapa>);
impl Embedder for EcapaRef {
    fn embed_many(&self, clips: &[&[f32]]) -> Result<Vec<Vec<f32>>, filmcraft_speech::SpeechError> {
        self.0.embed_many(clips)
    }
}
