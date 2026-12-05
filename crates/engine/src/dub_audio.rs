//! Dub packs, the sound ([`crate::dub`]): the music-and-effects bed, each line fitted into its
//! slot, the voice track laid over the bed at the original's balance, and the files.
//!
//! **The bed** is the sequence's own mix (the mixer graph as it plays) with the voice taken
//! out: narration clips (and tracks named for narration or voice-over) silenced, and the
//! tracks that carry speech in their clips ([`SpeechPlan::remove`]: Dialogue clips) either
//! muted or, where the voice is baked into a clip with its room and sound, run through voice
//! isolation (DeepFilterNet 3, offline) and the voice it finds subtracted, so the room stays.
//! The original mix and the speech alone are metered on the way ([`Bed::original_lufs`],
//! [`Bed::speech_lufs`]).
//!
//! **A dub** is the bed plus the voice track: every line at its place, the voice raised or
//! lowered so it is as loud as the original speech was, then the whole matched to the original
//! mix's integrated loudness (a true-peak limiter at −1 dBTP for the peaks that pushes over),
//! exactly the range's length in samples.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use filmcraft_audio_dsp::effects::voice::VoiceModel;
use filmcraft_audio_dsp::{AudioEffect, LoudnessMeter};
use filmcraft_project::{ClipId, Project, Sequence};
use filmcraft_render::{MixStream, SourceProvider};

/// The highest pitch-preserving speed-up a line gets to fit its slot.
pub const MAX_STRETCH: f64 = 1.15;
/// The true-peak ceiling of a dub, dBTP.
pub const CEILING_DBTP: f32 = -1.0;
/// The limiter's (sample-peak) ceiling: under the true-peak ceiling, so what passes between
/// samples mostly stays under it too.
const LIMITER_CEILING_DBFS: f32 = -1.5;
/// The bitrate of an `.m4a` dub, kbps.
pub const M4A_KBPS: u32 = 192;
/// Loudness used for the voice when the original has no speech to measure, LUFS.
const FALLBACK_SPEECH_LUFS: f64 = -18.0;

/// Which parts of a sequence carry the voice that is dubbed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeechPlan {
    /// Clips silenced in the bed (narrations).
    pub mute_clips: HashSet<ClipId>,
    /// Audio tracks (indexes) silenced in the bed (narration and voice-over tracks).
    pub mute_tracks: Vec<usize>,
    /// Audio tracks whose clips have speech baked in with other sound: the voice is taken out
    /// (isolated and subtracted), or the track muted when voice isolation is not installed.
    pub remove: Vec<usize>,
}

impl SpeechPlan {
    pub fn is_empty(&self) -> bool {
        self.mute_clips.is_empty() && self.mute_tracks.is_empty() && self.remove.is_empty()
    }
}

/// A track named for a voice-over ("Narration", "Voice-over", "VO", "Voice"): its clips are speech.
pub fn voice_track_name(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    n.contains("narrat") || n.contains("voice") || n == "vo" || n.starts_with("vo ") || n.contains("voiceover") || n.contains("dub")
}

/// What carries the voice of `seq` (see the module docs). `dialogue`: what to do with Dialogue
/// tracks (`remove`, `mute`, `keep`).
pub fn speech_plan(project: &Project, seq: &Sequence, dialogue: &str) -> SpeechPlan {
    let mut plan = SpeechPlan::default();
    for (k, t) in seq.audio_tracks.iter().enumerate() {
        if voice_track_name(&t.name) {
            plan.mute_tracks.push(k);
            continue;
        }
        let mut narrations = 0usize;
        for it in &t.items {
            if project.narrations.contains_key(&it.item) {
                plan.mute_clips.insert(it.id);
                narrations += 1;
            }
        }
        // narrations are silenced whole, never taken out (what voice isolation leaves of them would
        // stay in the bed): the track is dialogue only for what else it holds
        let role = if narrations == 0 {
            crate::mix_analysis::track_role(t)
        } else {
            let mut rest = t.clone();
            rest.items.retain(|i| !project.narrations.contains_key(&i.item));
            crate::mix_analysis::track_role(&rest)
        };
        if role == crate::mix_analysis::Role::Speech {
            match dialogue {
                "mute" => plan.mute_tracks.push(k),
                "keep" => {}
                _ => plan.remove.push(k),
            }
        }
    }
    plan
}

/// How many enabled clips that carry the voice (`plan`: narrations, voice and dialogue tracks)
/// have no file on disk. The original mix and its speech are then measured without them.
pub fn voice_files_missing(project: &Project, seq: &Sequence, plan: &SpeechPlan) -> usize {
    let mut n = 0usize;
    for (k, t) in seq.audio_tracks.iter().enumerate() {
        let whole = plan.mute_tracks.contains(&k) || plan.remove.contains(&k);
        for it in t.items.iter().filter(|i| i.enabled && (whole || plan.mute_clips.contains(&i.id))) {
            let gone = project.item(it.item).and_then(|x| x.as_media()).is_some_and(|m| match &m.media {
                filmcraft_project::MediaRef::File { path } => !std::path::Path::new(path).exists(),
                filmcraft_project::MediaRef::Generator(_) => false,
            });
            n = n.saturating_add(usize::from(gone));
        }
    }
    n
}

/// The bed and what was measured making it.
#[derive(Clone, Debug, Default)]
pub struct Bed {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub rate: u32,
    /// Integrated loudness of the original mix and of its speech alone, LUFS (not finite: silence).
    pub original_lufs: f64,
    pub speech_lufs: f64,
    /// What was done to which track, for the manifest.
    pub notes: Vec<String>,
}

/// A copy of `seq` with the `plan`'s voice silenced (`bed`), or with only it playing (`!bed`;
/// `only_remove`: only the tracks the voice is taken out of, without their narrations).
pub(crate) fn variant(seq: &Sequence, plan: &SpeechPlan, bed: bool, only_remove: bool) -> Sequence {
    let mut q = seq.clone();
    for (k, t) in q.audio_tracks.iter_mut().enumerate() {
        let muted_track = plan.mute_tracks.contains(&k);
        let removed = plan.remove.contains(&k);
        if bed {
            if muted_track || removed {
                t.muted = true;
            }
            for it in t.items.iter_mut() {
                if plan.mute_clips.contains(&it.id) {
                    it.enabled = false;
                }
            }
        } else if only_remove {
            t.muted = !removed;
            t.solo = false;
            // a narration is silenced in the bed; taken out here as well, what isolation leaves of
            // it would come back
            for it in t.items.iter_mut() {
                if plan.mute_clips.contains(&it.id) {
                    it.enabled = false;
                }
            }
        } else {
            let has_voice_clip = t.items.iter().any(|i| plan.mute_clips.contains(&i.id));
            t.solo = false;
            if muted_track || removed {
                continue;
            }
            if has_voice_clip {
                for it in t.items.iter_mut() {
                    if !plan.mute_clips.contains(&it.id) {
                        it.enabled = false;
                    }
                }
            } else {
                t.muted = true;
            }
        }
    }
    q
}

/// Render `q` over sequence samples `[a0, a1)`, one second at a time, into `f` (left, right);
/// stops with an error once `cancel` says so.
fn render(
    project: &Project,
    q: &Sequence,
    (a0, a1): (i64, i64),
    sources: &dyn SourceProvider,
    cancel: &dyn Fn() -> bool,
    f: &mut dyn FnMut(&[f32], &[f32]),
) -> Result<(), String> {
    let sr = i64::from(q.settings.sample_rate.max(1));
    let stream = MixStream::new();
    let mut pos = a0;
    while pos < a1 {
        if cancel() {
            return Err("cancelled".into());
        }
        let n = usize::try_from((a1 - pos).min(sr)).map_err(|_| "internal: block size")?;
        let b = filmcraft_render::audio::mix_sequence(project, q, pos, n, sources, &stream);
        let (Some(l), Some(r)) = (b.channels.first(), b.channels.get(1).or(b.channels.first())) else {
            return Err("the mixer rendered no channels".into());
        };
        let take = n.min(l.len()).min(r.len());
        f(l.get(..take).unwrap_or(&[]), r.get(..take).unwrap_or(&[]));
        if take < n {
            let pad = vec![0f32; n - take];
            f(&pad, &pad);
        }
        pos += n as i64;
    }
    Ok(())
}

/// The integrated loudness of `q` over the range (LUFS; not finite when silent).
fn loudness(project: &Project, q: &Sequence, range: (i64, i64), sources: &dyn SourceProvider, cancel: &dyn Fn() -> bool) -> Result<f64, String> {
    let mut m = LoudnessMeter::new(f64::from(q.settings.sample_rate.max(1)), 2);
    render(project, q, range, sources, cancel, &mut |l, r| m.process(&[l, r]))?;
    Ok(m.integrated())
}

/// Make the bed of `seq` over sequence samples `range` (see the module docs). `isolation`: the
/// voice isolation model (neural; `None`: tracks with baked-in speech are muted instead).
/// `step` is called after each of the passes (four at most).
#[allow(clippy::too_many_arguments)]
pub fn make_bed(
    project: &Project,
    seq: &Sequence,
    range: (i64, i64),
    plan: &SpeechPlan,
    sources: &dyn SourceProvider,
    isolation: Option<Arc<dyn VoiceModel>>,
    cancel: &dyn Fn() -> bool,
    step: &mut dyn FnMut(&str),
) -> Result<Bed, String> {
    let rate = seq.settings.sample_rate.max(1);
    let len = usize::try_from(range.1.saturating_sub(range.0)).map_err(|_| "the range is empty")?;
    let mut bed = Bed { rate, ..Default::default() };
    step("Measuring the original mix");
    bed.original_lufs = loudness(project, seq, range, sources, cancel)?;
    step("Measuring the original speech");
    bed.speech_lufs = if plan.is_empty() { f64::NEG_INFINITY } else { loudness(project, &variant(seq, plan, false, false), range, sources, cancel)? };
    let name = |k: usize| seq.audio_tracks.get(k).map_or_else(|| format!("A{}", k + 1), |t| format!("A{} {}", k + 1, t.name));
    let mut plan = plan.clone();
    if !plan.remove.is_empty() && isolation.is_none() {
        for k in std::mem::take(&mut plan.remove) {
            bed.notes.push(format!("{}: speech is baked into its clips and voice isolation is not installed (audio.downloadVoiceModel): muted", name(k)));
            plan.mute_tracks.push(k);
        }
    }
    for k in &plan.mute_tracks {
        bed.notes.push(format!("{}: muted (voice)", name(*k)));
    }
    if !plan.mute_clips.is_empty() {
        bed.notes.push(format!("{} narration clip(s) silenced", plan.mute_clips.len()));
    }
    step("Rendering the music and effects");
    bed.left.reserve_exact(len);
    bed.right.reserve_exact(len);
    render(project, &variant(seq, &plan, true, false), range, sources, cancel, &mut |l, r| {
        bed.left.extend_from_slice(l);
        bed.right.extend_from_slice(r);
    })?;
    if let Some(model) = isolation.filter(|_| !plan.remove.is_empty()) {
        step("Taking the voice out of the dialogue");
        let mut stem: Vec<Vec<f32>> = vec![Vec::with_capacity(len), Vec::with_capacity(len)];
        render(project, &variant(seq, &plan, false, true), range, sources, cancel, &mut |l, r| {
            if let Some(c) = stem.get_mut(0) {
                c.extend_from_slice(l);
            }
            if let Some(c) = stem.get_mut(1) {
                c.extend_from_slice(r);
            }
        })?;
        let original = stem.clone();
        let mut fx = filmcraft_audio_dsp::effects::VoiceIsolation::with_model(rate as f32, 2, Some(model));
        fx.set_param("intensity", 100.0);
        fx.reset();
        filmcraft_audio_dsp::effects::voice::process_offline(&mut fx, &mut stem);
        // what is left of the dialogue without its voice: the room, the sound of the scene
        for (c, dst) in [&mut bed.left, &mut bed.right].into_iter().enumerate() {
            let (Some(o), Some(v)) = (original.get(c), stem.get(c)) else { continue };
            for ((d, a), b) in dst.iter_mut().zip(o).zip(v) {
                let rest = a - b;
                if rest.is_finite() {
                    *d += rest;
                }
            }
        }
        for k in &plan.remove {
            bed.notes.push(format!("{}: the voice taken out with voice isolation (the room and the sound kept)", name(*k)));
        }
    }
    bed.left.resize(len, 0.0);
    bed.right.resize(len, 0.0);
    Ok(bed)
}

/// `x` (mono at `from`) at `to`.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || from == 0 || to == 0 {
        return x.to_vec();
    }
    filmcraft_audio_dsp::resample::resample_sinc(x, from, to)
}

/// `x` (mono at `rate`) played `speed` times as fast at its own pitch (WSOLA).
pub fn stretch(x: &[f32], rate: u32, speed: f64) -> Result<Vec<f32>, String> {
    if (speed - 1.0).abs() < 1e-4 {
        return Ok(x.to_vec());
    }
    let out = filmcraft_audio_dsp::stretch::stretch(&[x], rate, speed).map_err(|e| e.to_string())?;
    Ok(out.into_iter().next().unwrap_or_default())
}

/// Integrated loudness of a mono voice track heard on both speakers, LUFS.
pub fn voice_lufs(v: &[f32], rate: u32) -> f64 {
    let mut m = LoudnessMeter::new(f64::from(rate.max(1)), 2);
    for c in v.chunks(rate.max(1) as usize) {
        m.process(&[c, c]);
    }
    m.integrated()
}

/// What a dub measured once mixed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mixed {
    pub lufs: f64,
    pub true_peak: f64,
    pub voice_gain_db: f64,
    pub gain_db: f64,
}

/// The bed with the voice track `voice` (mono, the bed's rate and length) over it: the voice at
/// `speech_lufs` (the original speech's loudness), the whole at `target_lufs` with the
/// −1 dBTP limiter. Planar stereo, the bed's length.
pub fn mix(bed: &Bed, voice: &[f32], target_lufs: f64) -> (Vec<Vec<f32>>, Mixed) {
    let rate = bed.rate;
    let mut out = vec![bed.left.clone(), bed.right.clone()];
    let speech = if bed.speech_lufs.is_finite() { bed.speech_lufs } else { FALLBACK_SPEECH_LUFS };
    let have = voice_lufs(voice, rate);
    let voice_gain_db = if have.is_finite() { filmcraft_audio_dsp::normalize_gain_db(have, speech).clamp(-30.0, 30.0) } else { 0.0 };
    let g = filmcraft_audio_dsp::db_to_gain(voice_gain_db as f32);
    for c in out.iter_mut() {
        for (d, v) in c.iter_mut().zip(voice) {
            *d += v * g;
        }
    }
    let mut gain_db = 0.0;
    let channels = out.len();
    // the level, then the limiter (always: the voice laid over the bed can peak above it even
    // when the level is already right), a few rounds until it measures within 0.2 LU
    for _ in 0..4 {
        let l = lufs(&out, rate);
        let delta = if target_lufs.is_finite() && l.is_finite() {
            filmcraft_audio_dsp::normalize_gain_db(l, target_lufs).clamp(-40.0 - gain_db, 40.0 - gain_db)
        } else {
            0.0
        };
        if delta.abs() >= 0.2 {
            gain_db += delta;
            let gg = filmcraft_audio_dsp::db_to_gain(delta as f32);
            out.iter_mut().for_each(|c| c.iter_mut().for_each(|v| *v *= gg));
        }
        let mut lim = filmcraft_audio_dsp::effects::Limiter::new(rate as f32, channels);
        lim.set_param("ceiling", LIMITER_CEILING_DBFS);
        filmcraft_audio_dsp::effects::voice::process_offline(&mut lim, &mut out);
        if delta.abs() < 0.2 {
            break;
        }
    }
    // what the limiter let through between samples comes off the whole: the true peak at the ceiling
    let tp = true_peak(&out, rate);
    if tp.is_finite() && tp > f64::from(CEILING_DBTP) {
        let cut = f64::from(CEILING_DBTP) - tp;
        gain_db += cut;
        let gg = filmcraft_audio_dsp::db_to_gain(cut as f32);
        out.iter_mut().for_each(|c| c.iter_mut().for_each(|v| *v *= gg));
    }
    let mut m = LoudnessMeter::new(f64::from(rate.max(1)), 2);
    let refs: Vec<&[f32]> = out.iter().take(2).map(Vec::as_slice).collect();
    m.process(&refs);
    (out, Mixed { lufs: m.integrated(), true_peak: m.true_peak_dbtp(), voice_gain_db, gain_db })
}

/// The true peak of `ch` (the first two channels), dBTP.
fn true_peak(ch: &[Vec<f32>], rate: u32) -> f64 {
    let mut m = LoudnessMeter::new(f64::from(rate.max(1)), ch.len().clamp(1, 2));
    let refs: Vec<&[f32]> = ch.iter().take(2).map(Vec::as_slice).collect();
    m.process(&refs);
    m.true_peak_dbtp()
}

fn lufs(ch: &[Vec<f32>], rate: u32) -> f64 {
    let mut m = LoudnessMeter::new(f64::from(rate.max(1)), ch.len().clamp(1, 2));
    let refs: Vec<&[f32]> = ch.iter().take(2).map(Vec::as_slice).collect();
    m.process(&refs);
    m.integrated()
}

/// Write planar stereo `audio` at `rate` to `path`: `.m4a` (AAC-LC, [`M4A_KBPS`]) or `.wav`
/// (24-bit). The bytes written.
pub fn write_audio(path: &std::path::Path, audio: &[Vec<f32>], rate: u32) -> Result<u64, String> {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "m4a" => {
            let p = path.to_str().ok_or("the output path is not valid text")?;
            filmcraft_export::encode_m4a(p, audio, rate, M4A_KBPS).map_err(|e| format!("{}: {e}", path.display()))
        }
        "wav" => {
            let n = audio.iter().map(Vec::len).min().unwrap_or(0);
            let ch = audio.len().clamp(1, 2);
            let mut inter = Vec::with_capacity(n.saturating_mul(ch));
            for i in 0..n {
                for c in audio.iter().take(ch) {
                    inter.push(c.get(i).copied().unwrap_or(0.0));
                }
            }
            let data = filmcraft_export::write_wav(&inter, ch as u16, rate, filmcraft_export::SampleFormat::Int24)?;
            filmcraft_format::atomic_write(path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(data.len() as u64)
        }
        _ => Err(format!("{}: a dub is .m4a or .wav", path.display())),
    }
}

/// A job's progress counter moved on by `n`.
pub fn advance(p: &filmcraft_export::Progress, n: u64) {
    p.done.fetch_add(n, Ordering::Relaxed);
}
