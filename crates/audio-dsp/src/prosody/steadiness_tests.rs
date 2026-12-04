use super::*;
use crate::testutil::Rng;
use std::f64::consts::PI;

const RATE: u32 = 24_000;

/// A vowel as a train of glottal pulses, each ringing a 700 Hz formant: cycle `k` has period
/// `period(k)` seconds and amplitude `amp(k)`; `secs` of it.
fn pulses(secs: f64, period: impl Fn(usize) -> f64, amp: impl Fn(usize) -> f64) -> Vec<f32> {
    let sr = f64::from(RATE);
    let n = (secs * sr) as usize;
    let mut out = vec![0.0f64; n];
    let (mut at, mut k) = (0.01f64, 0usize);
    while at < secs {
        let first = (at * sr).ceil() as usize;
        let a = amp(k);
        for i in first..(first + (0.02 * sr) as usize).min(n) {
            let t = i as f64 / sr - at;
            out[i] += a * (-t / 0.004).exp() * (2.0 * PI * 700.0 * t).sin();
        }
        at += period(k);
        k += 1;
    }
    out.iter().map(|v| (*v * 0.3) as f32).collect()
}

fn measure(x: &[f32]) -> Steadiness {
    steadiness(x, RATE, &PitchSettings::default()).unwrap()
}

#[test]
fn a_steady_vowel_is_steady() {
    let s = measure(&pulses(2.0, |_| 1.0 / 110.0, |_| 1.0));
    assert!(s.cycles > 150, "{s:?}");
    assert!(s.jitter_pct < 0.1 && s.shimmer_pct < 0.5 && s.wobble_cents < 3.0, "{s:?}");
    assert!(s.hnr_db > 20.0 && s.jumps_per_s == 0.0 && s.voiced_fraction > 0.9, "{s:?}");
    assert!(s.shakiness() < 0.1, "{s:?}");
}

#[test]
fn jitter_and_shimmer_are_measured() {
    let mut r = Rng::new(7);
    let jit: Vec<f64> = (0..400).map(|_| 1.0 + 0.03 * f64::from(r.uniform())).collect();
    let s = measure(&pulses(2.0, |k| jit[k % jit.len()] / 110.0, |_| 1.0));
    // uniform ±3 %: the three-point perturbation is about 1.3 % of the period
    assert!((0.7..2.2).contains(&s.jitter_pct), "{s:?}");
    let steady = measure(&pulses(2.0, |_| 1.0 / 110.0, |_| 1.0));
    assert!(s.shakiness() > steady.shakiness() + 0.2, "{s:?} {steady:?}");

    let shim: Vec<f64> = (0..400).map(|_| 1.0 + 0.2 * f64::from(r.uniform())).collect();
    let s = measure(&pulses(2.0, |_| 1.0 / 110.0, |k| shim[k % shim.len()]));
    assert!(s.shimmer_pct > 3.0 && s.jitter_pct < 0.5, "{s:?}");
}

#[test]
fn a_glide_is_not_jitter_and_a_flutter_is_wobble() {
    // an octave up over two seconds: 6 semitones a second
    let glide = measure(&pulses(2.0, |k| 1.0 / (100.0 * 2f64.powf(k as f64 / 300.0)), |_| 1.0));
    assert!(glide.jitter_pct < 0.2 && glide.wobble_cents < 8.0, "{glide:?}");
    // a 9 Hz flutter of ±60 cents
    let mut t = 0.0;
    let periods: Vec<f64> = (0..600)
        .map(|_| {
            let p = 1.0 / (110.0 * 2f64.powf(0.05 * (2.0 * PI * 9.0 * t).sin()));
            t += p;
            p
        })
        .collect();
    let flutter = measure(&pulses(2.0, |k| periods[k % periods.len()], |_| 1.0));
    assert!(flutter.wobble_cents > 3.0 * glide.wobble_cents.max(3.0), "{flutter:?} {glide:?}");
}

#[test]
fn noise_lowers_the_harmonics_to_noise() {
    let clean = pulses(2.0, |_| 1.0 / 110.0, |_| 1.0);
    let mut r = Rng::new(3);
    let noisy: Vec<f32> = clean.iter().map(|v| v + 0.02 * r.uniform()).collect();
    let (c, n) = (measure(&clean), measure(&noisy));
    assert!(n.hnr_db < c.hnr_db - 6.0, "{c:?} {n:?}");
}

#[test]
fn hostile_audio_is_harmless() {
    let s = PitchSettings::default();
    assert_eq!(steadiness(&[], RATE, &s).unwrap(), Steadiness::default());
    assert_eq!(steadiness(&vec![0.0; 24_000], RATE, &s).unwrap().cycles, 0);
    assert!(steadiness(&[0.1; 10], 0, &s).is_err());
    let mut r = Rng::new(1);
    let mut x: Vec<f32> = (0..48_000).map(|_| r.uniform()).collect();
    x[100] = f32::NAN;
    x[200] = f32::INFINITY;
    let n = steadiness(&x, RATE, &s).unwrap();
    assert!(n.jitter_pct.is_finite() && n.hnr_db.is_finite() && n.shakiness().is_finite());
    // a track that does not belong to the audio
    let long = PitchTrack { hop: HOP_S, f0: vec![Some(200.0); 5000], confidence: vec![1.0; 5000], level_db: vec![-10.0; 5000] };
    assert!(steadiness_of(&x, RATE, &long).unwrap().shakiness().is_finite());
    let odd = PitchTrack { hop: f64::NAN, f0: vec![Some(f32::NAN), Some(0.0), Some(1e9), None, Some(-5.0), Some(90.0)], confidence: vec![], level_db: vec![] };
    assert!(steadiness_of(&x, RATE, &odd).unwrap().shakiness().is_finite());
}

/// A voice whose pitch flutters about its intonation: a 2-semitone rise and fall over two
/// seconds with a 9 Hz flutter of `cents` on it.
fn fluttering(cents: f64) -> Vec<f32> {
    let mut t = 0.0;
    let periods: Vec<f64> = (0..700)
        .map(|_| {
            let tune = 2.0 / 12.0 * (PI * t / 2.0).sin();
            let p = 1.0 / (110.0 * 2f64.powf(tune + cents / 1200.0 * (2.0 * PI * 9.0 * t).sin()));
            t += p;
            p
        })
        .collect();
    pulses(2.0, |k| periods[k % periods.len()], |_| 1.0)
}

#[test]
fn steadying_takes_the_wobble_out_and_keeps_the_intonation() {
    let s = PitchSettings::default();
    let x = fluttering(60.0);
    let before = crate::prosody::track(&x, RATE, &s).unwrap();
    let (w0, e0) = (wobble_cents(&before), crate::prosody::expressiveness_of(&x, RATE, &before).unwrap());
    assert!(w0 > 25.0, "{w0}");
    let share = steadying(w0, 15.0);
    assert!(share > 0.5 && share <= MAX_STEADYING, "{share}");
    let y = crate::prosody::reshape(&x, RATE, &crate::prosody::Shape { steady: share, ..Default::default() }, &s).unwrap();
    assert_eq!(y.len(), x.len());
    let after = crate::prosody::track(&y, RATE, &s).unwrap();
    let (w1, e1) = (wobble_cents(&after), crate::prosody::expressiveness_of(&y, RATE, &after).unwrap());
    assert!(w1 < 0.7 * w0, "the wobble came down: {w0} → {w1}");
    // the tune it rides on is where it was
    assert!((e1.f0_median_hz.unwrap() / e0.f0_median_hz.unwrap()).log2().abs() * 12.0 < 0.15, "{e0:?} {e1:?}");
    assert!((e1.f0_range_st - e0.f0_range_st).abs() < 0.6, "{e0:?} {e1:?}");
    // and the voice is no rougher for it
    let (m0, m1) = (measure(&x), measure(&y));
    assert!(m1.jitter_pct < m0.jitter_pct + 0.3 && m1.hnr_db > m0.hnr_db - 3.0, "{m0:?} {m1:?}");
    // nothing to take out: the audio comes back bit for bit
    let steady = pulses(1.0, |_| 1.0 / 110.0, |_| 1.0);
    let t = crate::prosody::track(&steady, RATE, &s).unwrap();
    assert_eq!(steadying(wobble_cents(&t), 15.0), 0.0);
    assert_eq!(crate::prosody::reshape(&steady, RATE, &crate::prosody::Shape { steady: 0.0, ..Default::default() }, &s).unwrap(), steady);
}

#[test]
fn steadying_is_bounded() {
    assert_eq!(steadying(30.0, 30.0), 0.0);
    assert_eq!(steadying(20.0, 30.0), 0.0);
    assert!((steadying(30.0, 27.0) - (1.0 - 27.0 / 30.0) / 0.6).abs() < 1e-12);
    assert_eq!(steadying(300.0, 1.0), MAX_STEADYING);
    for odd in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
        assert_eq!(steadying(odd, 27.0), 0.0);
        assert_eq!(steadying(30.0, odd), 0.0);
    }
    assert!(crate::prosody::Shape { steady: 1.5, ..Default::default() }.check().is_err());
    assert!(crate::prosody::Shape { steady: f64::NAN, ..Default::default() }.check().is_err());
    assert!(!crate::prosody::Shape { steady: 0.3, ..Default::default() }.is_neutral());
    // a track without pitch has no wobble
    assert!(wobble(&PitchTrack::default()).is_empty());
    let odd = PitchTrack { hop: HOP_S, f0: vec![Some(f32::NAN), None, Some(0.0), Some(100.0), Some(1e9), Some(100.0)], confidence: vec![], level_db: vec![] };
    assert!(wobble_cents(&odd).is_finite());
}
