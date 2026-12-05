//! Keep or silence chosen speakers of a recording, from speaker labels alone (no separation
//! model): who speaks when ([`crate::speakers`], or a transcript's labelled words), where two
//! speak at once ([`overlaps`]), and the gain that leaves the kept speakers and lowers the rest
//! ([`plan`], [`gain_keyframes`]).
//!
//! Overlapped speech cannot be pulled apart this way: a stretch where a kept and a silenced
//! speaker talk together is either kept (both heard) or silenced (both lost). [`overlaps`] finds
//! those stretches so they can be reported, from short windows' speaker embeddings: a window
//! whose embedding is close to two speakers' centres (the second at least
//! [`OverlapParams::second`] similar, within [`OverlapParams::margin`] of the first) is taken as
//! both talking. Measured on mixtures of two synthetic voices (`examples/speakers_lab.rs`, crate
//! README: "Keeping speakers"): what it reports is mostly right, but it finds only a small part
//! of the overlapped speech — an embedding of two voices is usually close to the louder one.
//!
//! Without the embedding model, [`MfccEmbedder`] stands in: the mean and spread of 19 cepstral
//! coefficients over a window's voiced frames, centred over the recording
//! ([`crate::speakers::Params::center`]) so similarities compare speakers, not the room.

use std::ops::Range;

use filmcraft_project::Word;
use filmcraft_time::Tick;

use crate::speakers::{Embedder, Params, Turn};
use crate::{SAMPLE_RATE, SpeechError, TICKS_PER_SAMPLE};

/// Overlap detection settings.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlapParams {
    /// Window length and step, seconds.
    pub window: f64,
    pub hop: f64,
    /// Smallest similarity to the second-closest speaker for an overlap.
    pub second: f32,
    /// Largest gap between the closest and second-closest similarity.
    pub margin: f32,
    /// Shortest overlap reported, seconds.
    pub min: f64,
}

impl Default for OverlapParams {
    fn default() -> Self {
        Self { window: 1.0, hop: 0.25, second: 0.25, margin: 0.25, min: 0.3 }
    }
}

/// Embeddings without a model: the mean and standard deviation of MFCC 1–19 over the window's
/// frames within 30 dB of its loudest (38 values). Use with [`Params::center`].
pub struct MfccEmbedder;

/// Mel bands and cepstral coefficients of [`MfccEmbedder`].
const N_MELS: usize = 40;
const N_MFCC: usize = 20;

impl Embedder for MfccEmbedder {
    fn embed_many(&self, clips: &[&[f32]]) -> Result<Vec<Vec<f32>>, SpeechError> {
        Ok(clips.iter().map(|c| mfcc_stats(c)).collect())
    }
}

fn mfcc_stats(audio: &[f32]) -> Vec<f32> {
    let dim = 2 * (N_MFCC - 1);
    let (frames, mel) = crate::mel::mel_energies(audio, N_MELS);
    if frames == 0 {
        return vec![0.0; dim];
    }
    let mut energy = vec![0f32; frames];
    let mut cep = vec![0f32; frames * N_MFCC];
    let mut lm = [0f32; N_MELS];
    for f in 0..frames {
        let mut e = 0f32;
        for (m, l) in lm.iter_mut().enumerate() {
            let v = mel.get(m * frames + f).copied().unwrap_or(0.0);
            e += v;
            *l = (v + 1e-10).ln();
        }
        energy[f] = 10.0 * (e + 1e-10).log10();
        for k in 0..N_MFCC {
            cep[f * N_MFCC + k] = (0..N_MELS).map(|m| (std::f32::consts::PI * k as f32 * (m as f32 + 0.5) / N_MELS as f32).cos() * lm[m]).sum();
        }
    }
    let peak = energy.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let voiced: Vec<usize> = (0..frames).filter(|&f| energy[f] > peak - 30.0).collect();
    let mut v = vec![0f32; dim];
    if voiced.is_empty() {
        return v;
    }
    let n = voiced.len() as f32;
    for k in 1..N_MFCC {
        let mean = voiced.iter().map(|&f| cep[f * N_MFCC + k]).sum::<f32>() / n;
        let var = voiced.iter().map(|&f| (cep[f * N_MFCC + k] - mean).powi(2)).sum::<f32>() / n;
        v[k - 1] = mean;
        v[N_MFCC - 1 + k - 1] = var.sqrt();
    }
    v
}

/// What [`analyse`] found: speaker turns, overlapped stretches and each speaker's talk time.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Analysis {
    /// 16 kHz sample ranges of the analysed audio, one speaker each (0-based, by first turn).
    pub turns: Vec<Turn>,
    /// Stretches where two speakers seem to talk at once.
    pub overlaps: Vec<Range<usize>>,
    /// Seconds each speaker talks.
    pub talk: Vec<f64>,
}

impl Analysis {
    /// The speaker who talks most.
    pub fn main(&self) -> Option<usize> {
        self.talk.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| k)
    }
}

/// Talk time of each speaker in `turns`, seconds.
pub fn talk_time(turns: &[Turn]) -> Vec<f64> {
    let n = turns.iter().map(|t| t.speaker + 1).max().unwrap_or(0);
    let mut out = vec![0.0; n];
    for t in turns {
        if let Some(v) = out.get_mut(t.speaker) {
            *v += t.end.saturating_sub(t.start) as f64 / f64::from(SAMPLE_RATE);
        }
    }
    out
}

/// Speaker turns of `audio` (mono 16 kHz) and where speakers overlap: the turns from `segments`
/// (speech) embedded by `embedder` ([`crate::speakers::turns`]), the overlaps by [`overlaps`].
pub fn analyse(audio: &[f32], segments: &[Range<usize>], embedder: &dyn Embedder, p: &Params, o: &OverlapParams) -> Result<Analysis, SpeechError> {
    let turns = crate::speakers::turns(audio, segments, embedder, p)?;
    let overlaps = overlaps(audio, &turns, embedder, p.center, o)?;
    let talk = talk_time(&turns);
    Ok(Analysis { turns, overlaps, talk })
}

/// Turns from a transcript's words between media times `from` and `to` (16 kHz samples from
/// `from`): consecutive words of one speaker less than `bridge` seconds apart are one turn.
pub fn turns_from_words(words: &[Word], from: Tick, to: Tick, bridge: f64) -> Vec<Turn> {
    let bridge = if bridge.is_finite() && bridge > 0.0 { (bridge.min(10.0) * f64::from(SAMPLE_RATE)) as usize } else { 0 };
    let at = |t: Tick| -> usize { usize::try_from((t.0.saturating_sub(from.0)) / TICKS_PER_SAMPLE).unwrap_or(0) };
    let mut out: Vec<Turn> = Vec::new();
    for w in words.iter().filter(|w| w.end > from && w.start < to) {
        let Some(sp) = w.speaker else { continue };
        let (a, b) = (at(w.start.max(from)), at(w.end.min(to)));
        if b <= a {
            continue;
        }
        match out.last_mut() {
            Some(l) if l.speaker == sp as usize && a <= l.end.saturating_add(bridge) => l.end = l.end.max(b),
            _ => out.push(Turn { start: a, end: b, speaker: sp as usize }),
        }
    }
    out
}

/// Stretches of `audio` where two of the `turns`' speakers seem to talk at once (see the module
/// docs). Empty with fewer than two speakers.
pub fn overlaps(audio: &[f32], turns: &[Turn], embedder: &dyn Embedder, center: bool, o: &OverlapParams) -> Result<Vec<Range<usize>>, SpeechError> {
    let speakers = turns.iter().map(|t| t.speaker + 1).max().unwrap_or(0);
    if speakers < 2 || audio.is_empty() {
        return Ok(Vec::new());
    }
    let secs = |s: f64| if s.is_finite() && s > 0.0 { (s.min(60.0) * f64::from(SAMPLE_RATE)) as usize } else { 0 };
    let (win, mut hop) = (secs(o.window).max(1600), secs(o.hop).max(160));
    // the speech the turns cover, in windows (capped like the turns' own)
    let speech: usize = turns.iter().map(|t| t.end.saturating_sub(t.start)).sum();
    if speech / hop > 4000 {
        hop = speech / 4000 + 1;
    }
    let mut wins: Vec<Range<usize>> = Vec::new();
    for t in turns {
        let (a, b) = (t.start.min(audio.len()), t.end.min(audio.len()));
        if b <= a {
            continue;
        }
        if b - a <= win {
            wins.push(a..b);
            continue;
        }
        let mut s = a;
        while s + win <= b {
            wins.push(s..s + win);
            s += hop;
        }
    }
    if wins.is_empty() {
        return Ok(Vec::new());
    }
    let mut embs: Vec<Vec<f32>> = vec![Vec::new(); wins.len()];
    let mut order: Vec<usize> = (0..wins.len()).collect();
    order.sort_by_key(|&i| wins[i].len());
    for group in order.chunk_by(|a, b| wins[*a].len() == wins[*b].len()) {
        let clips: Vec<&[f32]> = group.iter().map(|&i| audio.get(wins[i].clone()).unwrap_or(&[])).collect();
        let e = embedder.embed_many(&clips)?;
        for (k, &i) in group.iter().enumerate() {
            if let (Some(slot), Some(v)) = (embs.get_mut(i), e.get(k)) {
                *slot = v.clone();
            }
        }
    }
    if center {
        crate::speakers::center(&mut embs);
    }
    let units: Vec<Vec<f32>> = embs.iter().map(|e| unit(e)).collect();
    // each speaker's centre: the windows wholly inside one of its turns
    let owner = |w: &Range<usize>| turns.iter().find(|t| t.start <= w.start && w.end <= t.end).map(|t| t.speaker);
    let dim = units.iter().map(Vec::len).max().unwrap_or(0);
    let mut centres = vec![vec![0f32; dim]; speakers];
    for (w, u) in wins.iter().zip(&units) {
        if let Some(c) = owner(w).and_then(|s| centres.get_mut(s)) {
            for (x, y) in c.iter_mut().zip(u) {
                *x += y;
            }
        }
    }
    let centres: Vec<Vec<f32>> = centres.iter().map(|c| unit(c)).collect();
    let dot = |a: &[f32], b: &[f32]| -> f32 { a.iter().zip(b).map(|(x, y)| x * y).sum() };
    let mut marks: Vec<Range<usize>> = Vec::new();
    for (w, u) in wins.iter().zip(&units) {
        let mut sims: Vec<f32> = centres.iter().map(|c| dot(u, c)).collect();
        sims.sort_by(|a, b| b.total_cmp(a));
        let (s1, s2) = (sims.first().copied().unwrap_or(0.0), sims.get(1).copied().unwrap_or(-1.0));
        if s2 >= o.second && s1 - s2 <= o.margin {
            // the middle of the window, where it is most like itself
            let q = w.len() / 4;
            marks.push(w.start + q..w.end - q);
        }
    }
    marks.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for m in marks {
        match merged.last_mut() {
            Some(l) if m.start <= l.end + hop => l.end = l.end.max(m.end),
            _ => merged.push(m),
        }
    }
    let min = secs(o.min);
    merged.retain(|r| r.len() >= min);
    Ok(merged)
}

fn unit(e: &[f32]) -> Vec<f32> {
    let n = e.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n.is_finite() && n > 0.0 { e.iter().map(|x| x / n).collect() } else { vec![0.0; e.len()] }
}

/// What to silence when keeping `keep`.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Plan {
    /// Stretches to silence, seconds from the analysed audio's start.
    pub mute: Vec<(f64, f64)>,
    /// Overlaps of a kept and a silenced speaker, seconds (kept or silenced as asked).
    pub mixed: Vec<(f64, f64)>,
    /// Seconds silenced.
    pub muted: f64,
}

/// The stretches to silence: the turns of speakers not in `keep`, less the kept speakers' turns,
/// and less the overlaps when `keep_overlaps`; gaps under 0.15 s between them closed, stretches
/// under `min_mute` seconds left alone.
pub fn plan(a: &Analysis, keep: &[usize], keep_overlaps: bool, min_mute: f64) -> Plan {
    let sr = f64::from(SAMPLE_RATE);
    let to_s = |r: &Range<usize>| (r.start as f64 / sr, r.end as f64 / sr);
    let others: Vec<(f64, f64)> = a.turns.iter().filter(|t| !keep.contains(&t.speaker)).map(|t| to_s(&(t.start..t.end))).collect();
    let kept: Vec<(f64, f64)> = a.turns.iter().filter(|t| keep.contains(&t.speaker)).map(|t| to_s(&(t.start..t.end))).collect();
    // overlaps that touch both a kept and a silenced speaker's turn, or lie in a silenced turn
    let ov: Vec<(f64, f64)> = a.overlaps.iter().map(to_s).filter(|(x, y)| others.iter().any(|(p, q)| p < y && x < q)).collect();
    let mut mute = merge(others, 0.15);
    mute = subtract(&mute, &kept);
    if keep_overlaps {
        mute = subtract(&mute, &ov);
    }
    let min = if min_mute.is_finite() { min_mute.max(0.0) } else { 0.2 };
    mute.retain(|(x, y)| y - x >= min);
    let muted = mute.iter().map(|(x, y)| y - x).sum();
    Plan { mute, mixed: ov, muted }
}

fn merge(mut v: Vec<(f64, f64)>, gap: f64) -> Vec<(f64, f64)> {
    v.retain(|(a, b)| a.is_finite() && b.is_finite() && b > a);
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a <= l.1 + gap => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// `v` without the parts `cut` covers.
fn subtract(v: &[(f64, f64)], cut: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let cut = merge(cut.to_vec(), 0.0);
    let mut out = Vec::new();
    for &(a, b) in v {
        let mut s = a;
        for &(x, y) in cut.iter().filter(|(x, y)| *x < b && *y > a) {
            if x > s {
                out.push((s, x.min(b)));
            }
            s = s.max(y);
        }
        if s < b {
            out.push((s, b));
        }
    }
    out
}

/// Gain keyframes (seconds, dB) between `start` and `end` that sit at 0 dB and fall to
/// `depth_db` over each `mute` stretch: down over the first `fade` seconds of it, up over the
/// last, so the kept speech either side is never lowered (a stretch shorter than two fades
/// ramps half-way in and out). Times strictly increasing.
pub fn gain_keyframes(mute: &[(f64, f64)], start: f64, end: f64, depth_db: f64, fade: f64) -> Vec<(f64, f64)> {
    let depth = if depth_db.is_finite() { depth_db.clamp(-96.0, 0.0) } else { -60.0 };
    let fade = if fade.is_finite() { fade.clamp(0.001, 2.0) } else { 0.04 };
    if !(start.is_finite() && end.is_finite() && end > start) {
        return Vec::new();
    }
    let mut out: Vec<(f64, f64)> = vec![(start, 0.0)];
    for &(a, b) in &merge(mute.to_vec(), 0.0) {
        let (a, b) = (a.max(start), b.min(end));
        if b <= a {
            continue;
        }
        let f = fade.min((b - a) / 2.0);
        for (t, v) in [(a, 0.0), (a + f, depth), (b - f, depth), (b, 0.0)] {
            match out.last_mut() {
                Some(l) if t <= l.0 + 1e-9 => {
                    // a ramp that starts where the last ended: keep the lower level there
                    l.1 = l.1.min(v);
                }
                _ => out.push((t, v)),
            }
        }
    }
    if out.last().is_some_and(|l| l.0 < end) {
        out.push((end, 0.0));
    }
    out
}

/// The gain (linear) at `t` of keyframes from [`gain_keyframes`] (dB interpolated linearly).
pub fn gain_at(keys: &[(f64, f64)], t: f64) -> f32 {
    let i = keys.partition_point(|k| k.0 <= t);
    let db = match (i.checked_sub(1).and_then(|j| keys.get(j)), keys.get(i)) {
        (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0),
        (Some(a), _) => a.1,
        (None, Some(b)) => b.1,
        (None, None) => 0.0,
    };
    10f64.powf(db / 20.0) as f32
}

#[cfg(test)]
#[path = "keep_tests.rs"]
mod tests;
