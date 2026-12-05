//! The seed lab: a simulated seed recording, and the ways a phone recording goes bad, for trying
//! the seed check (`filmcraft-cli voice check-seed`, `voice seed`) without a recording.
//!
//! ```sh
//! # the reading script read by a voice into one file with pauses (a cloned voice reads English
//! # through VoxCPM2 and Malayalam through IndicF5, each passage in its delivery; another voice
//! # reads the English passages only), a faint room noise under it; <out>.json lists where
//! # every sentence is
//! seed_lab sim <models dir> <voice> <out.wav> [--script <file>] [--takes N] [--lang en|ml]
//! # the bad variants of a seed: noise, hum, reverb, clipped, lowpass4k, gated, quiet, and (with
//! # the simulation's <seed>.json beside it) missing: one Malayalam sentence cut out
//! seed_lab bad <seed.wav> <out dir>
//! ```
//!
//! `<models dir>` is a FilmCraft data directory's `models` (its `voices` beside it); use a copy
//! of the voices, never the real ones. The voice takes the GPU lock itself.

use std::path::Path;

use filmcraft_audio_dsp::biquad::{Biquad, Coeffs, FilterType};
use filmcraft_tts::voice_lab::{seed, signal};
use filmcraft_tts::{Params, wav};
use serde_json::{Value, json};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const RATE: u32 = 48_000;
/// Silence after a sentence, after a passage and between the languages, seconds.
const SENTENCE_PAUSE: f64 = 0.7;
const PASSAGE_PAUSE: f64 = 1.1;
const LANGUAGE_PAUSE: f64 = 3.0;
/// The room noise under a simulated seed, dBFS.
const ROOM_DB: f64 = -62.0;

struct Rng(u64);

impl Rng {
    /// −1…1.
    fn noise(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        2.0 * ((self.0 >> 33) as f64) / f64::from(1u32 << 31) - 1.0
    }
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

/// The level of the speech of `x`: the RMS of its speech frames.
fn speech_rms(x: &[f32], rate: u32) -> f64 {
    let f = signal::frames(x, rate);
    let a = signal::activity(&f);
    let speech: Vec<f32> = x.chunks(f.len).zip(&a.active).filter(|(_, on)| **on).flat_map(|(c, _)| c.iter().copied()).collect();
    rms(&speech)
}

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn sim(args: &[String]) -> Res<()> {
    let [models, voice, out, ..] = args else { return Err("sim <models dir> <voice> <out.wav>".into()) };
    let script = match opt(args, "--script") {
        Some(f) => seed::parse_script(&std::fs::read_to_string(f)?)?,
        None => seed::Script::builtin()?,
    };
    let takes: u32 = opt(args, "--takes").map(str::parse).transpose()?.unwrap_or(1).clamp(1, 3);
    let only = opt(args, "--lang");
    let models = Path::new(models);
    let cloned = voice.starts_with(filmcraft_tts::CLONE_PREFIX);
    let english = filmcraft_tts::voice_in(voice, Some(models))?;
    let malayalam = if cloned { Some(filmcraft_tts::voice_for(voice, filmcraft_tts::malayalam::TAG, Some(models))?) } else { None };
    let mut x: Vec<f32> = vec![0.0; RATE as usize / 2];
    let mut marks: Vec<Value> = Vec::new();
    let silence = |x: &mut Vec<f32>, secs: f64| x.resize(x.len() + (secs * f64::from(RATE)) as usize, 0.0);
    for take in 0..takes {
        let mut language = "";
        for p in &script.passages {
            if only.is_some_and(|l| l != p.language) || (p.language == "ml" && malayalam.is_none()) {
                continue;
            }
            if !language.is_empty() && language != p.language {
                silence(&mut x, LANGUAGE_PAUSE - PASSAGE_PAUSE);
            }
            language = &p.language;
            let v = match (p.language.as_str(), &malayalam) {
                ("ml", Some(m)) => m,
                _ => &english,
            };
            for (k, s) in p.sentences.iter().enumerate() {
                let params = Params { take, delivery: seed::style_of(&p.delivery), ..Params::default() };
                let a = v.synthesize(s, &params)?;
                let y = filmcraft_audio_dsp::resample::resample_sinc(&a.samples, a.sample_rate, RATE);
                let start = x.len() as f64 / f64::from(RATE);
                x.extend(y.iter().map(|v| if v.is_finite() { *v } else { 0.0 }));
                let end = x.len() as f64 / f64::from(RATE);
                eprintln!("take {} {} sentence {}: {:.1}–{:.1} s", take + 1, p.id, k + 1, start, end);
                marks.push(json!({"take": take + 1, "passage": p.id, "language": p.language, "sentence": k, "text": s, "start": start, "end": end}));
                silence(&mut x, if k + 1 < p.sentences.len() { SENTENCE_PAUSE } else { PASSAGE_PAUSE });
            }
        }
        silence(&mut x, LANGUAGE_PAUSE);
    }
    // a real recording has a floor: a faint room noise, and peaks under full scale
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
    if peak > 0.9 {
        x.iter_mut().for_each(|v| *v *= 0.9 / peak);
    }
    let mut r = Rng(1);
    let level = 10f64.powf(ROOM_DB / 20.0) * 3f64.sqrt();
    x.iter_mut().for_each(|v| *v += (level * r.noise()) as f32);
    wav::write(Path::new(out), &x, RATE)?;
    std::fs::write(format!("{out}.json"), serde_json::to_vec_pretty(&json!({"rate": RATE, "seconds": x.len() as f64 / f64::from(RATE), "sentences": marks}))?)?;
    eprintln!("{out}: {:.1} s, {} sentences", x.len() as f64 / f64::from(RATE), marks.len());
    Ok(())
}

/// `x` in a room: reflections dying away over `rt60` seconds.
fn room(x: &[f32], rate: u32, rt60: f64) -> Vec<f32> {
    let mut r = Rng(11);
    let mut y = x.to_vec();
    for _ in 0..400 {
        let t = 0.004 + 1.3 * rt60 * (0.5 + 0.5 * r.noise());
        let g = (0.1 * 10f64.powf(-3.0 * t / rt60) * r.noise().signum()) as f32;
        let d = (t * f64::from(rate)) as usize;
        for (o, v) in y.iter_mut().skip(d).zip(x) {
            *o += g * v;
        }
    }
    y
}

fn bad(args: &[String]) -> Res<()> {
    let [input, out, ..] = args else { return Err("bad <seed.wav> <out dir>".into()) };
    let (x, rate) = wav::read(Path::new(input))?;
    let out = Path::new(out);
    std::fs::create_dir_all(out)?;
    let level = speech_rms(&x, rate);
    let write = |name: &str, y: &[f32]| -> Res<()> {
        let y: Vec<f32> = y.iter().map(|v| v.clamp(-1.0, 1.0)).collect();
        wav::write(&out.join(format!("{name}.wav")), &y, rate)?;
        eprintln!("{name}.wav");
        Ok(())
    };
    // a fan: broadband noise 12 dB under the speech
    let mut r = Rng(3);
    let n = level * 10f64.powf(-12.0 / 20.0) * 3f64.sqrt();
    write("noise", &x.iter().map(|v| v + (n * r.noise()) as f32).collect::<Vec<_>>())?;
    // a mains hum, 50 Hz and two harmonics, 26 dB under the speech
    let a = level * 10f64.powf(-26.0 / 20.0);
    let hum = |k: usize| {
        let w = std::f64::consts::TAU * 50.0 * k as f64 / f64::from(rate);
        (a * (w.sin() + 0.7 * (2.0 * w).sin() + 0.5 * (3.0 * w).sin())) as f32
    };
    write("hum", &x.iter().enumerate().map(|(k, v)| v + hum(k)).collect::<Vec<_>>())?;
    // a bare room
    write("reverb", &room(&x, rate, 1.2))?;
    // too close, too loud
    write("clipped", &x.iter().map(|v| (v * 8.0).clamp(-1.0, 1.0)).collect::<Vec<_>>())?;
    // a call or a messaging app: nothing above 4 kHz
    let mut y = x.clone();
    let lp = Coeffs::design(FilterType::LowPass, f64::from(rate), 4000.0, std::f64::consts::FRAC_1_SQRT_2, 0.0);
    for _ in 0..4 {
        let mut st = Biquad::new();
        y.iter_mut().for_each(|v| *v = st.tick(&lp, f64::from(*v)) as f32);
    }
    write("lowpass4k", &y)?;
    // voice isolation: the pauses digitally silent
    let f = signal::frames(&x, rate);
    let act = signal::activity(&f);
    let mut y = x.clone();
    for (c, on) in y.chunks_mut(f.len).zip(&act.active) {
        if !on {
            c.fill(0.0);
        }
    }
    write("gated", &y)?;
    // far from the phone
    write("quiet", &x.iter().map(|v| v * 0.02).collect::<Vec<_>>())?;
    // a sentence left out: the second Malayalam sentence of the amazed passage (take 1)
    if let Ok(bytes) = std::fs::read(format!("{input}.json")) {
        let marks: Value = serde_json::from_slice(&bytes)?;
        let cut = marks["sentences"].as_array().into_iter().flatten().find(|m| m["passage"] == "ml-amazed" && m["sentence"] == 1 && m["take"] == 1);
        if let Some((a, b)) = cut.and_then(|m| Some((m["start"].as_f64()?, m["end"].as_f64()?))) {
            let at = |t: f64| ((t.max(0.0) * f64::from(rate)) as usize).min(x.len());
            let mut y = x.get(..at(a)).unwrap_or(&[]).to_vec();
            y.extend_from_slice(x.get(at(b + SENTENCE_PAUSE)..).unwrap_or(&[]));
            write("missing", &y)?;
        }
    }
    Ok(())
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("sim") => sim(args.get(1..).unwrap_or(&[])),
        Some("bad") => bad(args.get(1..).unwrap_or(&[])),
        _ => Err("seed_lab sim <models dir> <voice> <out.wav> [--script <file>] [--takes N] [--lang en|ml] | bad <seed.wav> <out dir>".into()),
    }
}
