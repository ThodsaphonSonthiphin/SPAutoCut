use super::*;

const SR: usize = SAMPLE_RATE as usize;

/// Two "voices" by their sound: a tone at 220 Hz with harmonics for A, a buzz at 140 Hz through a
/// resonance near 1.8 kHz for B.
fn voice(kind: usize, n: usize, seed: u64) -> Vec<f32> {
    let mut s = seed | 1;
    let mut rng = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / 16_777_216.0 - 0.5
    };
    let (f0, formant) = if kind == 0 { (220.0f32, 700.0f32) } else { (140.0, 1800.0) };
    (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            let mut v = 0.0;
            let mut k = 1.0;
            while k * f0 < 4000.0 {
                let f = k * f0;
                let g = 1.0 / (1.0 + ((f - formant) / 300.0).powi(2));
                v += g * (2.0 * std::f32::consts::PI * f * t).sin();
                k += 1.0;
            }
            // syllables
            let syl = (0.5 - 0.5 * (2.0 * std::f32::consts::PI * 3.0 * t).cos()).max(0.05);
            0.2 * v * syl + 0.002 * rng()
        })
        .collect()
}

/// A embedder that reads the share of energy near each voice's formant.
struct Bands;
impl Embedder for Bands {
    fn embed_many(&self, clips: &[&[f32]]) -> Result<Vec<Vec<f32>>, SpeechError> {
        Ok(clips
            .iter()
            .map(|c| {
                let e = |f: f32| {
                    let (mut re, mut im) = (0.0f32, 0.0f32);
                    for (i, v) in c.iter().enumerate() {
                        let a = 2.0 * std::f32::consts::PI * f * i as f32 / SR as f32;
                        re += v * a.cos();
                        im += v * a.sin();
                    }
                    (re * re + im * im).sqrt()
                };
                vec![e(660.0) + e(880.0), e(1680.0) + e(1820.0)]
            })
            .collect())
    }
}

#[test]
fn keeping_one_speaker_silences_the_other_and_leaves_overlaps_alone() {
    // A 0–4 s, B 4–8 s, both 8–9 s, A 9–12 s
    let n = 12 * SR;
    let (a, b) = (voice(0, n, 1), voice(1, n, 2));
    let on = |x: usize, lo: f64, hi: f64| (x as f64 / SR as f64) >= lo && (x as f64 / SR as f64) < hi;
    let mix: Vec<f32> = (0..n)
        .map(|i| {
            let ia = on(i, 0.0, 4.0) || on(i, 8.0, 12.0);
            let ib = on(i, 4.0, 9.0);
            (if ia { a[i] } else { 0.0 }) + if ib { b[i] } else { 0.0 }
        })
        .collect();
    let turns =
        vec![Turn { start: 0, end: 4 * SR, speaker: 0 }, Turn { start: 4 * SR, end: 9 * SR, speaker: 1 }, Turn { start: 9 * SR, end: 12 * SR, speaker: 0 }];
    let ov = overlaps(&mix, &turns, &Bands, false, &OverlapParams::default()).unwrap();
    println!("overlaps {ov:?}");
    assert_eq!(ov.len(), 1, "{ov:?}");
    let (x, y) = (ov[0].start as f64 / SR as f64, ov[0].end as f64 / SR as f64);
    assert!(x > 7.5 && x < 8.5 && y > 8.5 && y < 9.5, "{x}–{y}");
    let an = Analysis { talk: talk_time(&turns), turns, overlaps: ov };
    assert_eq!(an.main(), Some(0));
    assert_eq!(an.talk, vec![7.0, 5.0]);
    // keep A: B's 4–9 s turn silenced, less the overlap
    let p = plan(&an, &[0], true, 0.2);
    assert!((p.mute[0].0 - 4.0).abs() < 1e-9 && p.mute[0].1 < 8.6 && p.mute[0].1 > 7.5, "{:?}", p.mute);
    assert!(p.mute.iter().all(|(a, b)| *a >= 4.0 && *b <= 9.0), "{:?}", p.mute);
    assert!(p.muted > 3.5 && p.muted < 5.0, "{}", p.muted);
    assert_eq!(p.mixed.len(), 1);
    // silencing the overlap too
    let p2 = plan(&an, &[0], false, 0.2);
    assert_eq!(p2.mute, vec![(4.0, 9.0)]);
    // keep B: A's turns, B's own time never lowered
    let p3 = plan(&an, &[1], false, 0.2);
    assert_eq!(p3.mute, vec![(0.0, 4.0), (9.0, 12.0)]);
    // keyframes: 0 dB around, the depth inside, ramps within the stretch
    let k = gain_keyframes(&p2.mute, 0.0, 12.0, -60.0, 0.05);
    assert_eq!(k, vec![(0.0, 0.0), (4.0, 0.0), (4.05, -60.0), (8.95, -60.0), (9.0, 0.0), (12.0, 0.0)]);
    assert!((gain_at(&k, 3.99) - 1.0).abs() < 1e-6);
    assert!(gain_at(&k, 6.0) < 0.0011);
    assert!((gain_at(&k, 9.5) - 1.0).abs() < 1e-6);
    let mid = gain_at(&k, 4.025);
    assert!(mid > 0.001 && mid < 1.0, "{mid}");
}

#[test]
fn one_speaker_has_no_overlaps() {
    let n = 4 * SR;
    let x = voice(0, n, 3);
    let turns = vec![Turn { start: 0, end: n, speaker: 0 }];
    assert!(overlaps(&x, &turns, &Bands, false, &OverlapParams::default()).unwrap().is_empty());
    assert!(overlaps(&[], &turns, &Bands, false, &OverlapParams::default()).unwrap().is_empty());
}

#[test]
fn turns_follow_a_transcripts_words() {
    let s = |x: f64| Tick((x * filmcraft_time::TICKS_PER_SECOND as f64) as i64);
    let w = |a: f64, b: f64, sp: Option<u32>| Word { text: "w".into(), start: s(a), end: s(b), speaker: sp, confidence: 1.0 };
    let words = vec![w(1.0, 1.5, Some(0)), w(1.6, 2.0, Some(0)), w(2.1, 2.5, Some(1)), w(5.0, 5.5, Some(1)), w(6.0, 6.2, None), w(7.0, 7.5, Some(0))];
    let t = turns_from_words(&words, s(1.0), s(7.2), 0.3);
    let secs: Vec<(f64, f64, usize)> = t.iter().map(|t| (t.start as f64 / SR as f64, t.end as f64 / SR as f64, t.speaker)).collect();
    assert_eq!(secs, vec![(0.0, 1.0, 0), (1.1, 1.5, 1), (4.0, 4.5, 1), (6.0, 6.2, 0)]);
    assert!(turns_from_words(&words, s(10.0), s(20.0), 0.3).is_empty());
    assert!(turns_from_words(&words, s(1.0), s(7.2), f64::NAN).len() >= 4);
}

#[test]
fn the_cepstral_embedder_tells_two_voices_apart() {
    // A then B then A, labelled by speaker::turns with the model-free embedder
    let n = 6 * SR;
    let (a, b) = (voice(0, n, 5), voice(1, n, 6));
    let mix: Vec<f32> = (0..3 * n)
        .map(|i| {
            if i < n {
                a[i]
            } else if i < 2 * n {
                b[i - n]
            } else {
                a[i - 2 * n]
            }
        })
        .collect();
    let all = 0..3 * n;
    let p = Params { center: true, threshold: 0.0, ..Default::default() };
    let an = analyse(&mix, std::slice::from_ref(&all), &MfccEmbedder, &p, &OverlapParams::default()).unwrap();
    let speakers: Vec<usize> = an.turns.iter().map(|t| t.speaker).collect();
    println!("turns {:?}", an.turns.iter().map(|t| (t.start / SR, t.end / SR, t.speaker)).collect::<Vec<_>>());
    assert_eq!(an.talk.len(), 2, "{speakers:?}");
    let at = |sec: usize| an.turns.iter().find(|t| t.start <= sec * SR && sec * SR < t.end).map(|t| t.speaker);
    assert_eq!(at(2), at(15));
    assert_ne!(at(2), at(9));
    assert_eq!(an.main(), at(2));
}

#[test]
fn hostile_numbers_stay_harmless() {
    assert!(gain_keyframes(&[(1.0, 2.0)], 5.0, 1.0, -60.0, 0.05).is_empty());
    assert!(gain_keyframes(&[(1.0, 2.0)], f64::NAN, 3.0, -60.0, 0.05).is_empty());
    let k = gain_keyframes(&[(f64::NAN, 2.0), (2.5, f64::INFINITY), (3.0, 2.0)], 0.0, 4.0, f64::NEG_INFINITY, f64::NAN);
    assert_eq!(k, vec![(0.0, 0.0), (4.0, 0.0)]);
    // a stretch shorter than two fades ramps half-way in and out
    let k = gain_keyframes(&[(1.0, 1.02)], 0.0, 2.0, -96.0, 0.05);
    assert_eq!(k, vec![(0.0, 0.0), (1.0, 0.0), (1.01, -96.0), (1.02, 0.0), (2.0, 0.0)]);
    assert!(k.windows(2).all(|w| w[1].0 > w[0].0));
    assert_eq!(gain_at(&[], 1.0), 1.0);
    let an = Analysis { turns: Vec::new(), overlaps: Vec::new(), talk: Vec::new() };
    assert_eq!(an.main(), None);
    assert!(plan(&an, &[0], true, f64::NAN).mute.is_empty());
}
