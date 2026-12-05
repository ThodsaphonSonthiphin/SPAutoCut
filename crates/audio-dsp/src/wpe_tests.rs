use super::*;
use crate::room::{Room, convolve};

const SR: u32 = 16_000;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Speech-like test sound: syllables of a gliding glottal pulse train through two moving
/// formant resonators, fricative noise, pauses between.
fn speechlike(seconds: f64, rate: u32, seed: u64) -> Vec<f32> {
    let fs = f64::from(rate);
    let n = (seconds * fs) as usize;
    let mut rng = Rng(seed | 1);
    let mut x = vec![0f32; n];
    let mut at = (0.1 * fs) as usize;
    while at < n {
        let len = ((0.12 + 0.2 * rng.next()) * fs) as usize;
        let gap = ((0.06 + 0.25 * rng.next()) * fs) as usize;
        let (f0a, f0b) = (100.0 + 120.0 * rng.next(), 100.0 + 120.0 * rng.next());
        let (f1, f2) = (300.0 + 500.0 * rng.next(), 900.0 + 1600.0 * rng.next());
        let fric = rng.next() < 0.3;
        let mut phase = 0.0f64;
        // two resonators (two-pole), per syllable
        let res = |f: f64, bw: f64| {
            let r = (-std::f64::consts::PI * bw / fs).exp();
            (2.0 * r * (2.0 * std::f64::consts::PI * f / fs).cos(), -r * r)
        };
        let (a1, a2) = res(f1, 80.0);
        let (b1, b2) = res(f2, 120.0);
        let (mut s1, mut s2, mut u1, mut u2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for i in 0..len {
            let Some(slot) = x.get_mut(at + i) else { break };
            let u = i as f64 / len as f64;
            let f0 = f0a + (f0b - f0a) * u;
            phase += f0 / fs;
            let pulse = if phase >= 1.0 {
                phase -= 1.0;
                1.0
            } else {
                0.0
            };
            let src = if fric { rng.next() - 0.5 } else { pulse };
            let v = src + a1 * s1 + a2 * s2;
            s2 = s1;
            s1 = v;
            let w = v + b1 * u1 + b2 * u2;
            u2 = u1;
            u1 = w;
            let env = (std::f64::consts::PI * u).sin().powf(0.5);
            *slot = (0.02 * (v + 0.6 * w) * env) as f32;
        }
        at += len + gap;
    }
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-9);
    x.iter_mut().for_each(|v| *v *= 0.5 / peak);
    x
}

/// Scale-invariant signal-to-distortion ratio (dB) of `est` against `reference`.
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

fn room(rt60: f64) -> Room {
    Room { size: [6.0, 4.5, 3.0], source: [2.0, 2.2, 1.5], mic: [3.4, 2.6, 1.4], rt60 }
}

fn params() -> WpeParams {
    WpeParams::for_rate(SR)
}

#[test]
fn analysis_and_synthesis_give_the_signal_back() {
    for (n, hop) in [(512usize, 128usize), (1024, 256), (256, 128), (2048, 256)] {
        let plan = Plan::new(n, hop);
        for len in [1usize, 77, 1000, 4097] {
            let x: Vec<f32> = (0..len).map(|i| ((i * 7919 % 1013) as f32 / 506.0 - 1.0) * 0.7).collect();
            let m = plan.frames(len);
            let mut spec: Vec<Vec<C32>> = vec![vec![[0.0; 2]; m]; n / 2 + 1];
            stft(&[&x], len, m, &plan, &mut spec);
            let y = istft(&spec, 1, len, m, &plan);
            let err = x.iter().zip(&y[0]).fold(0f32, |e, (a, b)| e.max((a - b).abs()));
            assert!(err < 1e-4, "{n}/{hop}, {len}: {err}");
        }
    }
}

#[test]
fn removes_a_rooms_late_reverberation() {
    let dry = speechlike(8.0, SR, 7);
    for rt60 in [0.3, 0.6, 0.9] {
        let rir = room(rt60).impulse_response(SR, rt60 * 1.2).unwrap();
        let mut wet = convolve(&dry, &rir.samples);
        wet.truncate(dry.len());
        let mut reference = convolve(&dry, &rir.direct);
        reference.truncate(dry.len());
        let out = dereverberate(&[&wet], SR, &params()).unwrap();
        assert_eq!(out[0].len(), wet.len());
        let (before, after) = (si_sdr(&wet, &reference), si_sdr(&out[0], &reference));
        println!("RT60 {rt60}: SI-SDR {before:.2} → {after:.2} dB");
        // one microphone: the smaller gain (two gain about 5 dB, below)
        assert!(after - before > 1.0, "RT60 {rt60}: {before} → {after}");
    }
}

#[test]
fn stereo_microphones_both_improve() {
    let dry = speechlike(8.0, SR, 11);
    let mut wet = Vec::new();
    let mut refs = Vec::new();
    for dx in [0.0, 0.14] {
        let mut r = room(0.6);
        r.mic[0] += dx;
        let rir = r.impulse_response(SR, 0.8).unwrap();
        let mut w = convolve(&dry, &rir.samples);
        w.truncate(dry.len());
        let mut d = convolve(&dry, &rir.direct);
        d.truncate(dry.len());
        wet.push(w);
        refs.push(d);
    }
    let input: Vec<&[f32]> = wet.iter().map(Vec::as_slice).collect();
    let out = dereverberate(&input, SR, &params()).unwrap();
    for c in 0..2 {
        let (b, a) = (si_sdr(&wet[c], &refs[c]), si_sdr(&out[c], &refs[c]));
        println!("channel {c}: SI-SDR {b:.2} → {a:.2} dB");
        assert!(a - b > 3.0, "channel {c}: {b} → {a}");
    }
}

#[test]
fn dry_speech_is_left_nearly_alone() {
    let dry = speechlike(6.0, SR, 3);
    let out = dereverberate(&[&dry], SR, &params()).unwrap();
    let s = si_sdr(&out[0], &dry);
    println!("dry in, SI-SDR against itself {s:.1} dB");
    assert!(s > 12.0, "{s}");
}

#[test]
fn output_does_not_depend_on_how_the_input_is_cut() {
    let mut p = params();
    p.block_seconds = 4.0;
    p.overlap_seconds = 0.5;
    let x = speechlike(11.0, SR, 5);
    let mut y = convolve(&x, &room(0.5).impulse_response(SR, 0.6).unwrap().samples);
    y.truncate(x.len());
    let whole = dereverberate(&[&y, &x], SR, &p).unwrap();
    let mut s = WpeStream::new(SR, 2, p).unwrap();
    let mut got: Vec<Vec<f32>> = vec![Vec::new(); 2];
    let mut rng = Rng(99);
    let mut at = 0;
    while at < y.len() {
        let k = ((rng.next() * 30_000.0) as usize).min(y.len() - at);
        let out = s.push(&[&y[at..at + k], &x[at..at + k]]).unwrap();
        for (g, o) in got.iter_mut().zip(out) {
            g.extend(o);
        }
        at += k;
    }
    for (g, o) in got.iter_mut().zip(s.finish().unwrap()) {
        g.extend(o);
    }
    assert_eq!(got, whole);
    assert_eq!(whole[0].len(), y.len());
}

#[test]
fn blocks_join_without_a_seam() {
    // the same room throughout: block-wise output stays close to one block over everything
    let dry = speechlike(20.0, SR, 21);
    let rir = room(0.6).impulse_response(SR, 0.8).unwrap();
    let mut wet = convolve(&dry, &rir.samples);
    wet.truncate(dry.len());
    let mut reference = convolve(&dry, &rir.direct);
    reference.truncate(dry.len());
    let mut whole = params();
    whole.block_seconds = 30.0;
    let mut blocks = params();
    blocks.block_seconds = 6.0;
    blocks.overlap_seconds = 1.0;
    let a = dereverberate(&[&wet], SR, &whole).unwrap();
    let b = dereverberate(&[&wet], SR, &blocks).unwrap();
    let (sa, sb) = (si_sdr(&a[0], &reference), si_sdr(&b[0], &reference));
    println!("one block {sa:.2} dB, 6 s blocks {sb:.2} dB");
    assert!(sb > sa - 1.5, "{sa} vs {sb}");
    // no step at the joins: the largest sample-to-sample change stays like the input's
    let step = |v: &[f32]| v.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(step(&b[0]) < 2.0 * step(&wet), "{} vs {}", step(&b[0]), step(&wet));
}

#[test]
fn hostile_settings_and_audio() {
    let ok = params();
    let bad = |f: fn(&mut WpeParams)| {
        let mut p = ok;
        f(&mut p);
        dereverberate(&[&[0.0; 100]], SR, &p).is_err()
    };
    assert!(bad(|p| p.frame = 1000));
    assert!(bad(|p| p.frame = 1 << 20));
    assert!(bad(|p| p.hop = p.frame));
    assert!(bad(|p| p.hop = 3));
    assert!(bad(|p| p.taps = 0));
    assert!(bad(|p| p.taps = 41));
    assert!(bad(|p| p.delay = 0));
    assert!(bad(|p| p.iterations = 0));
    assert!(bad(|p| p.iterations = 11));
    assert!(bad(|p| p.context = 9));
    assert!(bad(|p| p.floor = f32::NAN));
    assert!(bad(|p| p.floor = 0.0));
    assert!(bad(|p| p.block_seconds = f64::INFINITY));
    assert!(bad(|p| p.block_seconds = 1.0));
    assert!(bad(|p| p.overlap_seconds = 20.0));
    assert!(bad(|p| p.threads = 1000));
    assert!(dereverberate(&[&[0.0; 10]], 0, &ok).is_err());
    assert!(dereverberate(&[&[0.0; 10]], 10_000_000, &ok).is_err());
    assert!(dereverberate(&[], SR, &ok).is_err(), "no channels");
    let nine: Vec<&[f32]> = vec![&[0.0; 10]; 9];
    assert!(dereverberate(&nine, SR, &ok).is_err());
    let mut many = ok;
    many.taps = 40;
    assert!(dereverberate(&[&[0.0; 10], &[0.0; 10], &[0.0; 10]], SR, &many).is_err(), "order over 80");
    // empty, silent, tiny and non-finite audio
    assert_eq!(dereverberate(&[&[]], SR, &ok).unwrap(), vec![Vec::<f32>::new()]);
    assert_eq!(dereverberate(&[&[0.0; 5000]], SR, &ok).unwrap()[0], vec![0.0; 5000]);
    assert_eq!(dereverberate(&[&[0.5]], SR, &ok).unwrap()[0].len(), 1);
    let mut x = speechlike(2.0, SR, 9);
    x[100] = f32::NAN;
    x[200] = f32::INFINITY;
    x[300] = 1e30;
    let y = dereverberate(&[&x], SR, &ok).unwrap();
    assert!(y[0].iter().all(|v| v.is_finite()));
    // a pure tone (a singular correlation) stays finite
    let tone: Vec<f32> = (0..32_000).map(|i| (i as f32 * 0.1).sin()).collect();
    assert!(dereverberate(&[&tone], SR, &ok).unwrap()[0].iter().all(|v| v.is_finite()));
    // channels of different lengths: the shortest counts
    assert_eq!(dereverberate(&[&[0.1; 300], &[0.1; 200]], SR, &ok).unwrap()[1].len(), 200);
}

#[test]
fn threads_do_not_change_the_result() {
    let x = speechlike(3.0, SR, 13);
    let y = convolve(&x, &room(0.6).impulse_response(SR, 0.7).unwrap().samples);
    let mut one = params();
    one.threads = 1;
    let mut four = params();
    four.threads = 4;
    assert_eq!(dereverberate(&[&y], SR, &one).unwrap(), dereverberate(&[&y], SR, &four).unwrap());
}

/// `cargo test --release -p filmcraft-audio-dsp wpe_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn wpe_speed() {
    let rate = 48_000;
    let x = speechlike(60.0, rate, 1);
    let y = convolve(&x, &room(0.6).impulse_response(rate, 0.8).unwrap().samples);
    let y = &y[..x.len()];
    for (name, ch, threads) in [("mono, 1 thread", 1, 1), ("mono, all threads", 1, 0), ("stereo, 1 thread", 2, 1), ("stereo, all threads", 2, 0)] {
        let mut p = WpeParams::for_rate(rate);
        p.threads = threads;
        let input: Vec<&[f32]> = vec![y; ch];
        let t0 = std::time::Instant::now();
        let out = dereverberate(&input, rate, &p).unwrap();
        let s = t0.elapsed().as_secs_f64();
        assert_eq!(out[0].len(), y.len());
        println!("{name}: 60 s in {s:.2} s = {:.0}× real time", 60.0 / s);
    }
}

#[test]
fn analysis_matches_a_direct_transform() {
    let (n, hop) = (256usize, 64usize);
    let plan = Plan::new(n, hop);
    let len = 2000;
    let x: Vec<f32> = (0..len).map(|i| ((i * 7919 % 1013) as f32 / 506.0 - 1.0) * 0.7).collect();
    let m = plan.frames(len);
    let mut spec: Vec<Vec<C32>> = vec![vec![[0.0; 2]; m]; n / 2 + 1];
    stft(&[&x], len, m, &plan, &mut spec);
    for t in [0usize, 5, 6, m - 1] {
        for k in [0usize, 1, 17, n / 2] {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for i in 0..n {
                let at = plan.start(t) + i as isize;
                let v = if at >= 0 && (at as usize) < len { f64::from(x[at as usize] * plan.win[i]) } else { 0.0 };
                let a = -2.0 * std::f64::consts::PI * (k * i) as f64 / n as f64;
                re += v * a.cos();
                im += v * a.sin();
            }
            let got = spec[k][t];
            assert!((f64::from(got[0]) - re).abs() < 1e-3 && (f64::from(got[1]) - im).abs() < 1e-3, "frame {t} bin {k}: {got:?} vs ({re}, {im})");
        }
    }
}

#[test]
fn one_bin_recovers_an_autoregressive_source() {
    // a source of changing power through a late "room" in one bin
    let m = 4000;
    let mut rng = Rng(17);
    let mut s: Vec<C32> = Vec::with_capacity(m);
    for t in 0..m {
        let sigma = if (t / 40) % 3 == 2 { 0.01 } else { 1.0 + ((t / 40) % 4) as f32 };
        s.push([(rng.next() as f32 - 0.5) * sigma, (rng.next() as f32 - 0.5) * sigma]);
    }
    let taps = [[0.4f32, 0.2], [0.2, -0.15], [-0.1, 0.1], [0.08, 0.05]];
    // autoregressive: y_t = s_t + Σ a_k·y_{t−3−k} (the late tail feeds on itself, as in a room)
    let mut y: Vec<C32> = Vec::with_capacity(m);
    for t in 0..m {
        let mut v = s[t];
        for (k, a) in taps.iter().enumerate() {
            if t >= 3 + k {
                let p = y[t - 3 - k];
                v[0] += a[0] * p[0] - a[1] * p[1];
                v[1] += a[0] * p[1] + a[1] * p[0];
            }
        }
        y.push(v);
    }
    let mut p = params();
    p.taps = 8;
    p.delay = 3;
    let mut z = vec![[0.0; 2]; m];
    let mut w = BinWork::new(1, m, &p);
    process_bin(&y, &mut z, 1, m, &p, &mut w);
    let err = |a: &[C32]| -> f64 { a.iter().zip(&s).map(|(u, v)| f64::from((u[0] - v[0]).powi(2) + (u[1] - v[1]).powi(2))).sum::<f64>() };
    let energy: f64 = s.iter().map(|v| f64::from(v[0] * v[0] + v[1] * v[1])).sum();
    let (before, after) = (10.0 * (energy / err(&y)).log10(), 10.0 * (energy / err(&z)).log10());
    println!("one bin: SNR {before:.1} → {after:.1} dB");
    assert!(after > 25.0, "{before} → {after}");
}

#[test]
fn cholesky_solve_is_exact_on_a_small_system() {
    // R = [[2, 1+i], [1-i, 3]] and G = [1, i] give P = R·G = [1+i, 1+2i]
    let mut r = vec![[2.0, 0.0], [1.0, 1.0], [1.0, -1.0], [3.0, 0.0]];
    let mut l = vec![[0.0; 2]; 4];
    let pm = vec![[1.0, 1.0], [1.0, 2.0]];
    let mut g = vec![[0.0; 2]; 2];
    assert!(solve(&mut r, &mut l, &pm, &mut g, 2, 1));
    assert!((g[0][0] - 1.0).abs() < 1e-6 && g[0][1].abs() < 1e-6 && g[1][0].abs() < 1e-6 && (g[1][1] - 1.0).abs() < 1e-6, "{g:?}");
}
