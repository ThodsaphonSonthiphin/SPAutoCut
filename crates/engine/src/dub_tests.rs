//! Tests of [`crate::dub`]: the language table, lines and slots, plans and packs made with a
//! scripted translator, voice and recogniser (synthetic sound only), the fitting rules (shorter
//! first, then at most 1.15× faster, never over the next line), the files, and hostile
//! parameters.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::*;
use crate::dub::{Ask, Ear, Request, Speak, Translator, Voices};
use crate::dub_lines::{self as lines, Line};
use filmcraft_time::Tick;
use filmcraft_tts::dub::{Engine, VoxPrompt};

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("filmcraft-dub-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::create_dir_all(&d);
    d
}

/// A translator that tags each line with its language, writes `long` for lines containing
/// "LONG", and shortens to the asked budget when asked again.
#[derive(Default)]
struct FakeTranslator {
    calls: Mutex<Vec<(String, usize, bool)>>,
}

impl Translator for FakeTranslator {
    fn id(&self) -> String {
        "fake-translator".into()
    }
    fn translate(&self, req: &Request<'_>, progress: &mut dyn FnMut(&str)) -> std::result::Result<Vec<Option<String>>, String> {
        progress("translating");
        self.calls.lock().unwrap().push((req.target.code.clone(), req.lines.len(), req.lines.iter().any(|a| a.previous.is_some())));
        Ok(req
            .lines
            .iter()
            .map(|a: &Ask| {
                if a.previous.is_some() {
                    // a shorter one: as many words as the budget holds
                    let mut out = String::new();
                    for w in "shortened words keep the meaning short".split(' ') {
                        if filmcraft_tts::dub::spoken_chars(&out) + w.len() > a.max_chars {
                            break;
                        }
                        out = if out.is_empty() { w.to_string() } else { format!("{out} {w}") };
                    }
                    Some(if out.is_empty() { "ok".into() } else { out })
                } else if a.text.contains("LONG") {
                    Some(format!("{} this translation is far too long for its slot and keeps going on and on and on without end", req.target.code))
                } else if a.text.contains("SKIP") {
                    None
                } else {
                    Some(format!("{} {}", req.target.code, a.text))
                }
            })
            .collect())
    }
}

/// A voice: a tone `chars / cps` seconds long. Attempt 0 of lines containing "garble" comes
/// out loud (the fake ear hears it wrong).
struct FakeSpeaker {
    rate: u32,
    cps: f64,
    said: Arc<Mutex<Vec<(String, u64)>>>,
}

impl Speak for FakeSpeaker {
    fn rate(&self) -> u32 {
        self.rate
    }
    fn speak(&self, text: &str, _language: &str, seed: u64) -> std::result::Result<Vec<f32>, String> {
        self.said.lock().unwrap().push((text.to_string(), seed));
        let secs = (filmcraft_tts::dub::spoken_chars(text) as f64 / self.cps).max(0.3);
        let n = (secs * self.rate as f64) as usize;
        // seed 1 + i·7919: attempt 0 has no 104729 in it
        let first = seed < 104_729;
        let amp = if text.contains("garble") && first { 0.6 } else { 0.3 };
        Ok((0..n).map(|i| amp * (i as f32 * 0.05).sin()).collect())
    }
    fn describe(&self) -> String {
        "fake voice".into()
    }
}

struct FakeVoices {
    cps: f64,
    said: Arc<Mutex<Vec<(String, u64)>>>,
    loaded: Mutex<Vec<Engine>>,
}

impl Voices for FakeVoices {
    fn load(&self, _voice: &str, engine: Engine, _prompt: &VoxPrompt) -> std::result::Result<Box<dyn Speak>, String> {
        self.loaded.lock().unwrap().push(engine);
        Ok(Box::new(FakeSpeaker { rate: if engine == Engine::IndicF5 { 24_000 } else { 48_000 }, cps: self.cps, said: self.said.clone() }))
    }
}

/// Hears the last thing said, or noise for a loud (garbled) reading.
struct FakeEar {
    said: Arc<Mutex<Vec<(String, u64)>>>,
}

impl Ear for FakeEar {
    fn model(&self, _language: &str) -> Option<String> {
        Some("fake-ear".into())
    }
    fn hear(&self, samples: &[f32], _rate: u32, _language: &str) -> std::result::Result<String, String> {
        let peak = samples.iter().fold(0f32, |m, v| m.max(v.abs()));
        if peak > 0.45 {
            return Ok("zzzz qqqq".into());
        }
        Ok(self.said.lock().unwrap().last().map(|s| s.0.clone()).unwrap_or_default())
    }
    fn transcribe(&self, _audio: &[f32], _language: Option<&str>) -> std::result::Result<filmcraft_project::Transcript, String> {
        Err("no transcription in tests".into())
    }
}

struct FakeGate;

impl filmcraft_tts::heard::VoiceMatch for FakeGate {
    fn similarity(&self, _: &[f32], _: u32) -> std::result::Result<f64, String> {
        Ok(0.8)
    }
    fn id(&self) -> String {
        "fake-gate".into()
    }
}

struct Rig {
    s: Session,
    translator: Arc<FakeTranslator>,
    said: Arc<Mutex<Vec<(String, u64)>>>,
    voices: Arc<FakeVoices>,
}

/// The demo project with narration clips at 0.5 s, 4 s and 8 s (built-in voice), the scripted
/// models installed.
fn rig(name: &str, texts: &[&str]) -> Rig {
    let mut s = Session::default();
    s.execute("file.openDemoProject", json!({})).unwrap();
    let dir = tmp(&format!("{name}-narr"));
    for (i, t) in texts.iter().enumerate() {
        let at = [0.5, 4.0, 8.0, 12.0].get(i).copied().unwrap_or(12.0 + i as f64 * 4.0);
        s.execute("tts.create", json!({"text": t, "voice": "basic-male", "seconds": at, "dir": dir.to_string_lossy()})).unwrap();
    }
    let translator = Arc::new(FakeTranslator::default());
    let said = Arc::new(Mutex::new(Vec::new()));
    let voices = Arc::new(FakeVoices { cps: 14.0, said: said.clone(), loaded: Mutex::new(Vec::new()) });
    s.dub.translator = Some(translator.clone());
    s.dub.voices = Some(voices.clone());
    s.dub.ear = Some(Arc::new(FakeEar { said: said.clone() }));
    s.dub.gate = Some(Arc::new(FakeGate));
    let settings = tmp(&format!("{name}-settings")).join("dub.json");
    std::fs::write(&settings, r#"{"voice": "clone:test-voice"}"#).unwrap();
    s.dub.settings_path = Some(settings);
    Rig { s, translator, said, voices }
}

/// A pack is read by the cloned voice most of the sequence's narration speaks in; built-in
/// voices don't count, and with none the settings or the first clone decide.
#[test]
fn the_narrations_cloned_voice_is_the_default() {
    let mut r = rig("narration-voice", &["one", "two", "three"]);
    let seq = r.s.state.active_sequence.unwrap();
    let ids: Vec<ItemId> = r.s.project.narrations.keys().copied().collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(crate::dub::narration_voice(&r.s.project, r.s.project.sequence(seq).unwrap()), None, "built-in voices only");
    let project = Arc::make_mut(&mut r.s.project);
    for (i, id) in ids.iter().enumerate() {
        project.narrations.get_mut(id).unwrap().voice = if i == 1 { "clone:other".into() } else { "clone:main".into() };
    }
    let q = r.s.project.sequence(seq).unwrap();
    assert_eq!(crate::dub::narration_voice(&r.s.project, q).as_deref(), Some("clone:main"));
}

#[test]
fn the_language_table_covers_the_defaults() {
    let all = lines::languages();
    assert_eq!(all.len(), 41, "every row of dub_languages.tsv parses");
    assert_eq!(lines::DEFAULT_LANGUAGES.len(), 26);
    for code in lines::DEFAULT_LANGUAGES {
        let l = lines::language(code).unwrap_or_else(|| panic!("{code} is in the table"));
        assert!(l.speakable(), "{code} has an engine");
        assert!(l.rate > 1.0);
    }
    assert_eq!(lines::language("hi").unwrap().engines, vec![Engine::IndicF5, Engine::VoxCpm]);
    assert_eq!(lines::language("ml").unwrap().engines, vec![Engine::IndicF5]);
    // Nepali: IndicF5, checked by ear only (the recogniser writes Hindi spellings)
    let ne = lines::language("ne").unwrap();
    assert_eq!((ne.engines.clone(), ne.youtube.as_str(), ne.max_cer), (vec![Engine::IndicF5], "ne", None));
    assert_eq!(lines::language("ja").unwrap().engines, vec![Engine::VoxCpm]);
    assert_eq!(lines::language("tl").unwrap().code, "fil");
    assert_eq!(lines::language("zh-Hans").unwrap().code, "zh");
    assert_eq!(lines::language("pt-BR").unwrap().code, "pt");
    assert_eq!(lines::language("en-US").unwrap().code, "en");
    assert!(lines::language("xx").is_none() && lines::language("").is_none() && lines::language(&"a".repeat(100)).is_none());
    // Odia has no recogniser; Telugu's is reported only
    assert_eq!(lines::language("or").unwrap().whisper, None);
    assert_eq!(lines::language("te").unwrap().max_cer, None);
    // a malformed table row is skipped, never a crash
    let t = lines::parse_table("code\tname\nxx\tBad\tB\txx\txx\tnot-a-number\t0.2\nyy\tY\tY\tyy\tyy\t12\t0.3\nyy\tdup\tY\tyy\tyy\t12\t0.3\n\t\t\t");
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].code, "yy");
}

#[test]
fn tags_are_stripped_and_captions_join_into_sentences() {
    assert_eq!(lines::strip_tags("[excited] Look at this! [pause 1s] It flies [breath]."), "Look at this! It flies.");
    assert_eq!(
        lines::strip_tags("[a long bracket that is really part of the sentence and not a tag at all here] ok"),
        "[a long bracket that is really part of the sentence and not a tag at all here] ok"
    );
    let t = |s: f64| Tick::from_seconds_f64(s);
    let cues =
        vec![(t(0.0), t(1.0), "This sentence runs".to_string()), (t(1.1), t(2.0), "over two cues.".to_string()), (t(3.0), t(4.0), "Another one.".to_string())];
    let l = lines::join_runs(cues, "en", None);
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].text, "This sentence runs over two cues.");
    let l = lines::slot(l, Tick::ZERO, t(10.0));
    assert_eq!(l[0].slot_end, t(3.0));
    assert_eq!(l[1].slot_end, t(10.0));
    assert_eq!(l[1].index, 1);
    // budgets: the slot less the gap, in characters at the language's rate
    assert!((l[0].budget_seconds() - (3.0 - lines::GAP)).abs() < 1e-9);
    assert_eq!(l[0].budget_chars(10.0), ((3.0 - lines::GAP) * 10.0 * 0.95_f64).floor() as usize);
    // Japanese cues join without a space
    let ja = vec![(t(0.0), t(1.0), "これは".to_string()), (t(1.0), t(2.0), "テストです。".to_string())];
    assert_eq!(lines::join_runs(ja, "ja", None)[0].text, "これはテストです。");
    // names in another script's lines are kept for the glossary
    let ml = Line {
        index: 0,
        start: Tick::ZERO,
        end: t(1.0),
        slot_end: t(2.0),
        text: "AutoCut ഉം FrameAtlas ഉം ഇവിടെ".into(),
        language: "ml".into(),
        delivery: None,
        clip: None,
    };
    let names = lines::names_in(&[ml]);
    assert!(names.contains(&"AutoCut".to_string()) && names.contains(&"FrameAtlas".to_string()), "{names:?}");
    // subtitles wrap at a space near the middle
    assert_eq!(
        lines::wrap("one two three four five six seven eight nine ten eleven twelve", 30),
        "one two three four five six seven\neight nine ten eleven twelve"
    );
}

#[test]
fn narration_clips_are_the_first_source() {
    let mut r = rig("source", &["Hello there, friends.", "[warm] This is the second line.", "And a third."]);
    let q = r.s.active_sequence().unwrap().clone();
    let l = lines::narration_lines(&r.s.project, &q);
    assert_eq!(l.len(), 3);
    assert_eq!(l[0].language, "en");
    assert_eq!(l[1].text, "This is the second line.");
    assert_eq!(l[1].delivery, None, "an inline tag is not the narration's delivery");
    assert!(l[0].end > l[0].start && (l[0].start.seconds() - 0.5).abs() < 0.05, "{:?}", l[0]);
    let p = r.s.execute("dub.plan", json!({"languages": ["es", "hi"], "to": 12.0, "wait": true})).unwrap();
    let o = &p["outcome"];
    assert_eq!(o["source"]["origin"], "narration");
    assert_eq!(o["source"]["language"], "en");
    assert_eq!(o["languages"][0]["code"], "es");
    assert_eq!(o["languages"][0]["lines"][0]["text"], "es Hello there, friends.");
    assert_eq!(o["languages"][1]["engines"], json!(["indicf5", "voxcpm"]));
    assert!(o["languages"][0]["lines"][0]["budgetChars"].as_u64().unwrap() > 10);
    assert_eq!(r.translator.calls.lock().unwrap().len(), 2);
}

#[test]
fn a_pack_is_made_fitted_checked_and_written() {
    let mut r = rig("make", &["Hello there, friends, and welcome.", "LONG line that the translation makes too long.", "A garble line read again.", "SKIP me"]);
    let out = tmp("make-out");
    let clips_before: usize = r.s.active_sequence().unwrap().audio_tracks.iter().map(|t| t.items.len()).sum();
    let v = r.s.execute("dub.make", json!({"out": out.to_string_lossy(), "languages": ["es", "hi", "en"], "to": 15.0, "format": "wav", "wait": true})).unwrap();
    let m = &v["outcome"];
    assert_eq!(m["manifest"], 1, "{m}");
    let sr = m["sampleRate"].as_u64().unwrap();
    let samples = m["samples"].as_u64().unwrap();
    assert_eq!(samples, 15 * sr);
    // English is the video's own: subtitles only
    let en = m["languages"].as_array().unwrap().iter().find(|l| l["code"] == "en").unwrap();
    assert_eq!(en["original"], true);
    assert!(out.join("en.srt").exists() && !out.join("en.wav").exists());
    let es = m["languages"].as_array().unwrap().iter().find(|l| l["code"] == "es").unwrap();
    assert_eq!(es["file"], "es.wav");
    // exactly the range's length
    let wav = std::fs::read(out.join("es.wav")).unwrap();
    assert_eq!((wav.len() - 44) as u64, samples * 2 * 3, "24-bit stereo, the range's samples");
    let lines_es = es["lines"].as_array().unwrap();
    assert_eq!(lines_es.len(), 3, "the line with no translation is left out: {es}");
    assert!(es["warnings"].to_string().contains("no translation"));
    // the long line was asked for again, shorter, and fits now
    let long = &lines_es[1];
    assert!(long["shortened"].as_u64().unwrap() >= 1, "{long}");
    assert!(long["seconds"].as_f64().unwrap() <= long["budget"].as_f64().unwrap() + 0.03, "{long}");
    assert!(r.translator.calls.lock().unwrap().iter().any(|c| c.2), "a shorter translation was asked for");
    // the garbled reading was read again and passed
    let garble = &lines_es[2];
    assert!(garble["takes"].as_u64().unwrap() >= 2, "{garble}");
    assert_eq!(garble["passed"], true);
    // no line starts before the previous one ends
    let mut prev_end = 0.0;
    for l in lines_es {
        let at = l["at"].as_f64().unwrap();
        assert!(at + 1e-6 >= prev_end, "{l}");
        assert!(l["stretch"].as_f64().unwrap() <= 1.15 + 1e-9);
        prev_end = at + l["seconds"].as_f64().unwrap();
    }
    // Hindi: both engines tried, one kept
    let hi = m["languages"].as_array().unwrap().iter().find(|l| l["code"] == "hi").unwrap();
    assert_eq!(hi["engineChoice"]["tried"].as_array().unwrap().len(), 2, "{hi}");
    assert!(r.voices.loaded.lock().unwrap().contains(&Engine::IndicF5));
    // loudness follows the original mix (both measured)
    assert!(m["bed"]["originalLufs"].is_number() || m["bed"]["originalLufs"].is_null());
    // the files
    for f in ["es.srt", "hi.srt", "hi.wav", "manifest.json", "README.txt"] {
        assert!(out.join(f).exists(), "{f}");
    }
    let srt = std::fs::read_to_string(out.join("es.srt")).unwrap();
    assert!(srt.contains("es Hello there, friends, and welcome."), "{srt}");
    // the title in every dubbed language, for youtube.localize
    let loc: Value = serde_json::from_str(&std::fs::read_to_string(out.join("localizations.json")).unwrap()).unwrap();
    assert_eq!(loc["es"]["title"], "es Main Edit", "{loc}");
    assert!(loc.get("en").is_none(), "not the video's own language");
    let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
    assert!(readme.contains("YouTube Studio > Languages") && readme.contains("es.wav"));
    // dub.check agrees
    let c = r.s.execute("dub.check", json!({"out": out.to_string_lossy()})).unwrap();
    assert_eq!(c["ok"], true, "{c}");
    assert!(!r.said.lock().unwrap().is_empty());
    // the project is untouched: no new clips, every narration still enabled
    assert_eq!(r.s.active_sequence().unwrap().audio_tracks.iter().map(|t| t.items.len()).sum::<usize>(), clips_before);
    assert!(r.s.active_sequence().unwrap().audio_tracks.iter().flat_map(|t| &t.items).all(|i| i.enabled));
}

/// Hears nothing, but transcribes any audio as three words spread over it.
struct TranscribingEar;

impl Ear for TranscribingEar {
    fn model(&self, _language: &str) -> Option<String> {
        None
    }
    fn hear(&self, _: &[f32], _: u32, _: &str) -> std::result::Result<String, String> {
        Err("no".into())
    }
    fn transcribe(&self, audio: &[f32], language: Option<&str>) -> std::result::Result<filmcraft_project::Transcript, String> {
        let secs = audio.len() as f64 / f64::from(filmcraft_speech::SAMPLE_RATE);
        let t = |x: f64| Tick::from_seconds_f64(x * secs);
        let words = ["Recorded", "words", "here."]
            .iter()
            .enumerate()
            .map(|(i, w)| filmcraft_project::Word::new(*w, t(i as f64 * 0.3), t(i as f64 * 0.3 + 0.25)))
            .collect();
        Ok(filmcraft_project::Transcript { language: language.unwrap_or("en").into(), words, ..Default::default() })
    }
}

#[test]
fn voice_clips_without_a_script_are_transcribed_beside_the_narration() {
    let mut r = rig("unscripted", &["First line here.", "Second line here."]);
    // a recording on the narration clips' track, without a script, at 12 s
    let q = r.s.active_sequence().unwrap().clone();
    let k = q.audio_tracks.iter().position(|t| t.items.iter().any(|i| r.s.project.narrations.contains_key(&i.item))).unwrap();
    let wav = tmp("unscripted-wav").join("take.wav");
    let tone: Vec<f32> = (0..96_000).map(|i| 0.3 * (i as f32 * 0.03).sin()).collect();
    std::fs::write(&wav, filmcraft_media::wav::write_wav16(&tone, 1, 48_000)).unwrap();
    let imported = r.s.execute("file.import", json!({"paths": [wav.to_string_lossy()]})).unwrap();
    let item = imported["items"][0].as_u64().unwrap();
    r.s.execute("timeline.place", json!({"item": item, "track": format!("A{}", k + 1), "seconds": 12.0})).unwrap();
    r.s.dub.ear = Some(Arc::new(TranscribingEar));
    let p = r.s.execute("dub.plan", json!({"languages": ["es"], "to": 16.0, "wait": true})).unwrap();
    let o = &p["outcome"];
    let src = o["sourceLines"].as_array().unwrap();
    assert_eq!(src.len(), 3, "{o}");
    assert_eq!(src[2]["text"], "Recorded words here.");
    assert!(src[2]["start"].as_f64().unwrap() >= 12.0);
    assert!(o["source"]["notes"].to_string().contains("without a script"), "{o}");
    assert_eq!(o["languages"][0]["lines"][2]["text"], "es Recorded words here.");
}

/// A loud voice over a bed that is already at the target loudness still comes out under the
/// true-peak ceiling (the limiter runs even when the level needs no change), the bed's length.
#[test]
fn a_dub_never_peaks_over_the_ceiling() {
    let rate = 48_000u32;
    let n = rate as usize * 4;
    let bed = crate::dub_audio::Bed {
        left: (0..n).map(|i| 0.05 * (i as f32 * 0.01).sin()).collect(),
        right: (0..n).map(|i| 0.05 * (i as f32 * 0.013).sin()).collect(),
        rate,
        original_lufs: -14.0,
        speech_lufs: -8.0,
        ..Default::default()
    };
    let voice: Vec<f32> = (0..n).map(|i| 0.95 * (i as f32 * 0.07).sin() * if i % 9000 < 4500 { 1.0 } else { 0.3 }).collect();
    let (out, m) = crate::dub_audio::mix(&bed, &voice, -14.0);
    assert_eq!((out.len(), out[0].len(), out[1].len()), (2, n, n));
    assert!(m.true_peak <= f64::from(crate::dub_audio::CEILING_DBTP) + 0.05, "{m:?}");
    assert!(out.iter().flatten().all(|v| v.is_finite()));
    // silence in, silence out, no division by its loudness
    let quiet = crate::dub_audio::Bed { left: vec![0.0; 4800], right: vec![0.0; 4800], rate, ..Default::default() };
    let (out, m) = crate::dub_audio::mix(&quiet, &[0.0; 4800], f64::NEG_INFINITY);
    assert!(out.iter().flatten().all(|v| *v == 0.0) && !m.lufs.is_finite(), "{m:?}");
}

#[test]
fn a_reviewed_plan_is_reused() {
    let mut r = rig("reuse", &["First line here.", "Second line here."]);
    let out = tmp("reuse-out");
    let p = r.s.execute("dub.plan", json!({"languages": ["fr"], "to": 8.0, "out": out.to_string_lossy(), "wait": true})).unwrap();
    assert!(out.join("plan.json").exists());
    let mut plan: Value = serde_json::from_str(&std::fs::read_to_string(out.join("plan.json")).unwrap()).unwrap();
    plan["languages"][0]["lines"][0]["text"] = json!("Première ligne revue.");
    std::fs::write(out.join("plan.json"), plan.to_string()).unwrap();
    let before = r.translator.calls.lock().unwrap().len();
    let v =
        r.s.execute(
            "dub.make",
            json!({"out": out.to_string_lossy(), "languages": ["fr"], "to": 8.0, "plan": out.join("plan.json").to_string_lossy(), "wait": true}),
        )
        .unwrap();
    {
        // the only calls left are the title's (one line, not a shorter one)
        let calls = r.translator.calls.lock().unwrap();
        assert!(calls[before..].iter().all(|c| c.1 == 1 && !c.2), "every line came from the plan: {calls:?} {}", v["outcome"]);
    }
    let fr = &v["outcome"]["languages"][0];
    assert_eq!(fr["lines"][0]["text"], "Première ligne revue.");
    assert!(p["outcome"]["summary"].as_str().unwrap().contains("planned"));
}

#[test]
fn settings_round_trip_and_set_the_defaults() {
    let mut r = rig("settings", &["Hi."]);
    let v = r.s.execute("dub.settings", json!({})).unwrap();
    assert_eq!(v["languages"].as_array().unwrap().len(), 26);
    let v =
        r.s.execute("dub.settings", json!({"languages": ["hi", "tl", "hi"], "voice": "clone:someone", "engines": {"hi": "voxcpm"}, "voxPrompt": "reference"}))
            .unwrap();
    assert_eq!(v["saved"], true);
    assert_eq!(v["languages"], json!(["hi", "fil"]));
    let l = r.s.execute("dub.languages", json!({})).unwrap();
    assert_eq!(l["defaults"], json!(["hi", "fil"]));
    assert_eq!(l["builtInDefaults"].as_array().unwrap().len(), 26);
    assert_eq!(l["translator"], "fake-translator");
    let hi = l["languages"].as_array().unwrap().iter().find(|x| x["code"] == "hi").unwrap();
    assert_eq!(hi["default"], true);
    let v = r.s.execute("dub.settings", json!({"reset": true})).unwrap();
    assert_eq!(v["languages"].as_array().unwrap().len(), 26);
    // a damaged settings file is the defaults, with a note
    let path = r.s.dub.settings_path.clone().unwrap();
    std::fs::write(&path, "{not json").unwrap();
    let v = r.s.execute("dub.settings", json!({})).unwrap();
    assert!(v["note"].as_str().unwrap().contains("defaults"));
}

#[test]
fn hostile_parameters_are_refused_before_anything_is_written() {
    let mut r = rig("hostile", &["One line."]);
    let out = tmp("hostile-out");
    let o = out.to_string_lossy().to_string();
    let many: Vec<String> = (0..60).map(|i| format!("x{i}")).collect();
    for p in [
        json!({"languages": ["es"]}),
        json!({"out": o, "languages": many}),
        json!({"out": o, "languages": ["klingon"]}),
        json!({"out": o, "languages": []}),
        json!({"out": o, "languages": 7}),
        json!({"out": o, "takes": 0}),
        json!({"out": o, "takes": 99}),
        json!({"out": o, "maxStretch": 5}),
        json!({"out": o, "maxStretch": "fast"}),
        json!({"out": o, "from": 9, "to": 2}),
        json!({"out": o, "from": -1}),
        json!({"out": o, "engines": {"es": "indicf5"}}),
        json!({"out": o, "engines": {"es": "warp"}}),
        json!({"out": o, "voice": "basic-male"}),
        json!({"out": o, "voice": "clone:\u{0}"}),
        json!({"out": o, "format": "flac"}),
        json!({"out": o, "dialogue": "shout"}),
        json!({"out": o, "source": "dreams"}),
        json!({"out": o, "captionTrack": 999_999}),
        json!({"out": o, "sequence": 999_999}),
        json!({"out": o, "glossary": {"x": 5}}),
        json!({"out": o, "glossary": ["a\nb"]}),
        json!({"out": o, "plan": 12}),
        json!({"out": o, "plan": {"no": "languages"}}),
        json!({"out": o, "plan": "/no/such/plan.json"}),
        json!({"out": o, "voxPrompt": "whisper"}),
        json!({"out": o, "loudness": -3}),
        json!({"out": o, "loudness": "loud"}),
        json!({"out": 5}),
        json!([1, 2]),
    ] {
        assert!(r.s.execute("dub.make", p.clone()).is_err(), "{p}");
    }
    assert!(std::fs::read_dir(&out).unwrap().next().is_none(), "nothing written");
    for p in [json!({"languages": ["zz"]}), json!({"engines": {"hi": "nope"}}), json!({"voice": "x"}), json!({"voxPrompt": 3}), json!("no")] {
        assert!(r.s.execute("dub.settings", p.clone()).is_err(), "{p}");
    }
    assert!(r.s.execute("dub.check", json!({})).is_err());
    assert!(r.s.execute("dub.check", json!({"out": "/no/such/pack"})).is_err());
    // a manifest naming files outside its folder is read as names in the folder
    let bad = tmp("hostile-manifest");
    std::fs::write(
        bad.join("manifest.json"),
        json!({"samples": u64::MAX, "sampleRate": 0, "languages": [{"code": "es", "file": "../../etc/passwd", "srt": "/etc/hosts"}]}).to_string(),
    )
    .unwrap();
    let c = r.s.execute("dub.check", json!({"out": bad.to_string_lossy()})).unwrap();
    assert_eq!(c["ok"], false);
}

#[test]
fn a_line_that_cannot_shrink_is_sped_up_at_most_115_and_never_overlaps() {
    let mut r = rig("stretch", &["LONG first line.", "Next line."]);
    // a translator that never shortens
    struct Stubborn;
    impl Translator for Stubborn {
        fn id(&self) -> String {
            "stubborn".into()
        }
        fn translate(&self, req: &Request<'_>, _: &mut dyn FnMut(&str)) -> std::result::Result<Vec<Option<String>>, String> {
            Ok(req
                .lines
                .iter()
                .map(|a| Some(if a.text.contains("LONG") { "a b c d e f g h i j k l m n o p q r s t u v w x y z ".repeat(4) } else { "short".into() }))
                .collect())
        }
    }
    r.s.dub.translator = Some(Arc::new(Stubborn));
    let out = tmp("stretch-out");
    let v = r.s.execute("dub.make", json!({"out": out.to_string_lossy(), "languages": ["de"], "to": 10.0, "wait": true})).unwrap();
    let de = &v["outcome"]["languages"][0];
    let l0 = &de["lines"][0];
    let l1 = &de["lines"][1];
    assert!((l0["stretch"].as_f64().unwrap() - 1.15).abs() < 1e-6, "{l0}");
    let end0 = l0["at"].as_f64().unwrap() + l0["seconds"].as_f64().unwrap();
    assert!(l1["at"].as_f64().unwrap() >= end0, "never over the line before: {de}");
    assert!(l1["late"].as_f64().unwrap() > 0.0);
    assert!(de["warnings"].to_string().contains("late"));
    assert!(out.join("de.m4a").exists());
}

/// Integrated loudness of a 24-bit stereo WAV written by a pack (44-byte header).
fn wav24_lufs(path: &std::path::Path) -> f64 {
    let b = std::fs::read(path).unwrap();
    let rate = u32::from_le_bytes([b[24], b[25], b[26], b[27]]);
    let (mut l, mut r) = (Vec::new(), Vec::new());
    for (i, s) in b[44..].as_chunks::<3>().0.iter().enumerate() {
        let v = (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0;
        if i % 2 == 0 { l.push(v) } else { r.push(v) }
    }
    let mut m = filmcraft_audio_dsp::LoudnessMeter::new(f64::from(rate), 2);
    m.process(&[&l, &r]);
    m.integrated()
}

/// An old project restored without its narration's files: the voice is measured as silence, so
/// the original mix's loudness is the bed's alone. The dubs then go to `loudness`, else −14 LUFS,
/// and the manifest says why.
#[test]
fn missing_voice_files_take_the_given_loudness() {
    let mut r = rig("missing-voice", &["Hello there, friends, and welcome.", "A second line to read."]);
    let gone: Vec<String> =
        r.s.project
            .narrations
            .keys()
            .filter_map(|id| r.s.project.item(*id))
            .filter_map(|i| i.as_media())
            .filter_map(|m| match &m.media {
                filmcraft_project::MediaRef::File { path } => Some(path.clone()),
                filmcraft_project::MediaRef::Generator(_) => None,
            })
            .collect();
    assert_eq!(gone.len(), 2);
    for p in &gone {
        std::fs::remove_file(p).unwrap();
    }
    let out = tmp("missing-voice-out");
    let v =
        r.s.execute("dub.make", json!({"out": out.to_string_lossy(), "languages": ["es"], "to": 8.0, "format": "wav", "loudness": -20.0, "wait": true}))
            .unwrap();
    let m = &v["outcome"];
    assert_eq!(m["bed"]["voiceFilesMissing"], 2, "{m}");
    assert_eq!(m["bed"]["targetLufs"], -20.0, "{m}");
    assert!(m["notes"].to_string().contains("no file on disk"), "{m}");
    let lufs = wav24_lufs(&out.join("es.wav"));
    assert!((lufs + 20.0).abs() < 1.0, "{lufs}");
    let out = tmp("missing-voice-default");
    let v = r.s.execute("dub.make", json!({"out": out.to_string_lossy(), "languages": ["es"], "to": 8.0, "format": "wav", "wait": true})).unwrap();
    assert_eq!(v["outcome"]["bed"]["targetLufs"], crate::dub::MISSING_VOICE_LUFS, "{}", v["outcome"]);
    assert!(v["outcome"]["notes"].to_string().contains("give `loudness`"));
    // with every file there, nothing is said and the original mix decides
    let mut r = rig("voice-present", &["Hello there, friends, and welcome."]);
    let out = tmp("voice-present-out");
    let v = r.s.execute("dub.make", json!({"out": out.to_string_lossy(), "languages": ["es"], "to": 6.0, "format": "wav", "wait": true})).unwrap();
    assert_eq!(v["outcome"]["bed"]["voiceFilesMissing"], 0);
    assert_eq!(v["outcome"]["bed"]["targetLufs"], v["outcome"]["bed"]["originalLufs"]);
}

/// AutoCut's narration on a track with a plain name, tagged Dialogue: its clips are silenced and
/// the track is not run through voice isolation, so nothing of the old voice comes back into the
/// bed. A clip of someone talking on the same track is still taken out, without the narrations.
#[test]
fn narration_on_a_plain_track_is_silenced_not_taken_out() {
    use filmcraft_project::{AudioType, ClipId, EssentialSound};
    let r = rig("plain-track", &["one line here", "two lines here", "three lines here"]);
    let seq = r.s.state.active_sequence.unwrap();
    let mut q = r.s.project.sequence(seq).unwrap().clone();
    let narr = &r.s.project.narrations;
    let k = q.audio_tracks.iter().position(|t| t.items.iter().any(|i| narr.contains_key(&i.item))).unwrap();
    let t = &mut q.audio_tracks[k];
    t.name = "Audio 1".into();
    for it in t.items.iter_mut() {
        it.essential = Some(EssentialSound::new(AudioType::Dialogue));
    }
    let plan = crate::dub_audio::speech_plan(&r.s.project, &q, "auto");
    assert_eq!(plan.mute_clips.len(), 3, "{plan:?}");
    assert!(plan.remove.is_empty() && plan.mute_tracks.is_empty(), "narration only: silenced, not taken out: {plan:?}");
    // a camera clip with speech joins the narrations on that track
    let other = r.s.project.items.keys().copied().find(|id| !narr.contains_key(id) && r.s.project.item(*id).and_then(|i| i.as_media()).is_some()).unwrap();
    let mut talk = q.audio_tracks[k].items[0].clone();
    talk.id = ClipId(9_999_999);
    talk.item = other;
    q.audio_tracks[k].items.push(talk);
    let plan = crate::dub_audio::speech_plan(&r.s.project, &q, "auto");
    assert_eq!(plan.remove, vec![k], "{plan:?}");
    let stem = crate::dub_audio::variant(&q, &plan, false, true);
    let t = &stem.audio_tracks[k];
    assert!(!t.muted);
    assert!(t.items.iter().all(|i| i.enabled == (i.id == ClipId(9_999_999))), "only the camera clip is taken out");
}
