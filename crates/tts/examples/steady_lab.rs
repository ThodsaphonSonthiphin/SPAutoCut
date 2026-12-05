//! The steadiness lab: how steady a cloned voice reads and how well its words are heard, as
//! numbers, against the speaker's own speech. Measurement only: the numbers in
//! `docs/malayalam-narration.md` ("Steadiness and pronunciation") come from here.
//!
//! ```sh
//! # steadiness and prosody of recordings (the speaker's own speech, or any reading)
//! steady_lab measure <clip.wav>…
//! # read the test lines in configurations, hear them with every recogniser, measure
//! steady_lab gen <models dir> <voice> <lines.txt> <out dir> <config>[,<config>…] \
//!     [--lang ml|en] [--takes N] [--first-take K] [--lines A-B] [--only I,J,…] [--asr <dir>]… [--strict | --words] [--f5]
//! # (`--f5` with `--lang en`: English read by the F5 voice instead of the English one;
//! # `FILMCRAFT_F5_RELEASE_DIR` names another F5-TTS release to read with in IndicF5's place)
//! # (`--strict`: read under the strict check, as the app does; `--words`: with its word check)
//! # tables from `gen` runs: one row per configuration, and the words that fail
//! steady_lab table <results.jsonl>… [--words]
//! # real speech through IndicF5's mel and each vocoder alone (the vocoder's share): Vocos and,
//! # when its release is there, BigVGAN; each also with the mel floored at 1e-7 (`….f7.wav`)
//! steady_lab vocode <models dir> <voice> <out dir> <clip.wav>…
//! # English words as IndicXlit writes them (the release in FILMCRAFT_INDICXLIT_DIR, or the
//! # models directory's `indicxlit-en-indic`)
//! steady_lab xlit <models dir> <language> <word>…
//! # a recording with its intonation reshaped (the styles' expressiveness), to measure
//! steady_lab reshape <range> <in.wav> <out.wav>
//! # a share of a recording's pitch wobble taken out; a recording through one audio effect
//! steady_lab dewobble <amount> <in.wav> <out.wav>
//! steady_lab fx <in.wav> <out.wav> <effect id> [<param>=<value>…] [--level <dBFS>]
//! # IndicF5's own output before any trimming; what recognisers hear in clips
//! steady_lab raw <models dir> <voice> <out dir> <speed>[,…] <lines.txt> [A-B]
//! steady_lab hear <lang> <asr dir>[,<asr dir>…] <clip.wav>…
//! # how like the speaker readings sound: the cosine of their ECAPA speaker embeddings with a
//! # recording's (the models directory's `ecapa-voxceleb`; run on the CPU), per folder of clips
//! steady_lab similar <models dir> <reference.wav> <folder or clip.wav>…
//! # lines of any language the F5 release writes, read as written after the voice's reference
//! # (no front end) and heard in that language by one recogniser: can the release speak it?
//! steady_lab say <models dir> <voice> <out dir> <lang> <asr dir> <lines.txt>
//! ```
//!
//! `<models dir>` is a FilmCraft data directory's `models` (its `voices` beside it); use a copy
//! of the voices, never the real ones. A configuration is `+`-joined: `default`, `nfe<n>`,
//! `cfg<x>`, `sway<x>`, `norate` (the duration as the reference's formula gives it), `rate<x>` (the lowest rate
//! held), `cap<ms>` (the longest pause left), `steady` / `unsteadied` (the pitch steadied to the
//! speaker's own wobble, or not), `new` and `old` (the defaults since and before 2026-12-04),
//! `natural` (the default at the speaker's own pace) and `pace` (the old reading at the speaker's
//! pace with long silences shortened, not steadied), `sent` (a
//! sentence an utterance), `tail<ms>`, `room<ms>`, `temp<x>`, `emph<x>`, `speed<x>`,
//! `expr<x>`, `pitch<semitones>`, `pace<x>`, `lex` (the lines through the built-in pronunciation
//! lexicon), `aslex` (read as written, scored against the lexicon's words), `lexx` (through the
//! lexicon, and IndicXlit for the Latin words it does not know: the app's path), `aslexx` (as
//! written, scored against those words), `vocos` / `bigvgan` (the vocoder; Vocos unless asked), `spring` (SPRING_F5 in IndicF5's place, when the models
//! directory has it)
//! and a delivery (`conversational`, `excited`, …). The voice takes the GPU
//! lock itself.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use filmcraft_audio_dsp::biquad::{Biquad, Coeffs, FilterType};
use filmcraft_audio_dsp::prosody::{self, PitchSettings};
use filmcraft_speech::Transcriber;
use filmcraft_tts::clone::Reading;
use filmcraft_tts::malayalam::Piece;
use filmcraft_tts::{Params, Voice, heard};
use serde_json::{Value, json};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn to16k(x: &[f32], rate: u32) -> Vec<f32> {
    if rate == 16_000 { x.to_vec() } else { filmcraft_audio_dsp::resample::resample_sinc(x, rate, 16_000) }
}

struct Asr {
    name: String,
    w: filmcraft_speech::whisper::Whisper,
}

fn load_asr(dir: &Path) -> Res<Asr> {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Ok(Asr { w: filmcraft_speech::whisper::Whisper::load_on(dir, &name, std::env::var_os("LAB_CPU").is_none())?, name })
}

fn hear(a: &Asr, x: &[f32], rate: u32, lang: &str) -> Res<String> {
    let mut h = |piece: &[f32]| a.w.hear(&to16k(piece, rate), lang).map_err(|e| filmcraft_tts::TtsError::Model(e.to_string()));
    let secs = if lang == "ml" { heard::HEARD_SECONDS } else { 28.0 };
    Ok(heard::hear_in_pieces(x, rate, secs, &mut h)?)
}

/// What a wav measures: steadiness and the prosody that goes with it.
fn measures(x: &[f32], rate: u32) -> Value {
    let s = PitchSettings::default();
    let Ok(t) = prosody::track(x, rate, &s) else { return json!({}) };
    let st = prosody::steadiness_of(x, rate, &t).unwrap_or_default();
    let e = prosody::expressiveness_of(x, rate, &t).unwrap_or_default();
    // the level of the speech (frames within 30 dB of the loud ones), dBFS
    let mut levels: Vec<f64> = t.level_db.iter().map(|l| f64::from(*l)).collect();
    levels.sort_by(f64::total_cmp);
    let loud = levels.get(levels.len() * 95 / 100).copied().unwrap_or(-120.0);
    let speech: Vec<f64> = levels.iter().filter(|l| **l >= loud - 30.0).map(|l| 10f64.powf(l / 10.0)).collect();
    let level = 10.0 * (speech.iter().sum::<f64>() / speech.len().max(1) as f64 + 1e-12).log10();
    // brightness: the energy above 2 kHz over the energy below it, dB (a proxy for the timbre)
    let band = |kind| {
        let c = Coeffs::design(kind, f64::from(rate), 2000.0, 0.707, 0.0);
        let mut y = x.to_vec();
        let (mut a, mut b) = (Biquad::new(), Biquad::new());
        a.process(&c, &mut y);
        b.process(&c, &mut y);
        y.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() + 1e-12
    };
    let brightness = 10.0 * (band(FilterType::HighPass) / band(FilterType::LowPass)).log10();
    // pauses: stretches of at least 180 ms under the speech level, inside the reading; and the
    // phrases between them
    let quiet: Vec<bool> = t.level_db.iter().map(|l| f64::from(*l) < loud - 30.0).collect();
    let first = quiet.iter().position(|q| !q).unwrap_or(0);
    let last = quiet.iter().rposition(|q| !q).unwrap_or(0);
    let (mut pauses, mut pause_s, mut phrases, mut run, mut phrase) = (0usize, 0.0f64, Vec::new(), 0usize, 0usize);
    for q in quiet.get(first..=last).unwrap_or(&[]) {
        if *q {
            run += 1;
        } else {
            if run >= 18 {
                pauses += 1;
                pause_s += run as f64 * t.hop;
                phrases.push((phrase.saturating_sub(run)) as f64 * t.hop);
                phrase = 0;
            }
            run = 0;
        }
        phrase += 1;
    }
    phrases.push(phrase as f64 * t.hop);
    let spoken = (last.saturating_sub(first) + 1) as f64 * t.hop;
    json!({
        "jitter": st.jitter_pct, "shimmer": st.shimmer_pct, "hnr": st.hnr_db, "wobble": st.wobble_cents,
        "jumps": st.jumps_per_s, "voiced": st.voiced_fraction, "shortRuns": st.short_runs, "shaky": st.shakiness(),
        "cycles": st.cycles, "f0": e.f0_median_hz, "range": e.f0_range_st, "movement": e.f0_movement_st_s,
        "syllableRate": e.syllable_rate, "energyVar": e.energy_variation_db, "seconds": e.seconds,
        "level": level, "brightness": brightness,
        "pausesPer10s": if spoken > 0.0 { pauses as f64 * 10.0 / spoken } else { 0.0 }, "pauseShare": if spoken > 0.0 { pause_s / spoken } else { 0.0 },
        "phrase": median(&mut phrases), "finalContour": e.final_contour_st,
    })
}

const MEASURES: [&str; 9] = ["jitter", "shimmer", "wobble", "hnr", "jumps", "voiced", "shortRuns", "shaky", "movement"];

fn median(v: &mut Vec<f64>) -> f64 {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// The standard deviation of the finite values.
fn spread(v: &[f64]) -> f64 {
    let v: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    let mean = v.iter().sum::<f64>() / v.len().max(1) as f64;
    (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / v.len().max(1) as f64).sqrt()
}

/// How much readings differ from one another: the spread (standard deviation) of their median
/// pitch (semitones), speech level (dB), brightness (dB) and syllable rate.
fn between(rows: &[Value]) -> (f64, f64, f64, f64) {
    let col = |k: &str| rows.iter().map(|m| m[k].as_f64().unwrap_or(f64::NAN)).collect::<Vec<_>>();
    let pitch: Vec<f64> = col("f0").iter().map(|f| 12.0 * f.log2()).collect();
    (spread(&pitch), spread(&col("level")), spread(&col("brightness")), spread(&col("syllableRate")))
}

/// The measures that say how lively and how phrased speech is, as medians over `rows`: the
/// pitch range, its movement, the energy variation over syllables, the syllable rate, pauses
/// (of 180 ms or more) per ten seconds, their share of the time and the phrase between them.
fn natural(rows: &[Value]) -> String {
    let med = |k: &str| median(&mut rows.iter().map(|m| m[k].as_f64().unwrap_or(f64::NAN)).collect());
    // the wobble against the intonation it rides on: a flat reading that wobbles sounds shaky
    let ratio = median(&mut rows.iter().map(|m| m["wobble"].as_f64().unwrap_or(f64::NAN) / m["range"].as_f64().unwrap_or(f64::NAN).max(0.5)).collect());
    format!(
        "wobble per semitone of range {ratio:.1} cents, pitch range {:.2} st, movement {:.1} st/s, energy variation {:.1} dB, {:.2} syllables/s, {:.1} pauses per 10 s ({:.0} % of the time), phrase {:.1} s, pitch {:.0} Hz",
        med("range"),
        med("movement"),
        med("energyVar"),
        med("syllableRate"),
        med("pausesPer10s"),
        100.0 * med("pauseShare"),
        med("phrase"),
        med("f0")
    )
}

fn measure(args: &[String]) -> Res<()> {
    // `--chunks <seconds>`: each clip in stretches of that length (phrase-sized pieces of a
    // recording, to compare with readings of single lines)
    let chunk: Option<f64> = args.iter().position(|a| a == "--chunks").and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok());
    let quiet = args.iter().any(|a| a == "--quiet");
    println!(
        "| clip | s | jitter % | shimmer % | wobble ¢ | HNR dB | jumps/s | voiced | short runs | shaky | movement st/s | range st | syll/s | f0 Hz | level dB | bright dB |"
    );
    let mut all: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut rows = Vec::new();
    let mut skip = false;
    for c in args {
        if skip || c.starts_with("--") {
            skip = c == "--chunks";
            continue;
        }
        let (x, rate) = filmcraft_tts::wav::read(Path::new(c))?;
        let n = chunk.map_or(x.len(), |s| ((s * f64::from(rate)) as usize).max(1));
        for (k, piece) in x.chunks(n.max(1)).enumerate() {
            if chunk.is_some() && piece.len() < n * 6 / 10 {
                continue;
            }
            let m = measures(piece, rate);
            let g = |k: &str| m[k].as_f64().unwrap_or(f64::NAN);
            if !quiet {
                println!(
                    "| {}#{k} | {:.1} | {:.2} | {:.2} | {:.1} | {:.1} | {:.2} | {:.2} | {:.2} | {:.2} | {:.1} | {:.2} | {:.2} | {:.0} | {:.1} | {:.1} |",
                    Path::new(c).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    g("seconds"),
                    g("jitter"),
                    g("shimmer"),
                    g("wobble"),
                    g("hnr"),
                    g("jumps"),
                    g("voiced"),
                    g("shortRuns"),
                    g("shaky"),
                    g("movement"),
                    g("range"),
                    g("syllableRate"),
                    g("f0"),
                    g("level"),
                    g("brightness")
                );
            }
            for k in MEASURES {
                all.entry(k).or_default().push(g(k));
            }
            rows.push(m);
        }
    }
    let mut med = |k: &str| median(all.entry(MEASURES.iter().find(|m| **m == k).copied().unwrap_or("jitter")).or_default());
    println!(
        "| MEDIAN of {} | | {:.2} | {:.2} | {:.1} | {:.1} | {:.2} | {:.2} | {:.2} | {:.2} | {:.1} | | | | | |",
        rows.len(),
        med("jitter"),
        med("shimmer"),
        med("wobble"),
        med("hnr"),
        med("jumps"),
        med("voiced"),
        med("shortRuns"),
        med("shaky"),
        med("movement")
    );
    println!("| NATURALNESS (medians) | {} |", natural(&rows));
    let (pitch, level, bright, rate) = between(&rows);
    println!("| SPREAD between them | pitch {pitch:.2} st | level {level:.2} dB | brightness {bright:.2} dB | syllable rate {rate:.2} /s |");
    Ok(())
}

/// A configuration by name (see the module docs): how the voice reads, and what it is asked.
fn config(name: &str) -> Res<(Reading, Params)> {
    let mut r = Reading::default();
    let mut p = Params::default();
    for part in name.split('+') {
        let num = |pre: &str| part.strip_prefix(pre).and_then(|v| v.parse::<f64>().ok()).ok_or_else(|| format!("{pre}<number> in `{part}`"));
        match part {
            // the lab's own: `lex` reads the lines through the pronunciation lexicon, `aslex`
            // reads them as written and scores them against the lexicon's words
            "default" | "lex" | "aslex" | "lexx" | "aslexx" => {}
            "vocos" => r.vocoder = filmcraft_tts::clone::VocoderChoice::Vocos,
            "bigvgan" => r.vocoder = filmcraft_tts::clone::VocoderChoice::BigVgan,
            "spring" => r.model = filmcraft_tts::clone::ModelChoice::SpringF5,
            "norate" => r.rate = (0.5, 30.0),
            "old" => r = Reading::before_steady(),
            "new" => r = Reading::default(),
            "natural" => r = Reading::natural(),
            "pace" => {
                r = Reading::before_steady();
                r.rate = filmcraft_tts::clone::NATURAL_RATE;
                r.max_pause_ms = filmcraft_tts::clone::MAX_PAUSE_MS;
            }
            "steady" => r.steady = true,
            "unsteadied" => r.steady = false,
            _ if part.starts_with("rate") => r.rate.0 = num("rate")?,
            _ if part.starts_with("cap") => r.max_pause_ms = num("cap")? as u32,
            "sent" => r.per_sentence = true,
            _ if filmcraft_tts::styles::find(part).is_some() => p.delivery = filmcraft_tts::styles::find(part),
            _ if part.starts_with("nfe") => r.steps = num("nfe")? as usize,
            _ if part.starts_with("cfg") => r.cfg = num("cfg")? as f32,
            _ if part.starts_with("sway") => r.sway = num("sway")? as f32,
            _ if part.starts_with("tail") => r.tail_ms = num("tail")? as u32,
            _ if part.starts_with("room") => {
                r.tail_ms = num("room")? as u32;
                r.room_tone = true;
            }
            _ if part.starts_with("temp") => p.temperature = Some(num("temp")? as f32),
            _ if part.starts_with("emph") => p.emphasis = Some(num("emph")? as f32),
            _ if part.starts_with("speed") => p.speed = Some(num("speed")? as f32),
            _ if part.starts_with("expr") => p.expressiveness = Some(num("expr")? as f32),
            _ if part.starts_with("pitch") => p.semitones = num("pitch")?,
            _ if part.starts_with("pace") => p.pace = num("pace")?,
            other => return Err(format!("unknown configuration part `{other}`").into()),
        }
    }
    Ok((r, p))
}

struct Flags {
    lang: String,
    takes: u32,
    first_take: u32,
    lines: Option<(usize, usize)>,
    only: Option<Vec<usize>>,
    asr: Vec<PathBuf>,
    strict: bool,
    words: bool,
    /// Read with the Malayalam voice (IndicF5, or the release in `FILMCRAFT_F5_RELEASE_DIR`)
    /// whatever `lang` the lines are heard and scored in.
    f5: bool,
}

fn flags(rest: &[String], models: &Path) -> Res<Flags> {
    let mut f = Flags { lang: "ml".into(), takes: 1, first_take: 0, lines: None, only: None, asr: Vec::new(), strict: false, words: false, f5: false };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--lang" => f.lang = val()?,
            "--takes" => f.takes = val()?.parse()?,
            "--first-take" => f.first_take = val()?.parse()?,
            "--lines" => {
                let v = val()?;
                let (a, b) = v.split_once('-').ok_or("--lines A-B")?;
                f.lines = Some((a.parse()?, b.parse()?));
            }
            "--only" => f.only = Some(val()?.split(',').map(str::parse).collect::<Result<_, _>>()?),
            "--asr" => f.asr.push(PathBuf::from(val()?)),
            "--strict" => f.strict = true,
            "--f5" => f.f5 = true,
            "--words" => {
                f.strict = true;
                f.words = true;
            }
            other => return Err(format!("unknown flag `{other}`").into()),
        }
    }
    if f.asr.is_empty() {
        let names: &[&str] = if f.lang == "ml" { &["whisper-medium-ml", "indicwhisper-ml"] } else { &["whisper-large-v3-turbo"] };
        f.asr = names.iter().map(|n| models.join(n)).collect();
    }
    Ok(f)
}

/// A recogniser as the strict check's hearer (the language; whether the numbers it writes in
/// figures are spelled as the script spells them, as the engine does for the second opinion).
struct LabHearer<'a>(&'a Asr, &'a str, bool);

impl heard::Hearer for LabHearer<'_> {
    fn id(&self) -> String {
        self.0.name.clone()
    }

    fn hear(&self, samples: &[f32], rate: u32) -> Result<String, String> {
        let got = hear(self.0, samples, rate, self.1).map_err(|e| e.to_string())?;
        Ok(if self.2 { filmcraft_tts::malayalam::spell_numbers(&got, filmcraft_tts::malayalam::Numbers::English) } else { got })
    }
}

fn generate(args: &[String]) -> Res<()> {
    let [models, voice, lines, out, configs, rest @ ..] = args else {
        return Err("usage: gen <models dir> <voice> <lines.txt> <out dir> <config>[,<config>…] [flags]".into());
    };
    let models = Path::new(models);
    let f = flags(rest, models)?;
    let ml = f.lang == "ml";
    let lines: Vec<String> =
        std::fs::read_to_string(lines)?.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect();
    let (lo, hi) = f.lines.unwrap_or((0, lines.len().saturating_sub(1)));
    let asrs: Vec<Asr> = f.asr.iter().map(|d| load_asr(d)).collect::<Res<_>>()?;
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out)?;
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(out.join("results.jsonl"))?;
    for name in configs.split(',') {
        let (reading, params) = config(name)?;
        let dir = out.join(name);
        std::fs::create_dir_all(&dir)?;
        // the voice, and the words it says for a line (after its front end)
        let (voice_box, mal): (Box<dyn Voice>, Option<filmcraft_tts::clone::MalayalamVoice>) = if f.f5 && !ml {
            // English through the F5 voice: read by it, heard and scored as English
            (Box::new(filmcraft_tts::clone::malayalam_voice(voice, models, reading.clone())?), None)
        } else if ml {
            (
                Box::new(filmcraft_tts::clone::malayalam_voice(voice, models, reading.clone())?),
                Some(filmcraft_tts::clone::malayalam_voice(voice, models, reading)?),
            )
        } else {
            (filmcraft_tts::clone::load(voice, models)?, None)
        };
        let parts: Vec<&str> = name.split('+').collect();
        let lexicon = filmcraft_tts::lexicon::Lexicon::default();
        // IndicXlit for the Latin words the lexicon does not know (`lexx`, `aslexx`)
        let xlit = if parts.contains(&"lexx") || parts.contains(&"aslexx") { Some(load_xlit(models)?) } else { None };
        for (li, line) in lines.iter().enumerate().filter(|(i, _)| (lo..=hi).contains(i) && f.only.as_ref().is_none_or(|o| o.contains(i))) {
            let respelled = match &xlit {
                Some(x) => {
                    let write = |w: &str| x.word(w, &f.lang).ok();
                    filmcraft_tts::lexicon::apply_with(line, &f.lang, &lexicon, Some(&write)).text
                }
                None => filmcraft_tts::lexicon::apply(line, &f.lang, &lexicon).text,
            };
            let line = if parts.contains(&"lex") || parts.contains(&"lexx") { &respelled } else { line };
            let scored = if parts.contains(&"aslex") || parts.contains(&"aslexx") { &respelled } else { line };
            let said = match &mal {
                Some(v) => v.pieces(scored)?.into_iter().filter_map(|p| if let Piece::Say(u) = p { Some(u) } else { None }).collect::<Vec<_>>().join(" "),
                None => heard::english_words(scored),
            };
            for take in f.first_take..f.first_take + f.takes {
                let p = Params { take, ..params };
                let t = std::time::Instant::now();
                let (audio, checks) = match (f.strict, asrs.first()) {
                    (true, Some(a)) => {
                        // as the engine checks: the second opinion when the first rejects, and
                        // with `--words` the word check
                        let h = LabHearer(a, &f.lang, false);
                        let second = asrs.get(1).map(|a| LabHearer(a, &f.lang, ml));
                        let policy = if ml { heard::Policy::default() } else { heard::Policy::english() };
                        let strict =
                            heard::Strict { second: second.as_ref().map(|s| s as &dyn heard::Hearer), words: f.words, ..heard::Strict::new(&h, policy) };
                        voice_box.synthesize_checked(line, &p, &strict)?
                    }
                    _ => (voice_box.synthesize(line, &p)?, Vec::new()),
                };
                let secs = t.elapsed().as_secs_f64();
                let (x, rate) = (audio.samples, audio.sample_rate);
                filmcraft_tts::wav::write(&dir.join(format!("line{li:02}-take{take}.wav")), &x, rate)?;
                let mut row = json!({"config": name, "line": li, "take": take, "said": said, "synthSeconds": secs,
                    "syllables": filmcraft_tts::malayalam::syllables(&said), "seconds": x.len() as f64 / f64::from(rate),
                    "signal": heard::signal(&x, rate), "m": measures(&x, rate), "readings": checks.iter().map(|c| c.takes).sum::<u32>(), "utterances": checks.len(),
                    "wordsLeft": checks.iter().flat_map(|c| c.words.iter().cloned()).collect::<Vec<_>>()});
                let mut fails: Option<Vec<String>> = None;
                let mut heard_by = serde_json::Map::new();
                for a in &asrs {
                    let mut got = hear(a, &x, rate, &f.lang)?;
                    if ml {
                        // a recogniser that writes spoken numbers as digits: spelled as the script
                        got = filmcraft_tts::malayalam::spell_numbers(&got, filmcraft_tts::malayalam::Numbers::English);
                    } else {
                        got = heard::english_words(&got);
                    }
                    let s = heard::score(&said, &got);
                    let bad = heard::wrong_words(&said, &got);
                    fails = Some(match fails {
                        None => bad.clone(),
                        Some(prev) => prev.into_iter().filter(|w| bad.contains(w)).collect(),
                    });
                    heard_by.insert(a.name.clone(), json!({"heard": got, "cer": s.cer, "startCer": s.start_cer, "starts": s.starts, "failed": bad}));
                }
                row["heard"] = Value::Object(heard_by);
                row["failedWords"] = json!(fails.unwrap_or_default());
                writeln!(log, "{row}")?;
                eprintln!(
                    "{name} line {li} take {take}: {:.1} s in {secs:.0} s; shaky {:.2} jitter {:.2} wobble {:.0}; {}; failed {}",
                    x.len() as f64 / f64::from(rate),
                    row["m"]["shaky"].as_f64().unwrap_or(0.0),
                    row["m"]["jitter"].as_f64().unwrap_or(0.0),
                    row["m"]["wobble"].as_f64().unwrap_or(0.0),
                    asrs.iter().map(|a| format!("{} CER {:.3}", a.name, row["heard"][&a.name]["cer"].as_f64().unwrap_or(0.0))).collect::<Vec<_>>().join(", "),
                    row["failedWords"]
                );
            }
        }
    }
    Ok(())
}

fn table(args: &[String]) -> Res<()> {
    let words = args.iter().any(|a| a == "--words");
    let remeasure = args.iter().any(|a| a == "--remeasure");
    let mut by: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for f in args.iter().filter(|a| !a.starts_with("--")) {
        for l in std::fs::read_to_string(f)?.lines() {
            let mut r: Value = serde_json::from_str(l)?;
            if remeasure {
                let wav = Path::new(f).with_file_name(r["config"].as_str().unwrap_or("")).join(format!(
                    "line{:02}-take{}.wav",
                    r["line"].as_u64().unwrap_or(0),
                    r["take"]
                ));
                let (x, rate) = filmcraft_tts::wav::read(&wav)?;
                r["m"] = measures(&x, rate);
                r["seconds"] = json!(x.len() as f64 / f64::from(rate));
                r["syllables"] = json!(filmcraft_tts::malayalam::syllables(r["said"].as_str().unwrap_or("")));
            }
            by.entry(r["config"].as_str().unwrap_or("").to_string()).or_default().push(r);
        }
    }
    let policy = heard::Policy::default();
    println!(
        "| configuration | readings | jitter % | shimmer % | wobble ¢ | HNR dB | jumps/s | short runs | shaky (median, worst tenth) | movement st/s | CER 1 | CER 2 | CER best | first start | starts over {} | lines failing both | words failing both | signal | synthesis s |",
        policy.max_start_cer
    );
    for (name, rows) in &by {
        let m = |k: &str| median(&mut rows.iter().map(|r| r["m"][k].as_f64().unwrap_or(f64::NAN)).collect());
        let mut shaky: Vec<f64> = rows.iter().map(|r| r["m"]["shaky"].as_f64().unwrap_or(f64::NAN)).filter(|v| v.is_finite()).collect();
        shaky.sort_by(f64::total_cmp);
        let p90 = shaky.get((shaky.len() * 9 / 10).min(shaky.len().saturating_sub(1))).copied().unwrap_or(f64::NAN);
        let names: Vec<String> = rows.first().and_then(|r| r["heard"].as_object()).map(|o| o.keys().cloned().collect()).unwrap_or_default();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        let cer_of = |r: &Value, n: &String| r["heard"][n]["cer"].as_f64().unwrap_or(1.0);
        // the recognisers in a fixed order: the strict check's first, then the second opinion
        let mut order = names.clone();
        order.sort_by_key(|n| if n.contains("medium") || n.contains("turbo") { 0 } else { 1 });
        let cers: Vec<f64> = order.iter().map(|n| mean(&rows.iter().map(|r| cer_of(r, n)).collect::<Vec<_>>())).collect();
        let best = mean(&rows.iter().map(|r| order.iter().map(|n| cer_of(r, n)).fold(1.0, f64::min)).collect::<Vec<_>>());
        let first = order.first();
        let starts: Vec<f64> =
            rows.iter().flat_map(|r| first.and_then(|n| r["heard"][n]["starts"].as_array().cloned()).unwrap_or_default()).filter_map(|v| v.as_f64()).collect();
        let first_starts: Vec<f64> = rows.iter().filter_map(|r| first.and_then(|n| r["heard"][n]["starts"].get(0)).and_then(Value::as_f64)).collect();
        let failing = rows
            .iter()
            .filter(|r| {
                order.iter().all(|n| {
                    let h = &r["heard"][n];
                    h["cer"].as_f64().unwrap_or(1.0) > policy.max_cer || h["startCer"].as_f64().unwrap_or(1.0) > policy.max_start_cer
                })
            })
            .count();
        let failed_words: usize = rows.iter().map(|r| r["failedWords"].as_array().map_or(0, Vec::len)).sum();
        let all_words: usize = rows.iter().map(|r| r["said"].as_str().unwrap_or("").split_whitespace().count()).sum();
        let signal = rows.iter().filter(|r| r["signal"].as_array().is_some_and(|s| !s.is_empty())).count();
        println!(
            "| {name} | {} | {:.2} | {:.2} | {:.1} | {:.1} | {:.2} | {:.2} | {:.2}, {:.2} | {:.1} | {:.3} | {} | {:.3} | {:.3} | {} of {} | {} of {} | {} of {} | {} | {:.0} |",
            rows.len(),
            m("jitter"),
            m("shimmer"),
            m("wobble"),
            m("hnr"),
            m("jumps"),
            m("shortRuns"),
            m("shaky"),
            p90,
            m("movement"),
            cers.first().copied().unwrap_or(f64::NAN),
            cers.get(1).map_or("—".to_string(), |c| format!("{c:.3}")),
            best,
            mean(&first_starts),
            starts.iter().filter(|s| **s > policy.max_start_cer).count(),
            starts.len(),
            failing,
            rows.len(),
            failed_words,
            all_words,
            signal,
            rows.iter().map(|r| r["synthSeconds"].as_f64().unwrap_or(0.0)).sum::<f64>()
        );
        let ms: Vec<Value> = rows.iter().map(|r| r["m"].clone()).collect();
        println!("  naturalness: {}", natural(&ms));
        let (pitch, level, bright, rate) = between(&ms);
        println!(
            "  between readings: pitch {pitch:.2} st, level {level:.2} dB, brightness {bright:.2} dB, syllable rate {rate:.2} /s; said syllables a second {:.2}",
            median(&mut rows.iter().map(|r| r["syllables"].as_f64().unwrap_or(f64::NAN) / r["seconds"].as_f64().unwrap_or(f64::NAN)).collect())
        );
        if words {
            let mut count: BTreeMap<String, usize> = BTreeMap::new();
            for r in rows {
                for w in r["failedWords"].as_array().cloned().unwrap_or_default() {
                    *count.entry(format!("{} (line {})", w.as_str().unwrap_or(""), r["line"])).or_default() += 1;
                }
            }
            let list: Vec<String> = count.iter().map(|(w, n)| if *n > 1 { format!("{w} ×{n}") } else { w.clone() }).collect();
            println!("  words: {}", list.join("; "));
        }
    }
    Ok(())
}

/// What recognisers hear in clips: `hear <lang> <asr dir>[,<asr dir>…] <clip.wav>…`; with a
/// `<clip>.txt` beside a clip, its error rate against those words.
fn hear_clips(args: &[String]) -> Res<()> {
    let [lang, dirs, clips @ ..] = args else { return Err("usage: hear <lang> <asr dir>[,<asr dir>…] <clip.wav>…".into()) };
    for d in dirs.split(',') {
        let a = load_asr(Path::new(d))?;
        for c in clips {
            let (x, rate) = filmcraft_tts::wav::read(Path::new(c))?;
            let got = hear(&a, &x, rate, lang)?;
            let said = std::fs::read_to_string(Path::new(c).with_extension("txt")).ok();
            let cer = said.map(|s| format!("CER {:.3}	", heard::score(&s, &got).cer)).unwrap_or_default();
            println!("{}	{c}	{cer}{got}", a.name);
        }
    }
    Ok(())
}

/// IndicF5's own output for lines, before any trimming: `raw <models dir> <voice> <out dir>
/// <speed>[,<speed>…] <lines.txt> [A-B]` reads each line (its first utterance) after the voice's
/// main reference at each speed (the duration the reference's formula gives, divided by it) and
/// says how much of the duration is speech.
fn raw(args: &[String]) -> Res<()> {
    use filmcraft_tts::f5::{F5, RATE, Settings};
    let [models, voice, out, speeds, lines, rest @ ..] = args else {
        return Err("usage: raw <models dir> <voice> <out dir> <speed>[,…] <lines.txt> [A-B]".into());
    };
    let models = Path::new(models);
    let v = filmcraft_tts::clone::malayalam_voice(voice, models, Reading::default())?;
    let r = filmcraft_tts::clone::cross_reference(models, voice)?.ok_or("no Malayalam reference")?;
    let mut clip =
        filmcraft_audio_dsp::resample::resample_sinc(&filmcraft_tts::clone::cross_audio(models, &r)?, filmcraft_tts::clone::CROSS_REFERENCE_RATE, RATE);
    clip.resize(clip.len() + RATE as usize / 20, 0.0);
    let m = F5::load(&models.join("indicf5"))?;
    let reference = m.reference(&clip, v.reference_text())?;
    let lines: Vec<String> =
        std::fs::read_to_string(lines)?.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect();
    let (lo, hi) =
        rest.first().and_then(|v| v.split_once('-')).and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))).unwrap_or((0, lines.len()));
    std::fs::create_dir_all(out)?;
    println!("| line | speed | syllables | asked s | speech s | lead s | trail s | asked syll/s | spoken syll/s |");
    for (li, line) in lines.iter().enumerate().filter(|(i, _)| (lo..=hi).contains(i)) {
        let Some(Piece::Say(text)) = v.pieces(line)?.into_iter().find(|p| matches!(p, Piece::Say(_))) else { continue };
        let syl = filmcraft_tts::malayalam::syllables(&text) as f64;
        for sp in speeds.split(',') {
            let speed: f32 = sp.parse()?;
            let x = m.speak(
                &reference,
                &text,
                &Settings { speed, seed: filmcraft_tts::clone::MalayalamVoice::seed(0, 0, 0), ..Default::default() },
                &mut |_, _| true,
            )?;
            let peak = x.iter().fold(0f32, |a, b| a.max(b.abs()));
            let th = peak * 0.003;
            let first = x.iter().position(|s| s.abs() > th).unwrap_or(0);
            let last = x.iter().rposition(|s| s.abs() > th).unwrap_or(x.len());
            let secs = |n: usize| n as f64 / f64::from(RATE);
            filmcraft_tts::wav::write(&Path::new(out).join(format!("line{li:02}-speed{sp}.wav")), &x, RATE)?;
            println!(
                "| {li} | {sp} | {syl} | {:.2} | {:.2} | {:.2} | {:.2} | {:.1} | {:.1} |",
                secs(x.len()),
                secs(last - first),
                secs(first),
                secs(x.len() - last),
                syl / secs(x.len()),
                syl / secs(last - first).max(0.01)
            );
        }
    }
    Ok(())
}

/// The median speaker similarity of each folder's clips (or each clip) to a recording.
fn similar(args: &[String]) -> Res<()> {
    let [models, reference, rest @ ..] = args else { return Err("usage: similar <models dir> <reference.wav> <folder or clip.wav>…".into()) };
    let e = filmcraft_speech::ecapa::Ecapa::load(&Path::new(models).join("ecapa-voxceleb").join("embedding_model.ckpt"), false)?;
    let embed = |p: &Path| -> Res<Vec<f32>> {
        let (x, rate) = filmcraft_tts::wav::read(p)?;
        Ok(e.embed(&to16k(&x, rate))?)
    };
    let r = embed(Path::new(reference))?;
    for a in rest {
        let p = Path::new(a);
        let mut clips: Vec<PathBuf> = if p.is_dir() {
            std::fs::read_dir(p)?.filter_map(|d| d.ok().map(|d| d.path())).filter(|f| f.extension().is_some_and(|x| x == "wav")).collect()
        } else {
            vec![p.to_path_buf()]
        };
        clips.sort();
        let mut sims: Vec<f64> = Vec::new();
        for c in &clips {
            // a clip too short to embed is left out
            if let Ok(v) = embed(c) {
                sims.push(f64::from(filmcraft_speech::ecapa::cosine(&r, &v)));
            }
        }
        let worst = sims.iter().copied().fold(f64::MAX, f64::min);
        println!("| {a} | {} clips | similarity median {:.3}, lowest {worst:.3} |", sims.len(), median(&mut sims));
    }
    Ok(())
}

/// Lines read as written by the F5 release (IndicF5, or `FILMCRAFT_F5_RELEASE_DIR`) after the
/// voice's Malayalam reference, through BigVGAN when it is there, and heard in `lang`.
fn say(args: &[String]) -> Res<()> {
    use filmcraft_tts::f5::{F5, RATE, Settings};
    let [models, voice, out, lang, asr, lines] = args else {
        return Err("usage: say <models dir> <voice> <out dir> <lang> <asr dir> <lines.txt>".into());
    };
    let models = Path::new(models);
    let v = filmcraft_tts::clone::malayalam_voice(voice, models, Reading::default())?;
    let r = filmcraft_tts::clone::cross_reference(models, voice)?.ok_or("no Malayalam reference")?;
    let mut clip =
        filmcraft_audio_dsp::resample::resample_sinc(&filmcraft_tts::clone::cross_audio(models, &r)?, filmcraft_tts::clone::CROSS_REFERENCE_RATE, RATE);
    clip.resize(clip.len() + RATE as usize / 20, 0.0);
    let dir = std::env::var_os("FILMCRAFT_F5_RELEASE_DIR").map(PathBuf::from).unwrap_or_else(|| models.join("indicf5"));
    let m = F5::load(&dir)?;
    let reference = m.reference(&clip, v.reference_text())?;
    let big = filmcraft_tts::catalog::bigvgan_dir(models);
    let a = load_asr(Path::new(asr))?;
    std::fs::create_dir_all(out)?;
    let lines: Vec<String> =
        std::fs::read_to_string(lines)?.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect();
    let _gpu = filmcraft_locks::acquire(filmcraft_locks::Resource::Gpu, "voice lab: another language", std::time::Duration::from_secs(30 * 60), &mut |e| {
        eprintln!("waiting: {e}")
    })
    .map_err(|e| e.to_string())?;
    let mut total = 0.0;
    for (li, line) in lines.iter().enumerate() {
        let unknown = m.vocab().encode(line).unknown;
        let x = m.speak_through(
            &reference,
            line,
            &Settings { seed: filmcraft_tts::clone::MalayalamVoice::seed(0, li, 0), ..Default::default() },
            big.as_deref(),
            &mut |_, _| true,
        )?;
        filmcraft_tts::wav::write(&Path::new(out).join(format!("{lang}-line{li:02}.wav")), &x, RATE)?;
        let got = hear(&a, &x, RATE, lang)?;
        let s = heard::score(line, &got);
        total += s.cer;
        println!(
            "{lang} line {li}: {:.1} s, CER {:.3}, not in the vocabulary {unknown:?}\n  said  {line}\n  heard {got}",
            x.len() as f64 / f64::from(RATE),
            s.cer
        );
    }
    println!("{lang}: mean CER {:.3} over {} lines", total / lines.len().max(1) as f64, lines.len());
    Ok(())
}

/// A recording through one audio effect at 48 kHz: `fx <in.wav> <out.wav> <effect id>
/// [<param>=<value>…] [--level <dBFS>]` (`--level`: the speech brought to that RMS first, as a
/// mix would meet it). Measurement only: what the mix's chain does to a voice.
fn fx(args: &[String]) -> Res<()> {
    let [src, dst, id, rest @ ..] = args else { return Err("usage: fx <in.wav> <out.wav> <effect> [<param>=<value>…] [--level <dBFS>]".into()) };
    let (x, rate) = filmcraft_tts::wav::read(Path::new(src))?;
    let mut x = filmcraft_audio_dsp::resample::resample_sinc(&x, rate, 48_000);
    let mut e = filmcraft_audio_dsp::effects::create_effect(id, 48_000.0, 1).ok_or_else(|| format!("no effect `{id}`"))?;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        if a == "--level" {
            let want: f64 = it.next().ok_or("--level <dBFS>")?.parse()?;
            let rms = (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len().max(1) as f64).sqrt().max(1e-9);
            let g = (10f64.powf(want / 20.0) / rms) as f32;
            x.iter_mut().for_each(|v| *v *= g);
        } else {
            let (k, v) = a.split_once('=').ok_or("<param>=<value>")?;
            if !e.set_param(k, v.parse()?) {
                return Err(format!("`{id}` has no parameter `{k}`").into());
            }
        }
    }
    e.reset();
    e.process(&mut [&mut x[..]]);
    filmcraft_tts::wav::write(Path::new(dst), &x, 48_000)?;
    Ok(())
}

/// A recording with the wobble of its pitch about its own trend taken out (`amount` of it, 0–1)
/// by pitch-synchronous overlap-add: `dewobble <amount> <in.wav> <out.wav>`. The measurement
/// behind `prosody::Shape::steady` (`docs/malayalam-narration.md`).
fn dewobble(args: &[String]) -> Res<()> {
    let [amount, src, dst] = args else { return Err("usage: dewobble <amount> <in.wav> <out.wav>".into()) };
    let amount: f64 = amount.parse()?;
    let (x, rate) = filmcraft_tts::wav::read(Path::new(src))?;
    let t = prosody::track(&x, rate, &PitchSettings::default()).map_err(|e| e.to_string())?;
    let lf: Vec<Option<f64>> = t.f0.iter().map(|f| f.map(|f| f64::from(f).log2())).collect();
    let mut ratios = vec![1.0f64; t.len()];
    for (a, b) in t.runs() {
        for i in a..=b {
            let half = 5usize.min(i - a).min(b - i);
            if half < 2 {
                continue;
            }
            let w: Vec<f64> = (i - half..=i + half).filter_map(|k| lf.get(k).copied().flatten()).collect();
            if let (Some(c), false) = (lf.get(i).copied().flatten(), w.is_empty()) {
                let trend = w.iter().sum::<f64>() / w.len() as f64;
                if let Some(r) = ratios.get_mut(i) {
                    *r = (amount * (trend - c)).exp2();
                }
            }
        }
    }
    let y = prosody::psola(&x, rate, &t, &ratios).map_err(|e| e.to_string())?;
    filmcraft_tts::wav::write(Path::new(dst), &y, rate)?;
    Ok(())
}

/// The IndicXlit release: `FILMCRAFT_INDICXLIT_DIR`, else the models directory's package (its
/// archive unpacked when that is all there is).
fn load_xlit(models: &Path) -> Res<std::sync::Arc<filmcraft_tts::xlit::Xlit>> {
    let pkg = &filmcraft_tts::catalog::INDICXLIT;
    let dir = std::env::var_os("FILMCRAFT_INDICXLIT_DIR").map(PathBuf::from).unwrap_or_else(|| filmcraft_tts::catalog::voxcpm_dir(models, pkg));
    let zip = pkg.files.first().map(|f| dir.join(f.name));
    filmcraft_tts::xlit::shared(&dir, zip.as_deref()).ok_or_else(|| format!("no IndicXlit release in {}", dir.display()).into())
}

fn xlit(args: &[String]) -> Res<()> {
    let [models, lang, words @ ..] = args else { return Err("usage: xlit <models dir> <language> <word>…".into()) };
    let x = load_xlit(Path::new(models))?;
    let lang = filmcraft_tts::xlit::language_of(lang).ok_or("a language IndicXlit writes (ml, hi, ta, …)")?;
    for w in words {
        let t = std::time::Instant::now();
        let c = x.candidates(w, lang, 5)?;
        println!("{w}\t{}\t({:.0} ms)", c.iter().map(|c| format!("{} {:.3}", c.text, c.score)).collect::<Vec<_>>().join("  "), t.elapsed().as_secs_f64() * 1e3);
    }
    Ok(())
}

fn vocode(args: &[String]) -> Res<()> {
    use filmcraft_tts::f5::Vocoder;
    let [models, voice, out, clips @ ..] = args else { return Err("usage: vocode <models dir> <voice> <out dir> <clip.wav>…".into()) };
    let v = filmcraft_tts::clone::malayalam_voice(voice, Path::new(models), Reading::default())?;
    let big = filmcraft_tts::catalog::bigvgan_dir(Path::new(models));
    std::fs::create_dir_all(out)?;
    // the vocoders run on the GPU: in turn with the narrations and the other jobs that use it
    let _gpu = filmcraft_locks::acquire(filmcraft_locks::Resource::Gpu, "voice lab: vocoders", std::time::Duration::from_secs(30 * 60), &mut |e| {
        eprintln!("waiting: {e}")
    })
    .map_err(|e| e.to_string())?;
    for c in clips {
        let (x, rate) = filmcraft_tts::wav::read(Path::new(c))?;
        let x = filmcraft_audio_dsp::resample::resample_sinc(&x, rate, 24_000);
        let name = Path::new(c).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        filmcraft_tts::wav::write(&Path::new(out).join(format!("{name}.orig.wav")), &x, 24_000)?;
        for (vocoder, tag) in [(Vocoder::Vocos, "vocos"), (Vocoder::BigVgan, "bigvgan")] {
            if vocoder == Vocoder::BigVgan && big.is_none() {
                continue;
            }
            for (floor, suffix) in [(1e-5f32, ""), (filmcraft_tts::f5::mel::VOCODER_FLOOR, ".f7")] {
                let t = std::time::Instant::now();
                let y = v.revocode_through(&x, vocoder, big.as_deref(), floor)?;
                let secs = t.elapsed().as_secs_f64();
                // how far the resynthesis is from the recording: the mean difference of their log
                // mels (nepers; over the frames both have, bands above the floor in the
                // recording), with the resynthesis moved by up to a hop either way (a vocoder
                // may place its frames half a hop from where the mel's are): the least, and where
                let fb = filmcraft_tts::f5::mel::filterbank();
                let (a, fa) = filmcraft_tts::f5::mel::mel(&x, &fb);
                let distance = |shift: isize| {
                    let moved: Vec<f32> =
                        (0..y.len()).map(|i| y.get((i as isize + shift).clamp(0, y.len() as isize - 1) as usize).copied().unwrap_or(0.0)).collect();
                    let (b, frames) = filmcraft_tts::f5::mel::mel(&moved, &fb);
                    let n = fa.min(frames) * filmcraft_tts::f5::MELS;
                    let (mut sum, mut count) = (0f64, 0usize);
                    for (p, q) in a.iter().zip(&b).take(n) {
                        if *p > -11.0 {
                            sum += f64::from((p - q).abs());
                            count += 1;
                        }
                    }
                    sum / count.max(1) as f64
                };
                let (best, at) = (-4..=4).map(|k| (distance(k * 64), k * 64)).fold((f64::MAX, 0), |m, d| if d.0 < m.0 { d } else { m });
                eprintln!(
                    "{name} {tag}{suffix}: {:.1} s in {secs:.2} s; mel distance {:.3} (least {best:.3} with the audio {at} samples later)",
                    x.len() as f64 / 24_000.0,
                    distance(0)
                );
                filmcraft_tts::wav::write(&Path::new(out).join(format!("{name}.{tag}{suffix}.wav")), &y, 24_000)?;
            }
        }
    }
    Ok(())
}

fn reshape(args: &[String]) -> Res<()> {
    let [range, src, dst] = args else { return Err("usage: reshape <range> <in.wav> <out.wav>".into()) };
    let (x, rate) = filmcraft_tts::wav::read(Path::new(src))?;
    let shape = prosody::Shape { range: range.parse()?, ..Default::default() };
    let y = prosody::reshape(&x, rate, &shape, &PitchSettings::default()).map_err(|e| e.to_string())?;
    filmcraft_tts::wav::write(Path::new(dst), &y, rate)?;
    Ok(())
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or(&[]);
    match args.first().map(String::as_str) {
        Some("measure") => measure(rest),
        Some("gen") => generate(rest),
        Some("table") => table(rest),
        Some("vocode") => vocode(rest),
        Some("xlit") => xlit(rest),
        Some("say") => say(rest),
        Some("similar") => similar(rest),
        Some("dewobble") => dewobble(rest),
        Some("fx") => fx(rest),
        Some("raw") => raw(rest),
        Some("hear") => hear_clips(rest),
        Some("reshape") => reshape(rest),
        _ => Err("usage: steady_lab measure|gen|table|vocode|reshape … (see the source)".into()),
    }
}
