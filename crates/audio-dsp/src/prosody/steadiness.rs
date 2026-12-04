//! How steady a voice is: what a listener calls "shaky", as numbers.
//!
//! [`Steadiness`] of mono speech, from its [`PitchTrack`] and the waveform's own glottal cycles:
//!
//! | measure | what it is |
//! |---|---|
//! | `jitter_pct` | cycle-to-cycle variation of the pitch period: each period against the mean of itself and its two neighbours, over the mean period, % (the *relative average perturbation*, which a steady glide of the pitch does not count towards) |
//! | `shimmer_pct` | the same for the cycles' amplitudes (their RMS), % (the three-point *amplitude perturbation quotient*) |
//! | `hnr_db` | harmonics to noise: the median over the cycles of `10·log₁₀(r / (1 − r))`, `r` the normalised correlation of a cycle with the next. Lower is hoarser, buzzier or noisier |
//! | `wobble_cents` | the F0 contour's movement about its own 110 ms trend, RMS, cents: flutter faster than intonation moves |
//! | `jumps_per_s` | F0 steps of more than three semitones between neighbouring frames, per voiced second: breaks and octave slips |
//! | `voiced_fraction` | voiced frames over the frames with speech level |
//! | `short_runs` | the share of voiced stretches shorter than 60 ms: voicing that flickers |
//!
//! [`wobble`] gives the wobble frame by frame and [`steadying`] the share of it to take out for
//! a target: [`super::Shape::steady`] reshapes a voice's pitch by that much towards its own
//! trend (a vocoder adds wobble to a low voice: measured, IndicF5's adds a quarter to a male
//! speaker's own), leaving its intonation, its timing and its timbre as they are.
//!
//! **Cycles** are found by waveform matching (as Boersma's cross-correlation method measures
//! periods, IFA Proceedings 1993): from the start of a voiced run, the lag near the tracked
//! period at which the next stretch of one period correlates best with this one, refined by a
//! parabola through the peak, is the cycle's period; the walk goes on from there. A pair of
//! neighbouring cycles whose periods differ by more than a factor of 1.3, or amplitudes by more
//! than 1.6, is a break, not perturbation, and is left out of jitter and shimmer (the usual
//! limits).
//!
//! The measures compare like with like: two recordings of one speaker, or a synthesized reading
//! against the speaker's own speech. Running speech reads higher than a held vowel (consonants
//! perturb the cycles around them), and a noisy recording has a lower `hnr_db` than a clean one.

use super::{HOP_S, PitchSettings, PitchTrack, ProsodyError, check_input, quantile, track};

/// Voiced runs shorter than this many frames are not walked for cycles.
const MIN_CYCLE_RUN: usize = 5;
/// The period searched around the tracked one, as factors of it.
const SEARCH: (f64, f64) = (0.8, 1.25);
/// Neighbouring periods further apart than this factor are a break.
const MAX_PERIOD_FACTOR: f64 = 1.3;
/// Neighbouring amplitudes further apart than this factor are a break.
const MAX_AMPLITUDE_FACTOR: f64 = 1.6;
/// Half the window of the F0 trend, frames (110 ms in all).
const TREND_HALF: usize = 5;
/// An F0 step over this between neighbouring frames is a jump, semitones.
const JUMP_ST: f64 = 3.0;
/// Voiced runs under this many frames are short.
const SHORT_RUN: usize = 6;
/// Frames this far under the loud ones are not speech, dB.
const SPEECH_FLOOR_DB: f64 = 30.0;
/// Most cycles walked (a guard: two hours of speech at 500 Hz is 3.6 million).
const MAX_CYCLES: usize = 4_000_000;

/// The steadiness of a stretch of speech (see the module docs). Measures without enough voiced
/// speech to judge are 0, and `cycles` says how much there was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steadiness {
    /// Voiced frames, seconds.
    pub voiced_seconds: f64,
    /// Glottal cycles measured.
    pub cycles: usize,
    /// Period perturbation (three-point), %.
    pub jitter_pct: f64,
    /// Amplitude perturbation (three-point), %.
    pub shimmer_pct: f64,
    /// Harmonics to noise, dB (median over the cycles).
    pub hnr_db: f64,
    /// F0 about its 110 ms trend, RMS, cents.
    pub wobble_cents: f64,
    /// F0 jumps over three semitones per voiced second.
    pub jumps_per_s: f64,
    /// Voiced over speech frames, 0…1.
    pub voiced_fraction: f64,
    /// Share of the voiced runs shorter than 60 ms, 0…1.
    pub short_runs: f64,
}

impl Steadiness {
    /// One number for ranking readings of the same words in the same voice, lower is steadier:
    /// jitter, shimmer and wobble, each over a typical value for running speech (1 %, 6 %, 35
    /// cents), plus jumps (one a second counts as much as typical jitter). Not a quality
    /// score across voices or recordings.
    pub fn shakiness(&self) -> f64 {
        let part = |v: f64, typical: f64| if v.is_finite() && v > 0.0 { v / typical } else { 0.0 };
        (part(self.jitter_pct, 1.0) + part(self.shimmer_pct, 6.0) + part(self.wobble_cents, 35.0)) / 3.0 + part(self.jumps_per_s, 3.0)
    }
}

/// The steadiness of `x` (mono at `rate`), tracking its pitch with `s`.
pub fn steadiness(x: &[f32], rate: u32, s: &PitchSettings) -> Result<Steadiness, ProsodyError> {
    let t = track(x, rate, s)?;
    steadiness_of(x, rate, &t)
}

/// One glottal cycle: its period (samples), its RMS and its correlation with the next.
#[derive(Clone, Copy)]
struct Cycle {
    period: f64,
    amplitude: f64,
    r: f64,
}

/// The steadiness of `x` (mono at `rate`) whose pitch track is `t`.
pub fn steadiness_of(x: &[f32], rate: u32, t: &PitchTrack) -> Result<Steadiness, ProsodyError> {
    check_input(x.len(), rate)?;
    let hop = if t.hop.is_finite() && t.hop > 0.0 { t.hop } else { HOP_S };
    let mut out = Steadiness::default();
    if t.is_empty() || x.is_empty() {
        return Ok(out);
    }
    let voiced = t.voiced();
    out.voiced_seconds = voiced as f64 * hop;
    // speech frames: within SPEECH_FLOOR_DB of the loud ones
    let levels: Vec<f64> = t.level_db.iter().map(|l| f64::from(*l)).collect();
    if let Some(loud) = quantile(&levels, 0.95) {
        let speech = levels.iter().zip(&t.f0).filter(|(l, f)| **l >= loud - SPEECH_FLOOR_DB || f.is_some()).count();
        out.voiced_fraction = if speech > 0 { (voiced as f64 / speech as f64).min(1.0) } else { 0.0 };
    }
    let runs = t.runs();
    if !runs.is_empty() {
        out.short_runs = runs.iter().filter(|(a, b)| b - a + 1 < SHORT_RUN).count() as f64 / runs.len() as f64;
    }
    let (wobble, jumps) = contour(t, &runs);
    out.wobble_cents = wobble;
    out.jumps_per_s = if out.voiced_seconds > 0.0 { jumps as f64 / out.voiced_seconds } else { 0.0 };

    // the cycles of every voiced run, and their perturbation
    let sr = f64::from(rate);
    let (mut period_dev, mut period_sum, mut amp_dev, mut amp_sum, mut triples) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0usize);
    let mut rs: Vec<f64> = Vec::new();
    let mut budget = MAX_CYCLES;
    for (a, b) in runs {
        if b - a + 1 < MIN_CYCLE_RUN || budget == 0 {
            continue;
        }
        let cycles = walk(x, sr, hop, t, a, b, budget);
        budget = budget.saturating_sub(cycles.len());
        out.cycles += cycles.len();
        rs.extend(cycles.iter().map(|c| c.r));
        for w in cycles.windows(3) {
            let [p, c, n] = w else { continue };
            let steady = |u: f64, v: f64, factor: f64| u > 0.0 && v > 0.0 && u.max(v) <= factor * u.min(v);
            if !(steady(p.period, c.period, MAX_PERIOD_FACTOR) && steady(c.period, n.period, MAX_PERIOD_FACTOR)) {
                continue;
            }
            if !(steady(p.amplitude, c.amplitude, MAX_AMPLITUDE_FACTOR) && steady(c.amplitude, n.amplitude, MAX_AMPLITUDE_FACTOR)) {
                continue;
            }
            period_dev += (c.period - (p.period + c.period + n.period) / 3.0).abs();
            period_sum += c.period;
            amp_dev += (c.amplitude - (p.amplitude + c.amplitude + n.amplitude) / 3.0).abs();
            amp_sum += c.amplitude;
            triples += 1;
        }
    }
    if triples > 0 && period_sum > 0.0 && amp_sum > 0.0 {
        out.jitter_pct = 100.0 * period_dev / period_sum;
        out.shimmer_pct = 100.0 * amp_dev / amp_sum;
    }
    if let Some(r) = quantile(&rs, 0.5) {
        let r = r.clamp(1e-3, 0.9999);
        out.hnr_db = 10.0 * (r / (1.0 - r)).log10();
    }
    Ok(out)
}

/// The F0 of each frame of `t` as log₂ Hz (`None` where unvoiced or not a pitch).
fn log2_f0(t: &PitchTrack) -> Vec<Option<f64>> {
    t.f0.iter().map(|f| f.map(f64::from).filter(|f| *f > 0.0 && f.is_finite()).map(f64::log2)).collect()
}

/// How far each frame's F0 is from the trend of the contour around it, cents: the wobble,
/// frame by frame. The trend is the mean over a symmetric window of up to 110 ms within the
/// frame's voiced run (so a steady glide is its own trend); `None` where there is no pitch, at
/// the two frames at either end of a run, and where the step is a jump, not wobble.
pub fn wobble(t: &PitchTrack) -> Vec<Option<f64>> {
    let lf = log2_f0(t);
    let at = |i: usize| lf.get(i).copied().flatten();
    let mut out = vec![None; t.len()];
    for (a, b) in t.runs() {
        for i in a..=b {
            let half = TREND_HALF.min(i - a).min(b - i);
            if half < 2 {
                continue;
            }
            let window: Vec<f64> = (i - half..=i + half).filter_map(at).collect();
            let (Some(c), false) = (at(i), window.is_empty()) else { continue };
            let cents = 1200.0 * (c - window.iter().sum::<f64>() / window.len() as f64);
            if cents.abs() < 100.0 * JUMP_ST
                && let Some(o) = out.get_mut(i)
            {
                *o = Some(cents);
            }
        }
    }
    out
}

/// The RMS of [`wobble`] over the frames that have one, cents (0 without any).
pub fn wobble_cents(t: &PitchTrack) -> f64 {
    let w: Vec<f64> = wobble(t).into_iter().flatten().collect();
    if w.is_empty() { 0.0 } else { (w.iter().map(|c| c * c).sum::<f64>() / w.len() as f64).sqrt() }
}

/// What reshaping the pitch realises of the wobble it is asked to take out (measured on
/// IndicF5 readings: half of it asked for took the RMS from 30.3 to 21.3 cents, all of it to
/// 16.1; the rest is the tracker's own noise and what overlap-add leaves).
const STEADYING_YIELD: f64 = 0.6;
/// Most of the wobble ever taken out: speech without any sounds synthetic.
pub const MAX_STEADYING: f64 = 0.8;

/// The share of a contour's wobble to take out ([`super::Shape::steady`]) so that a wobble of
/// `wobble_cents` comes down to `target_cents`: 0 when it is there already (or either is not a
/// positive number), at most [`MAX_STEADYING`].
pub fn steadying(wobble_cents: f64, target_cents: f64) -> f64 {
    if !(wobble_cents.is_finite() && target_cents.is_finite() && wobble_cents > 0.0 && target_cents > 0.0) || wobble_cents <= target_cents {
        return 0.0;
    }
    ((1.0 - target_cents / wobble_cents) / STEADYING_YIELD).clamp(0.0, MAX_STEADYING)
}

/// The F0 contour's wobble about its trend (RMS, cents) and its jumps.
fn contour(t: &PitchTrack, runs: &[(usize, usize)]) -> (f64, usize) {
    let lf = log2_f0(t);
    let at = |i: usize| lf.get(i).copied().flatten();
    let mut jumps = 0usize;
    for &(a, b) in runs {
        for i in a + 1..=b {
            if let (Some(p), Some(c)) = (at(i - 1), at(i))
                && 12.0 * (c - p).abs() > JUMP_ST
            {
                jumps += 1;
            }
        }
    }
    (wobble_cents(t), jumps)
}

/// The cycles of the voiced run of frames `a..=b`, at most `budget`.
fn walk(x: &[f32], sr: f64, hop: f64, t: &PitchTrack, a: usize, b: usize, budget: usize) -> Vec<Cycle> {
    let mut out = Vec::new();
    let end = (((b + 1) as f64 * hop * sr) as usize).min(x.len());
    let mut pos = a as f64 * hop * sr;
    let sample = |i: usize| x.get(i).copied().map(f64::from).filter(|v| v.is_finite()).unwrap_or(0.0);
    while out.len() < budget {
        let frame = ((pos / sr / hop).round() as usize).clamp(a, b);
        let Some(f0) = t.f0.get(frame).copied().flatten().map(f64::from).filter(|f| f.is_finite() && *f > 0.0) else { break };
        let period = sr / f0;
        let start = pos.round() as usize;
        let width = period.round() as usize;
        let (lo, hi) = ((period * SEARCH.0).floor() as usize, (period * SEARCH.1).ceil() as usize);
        if width < 4 || lo < 2 || start + hi + 1 + width > end {
            break;
        }
        let e0: f64 = (0..width).map(|k| sample(start + k) * sample(start + k)).sum();
        // the normalised correlation of this cycle with the stretch `lag` on
        let corr = |lag: usize| -> f64 {
            let (mut dot, mut e1) = (0.0f64, 0.0f64);
            for k in 0..width {
                let (u, v) = (sample(start + k), sample(start + lag + k));
                dot += u * v;
                e1 += v * v;
            }
            if e0 > 0.0 && e1 > 0.0 { dot / (e0 * e1).sqrt() } else { 0.0 }
        };
        let (mut best, mut best_r) = (lo, f64::NEG_INFINITY);
        for lag in lo..=hi {
            let r = corr(lag);
            if r > best_r {
                (best, best_r) = (lag, r);
            }
        }
        // a parabola through the peak and its neighbours
        let (l, c, r) = (corr(best - 1), best_r, corr(best + 1));
        let denom = l - 2.0 * c + r;
        let shift = if denom < -1e-12 { (0.5 * (l - r) / denom).clamp(-0.5, 0.5) } else { 0.0 };
        let measured = best as f64 + shift;
        out.push(Cycle { period: measured, amplitude: (e0 / width as f64).sqrt(), r: best_r.clamp(0.0, 1.0) });
        pos += measured;
    }
    out
}

#[cfg(test)]
#[path = "steadiness_tests.rs"]
mod tests;
