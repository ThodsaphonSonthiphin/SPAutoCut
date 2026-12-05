//! The seed check and the step from a seed to an audition (`voice.checkSeed`, `voice.seed`,
//! `voice.seedScript`; feature `neural-voices`): decoding, the models, the files. The measures,
//! the thresholds and the script matching are `filmcraft_tts::voice_lab::seed`.

use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use filmcraft_tts::clone;
use filmcraft_tts::voice_lab::{self as vl, Span, Target, seed as sd, signal, styles as st};

use super::super::{AuditionParams, FindParams, SeedParams, StylesParams};
use super::styles::{Hearers, features_json};
use super::{Ears, R, RATE, cancelled, decode, file_name, gpu, models, natural_profile, open, out_dir, reference_audio, safe, status, write_json};
use crate::Services;
use crate::media_pool::MediaPool;

/// The rate a seed's samples are measured at (the band to 24 kHz).
const SEED_RATE: u32 = 48_000;
/// The longest seed looked at, seconds (a seed is a few minutes).
const MAX_SEED_SECONDS: f64 = 1800.0;
/// The longest utterance heard at once, seconds.
const MAX_UTTERANCE_S: f64 = 20.0;
/// Largest reading script file read.
const MAX_SCRIPT_BYTES: u64 = 256 * 1024;
/// The speaker's tone colour and ECAPA embedding are taken from at most this many stretches of
/// this many seconds of the seed's speech, spread over it.
const SPEAKER_CHUNKS: usize = 6;
const SPEAKER_CHUNK_S: f64 = 15.0;
/// The speaker check of `voice refs` on a seed: this far under the lowest tone-colour similarity
/// of the seed's stretches to the voice (a new room and microphone move it, and so does the
/// language), never under the floor, never over the lab's default.
const SIMILARITY_MARGIN: f64 = 0.07;
const SIMILARITY_FLOOR: f64 = 0.5;
/// Lively deliveries should have this much more pitch range (semitones) than the plain ones.
const LIVELY_MARGIN_ST: f64 = 0.5;

/// The reading script `src` names: `builtin`, or a file.
fn load_script(src: &str) -> R<sd::Script> {
    if src == "builtin" {
        return sd::Script::builtin().map_err(|e| e.to_string());
    }
    let meta = std::fs::metadata(src).map_err(|e| format!("the reading script {src}: {e}"))?;
    if meta.len() > MAX_SCRIPT_BYTES {
        return Err(format!("the reading script {src} is too large ({} KB at most)", MAX_SCRIPT_BYTES / 1024));
    }
    let text = std::fs::read_to_string(src).map_err(|e| format!("the reading script {src}: {e}"))?;
    sd::parse_script(&text).map_err(|e| format!("{src}: {e}"))
}

/// `voice.seedScript`.
pub(crate) fn script_json() -> R<Value> {
    let s = sd::Script::builtin().map_err(|e| e.to_string())?;
    Ok(json!({"text": sd::BUILTIN_SCRIPT, "passages": s.passages, "sentences": s.sentences()}))
}

/// Up to [`SPEAKER_CHUNKS`] stretches of [`SPEAKER_CHUNK_S`] of `speech` (mono at `rate`),
/// spread over it.
fn speaker_chunks(speech: &[f32], rate: u32) -> Vec<&[f32]> {
    let len = (SPEAKER_CHUNK_S * f64::from(rate)) as usize;
    if speech.len() <= len || len == 0 {
        return vec![speech];
    }
    let n = (speech.len() / len).clamp(1, SPEAKER_CHUNKS);
    let step = (speech.len() - len) / n.max(2).saturating_sub(1).max(1);
    (0..n).filter_map(|k| speech.get(k * step..k * step + len)).collect()
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

/// ECAPA speaker similarity of stretches of the seed's speech (`speech`, mono at [`RATE`]) to the
/// voice's sample; none with a note when the speaker model is not there.
#[cfg(feature = "whisper")]
fn ecapa_similarity(models: &Path, profile: &clone::Profile, speech: &[f32], notes: &mut Vec<String>) -> Vec<f64> {
    let Some(model) = filmcraft_speech::ecapa::load_cached(models) else {
        notes.push(format!(
            "the speaker was not compared: the speaker model {} is not downloaded (transcript.downloadModel)",
            filmcraft_speech::models::ECAPA_MODEL
        ));
        return Vec::new();
    };
    let voices = clone::voices_dir(models);
    let Some(path) = clone::sample_path(&voices, profile).or_else(|| clone::full_sample_path(&voices, profile).ok()) else { return Vec::new() };
    let to16 = |x: &[f32], rate: u32| filmcraft_audio_dsp::resample::resample_sinc(x, rate, filmcraft_speech::SAMPLE_RATE);
    let reference =
        match filmcraft_tts::wav::read(&path).map_err(|e| e.to_string()).and_then(|(x, rate)| model.embed(&to16(&x, rate)).map_err(|e| e.to_string())) {
            Ok(r) => r,
            Err(e) => {
                notes.push(format!("the speaker was not compared: the voice's sample: {e}"));
                return Vec::new();
            }
        };
    speaker_chunks(speech, RATE)
        .into_iter()
        .filter_map(|c| model.embed(&to16(c, RATE)).ok())
        .map(|e| f64::from(filmcraft_speech::ecapa::cosine(&e, &reference)))
        .filter(|s| s.is_finite())
        .collect()
}

fn lowest(v: &[f64]) -> Option<f64> {
    v.iter().copied().filter(|x| x.is_finite()).min_by(f64::total_cmp)
}

#[cfg(not(feature = "whisper"))]
fn ecapa_similarity(_: &Path, _: &clone::Profile, _: &[f32], notes: &mut Vec<String>) -> Vec<f64> {
    notes.push("the speaker was not compared: this build has no speaker model".into());
    Vec::new()
}

/// What a check found, for the steps after it.
struct Checked {
    report: Value,
    go: bool,
    script: Option<sd::Script>,
    found: Vec<sd::PassageRead>,
    /// ECAPA and tone-colour similarity of the seed's stretches to the voice: the lowest.
    speaker_lowest: Option<f64>,
    tone_lowest: Option<f64>,
    /// The seed, mono at [`RATE`].
    audio: Vec<f32>,
}

/// Check the seed `sp` names.
fn run_check(sp: &SeedParams, media: &MediaPool, services: &dyn Services, prog: &filmcraft_export::Progress) -> R<Checked> {
    let limits = sd::Limits::DEFAULT;
    let script = sp.script.as_deref().map(load_script).transpose()?;
    let models = models().ok();
    let profile = match (&sp.voice, &models) {
        (Some(v), Some(m)) => Some(natural_profile(m, v)?),
        (Some(_), None) => return Err("no data directory for the voice".into()),
        _ => None,
    };
    let src = open(media, services, &sp.path).map_err(|e| format!("{}: {e}", sp.path))?;
    let secs = src.info().duration.seconds();
    if !secs.is_finite() || secs < 3.0 {
        return Err(format!("{}: shorter than 3 s", file_name(&sp.path)));
    }
    if secs > MAX_SEED_SECONDS {
        return Err(format!("{}: {:.0} minutes long; a seed is a few minutes ({:.0} at most)", file_name(&sp.path), secs / 60.0, MAX_SEED_SECONDS / 60.0));
    }
    status(prog, "measuring the recording");
    let x = decode(&src, 0.0, secs, SEED_RATE)?;
    let sig = sd::measure(&x, SEED_RATE, &limits).map_err(|e| e.to_string())?;
    let audio = filmcraft_audio_dsp::resample::resample_sinc(&x, SEED_RATE, RATE);
    drop(x);
    // the utterances: phrases joined across silences shorter than a sentence pause
    let f = signal::frames(&audio, RATE);
    let a = signal::activity(&f);
    let phrases = signal::phrases(&f, &a);
    let mut utts: Vec<sd::Utterance> = sd::utterances(&phrases, limits.sentence_pause_s, MAX_UTTERANCE_S)
        .into_iter()
        .map(|span| {
            let speech = (f.frame(span.start)..f.frame(span.end)).filter(|k| a.active.get(*k) == Some(&true)).count();
            sd::Utterance { span, speech_seconds: speech as f64 * signal::FRAME_S, language: "other".into(), heard: Vec::new() }
        })
        .collect();
    let mut notes: Vec<String> = Vec::new();
    let mut heard_with: Vec<String> = Vec::new();
    let mut languages = None;
    let unheard = if sp.hear { "no data directory for the speech models" } else { "the speech models were not asked (`hear: false`)" };
    let base = models.as_ref().filter(|_| sp.hear).ok_or_else(|| unheard.to_string()).and_then(|m| {
        filmcraft_speech::load_gpu_first(m, "whisper-base").map_err(|e| format!("the speech model whisper-base: {e} (transcript.downloadModel)"))
    });
    match (base, &models) {
        (Ok(base), Some(m)) => {
            let _gpu = gpu("voice lab: hearing the seed")?;
            prog.total.store((2 * utts.len()).max(1) as u64, Ordering::Relaxed);
            let to16 = |x: &[f32]| filmcraft_audio_dsp::resample::resample_sinc(x, RATE, filmcraft_speech::SAMPLE_RATE);
            let mut detected: Vec<String> = Vec::new();
            let count = utts.len();
            for (k, u) in utts.iter_mut().enumerate() {
                if cancelled(prog) {
                    return Err("cancelled".into());
                }
                prog.done.store(k as u64, Ordering::Relaxed);
                status(prog, &format!("hearing {}/{count} ({:.0}–{:.0} s)", k + 1, u.span.start, u.span.end));
                let opts = filmcraft_speech::Options { language: None, diarize: false, ..Default::default() };
                let tr = base.transcribe(&to16(signal::cut(&audio, RATE, u.span.widened(0.1))), &opts, &mut |_, _| true).map_err(|e| e.to_string())?;
                u.language = sd::language_of(&tr.language).to_string();
                u.heard = vec![tr.text()];
                detected.push(tr.language.clone());
            }
            heard_with.push(base.id());
            sd::smooth_languages(&mut utts);
            let hearers = utts.iter().any(|u| u.language == "ml").then(|| Hearers::load(m));
            if let Some(h) = &hearers {
                notes.extend(h.notes.iter().cloned());
            }
            for (k, u) in utts.iter_mut().enumerate() {
                if cancelled(prog) {
                    return Err("cancelled".into());
                }
                prog.done.store((count + k) as u64, Ordering::Relaxed);
                let piece = signal::cut(&audio, RATE, u.span.widened(0.1));
                match (u.language.as_str(), &hearers) {
                    ("ml", Some(h)) => {
                        status(prog, &format!("hearing the Malayalam {}/{count}", k + 1));
                        let heard = h.hear(piece, RATE, &mut notes);
                        for (model, _) in &heard {
                            if !heard_with.iter().any(|x| x == model) {
                                heard_with.push((*model).to_string());
                            }
                        }
                        if !heard.is_empty() {
                            u.heard = heard.into_iter().map(|(_, w)| w).collect();
                        }
                    }
                    // English the neighbours say it is, which the model named otherwise
                    ("en", _) if detected.get(k).is_some_and(|d| d != "en") => {
                        if let Ok(t) = base.hear(&to16(piece), "en") {
                            u.heard = vec![t];
                        }
                    }
                    _ => {}
                }
            }
            languages = Some(sd::Languages::of(&utts));
        }
        (Err(e), _) => notes.push(format!("the languages and the script were not checked: {e}")),
        (Ok(_), None) => {}
    }
    // the script
    let (found, read) = match (&script, &languages) {
        (Some(s), Some(_)) => {
            status(prog, "finding the script's sentences");
            let found = sd::read_passages(s, &utts, &limits);
            let read = sd::script_read(s, &found, &limits);
            (found, Some(read))
        }
        _ => (Vec::new(), None),
    };
    // the speaker
    let speech = clone::speech_only(&audio, RATE);
    let (mut speakers, mut tones) = (Vec::new(), Vec::new());
    if let (Some(m), Some(p)) = (&models, &profile) {
        status(prog, "comparing the speaker with the voice");
        speakers = ecapa_similarity(m, p, &speech, &mut notes);
        if filmcraft_tts::catalog::clone_installed(m) {
            let ears = Ears::new(m, false)?;
            let voice = ears.speech_colour(&reference_audio(m, p)?, RATE)?;
            let sims: Vec<f64> =
                speaker_chunks(&speech, RATE).into_iter().filter_map(|c| ears.colour_of(c, RATE).ok()).map(|c| vl::cosine(&c, &voice)).collect();
            tones = sims.into_iter().filter(|s| s.is_finite()).collect();
        }
    }
    let (speaker, tone) = (median(speakers.clone()), median(tones.clone()));
    let (speaker_lowest, tone_lowest) = (lowest(&speakers), lowest(&tones));
    let mut verdict = sd::judge(&sig, languages.as_ref(), read.as_ref(), speaker, &limits);
    // the passages, each with its prosody; lively deliveries should be livelier than plain ones
    let mut passages: Vec<Value> = Vec::new();
    let mut ranges: Vec<(String, f64)> = Vec::new();
    for r in &found {
        let mut v = serde_json::to_value(r).map_err(|e| e.to_string())?;
        v["seconds"] = json!(r.span.seconds());
        v["fitsReference"] = json!(r.language == "ml" && sd::fits_indicf5(r.span.seconds()));
        if let Ok(feat) = st::features(signal::cut(&audio, RATE, r.span), RATE) {
            v["pitchRangeSt"] = json!(feat.f0_range_st);
            v["syllableRate"] = json!(feat.syllable_rate);
            if r.clean && feat.f0_range_st.is_finite() {
                ranges.push((r.delivery.clone(), feat.f0_range_st));
            }
        }
        passages.push(v);
    }
    let of = |which: &[&str]| median(ranges.iter().filter(|(d, _)| which.contains(&d.as_str())).map(|(_, r)| *r).collect());
    let count = |which: &[&str]| ranges.iter().filter(|(d, _)| which.contains(&d.as_str())).count();
    let (lively, plain) = (["curious", "amazed", "excited"], ["plain", "explaining", "calm"]);
    let delivery = match (of(&lively), of(&plain)) {
        (Some(l), Some(p)) if count(&lively) >= 2 && count(&plain) >= 2 => {
            if l < p + LIVELY_MARGIN_ST {
                verdict.findings.push(sd::Finding {
                    id: "flat-deliveries",
                    severity: sd::Severity::Warn,
                    what: format!("the curious, amazed and excited passages are no livelier than the plain ones (pitch range {l:.1} against {p:.1} semitones)"),
                    fix: "read each passage the way its heading says, as you would say it to a friend: the cloned voice takes its liveliness from the delivery of its reference".into(),
                });
            }
            json!({"livelyPitchRangeSt": l, "plainPitchRangeSt": p})
        }
        _ => Value::Null,
    };
    let mut text = sd::verdict_text(&verdict);
    text.push_str(&measured_line(&sig, languages.as_ref(), read.as_ref(), speaker));
    let summary = match (verdict.go, verdict.findings.len()) {
        (true, 0) => "go: the recording is good to make the voice from".to_string(),
        (true, n) => format!("go, with {n} thing(s) to do better next time"),
        (false, _) => format!(
            "no-go: record again ({})",
            verdict.findings.iter().filter(|f| f.severity == sd::Severity::Block).map(|f| f.id).collect::<Vec<_>>().join(", ")
        ),
    };
    let report = json!({
        "path": sp.path,
        "summary": summary,
        "go": verdict.go,
        "findings": verdict.findings,
        "text": text,
        "signal": sig,
        "languages": languages,
        "script": read.as_ref().map(|r| {
            let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
            v["source"] = json!(sp.script);
            v["passages"] = json!(passages);
            v["deliveries"] = delivery.clone();
            v
        }),
        "utterances": utts.iter().map(|u| json!({"start": u.span.start, "end": u.span.end, "language": u.language, "heard": u.heard})).collect::<Vec<_>>(),
        "speaker": sp.voice.as_ref().map(|v| json!({
            "voice": v, "model": "ecapa-voxceleb", "similarity": speaker, "lowestSimilarity": speaker_lowest, "stretches": speakers.len(),
            "toneColourSimilarity": tone, "lowestToneColourSimilarity": tone_lowest,
        })),
        "heardWith": heard_with,
        "limits": limits,
        "notes": notes,
    });
    Ok(Checked { report, go: verdict.go, script, found, speaker_lowest, tone_lowest, audio })
}

/// What was measured, in one line under the verdict.
fn measured_line(sig: &sd::Signal, languages: Option<&sd::Languages>, read: Option<&sd::ScriptRead>, speaker: Option<f64>) -> String {
    let mut parts = vec![
        format!("level {:.1} LUFS (peak {:.1} dBFS)", sig.lufs, sig.peak_db),
        format!("noise {:.0} dBFS, {:.0} dB under the voice", sig.noise_db, sig.snr_db),
        match sig.decay_s {
            Some(t) => format!("room decay about {t:.2} s"),
            None => "room decay not measured".into(),
        },
        format!("sound up to {:.1} kHz", sig.bandwidth_hz / 1000.0),
    ];
    if let Some(l) = languages {
        parts.push(format!("English {:.0} s, Malayalam {:.0} s", l.english_s, l.malayalam_s));
    }
    if let Some(r) = read {
        parts.push(format!("script: {} of {} sentences read", r.read, r.sentences));
        if let Some(p) = r.pause_median_s {
            parts.push(format!("pauses {p:.1} s"));
        }
    }
    if let Some(s) = speaker {
        parts.push(format!("speaker similarity {s:.2}"));
    }
    format!("Measured: {}.\n", parts.join("; "))
}

fn write_check(dir: &Path, report: &mut Value) -> R<()> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("seed-check.json");
    report["report"] = json!(path);
    write_json(&path, report)?;
    std::fs::write(dir.join("seed-check.txt"), report["text"].as_str().unwrap_or("")).map_err(|e| format!("{}: {e}", dir.display()))
}

/// `voice.checkSeed`.
pub(crate) fn check(sp: &SeedParams, media: &MediaPool, services: &dyn Services, prog: &filmcraft_export::Progress) -> R<Value> {
    let mut c = run_check(sp, media, services, prog)?;
    if let Some(out) = &sp.out {
        write_check(Path::new(out), &mut c.report)?;
    }
    Ok(c.report)
}

/// A path as a shell argument.
fn quoted(p: &Path) -> String {
    format!("\"{}\"", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`"))
}

/// The references per delivery the script's Malayalam passages give: `styles.json` as the style
/// finder writes it (`tts.voiceStyles` takes its picks) and each pick's WAV.
fn script_styles(voice: &str, path: &str, out: &Path, c: &Checked, notes: &mut Vec<String>) -> R<Value> {
    let dir = out.join("styles");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let bounds = Target::Indicf5.bounds();
    let mut by_style: serde_json::Map<String, Value> = filmcraft_tts::styles::STYLES.iter().map(|s| (s.to_string(), json!([]))).collect();
    let mut picks = 0usize;
    for r in c.found.iter().filter(|r| r.language == "ml") {
        let Some(style) = sd::style_of(&r.delivery) else { continue };
        let Some((span, words)) = sd::reference_of(r, &bounds) else {
            notes.push(format!(
                "{} (take {}, {:.1} s) gives no {style} reference: {}",
                r.id,
                r.take,
                r.span.seconds(),
                if r.clean {
                    "it does not fit 6–12 s, and no pause between its sentences lets it be cut"
                } else {
                    "a sentence of it was stumbled over or left out, or other words are in it"
                }
            ));
            continue;
        };
        let Some(Value::Array(list)) = by_style.get_mut(style) else { continue };
        let id = format!("{style}-{}", list.len() + 1);
        let cut = signal::cut(&c.audio, RATE, span);
        let wav = dir.join(format!("{}.wav", safe(&id)));
        filmcraft_tts::wav::write(&wav, cut, RATE).map_err(|e| e.to_string())?;
        list.push(json!({
            "id": id,
            "style": style,
            "rank": list.len() + 1,
            "delivery": r.delivery,
            "passage": r.id,
            "take": r.take,
            "path": path,
            "clipName": file_name(path),
            "start": span.start,
            "end": span.end,
            "seconds": span.seconds(),
            "transcript": words,
            "wordsFrom": "script",
            "error": r.error,
            "features": st::features(cut, RATE).ok().map(|f| features_json(&f)),
            "wav": wav,
        }));
        picks += 1;
    }
    let report_path = out.join("styles.json");
    let tally: Vec<String> = by_style.iter().filter_map(|(k, v)| v.as_array().filter(|a| !a.is_empty()).map(|a| format!("{k} {}", a.len()))).collect();
    let report = json!({
        "voice": voice,
        "summary": format!("{picks} references by delivery from the script's passages: {}", if tally.is_empty() { "none".to_string() } else { tally.join(", ") }),
        "report": report_path,
        "out": out,
        "source": "the seed's reading script: each pick is a passage as it was read, with the script's exact words",
        "styles": by_style,
    });
    write_json(&report_path, &report)?;
    Ok(report)
}

/// `voice.seed`.
pub(crate) fn seed(sp: &SeedParams, media: &MediaPool, services: &dyn Services, prog: &filmcraft_export::Progress) -> R<Value> {
    let voice = sp.voice.clone().ok_or("`voice` is required")?;
    let models = models()?;
    let profile = natural_profile(&models, &voice)?;
    let mut c = run_check(sp, media, services, prog)?;
    let out = out_dir(sp.out.as_deref(), &models, &profile, "seed")?;
    write_check(&out, &mut c.report)?;
    let mut notes: Vec<String> = Vec::new();
    if !c.go && !sp.force {
        let text = format!(
            "{}\nNothing was auditioned: fix what the check found and record again (or go on anyway with `force`, `--force`).\n",
            c.report["text"].as_str().unwrap_or("")
        );
        std::fs::write(out.join("README.txt"), &text).map_err(|e| e.to_string())?;
        return Ok(json!({
            "voice": voice, "summary": format!("stopped at the check: {}", c.report["summary"].as_str().unwrap_or("no-go")),
            "go": false, "stopped": true, "out": out, "check": c.report, "readme": out.join("README.txt"), "text": text,
        }));
    }
    // the speaker check of the finder: a new room and microphone move the tone colour (and so
    // does the language), so it is set from the seed's own similarity when the speaker model
    // says every stretch of it is the voice's speaker
    let limits = sd::Limits::DEFAULT;
    let min_similarity = match (sp.min_similarity, c.speaker_lowest, c.tone_lowest) {
        (Some(m), _, _) => m,
        (None, Some(s), Some(t)) if s >= limits.speaker_unsure && t.is_finite() => (t - SIMILARITY_MARGIN).clamp(SIMILARITY_FLOOR, vl::MIN_SIMILARITY),
        _ => vl::MIN_SIMILARITY,
    };
    if min_similarity < vl::MIN_SIMILARITY {
        notes.push(format!(
            "the seed's tone colour is as little as {:.2} like the voice's reference (another room, microphone or language) while the speaker model says every stretch is the same speaker ({:.2} at least): stretches from {min_similarity:.2} are taken as the speaker's ({} by default), and the promote lines say so",
            c.tone_lowest.unwrap_or(0.0),
            c.speaker_lowest.unwrap_or(0.0),
            vl::MIN_SIMILARITY
        ));
    }
    // references: as many per engine as are auditioned, so that the rest of the seed is the
    // held-out speech they are compared with
    let fp = FindParams {
        voice: voice.clone(),
        paths: vec![sp.path.clone()],
        out: Some(out.to_string_lossy().into_owned()),
        max_clip_seconds: MAX_SEED_SECONDS,
        max_minutes: MAX_SEED_SECONDS / 60.0,
        max_files: 1,
        min_similarity,
        top: sp.top,
        per_clip: sp.top,
        held_out_seconds: 120.0,
        scan_per_clip: sp.top.max(3),
        own_language: true,
    };
    let mut refs = super::find(&fp, media, services, prog)?;
    let refs_path = out.join("refs.json");
    // IndicF5 candidates get the script's exact words
    let (mut exact, mut heard_only) = (0usize, 0usize);
    if let Some(list) = refs["candidates"].as_array_mut() {
        for v in list.iter_mut().filter(|v| v["target"].as_str() == Some(Target::Indicf5.id())) {
            let (Some(a), Some(b)) = (v["span"]["start"].as_f64(), v["span"]["end"].as_f64()) else { continue };
            match sd::script_words(Span::new(a, b), &c.found, &limits) {
                Some(words) => {
                    v["heardTranscript"] = v["transcript"].take();
                    v["transcript"] = json!(words);
                    v["wordsFrom"] = json!("script");
                    exact += 1;
                }
                None => {
                    v["wordsFrom"] = json!("heard");
                    heard_only += 1;
                }
            }
        }
    }
    if c.script.is_some() && heard_only > 0 {
        notes.push(format!("{heard_only} IndicF5 candidate(s) keep the words a speech model heard (their stretch is not whole script sentences read cleanly): check those words before promoting them"));
    }
    write_json(&refs_path, &refs)?;
    let candidates = |t: Target| refs["candidates"].as_array().map_or(0, |l| l.iter().filter(|v| v["target"].as_str() == Some(t.id())).count());
    for t in Target::ALL {
        if candidates(t) == 0 {
            notes.push(format!(
                "no {} candidate was found in the seed (stretches by the speaker: {:.0} s; median similarity of its speech {})",
                t.id(),
                refs["scanned"]["speakerSeconds"].as_f64().unwrap_or(0.0),
                refs["scanned"]["chunkSimilarity"]["p50"]
            ));
        }
    }
    for s in refs["scanned"]["skipped"].as_array().into_iter().flatten() {
        notes.push(format!("skipped: {}", s["reason"].as_str().unwrap_or("")));
    }
    // a reference per delivery
    let styles = match &c.script {
        Some(_) => script_styles(&voice, &sp.path, &out, &c, &mut notes),
        None => {
            let st_params = StylesParams {
                voice: voice.clone(),
                paths: vec![sp.path.clone()],
                items: Vec::new(),
                out: Some(out.to_string_lossy().into_owned()),
                top: 2,
                malayalam: true,
                hear: true,
                max_clip_seconds: MAX_SEED_SECONDS,
                max_minutes: MAX_SEED_SECONDS / 60.0,
                max_files: 1,
                min_similarity,
                speaker_refs: Vec::new(),
            };
            super::styles::find_styles(&st_params, media, services, prog)
        }
    };
    let styles = match styles {
        Ok(v) => Some(v),
        Err(e) => {
            notes.push(format!("no references by delivery: {e}"));
            None
        }
    };
    // the audition
    let mut audition = None;
    let mut audition_readme = String::new();
    if sp.audition && (candidates(Target::Voxcpm) > 0 || candidates(Target::Indicf5) > 0) {
        let ap = AuditionParams {
            voice: voice.clone(),
            report: refs_path.to_string_lossy().into_owned(),
            out: Some(out.to_string_lossy().into_owned()),
            top: sp.top,
            takes: sp.takes,
            engines: Target::ALL.iter().filter(|t| candidates(**t) > 0).map(|t| t.id().to_string()).collect(),
            variants: sp.variants,
            m4a: sp.m4a,
        };
        match super::audition(&ap, media, services, prog) {
            Ok(v) => {
                audition_readme = std::fs::read_to_string(out.join("README.txt")).unwrap_or_default();
                audition = Some(v);
            }
            Err(e) => notes.push(format!("not auditioned: {e}")),
        }
    }
    let (readme, promote) = seed_readme(&voice, &sp.path, &out, &c.report, &refs, styles.as_ref(), audition.as_ref(), min_similarity, &notes, &audition_readme);
    let readme_path = out.join("README.txt");
    std::fs::write(&readme_path, &readme).map_err(|e| format!("{}: {e}", readme_path.display()))?;
    let style_count = styles.as_ref().and_then(|s| s["styles"].as_object()).map_or(0, |m| m.values().filter_map(Value::as_array).map(Vec::len).sum::<usize>());
    let summary = format!(
        "{}; {} VoxCPM and {} IndicF5 candidates ({exact} with the script's words), {style_count} references by delivery; {}; read {}",
        c.report["summary"].as_str().unwrap_or(""),
        candidates(Target::Voxcpm),
        candidates(Target::Indicf5),
        audition.as_ref().and_then(|a| a["summary"].as_str()).unwrap_or("not auditioned"),
        readme_path.display()
    );
    Ok(json!({
        "voice": voice,
        "summary": summary,
        "go": c.go,
        "out": out,
        "readme": readme_path,
        "check": out.join("seed-check.json"),
        "findings": c.report["findings"],
        "refs": refs_path,
        "styles": styles.as_ref().map(|s| s["report"].clone()),
        "audition": audition.as_ref().map(|a| a["report"].clone()),
        "best": audition.as_ref().map(|a| a["best"].clone()),
        "minSimilarity": min_similarity,
        "promote": promote,
        "notes": notes,
    }))
}

/// `README.txt` of a seed: the check, what to listen to, and the lines that keep a reference.
/// Also returns those lines.
#[allow(clippy::too_many_arguments)]
fn seed_readme(
    voice: &str,
    path: &str,
    out: &Path,
    check: &Value,
    refs: &Value,
    styles: Option<&Value>,
    audition: Option<&Value>,
    min_similarity: f64,
    notes: &[String],
    audition_readme: &str,
) -> (String, Vec<String>) {
    let mut s = format!("Voice seed for {voice}: {}\n\n", file_name(path));
    let mut promote: Vec<String> = Vec::new();
    s.push_str("1. THE CHECK (seed-check.json has every number)\n\n");
    s.push_str(check["text"].as_str().unwrap_or(""));
    s.push_str("\n2. LISTEN\n\n");
    let report = if audition.is_some() { out.join("audition.json") } else { out.join("refs.json") };
    let similarity = if min_similarity < vl::MIN_SIMILARITY { format!(" --min-similarity {min_similarity:.2}") } else { String::new() };
    let rel = |file: &str| Path::new(file).strip_prefix(out).map_or_else(|_| file.to_string(), |p| p.to_string_lossy().into_owned());
    for t in Target::ALL {
        let (name, what) = match t {
            Target::Voxcpm => ("English (VoxCPM2)", "the voice sample"),
            Target::Indicf5 => ("Malayalam (IndicF5)", "the reference clip and its exact words"),
        };
        s.push_str(&format!("{name}: {what}\n"));
        let entries: Vec<&Value> =
            audition.and_then(|a| a["entries"].as_array()).into_iter().flatten().filter(|e| e["target"].as_str() == Some(t.id())).collect();
        if entries.is_empty() {
            // not auditioned: the candidates themselves
            let cands: Vec<&Value> = refs["candidates"].as_array().into_iter().flatten().filter(|c| c["target"].as_str() == Some(t.id())).collect();
            if cands.is_empty() {
                s.push_str("  no candidate was found in the seed.\n\n");
                continue;
            }
            for c in &cands {
                s.push_str(&format!("  {:10} {}\n", c["id"].as_str().unwrap_or(""), rel(c["wav"].as_str().unwrap_or(""))));
            }
        }
        for e in entries.iter().filter(|e| e["error"].is_null()) {
            let file = e["files"]["readingsM4a"].as_str().or_else(|| e["files"]["readings"].as_str()).unwrap_or("");
            s.push_str(&format!(
                "  #{} {:22} {}   (similarity {:.3}, misheard {:.3}, sentence starts {:.3})\n",
                e["rank"],
                e["id"].as_str().unwrap_or(""),
                rel(file),
                e["similarity"].as_f64().unwrap_or(0.0),
                e["cer"].as_f64().unwrap_or(0.0),
                e["startCer"].as_f64().unwrap_or(0.0)
            ));
        }
        // the one to keep: the best that is not the current reference
        let best = entries.iter().find(|e| e["kind"] != "current" && e["error"].is_null()).map(|e| e["id"].as_str().unwrap_or("").to_string()).or_else(|| {
            refs["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|c| c["target"].as_str() == Some(t.id()))
                .and_then(|c| c["id"].as_str())
                .map(str::to_string)
        });
        let current_best = entries.first().is_some_and(|e| e["kind"] == "current");
        if current_best {
            s.push_str("  The voice's current reference scored best: keep a new one only if you prefer what you hear.\n");
        }
        if let Some(id) = best {
            let line = format!("filmcraft-cli voice promote --voice {voice} --report {} \"{id}\"{similarity}", quoted(&report));
            if t == Target::Indicf5 {
                let words = entries
                    .iter()
                    .find(|e| e["id"].as_str() == Some(id.as_str()))
                    .map(|e| e["transcript"].as_str().unwrap_or(""))
                    .or_else(|| {
                        refs["candidates"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|c| c["id"].as_str() == Some(id.as_str()))
                            .and_then(|c| c["transcript"].as_str())
                    })
                    .unwrap_or("");
                s.push_str(&format!("  Its words: {words}\n"));
            }
            s.push_str(&format!("  To keep it:\n    {line}\n"));
            promote.push(line);
        }
        s.push('\n');
    }
    s.push_str("Listen for: is it your voice (not thinner, not darker)? Is the first word of every sentence whole?\nDoes it sound alive, or read out? Compare each candidate with `current`, the voice as it is now.\n\n");
    s.push_str("3. A REFERENCE PER DELIVERY (Malayalam)\n\n");
    let picks: Vec<&Value> = styles.and_then(|v| v["styles"].as_object()).into_iter().flat_map(|m| m.values()).filter_map(Value::as_array).flatten().collect();
    if picks.is_empty() {
        s.push_str("  none was cut from the seed.\n");
    }
    for p in &picks {
        let id = p["id"].as_str().unwrap_or("");
        let line = format!("filmcraft-cli voice style set --voice {voice} --report {} --candidate \"{id}\"", quoted(&out.join("styles.json")));
        s.push_str(&format!(
            "  {:18} {}   ({:.1} s, pitch range {} st)\n    {}\n    {line}\n",
            id,
            rel(p["wav"].as_str().unwrap_or("")),
            p["seconds"].as_f64().unwrap_or(0.0),
            p["features"]["f0RangeSt"].as_f64().map_or("-".to_string(), |r| format!("{r:.1}")),
            p["transcript"].as_str().unwrap_or("")
        ));
        promote.push(line);
    }
    s.push_str("\n  Listen to each clip first: a narration read in a delivery sounds like its clip.\n\n");
    s.push_str("4. NOTHING HAS CHANGED YET\n\n");
    s.push_str("  The voice is as it was. The lines above change it, one reference at a time, and every\n  earlier reference is kept:\n");
    s.push_str(&format!("    filmcraft-cli voice versions --voice {voice}\n    filmcraft-cli voice rollback --voice {voice} r0\n"));
    if !notes.is_empty() {
        s.push_str("\nNOTES\n\n");
        for n in notes {
            s.push_str(&format!("  - {n}\n"));
        }
    }
    if !audition_readme.is_empty() {
        s.push_str("\n---- the audition in full ----\n\n");
        s.push_str(audition_readme);
    }
    (s, promote)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readme_gives_the_lines_to_run_and_changes_nothing() {
        let out = Path::new("/tmp/seed out");
        let check = json!({"text": "GO: the recording is good to make the voice from.\n"});
        let refs = json!({"candidates": [
            {"id": "voxcpm-1", "target": "voxcpm", "wav": "/tmp/seed out/candidates/voxcpm-1.wav"},
            {"id": "indicf5-1", "target": "indicf5", "transcript": "ഇത് കണ്ടോ!", "wav": "/tmp/seed out/candidates/indicf5-1.wav"},
        ]});
        let styles = json!({"styles": {"warm": [{"id": "warm-1", "wav": "/tmp/seed out/styles/warm-1.wav", "seconds": 8.4, "transcript": "ഹായ്.", "features": {"f0RangeSt": 5.2}}], "calm": []}});
        let audition = json!({"entries": [
            {"id": "indicf5-1", "target": "indicf5", "kind": "candidate", "rank": 1, "similarity": 0.9, "cer": 0.05, "startCer": 0.0, "transcript": "ഇത് കണ്ടോ!", "files": {"readingsM4a": "/tmp/seed out/audition/indicf5/indicf5-1.m4a"}},
            {"id": "current", "target": "indicf5", "kind": "current", "rank": 2, "similarity": 0.8, "cer": 0.1, "startCer": 0.1, "files": {"readings": "/tmp/seed out/audition/indicf5/current.wav"}},
            {"id": "current", "target": "voxcpm", "kind": "current", "rank": 1, "similarity": 0.9, "cer": 0.0, "startCer": 0.0, "files": {}},
            {"id": "voxcpm-1", "target": "voxcpm", "kind": "candidate", "rank": 2, "similarity": 0.85, "cer": 0.0, "startCer": 0.0, "files": {}},
            {"id": "voxcpm-2", "target": "voxcpm", "kind": "candidate", "rank": 3, "error": "no sound", "files": {}},
        ]});
        let (text, lines) =
            seed_readme("clone:me", "/in/seed.m4a", out, &check, &refs, Some(&styles), Some(&audition), 0.78, &["a note".to_string()], "AUDITION");
        assert_eq!(
            lines,
            [
                "filmcraft-cli voice promote --voice clone:me --report \"/tmp/seed out/audition.json\" \"voxcpm-1\" --min-similarity 0.78",
                "filmcraft-cli voice promote --voice clone:me --report \"/tmp/seed out/audition.json\" \"indicf5-1\" --min-similarity 0.78",
                "filmcraft-cli voice style set --voice clone:me --report \"/tmp/seed out/styles.json\" --candidate \"warm-1\"",
            ]
        );
        for l in &lines {
            assert!(text.contains(l.as_str()), "{l}");
        }
        for want in [
            "GO: ",
            "audition/indicf5/indicf5-1.m4a",
            "Its words: ഇത് കണ്ടോ!",
            "current reference scored best",
            "styles/warm-1.wav",
            "NOTHING HAS CHANGED YET",
            "a note",
            "AUDITION",
        ] {
            assert!(text.contains(want), "{want}\n{text}");
        }
        assert!(!text.contains("voxcpm-2"), "{text}");
        // not auditioned: the candidates of refs.json, promoted from it, at the default threshold
        let (text, lines) = seed_readme("clone:me", "/in/seed.m4a", out, &check, &refs, None, None, vl::MIN_SIMILARITY, &[], "");
        assert_eq!(lines[0], "filmcraft-cli voice promote --voice clone:me --report \"/tmp/seed out/refs.json\" \"voxcpm-1\"");
        assert!(text.contains("candidates/indicf5-1.wav") && text.contains("none was cut"), "{text}");
        // hostile reports: nothing to promote, no panic
        let (text, lines) =
            seed_readme("clone:me", "", out, &json!(3), &json!([]), Some(&json!({"styles": 5})), Some(&json!({"entries": "x"})), f64::NAN, &[], "");
        assert!(lines.is_empty() && text.contains("no candidate was found"), "{text}");
    }

    #[test]
    fn paths_are_quoted_for_a_shell() {
        assert_eq!(quoted(Path::new("/a b/$c\"d`")), "\"/a b/\\$c\\\"d\\`\"");
    }

    #[test]
    fn the_speaker_is_measured_on_stretches_spread_over_the_seed() {
        let x = vec![0f32; 100 * RATE as usize];
        let c = speaker_chunks(&x, RATE);
        assert_eq!((c.len(), c[0].len()), (SPEAKER_CHUNKS, 15 * RATE as usize));
        assert_eq!(lowest(&[0.4, f64::NAN, 0.2, 0.9]), Some(0.2));
        assert_eq!(lowest(&[]), None);
        assert_eq!(speaker_chunks(&x[..5 * RATE as usize], RATE).len(), 1);
        assert_eq!(speaker_chunks(&[], RATE).len(), 1);
        assert_eq!(speaker_chunks(&x, 0).len(), 1);
        assert_eq!(median(vec![0.3, f64::NAN, 0.9, 0.5]), Some(0.5));
        assert_eq!(median(vec![]), None);
    }

    #[test]
    fn scripts_are_the_builtin_one_or_a_file_that_parses() {
        assert!(load_script("builtin").unwrap().passages.len() > 10);
        assert!(load_script("/no/such/script.txt").unwrap_err().contains("/no/such/script.txt"));
        let v = script_json().unwrap();
        assert!(v["text"].as_str().unwrap().contains("[ml warm]") && v["passages"].as_array().unwrap().len() > 10);
        let dir = std::env::temp_dir().join(format!("filmcraft-seed-script-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s.txt");
        std::fs::write(&f, "[en warm]\nHello there.\n").unwrap();
        assert_eq!(load_script(&f.to_string_lossy()).unwrap().passages.len(), 1);
        std::fs::write(&f, "no header").unwrap();
        assert!(load_script(&f.to_string_lossy()).is_err());
        std::fs::write(&f, vec![b'a'; MAX_SCRIPT_BYTES as usize + 1]).unwrap();
        assert!(load_script(&f.to_string_lossy()).unwrap_err().contains("too large"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
