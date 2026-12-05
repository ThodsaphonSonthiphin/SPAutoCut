//! Two voices that talk at once, pulled apart by a two-speaker separation network
//! ([`Separator`]; SepFormer is [`crate::sepformer`], feature `separation`), and what is built
//! around the network:
//!
//! - [`separate`]: long audio in overlapping windows of one length (batched), each window's two
//!   outputs put in the order of the window before (the pairing that correlates best over the overlap) and
//!   crossfaded with it over the overlap;
//! - [`full_band`]: the network's band-limited voices (8 kHz for SepFormer) turned into the two
//!   voices of the media's own sound: each STFT bin of the mixture shared between the voices by
//!   their power there, and above the network's band each frame shared as its top octave is
//!   ([`Band`] chooses that or the network's own output in the low band);
//! - [`si_snr`]: the scale-invariant signal-to-noise ratio the measurements use.
//!
//! Every number from the audio is treated as hostile: non-finite samples are silence, lengths
//! are checked, nothing divides by a value that can be zero.

use std::ops::Range;

use crate::SpeechError;

/// The rate of the separation network this crate runs (SepFormer on Libri2Mix: 8 kHz).
pub const NETWORK_RATE: u32 = 8000;

/// A two-speaker separation network.
pub trait Separator: Send + Sync {
    /// The sample rate it takes and gives.
    fn rate(&self) -> u32;
    /// The two voices of each window (all windows one length; each voice that length), at the
    /// window's own level and sign ([`fit_to_mixture`]): a network trained on a scale-invariant
    /// loss gives each output at any level and either sign, which would break the stitching.
    fn separate_batch(&self, windows: &[&[f32]]) -> Result<Vec<[Vec<f32>; 2]>, SpeechError>;
    /// Windows run together (one batch).
    fn batch(&self) -> usize {
        1
    }
}

/// How long audio is cut into windows.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowParams {
    /// Window length, seconds (0.5–60).
    pub window: f64,
    /// Overlap of consecutive windows, seconds (at most half a window).
    pub overlap: f64,
}

impl Default for WindowParams {
    /// 16 s every 12 s: measured best (crate README) — shorter windows hold one voice alone more
    /// often, which the network may split, and every window is one more pairing to get right.
    fn default() -> Self {
        Self { window: 16.0, overlap: 4.0 }
    }
}

/// Windows of `len` samples at `rate`: all of one length (the last ends at the end, overlapping
/// the one before more when it must), or one window of the whole audio when it is shorter.
pub fn windows(len: usize, rate: u32, p: &WindowParams) -> Vec<Range<usize>> {
    if len == 0 {
        return Vec::new();
    }
    let secs = |s: f64, lo: f64, hi: f64| -> usize {
        let s = if s.is_finite() { s.clamp(lo, hi) } else { lo };
        (s * f64::from(rate.max(1))).round() as usize
    };
    let win = secs(p.window, 0.5, 60.0).max(16);
    if len <= win {
        return std::iter::once(0..len).collect();
    }
    let ov = secs(p.overlap, 0.0, 30.0).min(win / 2);
    let hop = (win - ov).max(1);
    let mut out = Vec::new();
    let mut s = 0usize;
    while s + win < len {
        out.push(s..s + win);
        s += hop;
    }
    out.push(len - win..len);
    out
}

/// Scales the two voices so they add up to `mix` as nearly as they can (least squares, with a
/// little ridge so two near-identical outputs stay finite): a separation network trained on a
/// scale-invariant loss gives each voice at an arbitrary level and sign, window by window.
pub fn fit_to_mixture(mix: &[f32], voices: &mut [Vec<f32>; 2]) {
    let dot = |a: &[f32], b: &[f32]| -> f64 { a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum() };
    let [x, y] = &*voices;
    let (xx, yy, xy) = (dot(x, x), dot(y, y), dot(x, y));
    let (xm, ym) = (dot(x, mix), dot(y, mix));
    // each diagonal raised by a ten-thousandth of itself
    let (a, b, c) = (xx * (1.0 + 1e-4) + 1e-12, yy * (1.0 + 1e-4) + 1e-12, xy);
    let det = a * b - c * c;
    let (g0, g1) = if det.is_finite() && det > 0.0 { ((b * xm - c * ym) / det, (a * ym - c * xm) / det) } else { (xm / a, ym / b) };
    for (v, g) in voices.iter_mut().zip([g0, g1]) {
        let g = if g.is_finite() { g } else { 0.0 };
        for s in v.iter_mut() {
            let t = (f64::from(*s) * g) as f32;
            *s = if t.is_finite() { t } else { 0.0 };
        }
    }
}

/// What [`separate`] did.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Stitch {
    /// Windows run.
    pub windows: usize,
    /// Windows whose outputs were swapped to follow the window before.
    pub swapped: usize,
    /// Windows whose order was a guess: both pairings fit the overlap about as well (a quiet
    /// overlap, or one where the two outputs sound alike).
    pub uncertain: usize,
}

/// Longest audio separated at once, samples at the network's rate (4 hours at 8 kHz).
pub const MAX_SAMPLES: usize = 4 * 3600 * 8000;

/// The two voices of `mix` (mono, at `sep.rate()`), each `mix`'s length: windows from
/// [`windows`], run [`Separator::batch`] at a time, each window's pair ordered as the stitched
/// output before it (the pairing whose outputs correlate more over their overlap) and
/// crossfaded into it with a raised cosine across the overlap. `progress` gets the share done;
/// returning false stops with [`SpeechError::Cancelled`].
pub fn separate(sep: &dyn Separator, mix: &[f32], p: &WindowParams, progress: &mut dyn FnMut(f32) -> bool) -> Result<([Vec<f32>; 2], Stitch), SpeechError> {
    let len = mix.len();
    if len > MAX_SAMPLES {
        return Err(SpeechError::Model(format!("separation: {len} samples is more than the {MAX_SAMPLES} separated at once")));
    }
    let mut out = [vec![0f32; len], vec![0f32; len]];
    let mut st = Stitch::default();
    if len == 0 {
        return Ok((out, st));
    }
    let clean: Vec<f32> = mix.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).collect();
    let wins = windows(len, sep.rate(), p);
    let batch = sep.batch().clamp(1, 64);
    let mut prev_end = 0usize;
    let total = wins.len().max(1) as f32;
    for group in wins.chunks(batch) {
        if !progress(st.windows as f32 / total) {
            return Err(SpeechError::Cancelled);
        }
        let clips: Vec<&[f32]> = group.iter().map(|w| clean.get(w.clone()).unwrap_or(&[])).collect();
        let res = sep.separate_batch(&clips)?;
        if res.len() != group.len() {
            return Err(SpeechError::Model(format!("separation: {} windows in, {} out", group.len(), res.len())));
        }
        for (w, [a, b]) in group.iter().zip(res) {
            let n = w.len();
            if a.len() != n || b.len() != n {
                return Err(SpeechError::Model(format!("separation: a window of {n} samples gave {} and {}", a.len(), b.len())));
            }
            let ov = prev_end.clamp(w.start, w.end) - w.start;
            let [o0, o1] = &mut out;
            let (Some(p0), Some(p1)) = (o0.get_mut(w.clone()), o1.get_mut(w.clone())) else {
                return Err(SpeechError::Model("separation: a window outside the audio".into()));
            };
            let (a, b) = if ov > 0 {
                // how alike each new output is to each old one over the overlap (correlation)
                let corr = |x: &[f32], y: &[f32]| -> f64 {
                    let (mut xy, mut xx, mut yy) = (0f64, 0f64, 0f64);
                    for (u, v) in x.iter().zip(y) {
                        let (u, v) = (f64::from(*u), f64::from(*v));
                        xy += u * v;
                        xx += u * u;
                        yy += v * v;
                    }
                    if xx > 1e-12 && yy > 1e-12 { xy / (xx * yy).sqrt() } else { 0.0 }
                };
                let same = corr(&a[..ov], &p0[..ov]) + corr(&b[..ov], &p1[..ov]);
                let swap = corr(&b[..ov], &p0[..ov]) + corr(&a[..ov], &p1[..ov]);
                // the two pairings about as alike: a guess
                if (same - swap).abs() < 0.2 {
                    st.uncertain += 1;
                }
                if swap > same {
                    st.swapped += 1;
                    (b, a)
                } else {
                    (a, b)
                }
            } else {
                (a, b)
            };
            for (i, ((x, y), (u, v))) in p0.iter_mut().zip(p1.iter_mut()).zip(a.iter().zip(&b)).enumerate() {
                if i < ov {
                    let t = (i as f32 + 0.5) / ov as f32;
                    let g = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                    *x += g * (u - *x);
                    *y += g * (v - *y);
                } else {
                    *x = *u;
                    *y = *v;
                }
            }
            prev_end = w.end;
            st.windows += 1;
        }
    }
    progress(1.0);
    Ok((out, st))
}

/// Scale-invariant signal-to-noise ratio of `est` against `reference`, dB (both made zero-mean;
/// over their common length). −100 when the reference is silent or nothing matches.
pub fn si_snr(est: &[f32], reference: &[f32]) -> f64 {
    let n = est.len().min(reference.len());
    if n == 0 {
        return -100.0;
    }
    let mean = |x: &[f32]| x.iter().take(n).map(|v| f64::from(*v)).sum::<f64>() / n as f64;
    let (me, mr) = (mean(est), mean(reference));
    let (mut dot, mut rr) = (0.0f64, 0.0f64);
    for (e, r) in est.iter().zip(reference).take(n) {
        let (e, r) = (f64::from(*e) - me, f64::from(*r) - mr);
        dot += e * r;
        rr += r * r;
    }
    if !(rr > 0.0 && rr.is_finite() && dot.is_finite()) {
        return -100.0;
    }
    let a = dot / rr;
    let (mut st, mut en) = (0.0f64, 0.0f64);
    for (e, r) in est.iter().zip(reference).take(n) {
        let t = a * (f64::from(*r) - mr);
        st += t * t;
        en += (f64::from(*e) - me - t).powi(2);
    }
    if st <= 0.0 {
        return -100.0;
    }
    (10.0 * (st / en.max(1e-20)).log10()).clamp(-100.0, 200.0)
}

/// The SI-SNR of two estimates against two references, in the pairing that scores best:
/// `(first reference's, second reference's, swapped)`.
pub fn si_snr_pair(est: [&[f32]; 2], refs: [&[f32]; 2]) -> (f64, f64, bool) {
    let same = (si_snr(est[0], refs[0]), si_snr(est[1], refs[1]));
    let swap = (si_snr(est[1], refs[0]), si_snr(est[0], refs[1]));
    if swap.0 + swap.1 > same.0 + same.1 { (swap.0, swap.1, true) } else { (same.0, same.1, false) }
}

/// How [`full_band`] makes each voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Band {
    /// The mixture shared by masks at every frequency: the two voices add up to the mixture.
    Masks,
    /// The network's own (upsampled) output below its band edge, the masked mixture above.
    Hybrid,
    /// The network's output upsampled, nothing above its band.
    Upsampled,
}

/// The two voices at the mixture's `rate`, from `mix` and the network's voices `est` at
/// `est_rate` (see [`Band`]): STFT frames of about 32 ms (Hann, a quarter hop). Below 95 % of the
/// network's Nyquist frequency each bin of the mixture goes to the voices by their power there
/// (`|V₁|² / (|V₁|² + |V₂|²)`); above it, each frame's bins go as the frame's top octave of that
/// band does (its masks weighted by the mixture's power), so a voice keeps its own sibilants and
/// breath. Both outputs are `mix`'s length.
pub fn full_band(mix: &[f32], rate: u32, est: [&[f32]; 2], est_rate: u32, band: Band) -> [Vec<f32>; 2] {
    let len = mix.len();
    let mix: Vec<f32> = mix.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).collect();
    let up = |x: &[f32]| -> Vec<f32> {
        let clean: Vec<f32> = x.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).collect();
        let mut y = filmcraft_audio_dsp::resample::resample_sinc(&clean, est_rate, rate);
        y.resize(len, 0.0);
        y
    };
    let (u0, u1) = (up(est[0]), up(est[1]));
    if band == Band::Upsampled || len == 0 || rate == 0 || est_rate == 0 {
        return [u0, u1];
    }
    // frames of about 32 ms, a power of two
    let n = ((f64::from(rate) * 0.032) as usize).clamp(64, 8192).next_power_of_two();
    let hop = n / 4;
    let fft = filmcraft_audio_dsp::fft::Fft::new(n);
    let win: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
    let bin_hz = f64::from(rate) / n as f64;
    let edge = ((0.95 * f64::from(est_rate) / 2.0) / bin_hz).floor() as usize;
    let edge = edge.min(n / 2 + 1);
    let top = ((f64::from(est_rate) / 4.0) / bin_hz).floor() as usize;
    let top = top.min(edge);
    let half = n / 2;
    let frames = len / hop + 2;
    let mut acc = [vec![0f32; len + n], vec![0f32; len + n]];
    let mut norm = vec![0f32; len + n];
    let (mut xr, mut xi) = (vec![0f32; n], vec![0f32; n]);
    let (mut ar, mut ai) = (vec![0f32; n], vec![0f32; n]);
    let (mut br, mut bi) = (vec![0f32; n], vec![0f32; n]);
    let mut mask = vec![0.5f32; half + 1];
    let at = |x: &[f32], i: isize| -> f32 { usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0) };
    for f in 0..frames {
        // frame f is centred on sample f·hop
        let s0 = (f * hop) as isize - half as isize;
        for i in 0..n {
            let w = win[i];
            let t = s0 + i as isize;
            xr[i] = at(&mix, t) * w;
            ar[i] = at(&u0, t) * w;
            br[i] = at(&u1, t) * w;
            xi[i] = 0.0;
            ai[i] = 0.0;
            bi[i] = 0.0;
        }
        fft.forward(&mut xr, &mut xi);
        fft.forward(&mut ar, &mut ai);
        fft.forward(&mut br, &mut bi);
        let (mut num, mut den) = (0f64, 0f64);
        for k in 0..=half {
            if k >= edge {
                break;
            }
            let pa = ar[k] * ar[k] + ai[k] * ai[k];
            let pb = br[k] * br[k] + bi[k] * bi[k];
            let m = if pa + pb > 1e-20 { pa / (pa + pb) } else { 0.5 };
            mask[k] = m;
            if k >= top {
                let px = f64::from(xr[k] * xr[k] + xi[k] * xi[k]);
                num += f64::from(m) * px;
                den += px;
            }
        }
        let share = if den > 1e-20 { (num / den) as f32 } else { 0.5 };
        for m in mask.iter_mut().skip(edge) {
            *m = share;
        }
        // voice 1's spectrum (both halves: the mask is symmetric)
        for k in 0..n {
            let kk = if k <= half { k } else { n - k };
            let m = mask.get(kk).copied().unwrap_or(0.5);
            match band {
                Band::Hybrid if kk < edge => {
                    // the network's own voices below the edge
                    xr[k] = ar[k];
                    xi[k] = ai[k];
                    ar[k] = br[k];
                    ai[k] = bi[k];
                }
                _ => {
                    let (r, i) = (xr[k], xi[k]);
                    xr[k] = m * r;
                    xi[k] = m * i;
                    ar[k] = (1.0 - m) * r;
                    ai[k] = (1.0 - m) * i;
                }
            }
        }
        fft.inverse(&mut xr, &mut xi);
        fft.inverse(&mut ar, &mut ai);
        let scale = 1.0 / n as f32;
        for i in 0..n {
            let t = s0 + i as isize;
            let Some(t) = usize::try_from(t).ok().filter(|t| *t < len) else { continue };
            let w = win[i];
            acc[0][t] += xr[i] * scale * w;
            acc[1][t] += ar[i] * scale * w;
            norm[t] += w * w;
        }
    }
    let [mut v0, mut v1] = acc;
    v0.truncate(len);
    v1.truncate(len);
    for ((a, b), w) in v0.iter_mut().zip(v1.iter_mut()).zip(&norm) {
        let g = if *w > 1e-6 { 1.0 / w } else { 0.0 };
        *a *= g;
        *b *= g;
    }
    [v0, v1]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(len: usize, rate: u32, hz: f32, amp: f32) -> Vec<f32> {
        (0..len).map(|i| amp * (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin()).collect()
    }

    /// A perfect separator of known sources that answers each window in a random order (the
    /// windows come in the order of `plan`).
    struct Oracle {
        a: Vec<f32>,
        b: Vec<f32>,
        mix: Vec<f32>,
        plan: Vec<Range<usize>>,
        next: std::sync::Mutex<usize>,
        seed: std::sync::Mutex<u64>,
    }

    impl Separator for Oracle {
        fn rate(&self) -> u32 {
            8000
        }
        fn batch(&self) -> usize {
            3
        }
        fn separate_batch(&self, windows: &[&[f32]]) -> Result<Vec<[Vec<f32>; 2]>, SpeechError> {
            let mut out = Vec::new();
            for w in windows {
                let mut next = self.next.lock().unwrap();
                let r = self.plan[*next].clone();
                *next += 1;
                assert_eq!(w, &&self.mix[r.clone()]);
                let a = self.a[r.clone()].to_vec();
                let b = self.b[r].to_vec();
                let mut s = self.seed.lock().unwrap();
                *s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                out.push(if (*s >> 33) & 1 == 1 { [b, a] } else { [a, b] });
            }
            Ok(out)
        }
    }

    #[test]
    fn windows_cover_the_audio_at_one_length() {
        let p = WindowParams { window: 1.0, overlap: 0.25 };
        assert!(windows(0, 8000, &p).is_empty());
        assert_eq!(windows(5000, 8000, &p), vec![0..5000]);
        let w = windows(30_000, 8000, &p);
        assert!(w.iter().all(|r| r.len() == 8000));
        assert_eq!(w.first().unwrap().start, 0);
        assert_eq!(w.last().unwrap().end, 30_000);
        for pair in w.windows(2) {
            assert!(pair[1].start > pair[0].start && pair[1].start < pair[0].end, "{pair:?}");
        }
        // hostile settings stay sane
        let odd = WindowParams { window: f64::NAN, overlap: f64::INFINITY };
        let w = windows(100_000, 8000, &odd);
        assert!(!w.is_empty() && w.last().unwrap().end == 100_000);
        let w = windows(100, 0, &p);
        assert!(!w.is_empty() && w.iter().all(|r| r.end <= 100) && w.last().unwrap().end == 100);
    }

    #[test]
    fn stitching_keeps_each_voice_in_its_stream() {
        let rate = 8000;
        let len = 8000 * 20 + 123;
        // two voices that come and go, so some overlaps hold one voice only
        let gate = |i: usize, period: usize| if (i / period).is_multiple_of(2) { 1.0 } else { 0.1 };
        let a: Vec<f32> = tone(len, rate, 220.0, 0.3).iter().enumerate().map(|(i, v)| v * gate(i, 13_000)).collect();
        let b: Vec<f32> = tone(len, rate, 330.0, 0.2).iter().enumerate().map(|(i, v)| v * gate(i + 5000, 9_000)).collect();
        let mix: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
        let p = WindowParams { window: 3.0, overlap: 1.0 };
        let plan = windows(len, rate, &p);
        let o = Oracle { a: a.clone(), b: b.clone(), mix: mix.clone(), plan: plan.clone(), next: Default::default(), seed: std::sync::Mutex::new(7) };
        let mut seen = Vec::new();
        let ([x, y], st) = separate(&o, &mix, &p, &mut |f| {
            seen.push(f);
            true
        })
        .unwrap();
        assert_eq!((x.len(), y.len()), (len, len));
        assert_eq!(st.windows, plan.len());
        assert!(st.swapped > 0, "the oracle swaps some windows");
        let (s0, s1, _) = si_snr_pair([&x, &y], [&a, &b]);
        assert!(s0 > 60.0 && s1 > 60.0, "{s0} {s1}");
        assert_eq!(seen.last().copied(), Some(1.0));
        // stopping
        *o.next.lock().unwrap() = 0;
        let e = separate(&o, &mix, &p, &mut |_| false).unwrap_err();
        assert_eq!(e, SpeechError::Cancelled);
    }

    struct Broken(usize);

    impl Separator for Broken {
        fn rate(&self) -> u32 {
            8000
        }
        fn separate_batch(&self, windows: &[&[f32]]) -> Result<Vec<[Vec<f32>; 2]>, SpeechError> {
            Ok(windows.iter().map(|w| [vec![0.0; w.len() + self.0], vec![f32::NAN; w.len()]]).take(1).collect())
        }
    }

    #[test]
    fn a_misbehaving_network_is_an_error_not_a_panic() {
        let mix = vec![0.1f32; 8000 * 3];
        assert!(separate(&Broken(5), &mix, &WindowParams::default(), &mut |_| true).is_err());
        // empty audio is two empty voices
        let ([a, b], st) = separate(&Broken(0), &[], &WindowParams::default(), &mut |_| true).unwrap();
        assert!(a.is_empty() && b.is_empty() && st.windows == 0);
    }

    #[test]
    fn voices_are_brought_to_the_mixture_s_level_and_sign() {
        let a = tone(4000, 8000, 200.0, 0.3);
        let b = tone(4000, 8000, 470.0, 0.1);
        let mix: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
        let mut v = [a.iter().map(|x| x * -31.0).collect::<Vec<f32>>(), b.iter().map(|x| x * 7.0).collect()];
        fit_to_mixture(&mix, &mut v);
        let worst = v[0].iter().zip(&a).chain(v[1].iter().zip(&b)).map(|(p, q)| (p - q).abs()).fold(0f32, f32::max);
        assert!(worst < 1e-3, "{worst}");
        // two identical outputs, silence, hostile values: finite
        let mut same = [a.clone(), a.clone()];
        fit_to_mixture(&mix, &mut same);
        assert!(same.iter().flatten().all(|x| x.is_finite()));
        let mut quiet = [vec![0.0; 10], vec![f32::MAX; 10]];
        fit_to_mixture(&[f32::NAN; 10], &mut quiet);
        assert!(quiet.iter().flatten().all(|x| x.is_finite()));
    }

    #[test]
    fn si_snr_measures() {
        let r = tone(8000, 8000, 200.0, 0.5);
        assert!(si_snr(&r, &r) > 100.0);
        let scaled: Vec<f32> = r.iter().map(|v| v * -3.0).collect();
        assert!(si_snr(&scaled, &r) > 100.0, "scale does not matter");
        let noisy: Vec<f32> = r.iter().zip(tone(8000, 8000, 1234.0, 0.05)).map(|(a, b)| a + b).collect();
        assert!((si_snr(&noisy, &r) - 20.0).abs() < 0.5, "{}", si_snr(&noisy, &r));
        assert_eq!(si_snr(&[], &r), -100.0);
        assert_eq!(si_snr(&r, &[0.0; 100]), -100.0);
        assert_eq!(si_snr(&[f32::NAN; 10], &r), -100.0);
    }

    #[test]
    fn full_band_masks_add_up_to_the_mixture() {
        let rate = 48_000;
        let len = rate as usize * 2;
        // voice A: a low tone, one in the network's top octave and one above its band; voice B:
        // a mid tone
        let a: Vec<f32> =
            tone(len, rate, 300.0, 0.3).iter().zip(tone(len, rate, 3000.0, 0.1)).zip(tone(len, rate, 6000.0, 0.05)).map(|((x, y), z)| x + y + z).collect();
        let b = tone(len, rate, 1100.0, 0.3);
        let mix: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
        // the network's view: each voice at 8 kHz (the 6 kHz part is beyond it)
        let a8 = filmcraft_audio_dsp::resample::resample_sinc(&a, rate, 8000);
        let b8 = filmcraft_audio_dsp::resample::resample_sinc(&b, rate, 8000);
        let [x, y] = full_band(&mix, rate, [&a8, &b8], 8000, Band::Masks);
        assert_eq!((x.len(), y.len()), (len, len));
        let worst = x.iter().zip(&y).zip(&mix).map(|((p, q), m)| (p + q - m).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-4, "the voices add up to the mixture ({worst})");
        let up = full_band(&mix, rate, [&a8, &b8], 8000, Band::Upsampled);
        let hybrid = full_band(&mix, rate, [&a8, &b8], 8000, Band::Hybrid);
        // the masks give voice A its 6 kHz part (it owns the top octave), upsampling cannot
        let mid = len / 4..3 * len / 4;
        let s_mask = si_snr(&x[mid.clone()], &a[mid.clone()]);
        let s_up = si_snr(&up[0][mid.clone()], &a[mid.clone()]);
        let s_hyb = si_snr(&hybrid[0][mid.clone()], &a[mid.clone()]);
        assert!(s_mask > s_up + 5.0, "masks {s_mask}, upsampled {s_up}");
        assert!(s_hyb > s_up + 5.0, "hybrid {s_hyb}, upsampled {s_up}");
        assert!(si_snr(&y[mid.clone()], &b[mid]) > 20.0);
        // hostile input
        let [p, q] = full_band(&[f32::NAN; 1000], rate, [&[f32::INFINITY; 10], &[]], 8000, Band::Masks);
        assert!(p.len() == 1000 && p.iter().chain(&q).all(|v| v.is_finite()));
        let [p, _] = full_band(&mix, 0, [&a8, &b8], 0, Band::Masks);
        assert!(p.len() == len);
        let [p, q] = full_band(&[], rate, [&a8, &b8], 8000, Band::Hybrid);
        assert!(p.is_empty() && q.is_empty());
    }
}
