//! The seed check: is a recording made for cloning a voice good enough to make the voice from,
//! and if not, what should the speaker change before recording again?
//!
//! A seed is one take of a speaker reading a script ([`BUILTIN_SCRIPT`]) into a phone: English
//! for VoxCPM2, Malayalam for IndicF5, short passages in distinct deliveries. The check measures
//! it and gives a go or no-go with a fix for every finding ([`judge`]); every threshold is a
//! named field of [`Limits`].
//!
//! **The signal** ([`measure`], mono samples at any rate; the engine decodes at 48 kHz):
//!
//! - *Level*: integrated loudness (LUFS), the sample peak, and clipping as a pile-up of samples
//!   at the peak — the samples within 5 % of the peak against those in the 10 % below it. Speech
//!   thins out towards its peak (about a quarter as many); clipped or hard-limited speech piles
//!   up there (as many, or more). It works at any level, so a recording clipped in the phone and
//!   turned down afterwards is still found.
//! - *Noise*: the level of the quieter half of the pauses against the level of the speech, and
//!   whether the pauses are digitally silent (a noise gate or the phone's voice isolation).
//! - *Hum*: the median spectrum of the pauses (windows of about 0.17 s) at the harmonics of 50
//!   and 60 Hz against the 25 Hz either side of each.
//! - *Room echo* ([`decay_time`]): a blind decay-time estimate. Wherever the level (20 ms
//!   windows every 5 ms) falls at least [`DECAY_FALL_DB`] from a peak of speech without rising
//!   again, a line is fitted to the fall between 5 and 25 dB under the peak and extrapolated to
//!   60 dB. Speech stops slower than a room decays or as fast, never faster, so the estimate is
//!   the lower quartile of those times. It is not a measured RT60: it needs pauses, at least
//!   [`Limits::decay_min_snr_db`] of signal over the noise and [`DECAY_MIN_FALLS`] falls, it
//!   reads no lower than about 0.1 s (the windows), and a close microphone hides part of the
//!   room (the direct sound stops at once, the room's part decays under it).
//! - *Bandwidth*: the highest frequency whose long-term level in the speech is within 45 dB of
//!   its 300–3000 Hz level. A call or a messaging app's audio stops at 3.5–8 kHz.
//!
//! **The words** (the caller hears each utterance with its speech models and gives
//! [`Utterance`]s): the seconds of speech per language, and with a [`Script`] every passage is
//! found in what was heard ([`read_passages`]: the script's characters aligned inside the heard
//! ones, so words heard before and after cost nothing), every sentence is read, stumbled or
//! missing, with the pause after it and the stretch of the recording it is in — which gives
//! IndicF5 references their exact words ([`script_words`]) and a reference per delivery
//! ([`reference_of`]).
//!
//! Pure functions: no model here.

use serde::Serialize;

use super::signal::{self, Span};
use super::{Bounds, Target};
use crate::TtsError;

/// The reading script shipped with the app (`docs/voice-recording.md` shows the same words).
pub const BUILTIN_SCRIPT: &str = include_str!("seed-script.txt");

/// A fall of the level this deep (dB) is fitted for the decay time.
pub const DECAY_FALL_DB: f64 = 15.0;
/// The fewest falls an estimate is made from.
pub const DECAY_MIN_FALLS: usize = 6;
/// Largest script read: passages, sentences a passage, characters a sentence.
const MAX_PASSAGES: usize = 200;
const MAX_SENTENCES: usize = 40;
const MAX_SENTENCE_CHARS: usize = 600;
/// Longest passage and longest heard text aligned, comparable characters (the alignment is their
/// product).
const MAX_PASSAGE_CHARS: usize = 900;
const MAX_HEARD_CHARS: usize = 16_000;
/// Readings of one passage looked for (takes).
const MAX_TAKES: usize = 4;

/// Every threshold of the seed check, in one place. [`Limits::DEFAULT`] is what the check uses;
/// a report carries the limits it was judged by.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    /// Quieter than this (LUFS) the speech is too far from the phone: a warning, and under
    /// `lufs_too_quiet` a no-go.
    pub lufs_quiet: f64,
    pub lufs_too_quiet: f64,
    /// Samples at the peak over samples just under it ([`Signal::clip_pileup`]): from here the
    /// loud words are clipped or limited.
    pub clip_pileup: f64,
    /// The fewest samples at the peak that count as clipping (one loud word is not).
    pub clip_min_samples: usize,
    /// From this share of all samples at the peak, clipping is a no-go (under it a warning).
    pub clip_share_block: f64,
    /// Speech over the noise in the pauses, dB: under `snr_low` a warning, under `snr_too_low`
    /// a no-go.
    pub snr_low_db: f64,
    pub snr_too_low_db: f64,
    /// A hum is a mains harmonic this far (dB) over the spectrum around it, in two harmonics, or
    /// `hum_single_db` in one.
    pub hum_prominence_db: f64,
    pub hum_single_db: f64,
    /// A hum closer to the speech level than this (dB) is a warning; closer than
    /// `hum_block_under_speech_db` a no-go.
    pub hum_warn_under_speech_db: f64,
    pub hum_block_under_speech_db: f64,
    /// A share of tonal, loud pause frames from here on is music or a television.
    pub tonal_share: f64,
    /// Pause frames under this level (dBFS) and this far (dB) under the speech are digitally
    /// silent (no microphone is that quiet); from `gated_share` of the pauses, a noise gate or
    /// voice isolation is on.
    pub gated_floor_db: f64,
    pub gated_under_speech_db: f64,
    pub gated_share: f64,
    /// The decay time is estimated only with this much signal over the noise, dB.
    pub decay_min_snr_db: f64,
    /// A decay time over `echo_s` is an echoing room (a warning), over `echo_too_long_s` a no-go.
    pub echo_s: f64,
    pub echo_too_long_s: f64,
    /// Bandwidth under `bandwidth_low_hz` is a warning, under `bandwidth_too_low_hz` a no-go
    /// (IndicF5 works to 12 kHz, VoxCPM2 hears its sample to 8 kHz; a call stops at 3.5–4 kHz,
    /// a wideband call at 7 kHz, a messaging app's voice note at 8 kHz).
    pub bandwidth_low_hz: f64,
    pub bandwidth_too_low_hz: f64,
    /// Seconds of speech per language: under `language_short_s` a warning, under
    /// `language_too_short_s` a no-go (a reference and held-out speech to audition against).
    pub language_short_s: f64,
    pub language_too_short_s: f64,
    /// Silences shorter than this (seconds) join phrases into one utterance, and a sentence
    /// followed by less has no pause after it.
    pub sentence_pause_s: f64,
    /// From this share of sentences without a pause after them, a warning.
    pub pauses_missing_share: f64,
    /// Speech this long (seconds) without a pause cannot be cut into an IndicF5 reference.
    pub unbroken_s: f64,
    /// A script sentence is read when at most this share of its characters was missed or heard
    /// as others (speech models mishear some themselves), and missing over
    /// `sentence_missing_error`; between the two it was stumbled over (or badly misheard).
    pub sentence_read_error: f64,
    pub sentence_missing_error: f64,
    /// Words heard inside a sentence that are not its own, as a share of its characters: over
    /// this it was stumbled over (started again, something said in between).
    pub sentence_extra: f64,
    /// A passage is found when at most this share of its characters was missed or misheard.
    pub passage_found_error: f64,
    /// From this share of script sentences missing, a no-go (fewer: a warning).
    pub missing_share_block: f64,
    /// ECAPA speaker similarity to the existing voice: under `speaker_unsure` a warning, under
    /// `speaker_other` a no-go (different speakers measure 0.06–0.13, the same speaker in
    /// another room 0.37 and more: `filmcraft-speech`'s README, "The voice gate").
    pub speaker_unsure: f64,
    pub speaker_other: f64,
}

impl Limits {
    pub const DEFAULT: Limits = Limits {
        lufs_quiet: -30.0,
        lufs_too_quiet: -40.0,
        clip_pileup: 0.8,
        clip_min_samples: 40,
        clip_share_block: 0.0002,
        snr_low_db: 30.0,
        snr_too_low_db: 20.0,
        hum_prominence_db: 12.0,
        hum_single_db: 20.0,
        hum_warn_under_speech_db: 55.0,
        hum_block_under_speech_db: 40.0,
        tonal_share: 0.3,
        gated_floor_db: -85.0,
        gated_under_speech_db: 70.0,
        gated_share: 0.3,
        decay_min_snr_db: 20.0,
        echo_s: 0.5,
        echo_too_long_s: 0.8,
        bandwidth_low_hz: 11_000.0,
        bandwidth_too_low_hz: 7_000.0,
        language_short_s: 45.0,
        language_too_short_s: 20.0,
        sentence_pause_s: 0.4,
        pauses_missing_share: 0.25,
        unbroken_s: 13.0,
        sentence_read_error: 0.3,
        sentence_missing_error: 0.6,
        sentence_extra: 0.35,
        passage_found_error: 0.5,
        missing_share_block: 0.2,
        speaker_unsure: 0.35,
        speaker_other: 0.25,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Limits::DEFAULT
    }
}

/// A hum in the pauses.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hum {
    /// 50 or 60: the mains frequency its harmonics are of.
    pub mains_hz: f64,
    /// Its strongest harmonic, Hz.
    pub strongest_hz: f64,
    /// That harmonic over the spectrum around it, dB.
    pub prominence_db: f64,
    /// Harmonics found.
    pub harmonics: usize,
    /// The level of the harmonics together, dBFS.
    pub level_db: f64,
}

/// What the samples of a seed measure (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signal {
    pub seconds: f64,
    /// Seconds of speech (the pauses left out).
    pub speech_seconds: f64,
    pub lufs: f64,
    pub peak_db: f64,
    /// Samples within 5 % of the peak over those in the 10 % under it.
    pub clip_pileup: f64,
    /// Samples within 5 % of the peak, and their share of all samples.
    pub clip_samples: usize,
    pub clip_share: f64,
    /// Mean level of the speech, dBFS.
    pub speech_db: f64,
    /// The floor: the quieter half of the pauses, dBFS.
    pub noise_db: f64,
    pub snr_db: f64,
    /// Share of the pause frames that are digitally silent.
    pub silent_share: f64,
    pub hum: Option<Hum>,
    /// Share of the pauses that are tonal and loud (music, a television).
    pub tonal: f64,
    /// The decay-time estimate, seconds, and the falls it is from.
    pub decay_s: Option<f64>,
    pub decays: usize,
    pub bandwidth_hz: f64,
    /// The longest stretch of speech without a pause of [`signal::MIN_PAUSE_S`], seconds.
    pub longest_phrase_s: f64,
}

fn finite(v: f32) -> f64 {
    if v.is_finite() { f64::from(v) } else { 0.0 }
}

fn db(power: f64) -> f64 {
    10.0 * (power + 1e-12).log10()
}

/// A percentile (0…1) of values (sorted here).
fn percentile(v: &mut [f64], p: f64) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        return None;
    }
    v.get(((n - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize).copied()
}

/// The pile-up at the peak: `(ratio, samples at the peak, peak)` — the samples within 5 % of
/// the peak over those in the 10 % under it.
pub fn clip_pileup(x: &[f32]) -> (f64, usize, f64) {
    let peak = x.iter().fold(0f64, |m, v| m.max(finite(*v).abs()));
    if peak <= 1e-4 {
        return (0.0, 0, peak);
    }
    let (mut top, mut under) = (0usize, 0usize);
    for v in x {
        let a = finite(*v).abs() / peak;
        if a >= 0.95 {
            top += 1;
        } else if a >= 0.85 {
            under += 1;
        }
    }
    (top as f64 / under.max(1) as f64, top, peak)
}

/// The mean (or, `median`, the per-bin median) power spectrum of Hann windows of `n` samples of
/// `x` starting at `starts`; `None` without a whole window. `n` must be a power of two.
fn spectrum(x: &[f32], starts: &[usize], n: usize, median: bool) -> Option<Vec<f64>> {
    if n < 2 || !n.is_power_of_two() {
        return None;
    }
    let fft = filmcraft_audio_dsp::fft::Fft::new(n);
    let window: Vec<f32> = (0..n).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos()) as f32).collect();
    let (mut re, mut im) = (vec![0f32; n], vec![0f32; n]);
    let bins = n / 2 + 1;
    let mut all: Vec<Vec<f64>> = Vec::new();
    for s in starts {
        let Some(w) = s.checked_add(n).and_then(|e| x.get(*s..e)) else { continue };
        for ((r, i), (v, h)) in re.iter_mut().zip(im.iter_mut()).zip(w.iter().zip(&window)) {
            *r = if v.is_finite() { v * h } else { 0.0 };
            *i = 0.0;
        }
        fft.forward(&mut re, &mut im);
        all.push(re.iter().zip(&im).take(bins).map(|(r, i)| f64::from(*r) * f64::from(*r) + f64::from(*i) * f64::from(*i)).collect());
    }
    if all.is_empty() {
        return None;
    }
    let mut out = vec![0f64; bins];
    for (b, o) in out.iter_mut().enumerate() {
        let mut col: Vec<f64> = all.iter().filter_map(|s| s.get(b).copied()).collect();
        *o = if median { percentile(&mut col, 0.5).unwrap_or(0.0) } else { col.iter().sum::<f64>() / col.len().max(1) as f64 };
    }
    Some(out)
}

/// At most `max` of `v`, evenly spread.
fn spread(v: &[usize], max: usize) -> Vec<usize> {
    if v.len() <= max || max == 0 {
        return v.to_vec();
    }
    (0..max).filter_map(|i| v.get(i * v.len() / max).copied()).collect()
}

/// The highest frequency of the speech (see the module docs): windows of about 43 ms centred on
/// speech frames spread over the whole recording.
fn bandwidth(x: &[f32], f: &signal::Frames, a: &signal::Activity) -> f64 {
    let rate = f64::from(f.rate.max(1));
    let n = ((rate * 0.043) as usize).next_power_of_two().clamp(256, 8192);
    let centres: Vec<usize> = a.active.iter().enumerate().filter(|(_, v)| **v).map(|(k, _)| k * f.len + f.len / 2).collect();
    let starts: Vec<usize> = spread(&centres, 800).into_iter().filter_map(|c| c.checked_sub(n / 2)).collect();
    let Some(lt) = spectrum(x, &starts, n, false) else { return 0.0 };
    let level: Vec<f64> = lt.iter().map(|v| 10.0 * (v + 1e-20).log10()).collect();
    let bins = level.len();
    let bin_hz = rate / n as f64;
    let (r0, r1) = (((300.0 / bin_hz) as usize).max(1), ((3000.0 / bin_hz) as usize).min(bins.saturating_sub(1)));
    let reference = level.get(r0..r1.max(r0 + 1)).map_or(-200.0, |s| s.iter().sum::<f64>() / s.len().max(1) as f64);
    let half = ((100.0 / bin_hz) as usize).max(1);
    let smooth = |b: usize| {
        let w = level.get(b.saturating_sub(half)..(b + half + 1).min(bins)).unwrap_or(&[]);
        w.iter().sum::<f64>() / w.len().max(1) as f64
    };
    (r0..bins).rev().find(|b| smooth(*b) >= reference - 45.0).map_or(0.0, |b| b as f64 * bin_hz)
}

/// Runs of pause frames `(first, end)`, each shortened by `skip` frames at its start (the tail
/// of the speech before it).
fn pause_runs(a: &signal::Activity, skip: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut k = 0;
    let n = a.active.len();
    while k < n {
        if a.active.get(k) == Some(&false) {
            let s = k;
            while a.active.get(k) == Some(&false) {
                k += 1;
            }
            if s + skip < k {
                out.push((s + skip, k));
            }
        } else {
            k += 1;
        }
    }
    out
}

/// A hum in the pauses of `x` (see the module docs), judged by `l`'s prominences.
fn hum(x: &[f32], f: &signal::Frames, a: &signal::Activity, l: &Limits) -> Option<Hum> {
    let rate = f64::from(f.rate.max(1));
    let n = ((rate * 0.17) as usize).next_power_of_two().clamp(1024, 16_384);
    // windows inside the pauses, 150 ms after the speech before each, half overlapping
    let mut starts = Vec::new();
    for (s, e) in pause_runs(a, 15) {
        let (first, end) = (s * f.len, (e * f.len).min(x.len()));
        let mut at = first;
        while at + n <= end {
            starts.push(at);
            at += n / 2;
        }
    }
    if starts.len() < 3 {
        return None;
    }
    let p = spectrum(x, &spread(&starts, 400), n, true)?;
    let bin_hz = rate / n as f64;
    let around = ((25.0 / bin_hz) as usize).max(4);
    let mut best: Option<Hum> = None;
    for mains in [50.0, 60.0] {
        let (mut found, mut power, mut top) = (0usize, 0f64, (0f64, 0f64));
        for h in 1..=6 {
            let hz = mains * f64::from(h);
            let b = (hz / bin_hz).round() as usize;
            if b < 2 || b + around >= p.len() {
                continue;
            }
            let peak3 = p.get(b - 1..b + 2).map_or(0.0, |s| s.iter().sum::<f64>());
            let peak = p.get(b - 1..b + 2).map_or(0.0, |s| s.iter().copied().fold(0.0, f64::max));
            let mut near: Vec<f64> = (b.saturating_sub(around)..=b + around).filter(|k| k.abs_diff(b) > 2).filter_map(|k| p.get(k).copied()).collect();
            let Some(floor) = percentile(&mut near, 0.5) else { continue };
            let prominence = 10.0 * ((peak + 1e-30) / (floor + 1e-30)).log10();
            if prominence >= l.hum_prominence_db {
                found += 1;
                power += peak3;
                if prominence > top.1 {
                    top = (hz, prominence);
                }
            }
        }
        let is_hum = found >= 2 || top.1 >= l.hum_single_db;
        if is_hum && best.as_ref().is_none_or(|b| found > b.harmonics || (found == b.harmonics && top.1 > b.prominence_db)) {
            // a Hann-windowed sine of mean square m puts m·n²·3/16 into its three bins
            let mean_square = power / (n as f64 * n as f64 * 3.0 / 16.0);
            best = Some(Hum { mains_hz: mains, strongest_hz: top.0, prominence_db: top.1, harmonics: found, level_db: db(mean_square) });
        }
    }
    best
}

/// The blind decay-time estimate of `x` (mono at `rate`) and the falls it is from (see the
/// module docs); `floor_db` is the noise in the pauses and `speech_db` the level of the speech.
pub fn decay_time(x: &[f32], rate: u32, floor_db: f64, speech_db: f64) -> (Option<f64>, usize) {
    let hop = ((f64::from(rate) * 0.005) as usize).max(1);
    let win = hop * 4;
    if x.len() < win * 8 {
        return (None, 0);
    }
    // the level in 20 ms windows every 5 ms, from the energy of the 5 ms hops
    let hops: Vec<f64> = x.chunks(hop).map(|c| c.iter().map(|v| finite(*v) * finite(*v)).sum::<f64>()).collect();
    let level: Vec<f64> = hops.windows(4).map(|w| db(w.iter().sum::<f64>() / win as f64)).collect();
    let dt = hop as f64 / f64::from(rate.max(1));
    let at = |k: usize| level.get(k).copied().unwrap_or(-120.0);
    let longest = (0.9 / dt) as usize;
    let mut times = Vec::new();
    let mut k = 1;
    while k + 4 < level.len() {
        let top = at(k);
        // a peak of the speech: loud, and the loudest of its neighbours
        let is_peak = top >= speech_db - 12.0 && top >= at(k - 1) && (1..=4).all(|d| top >= at(k + d));
        if !is_peak {
            k += 1;
            continue;
        }
        let mut lowest = top;
        let mut ys: Vec<(f64, f64)> = Vec::new();
        let mut j = k + 1;
        while j < level.len() && j - k <= longest {
            let v = at(j);
            if v > lowest + 6.0 || v <= floor_db + 4.0 {
                break;
            }
            lowest = lowest.min(v);
            if v <= top - 5.0 && v >= top - 25.0 {
                ys.push(((j - k) as f64 * dt, v));
            } else if v < top - 25.0 {
                break;
            }
            j += 1;
        }
        let fall = ys.first().zip(ys.last()).map_or(0.0, |(a, b)| a.1 - b.1);
        if fall >= DECAY_FALL_DB && ys.len() >= 4 {
            let n = ys.len() as f64;
            let (mx, my) = (ys.iter().map(|p| p.0).sum::<f64>() / n, ys.iter().map(|p| p.1).sum::<f64>() / n);
            let (num, den) = ys.iter().fold((0.0, 0.0), |(a, b), p| (a + (p.0 - mx) * (p.1 - my), b + (p.0 - mx) * (p.0 - mx)));
            if den > 0.0 && num / den < -1.0 {
                times.push((60.0 / -(num / den)).clamp(0.02, 5.0));
            }
            k = j;
        } else {
            k += 1;
        }
    }
    let count = times.len();
    let estimate = if count >= DECAY_MIN_FALLS { percentile(&mut times, 0.25) } else { None };
    (estimate, count)
}

/// Measure the samples of a seed (`x`, mono at `rate`) by `l`.
pub fn measure(x: &[f32], rate: u32, l: &Limits) -> Result<Signal, TtsError> {
    if rate < 8000 {
        return Err(TtsError::Invalid("the recording has no usable sample rate".into()));
    }
    if (x.len() as f64) < 3.0 * f64::from(rate) {
        return Err(TtsError::Invalid("the recording is shorter than 3 s".into()));
    }
    let f = signal::frames(x, rate);
    let a = signal::activity(&f);
    let phrases = signal::phrases(&f, &a);
    let at = |k: usize| f64::from(f.db.get(k).copied().unwrap_or(-120.0)).max(-120.0);
    let power = |k: usize| 10f64.powf(at(k) / 10.0);
    let active: Vec<usize> = a.active.iter().enumerate().filter(|(_, v)| **v).map(|(k, _)| k).collect();
    let mut pauses: Vec<f64> = a.active.iter().enumerate().filter(|(_, v)| !**v).map(|(k, _)| at(k)).collect();
    pauses.sort_by(f64::total_cmp);
    let speech_db = if active.is_empty() { -120.0 } else { db(active.iter().map(|k| power(*k)).sum::<f64>() / active.len() as f64) };
    // the floor: the quieter half of the pauses (a breath or a click in the louder half)
    let quiet = pauses.get(..(pauses.len() / 2).max(1).min(pauses.len())).unwrap_or(&[]);
    let noise_db = if quiet.is_empty() { speech_db - 6.0 } else { db(quiet.iter().map(|v| 10f64.powf(v / 10.0)).sum::<f64>() / quiet.len() as f64) };
    let silent = pauses.iter().filter(|v| **v <= l.gated_floor_db.min(speech_db - l.gated_under_speech_db)).count();
    let snr_db = (speech_db - noise_db).clamp(0.0, 90.0);
    let lufs = filmcraft_audio_dsp::loudness::measure(&[x], f64::from(rate)).integrated_lufs;
    let (pileup, clip_samples, peak) = clip_pileup(x);
    let whole = Span::new(0.0, x.len() as f64 / f64::from(rate));
    let (decay_s, decays) = if snr_db >= l.decay_min_snr_db { decay_time(x, rate, noise_db, speech_db) } else { (None, 0) };
    Ok(Signal {
        seconds: whole.end,
        speech_seconds: active.len() as f64 * signal::FRAME_S,
        lufs: if lufs.is_finite() { lufs } else { -120.0 },
        peak_db: 20.0 * peak.max(1e-6).log10(),
        clip_pileup: pileup,
        clip_samples,
        clip_share: clip_samples as f64 / x.len().max(1) as f64,
        speech_db,
        noise_db,
        snr_db,
        silent_share: silent as f64 / pauses.len().max(1) as f64,
        hum: hum(x, &f, &a, l),
        tonal: signal::quality(x, &f, &a, whole, whole).music,
        decay_s,
        decays,
        bandwidth_hz: bandwidth(x, &f, &a),
        longest_phrase_s: phrases.iter().map(Span::seconds).fold(0.0, f64::max),
    })
}

/// A stretch of the seed between pauses, as the speech models heard it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Utterance {
    pub span: Span,
    /// Seconds of speech in it.
    pub speech_seconds: f64,
    /// `en`, `ml` or `other` ([`language_of`]).
    pub language: String,
    /// What each speech model heard (one or more models of the language).
    pub heard: Vec<String>,
}

/// Phrases joined into utterances: across silences shorter than `pause` seconds, never longer
/// than `max` seconds.
pub fn utterances(phrases: &[Span], pause: f64, max: f64) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for p in phrases {
        match out.last_mut() {
            Some(u) if p.start - u.end < pause && p.end - u.start <= max => u.end = p.end,
            _ => out.push(*p),
        }
    }
    out
}

/// The seed's language for what a speech model says it heard: English, Malayalam (a multilingual
/// Whisper names Malayalam speech as Tamil and other Indian languages too) or `other`.
pub fn language_of(detected: &str) -> &'static str {
    match detected {
        "en" => "en",
        "ml" | "ta" | "te" | "kn" | "hi" | "si" | "bn" | "mr" | "ne" | "sa" | "gu" | "pa" | "ur" => "ml",
        _ => "other",
    }
}

/// A speech model names the language of a word or two badly, and Malayalam now and then as a
/// language that is neither (Turkish, Arabic, Japanese): a short utterance (under 2 s) takes its
/// neighbours' language when both agree, and an unknown one becomes Malayalam beside a Malayalam
/// neighbour (English is the language such a model knows best: what it does not call English
/// seldom is), else its neighbours' when they agree, else the one neighbour it has.
pub fn smooth_languages(u: &mut [Utterance]) {
    // twice: a run of unknown utterances is named from its edges inwards
    for _ in 0..2 {
        let before: Vec<String> = u.iter().map(|x| x.language.clone()).collect();
        for (i, x) in u.iter_mut().enumerate() {
            let unknown = x.language == "other";
            if x.speech_seconds >= 2.0 && !unknown {
                continue;
            }
            let prev = i.checked_sub(1).and_then(|k| before.get(k)).map(String::as_str);
            let next = before.get(i + 1).map(String::as_str);
            match (prev, next) {
                (Some(a), Some(b)) if a == b && a != "other" => x.language = a.to_string(),
                (Some("ml"), _) | (_, Some("ml")) if unknown => x.language = "ml".into(),
                (Some(a), None) | (None, Some(a)) if a != "other" && unknown => x.language = a.to_string(),
                _ => {}
            }
        }
    }
}

/// Seconds of speech in `language`.
pub fn language_seconds(u: &[Utterance], language: &str) -> f64 {
    // (an empty sum is −0, which reads badly in a report)
    u.iter().filter(|x| x.language == language).map(|x| x.speech_seconds).sum::<f64>() + 0.0
}

/// One passage of a reading script: a few sentences in one language and delivery.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Passage {
    /// `ml-warm`, `ml-plain-2`, …
    pub id: String,
    /// `en` or `ml`.
    pub language: String,
    /// How it is read: `warm`, `curious`, `amazed`, `excited`, `explaining`, `calm`, `plain`, …
    pub delivery: String,
    pub sentences: Vec<String>,
}

impl Passage {
    pub fn text(&self) -> String {
        self.sentences.join(" ")
    }
}

/// A reading script.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Script {
    pub passages: Vec<Passage>,
}

impl Script {
    /// The script shipped with the app.
    pub fn builtin() -> Result<Script, TtsError> {
        parse_script(BUILTIN_SCRIPT)
    }

    pub fn sentences(&self) -> usize {
        self.passages.iter().map(|p| p.sentences.len()).sum()
    }
}

/// The voice style ([`crate::styles::STYLES`]) a delivery of the script becomes a reference of:
/// its own name, `explaining` as `conversational`; `plain` and unknown ones none.
pub fn style_of(delivery: &str) -> Option<&'static str> {
    match delivery {
        "explaining" => Some("conversational"),
        other => crate::styles::find(other),
    }
}

/// Read a script (see `seed-script.txt` for the format): `[<language> <delivery>]` starts a
/// passage, its text follows, `#` starts a note.
pub fn parse_script(text: &str) -> Result<Script, TtsError> {
    let bad = |m: String| TtsError::Invalid(format!("the reading script: {m}"));
    let mut passages: Vec<Passage> = Vec::new();
    let mut body = String::new();
    let close = |passages: &mut Vec<Passage>, body: &mut String| -> Result<(), TtsError> {
        if let Some(p) = passages.last_mut() {
            p.sentences = crate::malayalam::sentences(body.trim());
            if p.sentences.is_empty() {
                return Err(bad(format!("passage [{} {}] has no words", p.language, p.delivery)));
            }
            if p.sentences.len() > MAX_SENTENCES || p.sentences.iter().any(|s| s.chars().count() > MAX_SENTENCE_CHARS) {
                return Err(bad(format!("passage {} is too long (at most {MAX_SENTENCES} sentences of {MAX_SENTENCE_CHARS} characters)", p.id)));
            }
        } else if body.chars().any(char::is_alphanumeric) {
            return Err(bad("text before the first passage header (`[ml warm]`)".into()));
        }
        body.clear();
        Ok(())
    };
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(head) = line.strip_prefix('[') {
            close(&mut passages, &mut body)?;
            let head = head.strip_suffix(']').ok_or_else(|| bad(format!("line {}: a passage header is `[<language> <delivery>]`", n + 1)))?;
            let mut parts = head.split_whitespace();
            let (Some(language), Some(delivery), None) = (parts.next(), parts.next(), parts.next()) else {
                return Err(bad(format!("line {}: a passage header is `[<language> <delivery>]`, such as `[ml warm]`", n + 1)));
            };
            if !matches!(language, "en" | "ml") {
                return Err(bad(format!("line {}: the language is `en` or `ml`, not `{language}`", n + 1)));
            }
            if delivery.len() > 32 || !delivery.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                return Err(bad(format!("line {}: a delivery is a lower-case word, not `{delivery}`", n + 1)));
            }
            if passages.len() >= MAX_PASSAGES {
                return Err(bad(format!("more than {MAX_PASSAGES} passages")));
            }
            let same = passages.iter().filter(|p| p.language == language && p.delivery == delivery).count();
            let id = if same == 0 { format!("{language}-{delivery}") } else { format!("{language}-{delivery}-{}", same + 1) };
            passages.push(Passage { id, language: language.into(), delivery: delivery.into(), sentences: Vec::new() });
        } else {
            body.push_str(line);
            body.push(' ');
        }
    }
    close(&mut passages, &mut body)?;
    if passages.is_empty() {
        return Err(bad("no passages (a passage starts with `[ml warm]` or `[en calm]`)".into()));
    }
    Ok(Script { passages })
}

/// How a script sentence was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Read,
    Stumbled,
    Missing,
}

/// One script sentence in one reading of its passage.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceRead {
    /// Which sentence of the passage (0 the first).
    pub sentence: usize,
    pub text: String,
    pub status: Status,
    /// The share of its characters missed or heard as others.
    pub error: f64,
    /// Characters heard inside it that are not its own, as a share of its characters.
    pub extra: f64,
    /// The utterances it was heard in (first and last), and their stretch of the recording.
    pub utterances: Option<(usize, usize)>,
    pub span: Option<Span>,
    /// The silence after it, seconds: 0 when the next sentence follows in the same utterance,
    /// `None` at the end of the recording.
    pub pause_after: Option<f64>,
}

/// One reading of a passage found in the recording.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PassageRead {
    /// Which passage of the script, and its id, language and delivery.
    pub passage: usize,
    pub id: String,
    pub language: String,
    pub delivery: String,
    /// 1 for the first reading of the passage in the recording, 2 for the second, …
    pub take: usize,
    pub span: Span,
    /// The share of the passage's characters missed or heard as others.
    pub error: f64,
    /// Every sentence was read, and nothing else is in its utterances: the stretch holds the
    /// passage's exact words.
    pub clean: bool,
    pub sentences: Vec<SentenceRead>,
    /// Which of the utterances' hearings matched best (the index into [`Utterance::heard`]).
    pub model: usize,
}

/// One step of an alignment of a passage inside heard text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Passage character `i` against heard character `j`, equal or not.
    Pair(usize, usize, bool),
    /// Passage character `i` not heard.
    Missed(usize),
    /// Heard character `j` that is not the passage's, inside it.
    Extra(usize),
}

/// The cheapest alignment of all of `a` inside `b` (any stretch of `b`: what is heard before and
/// after costs nothing), as `(edits, steps)`; `None` when either is empty or too long.
fn fit(a: &[char], b: &[char]) -> Option<(usize, Vec<Step>)> {
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 || n > MAX_PASSAGE_CHARS || m > MAX_HEARD_CHARS {
        return None;
    }
    // 0 diagonal, 1 up (a character missed), 2 left (a character extra)
    let mut from = vec![0u8; (n + 1) * (m + 1)];
    let mut prev: Vec<u32> = vec![0; m + 1];
    let mut cur: Vec<u32> = vec![0; m + 1];
    for i in 1..=n {
        if let Some(c) = cur.first_mut() {
            *c = i as u32;
        }
        if let Some(d) = from.get_mut(i * (m + 1)) {
            *d = 1;
        }
        for j in 1..=m {
            let same = a.get(i - 1) == b.get(j - 1);
            let diag = prev.get(j - 1).copied().unwrap_or(u32::MAX - 1) + u32::from(!same);
            let up = prev.get(j).copied().unwrap_or(u32::MAX - 1) + 1;
            let left = cur.get(j - 1).copied().unwrap_or(u32::MAX - 1) + 1;
            let (best, dir) = if diag <= up && diag <= left {
                (diag, 0)
            } else if up <= left {
                (up, 1)
            } else {
                (left, 2)
            };
            if let Some(c) = cur.get_mut(j) {
                *c = best;
            }
            if let Some(d) = from.get_mut(i * (m + 1) + j) {
                *d = dir;
            }
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    // the cheapest end (the earliest of equals), then back to the passage's first character
    let (mut j, cost) = prev.iter().enumerate().min_by_key(|(_, c)| **c).map(|(j, c)| (j, *c as usize))?;
    let mut i = n;
    let mut steps = Vec::with_capacity(n + 16);
    while i > 0 {
        match from.get(i * (m + 1) + j).copied() {
            Some(0) if j > 0 => {
                steps.push(Step::Pair(i - 1, j - 1, a.get(i - 1) == b.get(j - 1)));
                i -= 1;
                j -= 1;
            }
            Some(2) if j > 0 => {
                steps.push(Step::Extra(j - 1));
                j -= 1;
            }
            _ => {
                steps.push(Step::Missed(i - 1));
                i -= 1;
            }
        }
    }
    steps.reverse();
    Some((cost, steps))
}

/// The heard text of the utterances `range` in `language`, hearing `model`: its comparable
/// characters and the utterance each is from.
fn heard_chars(u: &[Utterance], range: (usize, usize), language: &str, model: usize) -> (Vec<char>, Vec<usize>) {
    let (mut chars, mut owner) = (Vec::new(), Vec::new());
    for (k, x) in u.iter().enumerate().skip(range.0).take(range.1.saturating_sub(range.0)) {
        if x.language != language {
            continue;
        }
        let Some(text) = x.heard.get(model).or_else(|| x.heard.first()) else { continue };
        let c = crate::heard::comparable(text);
        if chars.len() + c.len() > MAX_HEARD_CHARS {
            break;
        }
        owner.extend(std::iter::repeat_n(k, c.len()));
        chars.extend(c);
    }
    (chars, owner)
}

/// The best reading of passage `p` among the utterances `range`, if one is found.
fn read_in(index: usize, p: &Passage, u: &[Utterance], range: (usize, usize), l: &Limits) -> Option<PassageRead> {
    // the passage's characters and the sentence each is of
    let (mut a, mut of) = (Vec::new(), Vec::new());
    for (s, text) in p.sentences.iter().enumerate() {
        let c = crate::heard::comparable(text);
        of.extend(std::iter::repeat_n(s, c.len()));
        a.extend(c);
    }
    let models = u.iter().map(|x| x.heard.len()).max().unwrap_or(0).clamp(1, 4);
    let mut best: Option<(usize, usize, Vec<Step>, Vec<usize>)> = None;
    for model in 0..models {
        let (b, owner) = heard_chars(u, range, &p.language, model);
        if let Some((cost, steps)) = fit(&a, &b)
            && best.as_ref().is_none_or(|x| cost < x.0)
        {
            best = Some((cost, model, steps, owner));
        }
    }
    let (cost, model, steps, owner) = best?;
    let error = cost as f64 / a.len().max(1) as f64;
    // per sentence: characters, the ones missed or misheard, the extra ones, the utterances
    let count = p.sentences.len();
    let (mut len, mut wrong, mut extra) = (vec![0usize; count], vec![0usize; count], vec![0usize; count]);
    let mut utts: Vec<Option<(usize, usize)>> = vec![None; count];
    for s in &of {
        if let Some(x) = len.get_mut(*s) {
            *x += 1;
        }
    }
    let mut last = 0usize;
    let (mut matched, mut matched_wrong) = (0usize, 0usize);
    for st in &steps {
        match *st {
            Step::Pair(i, j, ok) => {
                let Some(s) = of.get(i).copied() else { continue };
                last = s;
                matched += 1;
                if !ok {
                    matched_wrong += 1;
                    if let Some(w) = wrong.get_mut(s) {
                        *w += 1;
                    }
                }
                if let (Some(k), Some(x)) = (owner.get(j).copied(), utts.get_mut(s)) {
                    *x = Some(x.map_or((k, k), |(a, b)| (a.min(k), b.max(k))));
                }
            }
            Step::Missed(i) => {
                if let Some(w) = of.get(i).and_then(|s| wrong.get_mut(*s)) {
                    *w += 1;
                }
            }
            Step::Extra(_) => {
                if let Some(e) = extra.get_mut(last) {
                    *e += 1;
                }
            }
        }
    }
    // found: enough of it was heard as written (an alignment of anything in anything pairs
    // characters; a passage that was not read pairs mostly wrong ones)
    if error > l.passage_found_error || matched == 0 || 2 * matched_wrong > matched {
        return None;
    }
    // each sentence's verdict; a missing one is in no utterance (what little of it was paired
    // is other words)
    let rates = |s: usize| {
        let n = len.get(s).copied().unwrap_or(0).max(1) as f64;
        (wrong.get(s).copied().unwrap_or(0) as f64 / n, extra.get(s).copied().unwrap_or(0) as f64 / n)
    };
    let statuses: Vec<Status> = (0..count)
        .map(|s| {
            let (err, ext) = rates(s);
            if err > l.sentence_missing_error {
                Status::Missing
            } else if err > l.sentence_read_error || ext > l.sentence_extra {
                Status::Stumbled
            } else {
                Status::Read
            }
        })
        .collect();
    for (x, st) in utts.iter_mut().zip(&statuses) {
        if *st == Status::Missing {
            *x = None;
        }
    }
    let first = utts.iter().flatten().map(|x| x.0).min()?;
    let end = utts.iter().flatten().map(|x| x.1).max()?;
    let span = Span::new(u.get(first)?.span.start, u.get(end)?.span.end);
    let mut sentences = Vec::new();
    for (s, text) in p.sentences.iter().enumerate() {
        let (err, ext) = rates(s);
        let status = statuses.get(s).copied().unwrap_or(Status::Missing);
        let ut = utts.get(s).copied().flatten();
        // the pause after it: to where the next sentence (or whatever follows the passage) starts
        let next = utts.get(s + 1..).and_then(|rest| rest.iter().flatten().next()).map(|x| x.0);
        let pause_after = ut.and_then(|(_, b)| {
            let after = match next {
                Some(n) if s + 1 < count => n,
                _ => b + 1,
            };
            if after <= b {
                return Some(0.0);
            }
            Some((u.get(after)?.span.start - u.get(b)?.span.end).max(0.0))
        });
        sentences.push(SentenceRead {
            sentence: s,
            text: text.clone(),
            status,
            error: err,
            extra: ext,
            utterances: ut,
            span: ut.and_then(|(a, b)| Some(Span::new(u.get(a)?.span.start, u.get(b)?.span.end))),
            pause_after,
        });
    }
    // nothing else in its utterances: the heard characters of the first and the last utterance
    // outside the match are few
    let (from_j, to_j) = steps.iter().fold((usize::MAX, 0usize), |(a, b), s| match s {
        Step::Pair(_, j, _) | Step::Extra(j) => (a.min(*j), b.max(*j)),
        Step::Missed(_) => (a, b),
    });
    let outside = owner.iter().enumerate().filter(|(j, k)| (**k == first && *j < from_j) || (**k == end && *j > to_j)).count();
    let clean = sentences.iter().all(|s| s.status == Status::Read) && (outside as f64) <= 0.15 * a.len() as f64;
    Some(PassageRead {
        passage: index,
        id: p.id.clone(),
        language: p.language.clone(),
        delivery: p.delivery.clone(),
        take: 0,
        span,
        error,
        clean,
        sentences,
        model,
    })
}

/// A passage whose reading was not found as a whole (half of it left out, or read in another
/// order): its longer sentences looked for one by one, the others missing. `None` when none is
/// found.
fn read_apart(index: usize, p: &Passage, u: &[Utterance], l: &Limits) -> Option<PassageRead> {
    if p.sentences.len() < 2 {
        return None;
    }
    let mut sentences = Vec::new();
    let mut model = 0;
    for (s, text) in p.sentences.iter().enumerate() {
        let alone = Passage { sentences: vec![text.clone()], ..p.clone() };
        // a word or two would be found in anything
        let long_enough = crate::heard::comparable(text).len() >= 12;
        let read = if long_enough { read_in(index, &alone, u, (0, u.len()), l) } else { None };
        match read.and_then(|r| r.sentences.into_iter().next().filter(|x| x.status == Status::Read).map(|x| (x, r.model))) {
            Some((mut x, m)) => {
                x.sentence = s;
                model = m;
                sentences.push(x);
            }
            None => sentences.push(SentenceRead {
                sentence: s,
                text: text.clone(),
                status: Status::Missing,
                error: 1.0,
                extra: 0.0,
                utterances: None,
                span: None,
                pause_after: None,
            }),
        }
    }
    let spans: Vec<Span> = sentences.iter().filter_map(|s| s.span).collect();
    let start = spans.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
    let end = spans.iter().map(|s| s.end).fold(f64::NEG_INFINITY, f64::max);
    if spans.is_empty() || !(start.is_finite() && end.is_finite()) {
        return None;
    }
    let error = sentences.iter().map(|s| s.error).sum::<f64>() / sentences.len().max(1) as f64;
    Some(PassageRead {
        passage: index,
        id: p.id.clone(),
        language: p.language.clone(),
        delivery: p.delivery.clone(),
        take: 0,
        span: Span::new(start, end),
        error,
        clean: false,
        sentences,
        model,
    })
}

/// Every reading of every passage of `script` found in the utterances (see the module docs), by
/// passage and then by time; a passage read twice is there twice (`take` 1 and 2).
pub fn read_passages(script: &Script, u: &[Utterance], l: &Limits) -> Vec<PassageRead> {
    let mut out = Vec::new();
    for (index, p) in script.passages.iter().enumerate() {
        let mut found: Vec<(PassageRead, (usize, usize))> = Vec::new();
        let mut ranges = vec![(0usize, u.len())];
        while let Some(range) = ranges.pop() {
            if found.len() >= MAX_TAKES || range.0 >= range.1 {
                continue;
            }
            let Some(r) = read_in(index, p, u, range, l) else { continue };
            let (a, b) = r.sentences.iter().filter_map(|s| s.utterances).fold((usize::MAX, 0usize), |(a, b), x| (a.min(x.0), b.max(x.1)));
            if a > b {
                continue;
            }
            // look again before and after it
            ranges.push((range.0, a));
            ranges.push((b + 1, range.1));
            found.push((r, (a, b)));
        }
        if found.is_empty()
            && let Some(r) = read_apart(index, p, u, l)
        {
            found.push((r, (0, 0)));
        }
        found.sort_by_key(|x| x.1);
        for (take, (mut r, _)) in found.into_iter().enumerate() {
            r.take = take + 1;
            out.push(r);
        }
    }
    out
}

/// How the script was read: every sentence at its best over the readings of its passage.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRead {
    pub sentences: usize,
    pub read: usize,
    /// `(passage id, sentence text)` of the sentences stumbled over and the ones not found.
    pub stumbled: Vec<(String, String)>,
    pub missing: Vec<(String, String)>,
    /// Sentences that are followed by another: how many, how many of them without a pause of
    /// [`Limits::sentence_pause_s`], and the median pause, seconds.
    pub pauses: usize,
    pub pauses_missing: usize,
    pub pause_median_s: Option<f64>,
}

/// [`ScriptRead`] of the readings `found` of `script`.
pub fn script_read(script: &Script, found: &[PassageRead], l: &Limits) -> ScriptRead {
    let mut out = ScriptRead { sentences: script.sentences(), ..Default::default() };
    let mut pauses = Vec::new();
    for (index, p) in script.passages.iter().enumerate() {
        for (s, text) in p.sentences.iter().enumerate() {
            let best = found
                .iter()
                .filter(|r| r.passage == index)
                .filter_map(|r| r.sentences.get(s))
                .min_by(|a, b| (a.status as u8).cmp(&(b.status as u8)).then(a.error.total_cmp(&b.error)));
            match best.map(|b| b.status) {
                Some(Status::Read) => out.read += 1,
                Some(Status::Stumbled) => out.stumbled.push((p.id.clone(), text.clone())),
                _ => out.missing.push((p.id.clone(), text.clone())),
            }
            if let Some(pause) = best.filter(|b| b.status != Status::Missing).and_then(|b| b.pause_after) {
                pauses.push(pause);
            }
        }
    }
    out.pauses = pauses.len();
    out.pauses_missing = pauses.iter().filter(|p| **p < l.sentence_pause_s).count();
    out.pause_median_s = percentile(&mut pauses, 0.5);
    out
}

/// The script's exact words for the stretch `span` of the recording: the sentences read inside
/// it, in order. `None` when it holds no sentence, cuts through one, holds one that was stumbled
/// over, or holds much speech that is no script sentence (under 60 % of it covered). Only
/// readings found well count (a passage error of at most [`Limits::sentence_read_error`]): a
/// passage half heard in other words says nothing about what a stretch holds.
pub fn script_words(span: Span, found: &[PassageRead], l: &Limits) -> Option<String> {
    let mut inside: Vec<(Span, usize, usize, &SentenceRead)> = Vec::new();
    for r in found.iter().filter(|r| r.error <= l.sentence_read_error) {
        for s in &r.sentences {
            let Some(sp) = s.span else { continue };
            let overlap = sp.end.min(span.end) - sp.start.max(span.start);
            if overlap <= 0.3 {
                continue;
            }
            let within = sp.start >= span.start - 0.25 && sp.end <= span.end + 0.25;
            if !within || s.status != Status::Read {
                return None;
            }
            inside.push((sp, r.passage, s.sentence, s));
        }
    }
    inside.sort_by(|a, b| a.0.start.total_cmp(&b.0.start).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    inside.dedup_by(|a, b| a.1 == b.1 && a.2 == b.2 && a.0 == b.0);
    // the seconds covered (sentences heard in one utterance share its stretch)
    let mut covered = 0.0;
    let mut reach = f64::NEG_INFINITY;
    for (sp, ..) in &inside {
        covered += (sp.end - sp.start.max(reach)).max(0.0);
        reach = reach.max(sp.end);
    }
    if inside.is_empty() || covered < 0.6 * span.seconds() {
        return None;
    }
    Some(inside.iter().map(|x| x.3.text.as_str()).collect::<Vec<_>>().join(" "))
}

/// The stretch of a passage's reading that can be a reference within `b`, and its exact words:
/// the whole reading when it fits, else the longest run of its sentences from the first or to
/// the last that does (cut only where a pause separates two sentences). `None` when the reading
/// is not clean or nothing of it fits.
pub fn reference_of(r: &PassageRead, b: &Bounds) -> Option<(Span, String)> {
    if !r.clean {
        return None;
    }
    let fits = |s: &Span| s.seconds() >= b.min && s.seconds() <= b.max;
    let words = |v: &[SentenceRead]| v.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    if fits(&r.span) {
        return Some((r.span, words(&r.sentences)));
    }
    let n = r.sentences.len();
    let cut_after = |k: usize| match (r.sentences.get(k).and_then(|s| s.utterances), r.sentences.get(k + 1).and_then(|s| s.utterances)) {
        (Some(a), Some(b)) => a.1 < b.0,
        _ => false,
    };
    let mut best: Option<(Span, String)> = None;
    for keep in (1..n).rev() {
        // the first `keep` sentences, then the last `keep`
        let head = r.sentences.get(..keep).filter(|_| cut_after(keep - 1));
        let tail = r.sentences.get(n - keep..).filter(|_| cut_after(n - keep - 1));
        for part in [head, tail].into_iter().flatten() {
            let (Some(a), Some(z)) = (part.first().and_then(|s| s.span), part.last().and_then(|s| s.span)) else { continue };
            let sp = Span::new(a.start, z.end);
            if fits(&sp) && best.is_none() {
                best = Some((sp, words(part)));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best
}

/// How serious a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Record again.
    Block,
    /// Usable; better next time.
    Warn,
}

/// One thing the check found, and what to do about it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    /// `clipping`, `quiet`, `noise`, `hum`, `background`, `gated`, `echo`, `narrowband`,
    /// `english-short`, `malayalam-short`, `pauses`, `unbroken`, `missing`, `stumbled`, `speaker`.
    pub id: &'static str,
    pub severity: Severity,
    /// What was measured, in plain words.
    pub what: String,
    /// What the speaker should do.
    pub fix: String,
}

/// The check's verdict.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Verdict {
    /// No blocking finding: the seed can make the voice.
    pub go: bool,
    pub findings: Vec<Finding>,
}

/// Seconds of speech per language heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Languages {
    pub english_s: f64,
    pub malayalam_s: f64,
    pub other_s: f64,
}

impl Languages {
    pub fn of(u: &[Utterance]) -> Languages {
        Languages { english_s: language_seconds(u, "en"), malayalam_s: language_seconds(u, "ml"), other_s: language_seconds(u, "other") }
    }
}

/// Judge a seed: its samples, the languages heard (when the speech models were there), how the
/// script was read (when one was given) and the speaker similarity to the existing voice (when
/// one was given), by `l`.
pub fn judge(sig: &Signal, languages: Option<&Languages>, script: Option<&ScriptRead>, speaker: Option<f64>, l: &Limits) -> Verdict {
    let mut f: Vec<Finding> = Vec::new();
    let mut add = |id: &'static str, block: bool, what: String, fix: &str| {
        f.push(Finding { id, severity: if block { Severity::Block } else { Severity::Warn }, what, fix: fix.to_string() });
    };
    // level
    if sig.clip_pileup >= l.clip_pileup && sig.clip_samples >= l.clip_min_samples {
        add(
            "clipping",
            sig.clip_share >= l.clip_share_block,
            format!(
                "the loud words are clipped ({} samples at the peak, {:.3} % of the recording; peak {:.1} dBFS)",
                sig.clip_samples,
                100.0 * sig.clip_share,
                sig.peak_db
            ),
            "move the phone a little further away (a hand's span and a half, about 30 cm) or speak a little softer, and record again",
        );
    }
    if sig.lufs < l.lufs_quiet {
        add(
            "quiet",
            sig.lufs < l.lufs_too_quiet,
            format!("the speech is quiet ({:.1} LUFS; {:.0} or more wanted)", sig.lufs, l.lufs_quiet),
            "move the phone closer (a hand's span, about 20 cm, from your mouth) and speak as loudly as you do on camera",
        );
    }
    // noise: a hum has its own fix; else the fan
    let hum = sig.hum.filter(|h| h.level_db >= sig.speech_db - l.hum_warn_under_speech_db);
    if let Some(h) = hum {
        add(
            "hum",
            h.level_db >= sig.speech_db - l.hum_block_under_speech_db,
            format!(
                "something hums at {:.0} Hz (mains {:.0} Hz, {} harmonics, {:.0} dB under your voice)",
                h.strongest_hz,
                h.mains_hz,
                h.harmonics,
                sig.speech_db - h.level_db
            ),
            "unplug the phone from its charger and move away from what hums (a fridge, a transformer, a fluorescent light, a computer); record on battery",
        );
    }
    let hum_is_the_noise = hum.is_some_and(|h| h.level_db >= sig.noise_db - 3.0);
    if sig.snr_db < l.snr_low_db && !hum_is_the_noise {
        add(
            "noise",
            sig.snr_db < l.snr_too_low_db,
            format!("the room is noisy: your voice is only {:.0} dB over the noise in the pauses ({:.0} dB or more wanted)", sig.snr_db, l.snr_low_db),
            "turn off the fan and the air conditioner, close the windows and the door, and keep the phone a hand's span from your mouth",
        );
    }
    if sig.tonal >= l.tonal_share && hum.is_none() {
        add(
            "background",
            false,
            format!("something tonal is playing in the pauses (music or a television; {:.0} % of them)", 100.0 * sig.tonal),
            "turn off music, the television and notification sounds, and record again",
        );
    }
    if sig.silent_share >= l.gated_share {
        add(
            "gated",
            false,
            format!("{:.0} % of the pauses are digitally silent: a noise gate or voice isolation has processed the recording", 100.0 * sig.silent_share),
            "turn off the phone's voice isolation (on an iPhone: Control Centre while recording, Mic Mode, Standard) and any noise reduction or studio mode in the recording app",
        );
    }
    // the room
    if let Some(t) = sig.decay_s.filter(|t| *t > l.echo_s) {
        add(
            "echo",
            t > l.echo_too_long_s,
            format!("the room echoes: the sound takes about {t:.1} s to die away ({:.1} s or less wanted)", l.echo_s),
            "record in the bedroom (curtains drawn, near the bed or an open wardrobe full of clothes), not in a bare or tiled room, and keep the phone a hand's span from your mouth",
        );
    }
    // the band
    if sig.bandwidth_hz < l.bandwidth_low_hz {
        add(
            "narrowband",
            sig.bandwidth_hz < l.bandwidth_too_low_hz,
            format!(
                "the recording has no sound above {:.1} kHz ({:.0} kHz or more wanted): it went through a call, a messaging app or a voice filter",
                sig.bandwidth_hz / 1000.0,
                l.bandwidth_low_hz / 1000.0
            ),
            "record with the phone's own Camera or Voice Memos app at its best quality, voice isolation off, and copy the original file over (AirDrop, a cable or the cloud), never through a messaging app",
        );
    }
    // the languages
    if let Some(lang) = languages {
        for (id, name, secs) in [("english-short", "English", lang.english_s), ("malayalam-short", "Malayalam", lang.malayalam_s)] {
            if secs < l.language_short_s {
                add(
                    id,
                    secs < l.language_too_short_s,
                    format!("only {secs:.0} s of {name} speech ({:.0} s or more wanted)", l.language_short_s),
                    &format!("read all the {name} passages of the script, in one take"),
                );
            }
        }
    }
    // the reading
    if let Some(s) = script {
        let total = s.sentences.max(1) as f64;
        let list = |v: &[(String, String)]| v.iter().take(6).map(|(id, t)| format!("[{id}] {t}")).collect::<Vec<_>>().join(" / ");
        if !s.missing.is_empty() {
            add(
                "missing",
                s.missing.len() as f64 / total >= l.missing_share_block,
                format!("{} of {} script sentences were not found: {}", s.missing.len(), s.sentences, list(&s.missing)),
                "read these sentences too (the whole passage each is in), as the script has them",
            );
        }
        if !s.stumbled.is_empty() {
            add(
                "stumbled",
                false,
                format!("{} script sentences were stumbled over or said differently: {}", s.stumbled.len(), list(&s.stumbled)),
                "listen to them; after a stumble, pause and say the whole passage again (the passages with these sentences will not become references)",
            );
        }
        if s.pauses > 0 && s.pauses_missing as f64 / s.pauses as f64 >= l.pauses_missing_share {
            add(
                "pauses",
                false,
                format!("{} of {} sentences run into the next one without a pause of {:.1} s", s.pauses_missing, s.pauses, l.sentence_pause_s),
                "pause for half a second to a second after every sentence, and take a breath after every passage",
            );
        }
    } else if sig.longest_phrase_s > l.unbroken_s {
        add(
            "unbroken",
            false,
            format!("{:.0} s of speech without a pause (a reference is cut at pauses; IndicF5 takes 6–12 s)", sig.longest_phrase_s),
            "pause for half a second to a second after every sentence",
        );
    }
    // the speaker
    if let Some(sim) = speaker.filter(|s| *s < l.speaker_unsure) {
        add(
            "speaker",
            sim < l.speaker_other,
            format!("the speaker does not sound like the voice's own ({sim:.2} similarity; {:.2} or more for the same speaker)", l.speaker_unsure),
            "a voice is re-made only from its own speaker's recording (the consent given covers their voice): check `--voice`, or make a new voice from this recording with tts.cloneVoice",
        );
    }
    Verdict { go: f.iter().all(|x| x.severity != Severity::Block), findings: f }
}

/// The verdict as plain lines: go or no-go, then each finding and its fix.
pub fn verdict_text(v: &Verdict) -> String {
    let blocks = v.findings.iter().filter(|f| f.severity == Severity::Block).count();
    let mut s = match (v.go, v.findings.len()) {
        (true, 0) => "GO: the recording is good to make the voice from.\n".to_string(),
        (true, n) => format!("GO, with {n} thing(s) to do better next time:\n"),
        (false, _) => format!("NO-GO: record again ({blocks} thing(s) to fix first):\n"),
    };
    for f in &v.findings {
        let mark = if f.severity == Severity::Block { "FIX " } else { "note" };
        s.push_str(&format!("  {mark} [{}] {}\n       -> {}\n", f.id, f.what, f.fix));
    }
    s
}

/// Whether a reading of `seconds` fits the IndicF5 reference bounds, for reports.
pub fn fits_indicf5(seconds: f64) -> bool {
    let b = Target::Indicf5.bounds();
    seconds >= b.min && seconds <= b.max
}

#[cfg(test)]
#[path = "seed_tests.rs"]
mod tests;
