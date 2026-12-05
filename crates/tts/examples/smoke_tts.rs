//! A smoke run of the voices on candle, for comparing two builds (a candle upgrade): each model
//! speaks one fixed line with a fixed seed, and the samples, the times and what was heard are
//! written to `<out>` for `candle_smoke_compare.py`-style diffs. Measurement only.
//!
//! ```sh
//! cargo run --release -p filmcraft-tts --features indicf5 --example smoke_tts -- <models dir> <out dir> <what> [args]
//! ```
//!
//! `<what>`: `kokoro`, `voxcpm <ref.wav> "<ref text>"`, `f5 <ref.wav> "<ref text>"` (also heard
//! back by the Malayalam speech model and scored by the strict check), `bigvgan <ref.wav>`
//! (`FILMCRAFT_BIGVGAN_DIR`), `xlit` (`FILMCRAFT_INDICXLIT_DIR`), `openvoice <ref.wav> <other.wav>`.

use std::path::{Path, PathBuf};
use std::time::Instant;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const KOKORO_LINE: &str = "The quick brown fox jumps over the lazy dog, and then it rests beside the river.";
const VOXCPM_LINE: &str = "Every Saturday morning we print a new part and test it on the robot.";
const F5_LINE: &str = "ഇന്ന് നമ്മൾ ഒരു പുതിയ റോബോട്ട് ഉണ്ടാക്കുന്നു.";
const SEED: u64 = 7;

fn save(out: &Path, name: &str, v: &serde_json::Value) -> Res<()> {
    std::fs::write(out.join(format!("{name}.json")), serde_json::to_vec_pretty(v)?)?;
    eprintln!("{name}: {v}");
    Ok(())
}

fn secs(t: Instant) -> f64 {
    t.elapsed().as_secs_f64()
}

/// `x` (any rate) at 16 kHz for the speech model.
fn to16k(x: &[f32], rate: u32) -> Vec<f32> {
    filmcraft_audio_dsp::resample::resample_sinc(x, rate, 16_000)
}

fn main() -> Res<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (Some(models), Some(out), Some(what)) = (a.first(), a.get(1), a.get(2)) else {
        eprintln!("usage: smoke_tts <models dir> <out dir> <kokoro|voxcpm|f5|bigvgan|xlit|openvoice> [args]");
        std::process::exit(2);
    };
    let (models, out) = (PathBuf::from(models), PathBuf::from(out));
    std::fs::create_dir_all(&out)?;
    let arg = |i: usize| a.get(3 + i).cloned().ok_or_else(|| format!("{what}: argument {} missing", i + 1));
    match what.as_str() {
        "kokoro" => {
            let t = Instant::now();
            let v = filmcraft_tts::voice_in("kokoro-heart", Some(&models))?;
            let load = secs(t);
            let p = filmcraft_tts::Params::default();
            let t = Instant::now();
            let first = v.synthesize(KOKORO_LINE, &p)?;
            let first_s = secs(t);
            let t = Instant::now();
            let again = v.synthesize(KOKORO_LINE, &p)?;
            let warm_s = secs(t);
            let same = first.samples == again.samples;
            filmcraft_tts::wav::write(&out.join("kokoro.wav"), &again.samples, again.sample_rate)?;
            // for the speech models: mono 16 kHz f32
            let x16 = to16k(&again.samples, again.sample_rate);
            std::fs::write(out.join("kokoro_16k.f32"), x16.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
            let gpu = filmcraft_tts::kokoro::device().location();
            save(
                &out,
                "kokoro",
                &serde_json::json!({"load_s": load, "first_s": first_s, "warm_s": warm_s, "audio_s": again.seconds(), "repeatable": same, "device": format!("{gpu:?}")}),
            )?;
        }
        "voxcpm" => {
            use filmcraft_tts::voxcpm::{Settings, VoxCpm, text};
            let (wav, said) = (arg(0)?, arg(1)?);
            let t = Instant::now();
            let m = VoxCpm::load(&models.join("voxcpm-2"))?;
            let load = secs(t);
            let (x, rate) = filmcraft_tts::wav::read(Path::new(&wav))?;
            let x = filmcraft_audio_dsp::resample::resample_sinc(&x, rate, m.encode_rate());
            let t = Instant::now();
            let p = m.prompt(&x, Some(&text::sentences(&said)?.join(" ")))?;
            let prompt_s = secs(t);
            let s = Settings { seed: SEED, ..Settings::default() };
            let mut runs = Vec::new();
            let mut audio = Vec::new();
            for _ in 0..2 {
                let t = Instant::now();
                audio = m.speak(VOXCPM_LINE, Some(&p), &s, &mut |_, _| true)?;
                runs.push(secs(t));
            }
            filmcraft_tts::wav::write(&out.join("voxcpm.wav"), &audio, m.output_rate())?;
            let audio_s = audio.len() as f64 / f64::from(m.output_rate());
            save(
                &out,
                "voxcpm",
                &serde_json::json!({"load_s": load, "prompt_s": prompt_s, "speak_s": runs, "audio_s": audio_s, "device": format!("{:?}", filmcraft_tts::voxcpm::device().location())}),
            )?;
        }
        "f5" => {
            use filmcraft_tts::f5::{F5, RATE, Settings};
            let (wav, said) = (arg(0)?, arg(1)?);
            let t = Instant::now();
            let m = F5::load(&models.join("indicf5"))?;
            let load = secs(t);
            let (x, rate) = filmcraft_tts::wav::read(Path::new(&wav))?;
            let x = filmcraft_audio_dsp::resample::resample_sinc(&x, rate, RATE);
            let r = m.reference(&x, &said)?;
            let s = Settings { seed: SEED, ..Settings::default() };
            let mut runs = Vec::new();
            let mut audio = Vec::new();
            for _ in 0..2 {
                let t = Instant::now();
                audio = m.speak(&r, F5_LINE, &s, &mut |_, _| true)?;
                runs.push(secs(t));
            }
            filmcraft_tts::wav::write(&out.join("f5.wav"), &audio, RATE)?;
            let audio_s = audio.len() as f64 / f64::from(RATE);
            let device = format!("{:?}", m.device().location());
            drop(m);
            // the strict check: heard back by the Malayalam speech model, scored
            let id = filmcraft_speech::models::MALAYALAM_MODEL;
            let t = Instant::now();
            let w = filmcraft_speech::whisper::Whisper::load_on(&models.join(id), id, true)?;
            let mut hear = |piece: &[f32]| {
                use filmcraft_speech::Transcriber;
                w.hear(&to16k(piece, RATE), "ml").map_err(|e| filmcraft_tts::TtsError::Model(e.to_string()))
            };
            let heard = filmcraft_tts::heard::hear_in_pieces(&audio, RATE, filmcraft_tts::heard::HEARD_SECONDS, &mut hear)?;
            let hear_s = secs(t);
            let score = filmcraft_tts::heard::score(F5_LINE, &heard);
            save(
                &out,
                "f5",
                &serde_json::json!({"load_s": load, "speak_s": runs, "audio_s": audio_s, "device": device, "said": F5_LINE, "heard": heard, "cer": score.cer, "startCer": score.start_cer, "hear_s": hear_s, "signal": filmcraft_tts::heard::signal(&audio, RATE)}),
            )?;
        }
        "bigvgan" => {
            use filmcraft_tts::f5::{F5, RATE, Vocoder};
            let wav = arg(0)?;
            let dir = std::env::var_os("FILMCRAFT_BIGVGAN_DIR").map(PathBuf::from).ok_or("FILMCRAFT_BIGVGAN_DIR is not set")?;
            let m = F5::load(&models.join("indicf5"))?;
            let (x, rate) = filmcraft_tts::wav::read(Path::new(&wav))?;
            let x = filmcraft_audio_dsp::resample::resample_sinc(&x, rate, RATE);
            let t = Instant::now();
            m.has_bigvgan(&dir)?;
            let load = secs(t);
            let mut runs = Vec::new();
            let mut audio = Vec::new();
            for _ in 0..2 {
                let t = Instant::now();
                audio = m.revocode_through(&x, Vocoder::BigVgan, Some(&dir), 1e-5)?;
                runs.push(secs(t));
            }
            let t = Instant::now();
            let vocos = m.revocode_through(&x, Vocoder::Vocos, None, 1e-5)?;
            let vocos_s = secs(t);
            filmcraft_tts::wav::write(&out.join("bigvgan.wav"), &audio, RATE)?;
            filmcraft_tts::wav::write(&out.join("vocos.wav"), &vocos, RATE)?;
            save(
                &out,
                "bigvgan",
                &serde_json::json!({"load_s": load, "decode_s": runs, "vocos_s": vocos_s, "audio_s": audio.len() as f64 / f64::from(RATE), "device": format!("{:?}", m.device().location())}),
            )?;
        }
        "xlit" => {
            let dir = std::env::var_os("FILMCRAFT_INDICXLIT_DIR").map(PathBuf::from).ok_or("FILMCRAFT_INDICXLIT_DIR is not set")?;
            let t = Instant::now();
            let x = filmcraft_tts::xlit::Xlit::load(&dir)?;
            let load = secs(t);
            let mut words = Vec::new();
            let t = Instant::now();
            for w in ["computer", "printer", "robot", "Tesla", "battery", "YouTube", "filament", "Saturday"] {
                let c = x.candidates(w, "ml", 4)?;
                words.push(
                    serde_json::json!({"word": w, "candidates": c.iter().map(|c| serde_json::json!({"text": c.text, "score": c.score})).collect::<Vec<_>>()}),
                );
            }
            let run = secs(t);
            save(&out, "xlit", &serde_json::json!({"load_s": load, "run_s": run, "words": words}))?;
            // the archive read with the zip reader into a folder of our own
            let archive = dir.parent().map(|p| p.join("indicxlit-en-indic-v1.0.zip")).filter(|p| p.is_file());
            if let Some(zip) = archive {
                let to = out.join("xlit-unpacked");
                let _ = std::fs::remove_dir_all(&to);
                let t = Instant::now();
                filmcraft_tts::xlit::unpack(&zip, &to)?;
                save(&out, "xlit_unpack", &serde_json::json!({"unpack_s": secs(t), "unpacked": filmcraft_tts::xlit::unpacked(&to)}))?;
                let _ = std::fs::remove_dir_all(&to);
            }
        }
        "openvoice" => {
            use filmcraft_tts::openvoice::Converter;
            let (a_wav, b_wav) = (arg(0)?, arg(1)?);
            let t = Instant::now();
            let c = Converter::load(&models.join("openvoice-v2"))?;
            let load = secs(t);
            let rate = filmcraft_tts::openvoice::RATE;
            let read = |p: &str| -> Res<Vec<f32>> {
                let (x, r) = filmcraft_tts::wav::read(Path::new(p))?;
                Ok(filmcraft_audio_dsp::resample::resample_sinc(&x, r, rate))
            };
            let (x, y) = (read(&a_wav)?, read(&b_wav)?);
            let t = Instant::now();
            let (src, tgt) = (c.tone_colour(&x)?, c.tone_colour(&y)?);
            let colour_s = secs(t);
            let t = Instant::now();
            let converted = c.convert(&x, &src, &tgt, 0.3, SEED)?;
            let convert_s = secs(t);
            filmcraft_tts::wav::write(&out.join("openvoice.wav"), &converted, rate)?;
            std::fs::write(out.join("openvoice_colour.f32"), src.iter().chain(&tgt).flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
            save(
                &out,
                "openvoice",
                &serde_json::json!({"load_s": load, "colour_s": colour_s, "convert_s": convert_s, "on_gpu": c.on_gpu(), "audio_s": converted.len() as f64 / f64::from(rate)}),
            )?;
        }
        other => return Err(format!("unknown model {other}").into()),
    }
    Ok(())
}
