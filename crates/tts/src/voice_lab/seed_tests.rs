//! The seed check on small synthetic signals: a speech-like recording, and the same recording
//! made bad the ways a phone recording goes bad.

use super::*;
use filmcraft_audio_dsp::biquad::{Biquad, Coeffs, FilterType};

const RATE: u32 = 32_000;

struct Rng(u64);

impl Rng {
    /// 0…1.
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f64) / f64::from(1u32 << 31)
    }

    /// −1…1.
    fn noise(&mut self) -> f64 {
        2.0 * self.next() - 1.0
    }
}

/// Speech-like sound: sentences of syllables (a buzz of harmonics under a rounded envelope, each
/// syllable its own loudness and pitch, a hiss between some), a pause after each sentence, and a
/// faint room noise under all of it.
fn speech(seconds: f64, pause: f64, seed: u64) -> Vec<f32> {
    let mut r = Rng(seed);
    let n = (seconds * f64::from(RATE)) as usize;
    let mut x = vec![0f32; n];
    let dt = 1.0 / f64::from(RATE);
    let mut t = 0.3;
    while t < seconds - 0.5 {
        let sentence_end = (t + 1.6 + 0.8 * r.next()).min(seconds - 0.3);
        while t + 0.2 < sentence_end {
            let (len, amp, f0) = (0.13 + 0.05 * r.next(), 0.25 + 0.45 * r.next(), 105.0 + 40.0 * r.next());
            let hiss = r.next() < 0.4;
            let (first, count) = ((t * f64::from(RATE)) as usize, (len * f64::from(RATE)) as usize);
            for k in 0..count {
                let u = k as f64 / count as f64;
                let env = (std::f64::consts::PI * u).sin().powi(2);
                let tt = k as f64 * dt;
                let mut v = 0.0;
                for h in 1..=60 {
                    let hz = f0 * f64::from(h);
                    if hz > 0.45 * f64::from(RATE) {
                        break;
                    }
                    // a voice: strong to 3 kHz, falling above
                    let g = 1.0 / f64::from(h) / (1.0 + (hz / 3500.0).powi(2));
                    v += g * (std::f64::consts::TAU * hz * tt + f64::from(h)).sin();
                }
                let s = amp * env * (0.6 * v + if hiss { 0.08 * r.noise() } else { 0.02 * r.noise() });
                if let Some(o) = x.get_mut(first + k) {
                    *o = s as f32;
                }
            }
            t += len + 0.02;
        }
        t = sentence_end + pause;
    }
    // a quiet room
    for v in x.iter_mut() {
        *v += (0.0004 * r.noise()) as f32;
    }
    x
}

fn clean() -> Vec<f32> {
    speech(24.0, 0.7, 7)
}

fn rms_db(x: &[f32]) -> f64 {
    10.0 * (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len().max(1) as f64 + 1e-12).log10()
}

fn check(x: &[f32]) -> (Signal, Verdict) {
    let l = Limits::DEFAULT;
    let s = measure(x, RATE, &l).unwrap();
    let v = judge(&s, None, None, None, &l);
    (s, v)
}

fn finding<'a>(v: &'a Verdict, id: &str) -> Option<&'a Finding> {
    v.findings.iter().find(|f| f.id == id)
}

fn ids(v: &Verdict) -> Vec<&'static str> {
    v.findings.iter().map(|f| f.id).collect()
}

#[test]
fn a_clean_recording_is_a_go_with_nothing_to_fix() {
    let (s, v) = check(&clean());
    assert!(v.go && v.findings.is_empty(), "{:?}\n{s:?}", v.findings);
    assert!(s.snr_db > 35.0 && s.bandwidth_hz > 11_000.0 && s.clip_pileup < 0.5, "{s:?}");
    assert!(s.hum.is_none() && s.silent_share < 0.05, "{s:?}");
    assert!(s.decay_s.is_none_or(|t| t < 0.3), "{s:?}");
    assert!(verdict_text(&v).starts_with("GO: "));
}

#[test]
fn a_fan_is_noise_and_the_fix_is_to_turn_it_off() {
    let mut x = clean();
    let mut r = Rng(3);
    // noise 14 dB under the speech level
    let level = 10f64.powf((rms_db(&x) - 8.0) / 20.0) * 3f64.sqrt();
    x.iter_mut().for_each(|v| *v += (level * r.noise()) as f32);
    let (s, v) = check(&x);
    let f = finding(&v, "noise").unwrap_or_else(|| panic!("{:?} {s:?}", ids(&v)));
    assert!(!v.go && f.severity == Severity::Block && f.fix.contains("fan"), "{f:?} {s:?}");
    assert!(finding(&v, "hum").is_none(), "{:?}", ids(&v));
    // a quieter fan is a warning, and still a go
    let mut x = clean();
    let level = 10f64.powf((rms_db(&x) - 22.0) / 20.0) * 3f64.sqrt();
    x.iter_mut().for_each(|v| *v += (level * r.noise()) as f32);
    let (s, v) = check(&x);
    assert!(v.go && finding(&v, "noise").is_some_and(|f| f.severity == Severity::Warn), "{:?} {s:?}", ids(&v));
}

#[test]
fn a_mains_hum_is_named_with_its_own_fix() {
    for mains in [50.0, 60.0] {
        let mut x = clean();
        let a = 10f64.powf((rms_db(&x) - 22.0) / 20.0);
        for (k, v) in x.iter_mut().enumerate() {
            let t = k as f64 / f64::from(RATE);
            let w = std::f64::consts::TAU * mains * t;
            *v += (a * (w.sin() + 0.7 * (2.0 * w).sin() + 0.5 * (3.0 * w).sin())) as f32;
        }
        let (s, v) = check(&x);
        let f = finding(&v, "hum").unwrap_or_else(|| panic!("{:?} {s:?}", ids(&v)));
        assert!(!v.go && f.fix.contains("charger"), "{f:?}");
        assert_eq!(s.hum.map(|h| h.mains_hz), Some(mains), "{s:?}");
        // the hum is the noise: no second finding sends the speaker after a fan
        assert!(finding(&v, "noise").is_none(), "{:?} {s:?}", ids(&v));
    }
}

/// `x` in a room: a direct sound and `taps` reflections dying away over `rt60` seconds.
fn room(x: &[f32], rt60: f64, seed: u64) -> Vec<f32> {
    let mut r = Rng(seed);
    let taps: Vec<(usize, f32)> = (0..500)
        .map(|_| {
            let t = 0.004 + 1.3 * rt60 * r.next();
            let g = 0.09 * 10f64.powf(-3.0 * t / rt60) * if r.next() < 0.5 { -1.0 } else { 1.0 };
            ((t * f64::from(RATE)) as usize, g as f32)
        })
        .collect();
    let mut y = x.to_vec();
    for (d, g) in taps {
        for (o, v) in y.iter_mut().skip(d).zip(x) {
            *o += g * v;
        }
    }
    y
}

#[test]
fn an_echoing_room_is_found_and_a_soft_one_passes() {
    let dry = clean();
    let (s, v) = check(&room(&dry, 0.25, 11));
    assert!(finding(&v, "echo").is_none(), "{:?} {s:?}", ids(&v));
    assert!(s.decay_s.is_some_and(|t| t < 0.5), "{s:?}");
    let (s, v) = check(&room(&dry, 1.3, 11));
    let f = finding(&v, "echo").unwrap_or_else(|| panic!("{:?} {s:?}", ids(&v)));
    assert!(!v.go && f.severity == Severity::Block && f.fix.contains("bedroom"), "{f:?} {s:?}");
    assert!(s.decay_s.is_some_and(|t| t > 0.8 && t < 2.5), "{s:?}");
    // in between: a warning
    let (s, v) = check(&room(&dry, 0.7, 11));
    assert!(s.decay_s.is_some_and(|t| t > 0.45 && t < 1.1), "{s:?}");
    assert!(finding(&v, "echo").is_some(), "{:?} {s:?}", ids(&v));
}

#[test]
fn clipping_is_found_at_any_level() {
    let mut x = clean();
    x.iter_mut().for_each(|v| *v = (*v * 6.0).clamp(-1.0, 1.0));
    let (s, v) = check(&x);
    let f = finding(&v, "clipping").unwrap_or_else(|| panic!("{:?} {s:?}", ids(&v)));
    assert!(!v.go && f.severity == Severity::Block && f.fix.contains("further away"), "{f:?} {s:?}");
    // clipped in the phone, then turned down: still clipped
    x.iter_mut().for_each(|v| *v *= 0.2);
    let (s, v) = check(&x);
    assert!(finding(&v, "clipping").is_some_and(|f| f.severity == Severity::Block), "{:?} {s:?}", ids(&v));
    // loud but whole: nothing
    let mut x = clean();
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
    x.iter_mut().for_each(|v| *v *= 0.99 / peak);
    let (s, v) = check(&x);
    assert!(finding(&v, "clipping").is_none(), "{:?} {s:?}", ids(&v));
}

#[test]
fn a_call_codecs_low_pass_is_narrowband() {
    let mut x = clean();
    let lp = Coeffs::design(FilterType::LowPass, f64::from(RATE), 4000.0, std::f64::consts::FRAC_1_SQRT_2, 0.0);
    for _ in 0..4 {
        let mut st = Biquad::new();
        x.iter_mut().for_each(|v| *v = st.tick(&lp, f64::from(*v)) as f32);
    }
    let (s, v) = check(&x);
    let f = finding(&v, "narrowband").unwrap_or_else(|| panic!("{:?} {s:?}", ids(&v)));
    assert!(!v.go && f.severity == Severity::Block && f.fix.contains("messaging app"), "{f:?} {s:?}");
    assert!(s.bandwidth_hz > 3000.0 && s.bandwidth_hz < 7000.0, "{s:?}");
    // a messaging app's voice note (sampled at 16 kHz: nothing above 8 kHz) is a warning
    let narrow = filmcraft_audio_dsp::resample::resample_sinc(&clean(), RATE, 16_000);
    let (s, v) = check(&filmcraft_audio_dsp::resample::resample_sinc(&narrow, 16_000, RATE));
    assert!(v.go && finding(&v, "narrowband").is_some_and(|f| f.severity == Severity::Warn), "{:?} {s:?}", ids(&v));
}

#[test]
fn gated_pauses_point_at_voice_isolation() {
    let mut x = clean();
    let f = signal::frames(&x, RATE);
    let a = signal::activity(&f);
    for (k, c) in x.chunks_mut(f.len).enumerate() {
        if a.active.get(k) != Some(&true) {
            c.fill(0.0);
        }
    }
    let (s, v) = check(&x);
    let g = finding(&v, "gated").unwrap_or_else(|| panic!("{:?} {s:?}", ids(&v)));
    assert!(v.go && g.severity == Severity::Warn && g.fix.contains("voice isolation"), "{g:?}");
}

#[test]
fn far_from_the_phone_is_quiet() {
    let mut x = clean();
    x.iter_mut().for_each(|v| *v *= 0.02);
    let (s, v) = check(&x);
    let f = finding(&v, "quiet").unwrap_or_else(|| panic!("{:?} {s:?}", ids(&v)));
    assert!(f.fix.contains("closer"), "{f:?}");
    assert!(s.lufs < -40.0 && !v.go, "{s:?}");
    // its pauses are quiet because everything is: no gate
    assert!(finding(&v, "gated").is_none() && s.silent_share < 0.05, "{:?} {s:?}", ids(&v));
}

#[test]
fn speech_without_pauses_is_flagged_when_there_is_no_script() {
    let x = speech(24.0, 0.05, 9);
    let (s, v) = check(&x);
    assert!(s.longest_phrase_s > 13.0, "{s:?}");
    assert!(finding(&v, "unbroken").is_some_and(|f| f.fix.contains("pause")), "{:?}", ids(&v));
}

#[test]
fn hostile_samples_and_rates_are_errors_or_measures_never_a_panic() {
    let l = Limits::DEFAULT;
    assert!(measure(&[], RATE, &l).is_err());
    assert!(measure(&clean(), 0, &l).is_err());
    assert!(measure(&[0.1; 1000], RATE, &l).is_err());
    let mut x = clean();
    for (k, v) in x.iter_mut().enumerate() {
        if k % 97 == 0 {
            *v = if k % 2 == 0 { f32::NAN } else { f32::INFINITY };
        }
    }
    let s = measure(&x, RATE, &l).unwrap();
    assert!(s.lufs.is_finite() && s.snr_db.is_finite() && s.peak_db.is_finite() && s.bandwidth_hz.is_finite(), "{s:?}");
    // silence, a constant, full-scale noise, odd rates
    for (x, rate) in [(vec![0f32; 200_000], RATE), (vec![1f32; 200_000], 8000), (vec![-1e30f32; 600_000], 192_000), (vec![1e-30f32; 400_000], 96_000)] {
        let s = measure(&x, rate, &l).unwrap();
        let _ = judge(&s, None, None, None, &l);
    }
    assert_eq!(decay_time(&[0.0; 10], RATE, -80.0, -20.0), (None, 0));
    assert_eq!(clip_pileup(&[]).1, 0);
}

// ---- the script ----

fn utt(start: f64, end: f64, language: &str, heard: &str) -> Utterance {
    Utterance { span: Span::new(start, end), speech_seconds: end - start, language: language.into(), heard: vec![heard.into()] }
}

/// Every sentence of the script as its own utterance (`secs` long, `pause` after it, 1.2 s
/// after a passage), heard exactly; `skip` leaves sentences out.
fn reading(script: &Script, from: f64, secs: f64, pause: f64, skip: &dyn Fn(&Passage, usize) -> bool) -> Vec<Utterance> {
    let mut t = from;
    let mut out = Vec::new();
    for p in &script.passages {
        for (k, s) in p.sentences.iter().enumerate() {
            if skip(p, k) {
                continue;
            }
            out.push(utt(t, t + secs, &p.language, s));
            t += secs + pause;
        }
        t += 1.2 - pause;
    }
    out
}

#[test]
fn the_builtin_script_has_every_delivery_in_both_languages() {
    let s = Script::builtin().unwrap();
    for language in ["en", "ml"] {
        for delivery in ["warm", "curious", "amazed", "excited", "explaining", "calm", "plain"] {
            assert!(s.passages.iter().any(|p| p.language == language && p.delivery == delivery), "no [{language} {delivery}]");
        }
    }
    // ids are unique, Malayalam passages are Malayalam, English ones English
    let mut ids: Vec<&str> = s.passages.iter().map(|p| p.id.as_str()).collect();
    ids.sort_unstable();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n);
    for p in &s.passages {
        assert_eq!(crate::malayalam::detect(&p.text()), p.language == "ml", "{}", p.id);
        assert!((2..=5).contains(&p.sentences.len()), "{}: {} sentences", p.id, p.sentences.len());
        if p.language == "ml" {
            // 6–12 s at the speaker's 3.5–4.7 syllables a second
            let syllables = crate::malayalam::syllables(&p.text());
            assert!((26..=46).contains(&syllables), "{}: {syllables} syllables", p.id);
            // no Latin letters, no digits: the voice reads Malayalam script
            assert!(!p.text().chars().any(|c| c.is_ascii_alphanumeric()), "{}", p.id);
        }
    }
    // the deliveries that become voice styles
    assert_eq!(style_of("explaining"), Some("conversational"));
    assert_eq!(style_of("amazed"), Some("amazed"));
    assert_eq!((style_of("plain"), style_of("shouting")), (None, None));
    // the sounds and words the voice loses are in it
    let ml: String = s.passages.iter().filter(|p| p.language == "ml").map(Passage::text).collect();
    for w in ["പി ഇ ടി ജി", "എ ഐ", "ഫോർ കെ", "ട്വന്റി ട്വന്റി വൺ", "ജൈടെക്സ", "എനിക്യൂബിക്ക", "സബ്സ്ക്രൈബ്", "ഫേംവെയർ", "ഴ", "ഞ്ഞ", "ങ്ങ", "ൾ", "ൽ", "ൻ", "ർ", "ൺ"]
    {
        assert!(ml.contains(w), "the Malayalam script lacks {w}");
    }
}

#[test]
fn the_recording_guide_shows_the_builtin_script_word_for_word() {
    let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/voice-recording.md")).unwrap();
    let flat: String = doc.replace("\n> ", " ").replace('\n', " ");
    for p in Script::builtin().unwrap().passages {
        for s in &p.sentences {
            assert!(flat.contains(s.as_str()), "docs/voice-recording.md lacks [{}] {s}", p.id);
        }
    }
}

#[test]
fn script_files_that_are_wrong_say_why() {
    for (text, why) in [
        ("", "no passages"),
        ("just words.", "before the first passage"),
        ("[ml]\nവാക്ക്.", "passage header"),
        ("[fr warm]\nBonjour.", "language"),
        ("[ml Warm!]\nവാക്ക്.", "delivery"),
        ("[ml warm]\n# nothing\n[en calm]\nHello.", "no words"),
        ("[ml warm\nവാക്ക്.", "passage header"),
    ] {
        let e = parse_script(text).unwrap_err().to_string();
        assert!(e.contains(why), "{text:?}: {e}");
    }
    let long = format!("[en warm]\n{}", "Word. ".repeat(60));
    assert!(parse_script(&long).is_err());
    let many: String = (0..300).map(|_| "[en warm]\nHello there.\n").collect();
    assert!(parse_script(&many).is_err());
    let s = parse_script("# note\n[en warm]\nHello there. How are you?\n\n[en warm]\nFine.\n").unwrap();
    assert_eq!(s.passages.iter().map(|p| (p.id.as_str(), p.sentences.len())).collect::<Vec<_>>(), [("en-warm", 2), ("en-warm-2", 1)]);
}

#[test]
fn a_whole_reading_is_read_and_every_sentence_knows_its_stretch() {
    let l = Limits::DEFAULT;
    let script = Script::builtin().unwrap();
    let u = reading(&script, 1.0, 2.5, 0.7, &|_, _| false);
    let found = read_passages(&script, &u, &l);
    assert_eq!(found.len(), script.passages.len());
    assert!(found.iter().all(|r| r.clean && r.take == 1 && r.error == 0.0), "{found:?}");
    let sr = script_read(&script, &found, &l);
    assert_eq!((sr.read, sr.missing.len(), sr.stumbled.len()), (script.sentences(), 0, 0));
    assert_eq!(sr.pauses_missing, 0);
    assert!(sr.pause_median_s.is_some_and(|p| (p - 0.7).abs() < 1e-6), "{sr:?}");
    let v = judge(&Signal { lufs: -20.0, snr_db: 40.0, bandwidth_hz: 16_000.0, ..Default::default() }, Some(&Languages::of(&u)), Some(&sr), Some(0.6), &l);
    assert!(v.go && v.findings.is_empty(), "{:?}", v.findings);
    // a passage's stretch gives its exact words
    let warm = found.iter().find(|r| r.id == "ml-warm").unwrap();
    assert_eq!(script_words(warm.span, &found, &l).as_deref(), Some(script.passages[warm.passage].text().as_str()));
    // … two sentences of it too, and a stretch that cuts through a sentence has none
    let two = Span::new(warm.sentences[0].span.unwrap().start, warm.sentences[1].span.unwrap().end);
    assert_eq!(script_words(two, &found, &l), Some(script.passages[warm.passage].sentences[..2].join(" ")));
    assert_eq!(script_words(Span::new(two.start, two.end - 1.2), &found, &l), None);
    assert_eq!(script_words(Span::new(5000.0, 5010.0), &found, &l), None);
}

#[test]
fn a_sentence_left_out_is_named() {
    let l = Limits::DEFAULT;
    let script = Script::builtin().unwrap();
    // the second sentence of the amazed Malayalam passage, and a whole English passage
    let u = reading(&script, 0.0, 2.5, 0.7, &|p, k| (p.id == "ml-amazed" && k == 1) || p.id == "en-curious");
    let found = read_passages(&script, &u, &l);
    let sr = script_read(&script, &found, &l);
    let amazed = &script.passages.iter().find(|p| p.id == "ml-amazed").unwrap().sentences[1];
    assert!(sr.missing.contains(&("ml-amazed".to_string(), amazed.clone())), "{:?}", sr.missing);
    assert_eq!(sr.missing.iter().filter(|(id, _)| id == "en-curious").count(), 4, "{:?}", sr.missing);
    assert_eq!(sr.missing.len(), 5);
    assert!(!found.iter().find(|r| r.id == "ml-amazed").unwrap().clean);
    let v = judge(&Signal { lufs: -20.0, snr_db: 40.0, bandwidth_hz: 16_000.0, ..Default::default() }, None, Some(&sr), None, &l);
    let f = finding(&v, "missing").unwrap();
    assert!(v.go && f.what.contains(amazed.as_str()) && f.fix.contains("read these sentences"), "{f:?}");
    // most of the script missing: a no-go
    let u = reading(&script, 0.0, 2.5, 0.7, &|p, _| p.language == "ml");
    let sr = script_read(&script, &read_passages(&script, &u, &l), &l);
    let lang = Languages::of(&u);
    let v = judge(&Signal { lufs: -20.0, snr_db: 40.0, bandwidth_hz: 16_000.0, ..Default::default() }, Some(&lang), Some(&sr), None, &l);
    assert!(!v.go && finding(&v, "missing").is_some_and(|f| f.severity == Severity::Block), "{:?}", ids(&v));
    assert!(finding(&v, "malayalam-short").is_some_and(|f| f.severity == Severity::Block), "{:?}", ids(&v));
    assert!(finding(&v, "english-short").is_none(), "{lang:?}");
}

#[test]
fn a_stumble_is_named_and_its_passage_is_no_reference() {
    let l = Limits::DEFAULT;
    let script = parse_script("[ml warm]\nഇന്ന് നമ്മൾ ഒരു അടിപൊളി റോബോട്ട് എക്സ്പോയിലേക്കാണ് പോകുന്നത്. ഇവിടെ ഒരുപാട് റോബോട്ടുകൾ ഉണ്ട്.").unwrap();
    // the first sentence started, dropped, and said again with other words in between
    let u = vec![
        utt(0.0, 2.0, "ml", "ഇന്ന് നമ്മൾ ഒരു അടിപൊളി"),
        utt(2.6, 6.0, "ml", "അല്ല ക്ഷമിക്കണം വീണ്ടും പറയാം ഇന്ന് നമ്മൾ ഒരു മോശം കാര്യത്തിലേക്കാണ് പോകുന്നത്"),
        utt(6.7, 9.0, "ml", "ഇവിടെ ഒരുപാട് റോബോട്ടുകൾ ഉണ്ട്"),
    ];
    let found = read_passages(&script, &u, &l);
    let sr = script_read(&script, &found, &l);
    assert_eq!((sr.read, sr.stumbled.len(), sr.missing.len()), (1, 1, 0), "{found:?}");
    assert!(!found[0].clean && reference_of(&found[0], &Target::Indicf5.bounds()).is_none());
    let v = judge(&Signal { lufs: -20.0, snr_db: 40.0, bandwidth_hz: 16_000.0, ..Default::default() }, None, Some(&sr), None, &l);
    assert!(v.go && finding(&v, "stumbled").is_some_and(|f| f.fix.contains("say the whole passage again")), "{:?}", ids(&v));
    // a speech model's own slips (a letter here and there) are not stumbles
    let u = vec![utt(0.0, 4.0, "ml", "ഇന്ന് നമ്മൾ ഒരു അടിപ്പൊളി റോബോട് എക്സ്പോയിലേക്കാണ് പോകുന്നത്"), utt(4.7, 7.0, "ml", "ഇവിടെ ഒരുപാട് റോബോട്ടുകൾ ഉണ്ട്")];
    let found = read_passages(&script, &u, &l);
    assert!(found[0].clean && found[0].error > 0.0, "{found:?}");
    // … and the better of two models' hearings counts
    let mut two = u.clone();
    two[0].heard = vec!["എന്തോ പറഞ്ഞു".into(), script.passages[0].sentences[0].clone()];
    two[1].heard = vec!["വേറെ എന്തോ".into(), script.passages[0].sentences[1].clone()];
    let found = read_passages(&script, &two, &l);
    assert!(found[0].clean && found[0].model == 1 && found[0].error == 0.0, "{found:?}");
}

#[test]
fn a_missing_sentence_does_not_stretch_its_passage_over_the_next() {
    let l = Limits::DEFAULT;
    let script = parse_script(
        "[ml curious]\nഇതിന്റെ ഉള്ളിൽ എന്തായിരിക്കും? ഇത് എങ്ങനെയാണ് ഇത്ര സ്പീഡിൽ വർക്ക് ചെയ്യുന്നത്? നമുക്ക് ഒന്ന് തുറന്ന് നോക്കിയാലോ?\n[ml amazed]\nഞാൻ ശരിക്കും ഞെട്ടിപ്പോയി. ഇത്രയും ചെറിയ മെഷീൻ ഇങ്ങനെയൊക്കെ ചെയ്യുമെന്ന് വിശ്വസിക്കാൻ പറ്റുന്നില്ല!",
    )
    .unwrap();
    // the third curious sentence was not heard; the amazed passage follows
    let u = vec![
        utt(0.0, 1.0, "ml", "ഇതിന്റെ ഉള്ളിൽ എന്തായിരിക്കും"),
        utt(1.7, 4.2, "ml", "ഇത് എങ്ങനെയാണ് ഇത്ര സ്പീഡിൽ വർക്ക് ചെയ്യുന്നത്"),
        utt(4.9, 6.3, "ml", "അങ്ങനെ വേറെ എന്തോ"),
        utt(8.0, 9.0, "ml", "ഞാൻ ശരിക്കും ഞെട്ടിപ്പോയി"),
        utt(9.7, 13.6, "ml", "ഇത്രയും ചെറിയ മെഷീൻ ഇങ്ങനെയൊക്കെ ചെയ്യുമെന്ന് വിശ്വസിക്കാൻ പറ്റുന്നില്ല"),
    ];
    let found = read_passages(&script, &u, &l);
    let curious = found.iter().find(|r| r.id == "ml-curious").unwrap();
    assert_eq!(curious.sentences.iter().map(|s| s.status).collect::<Vec<_>>(), [Status::Read, Status::Read, Status::Missing]);
    assert_eq!((curious.span, curious.sentences[2].span, curious.clean), (Span::new(0.0, 4.2), None, false));
    let amazed = found.iter().find(|r| r.id == "ml-amazed").unwrap();
    assert_eq!((amazed.span, amazed.clean), (Span::new(8.0, 13.6), true));
}

#[test]
fn sentences_run_together_have_no_pause_and_two_takes_are_two_readings() {
    let l = Limits::DEFAULT;
    let script = Script::builtin().unwrap();
    // every passage in one breath: one utterance a passage
    let mut t = 0.0;
    let mut u = Vec::new();
    for p in &script.passages {
        u.push(utt(t, t + 9.0, &p.language, &p.text()));
        t += 10.2;
    }
    let found = read_passages(&script, &u, &l);
    let sr = script_read(&script, &found, &l);
    assert_eq!(sr.read, script.sentences());
    assert!(sr.pauses_missing * 2 > sr.pauses, "{sr:?}");
    let v = judge(&Signal { lufs: -20.0, snr_db: 40.0, bandwidth_hz: 16_000.0, ..Default::default() }, None, Some(&sr), None, &l);
    assert!(finding(&v, "pauses").is_some_and(|f| f.fix.contains("half a second")), "{:?}", ids(&v));
    // read twice: two takes of every passage, in time order
    let mut twice = reading(&script, 0.0, 2.5, 0.7, &|_, _| false);
    let end = twice.last().unwrap().span.end;
    twice.extend(reading(&script, end + 3.0, 2.5, 0.7, &|_, _| false));
    let found = read_passages(&script, &twice, &l);
    assert_eq!(found.len(), 2 * script.passages.len());
    for pair in found.chunks(2) {
        assert_eq!((pair[0].passage, pair[0].take, pair[1].take), (pair[1].passage, 1, 2));
        assert!(pair[0].span.end < pair[1].span.start && pair[0].clean && pair[1].clean, "{pair:?}");
    }
}

#[test]
fn a_reading_too_long_for_a_reference_is_cut_at_a_sentence_pause() {
    let l = Limits::DEFAULT;
    let b = Target::Indicf5.bounds();
    let script = parse_script("[ml calm]\nഅപ്പോൾ ഇന്നത്തേക്ക് ഇത്രയേ ഉള്ളൂ. കണ്ടതിന് താങ്ക്സ്. അടുത്ത വീഡിയോയിൽ വീണ്ടും കാണാം.").unwrap();
    let p = &script.passages[0];
    // 4 s a sentence: 13.4 s in all, over the 12 s a reference may be
    let u: Vec<Utterance> = p.sentences.iter().enumerate().map(|(k, s)| utt(k as f64 * 4.7, k as f64 * 4.7 + 4.0, "ml", s)).collect();
    let found = read_passages(&script, &u, &l);
    let (span, words) = reference_of(&found[0], &b).unwrap();
    assert_eq!((span, words), (Span::new(0.0, 8.7), p.sentences[..2].join(" ")));
    // fits whole
    let u: Vec<Utterance> = p.sentences.iter().enumerate().map(|(k, s)| utt(k as f64 * 3.0, k as f64 * 3.0 + 2.5, "ml", s)).collect();
    let found = read_passages(&script, &u, &l);
    assert_eq!(reference_of(&found[0], &b), Some((Span::new(0.0, 8.5), p.text())));
    // too short, and one breath too long: nothing
    let u: Vec<Utterance> = p.sentences.iter().enumerate().map(|(k, s)| utt(k as f64, k as f64 + 0.8, "ml", s)).collect();
    assert_eq!(reference_of(&read_passages(&script, &u, &l)[0], &b), None);
    let u = vec![utt(0.0, 14.0, "ml", &p.text())];
    assert_eq!(reference_of(&read_passages(&script, &u, &l)[0], &b), None);
}

#[test]
fn languages_are_smoothed_and_counted() {
    assert_eq!((language_of("en"), language_of("ta"), language_of("ml"), language_of("fr"), language_of("")), ("en", "ml", "ml", "other", "other"));
    let mut u = vec![utt(0.0, 5.0, "ml", ""), utt(5.5, 6.3, "en", ""), utt(7.0, 12.0, "ml", ""), utt(13.0, 13.5, "other", ""), utt(14.0, 20.0, "en", "")];
    smooth_languages(&mut u);
    assert_eq!(u.iter().map(|x| x.language.as_str()).collect::<Vec<_>>(), ["ml", "ml", "ml", "ml", "en"]);
    let lang = Languages::of(&u);
    assert!((lang.malayalam_s - 11.3).abs() < 1e-9 && (lang.english_s - 6.0).abs() < 1e-9 && lang.other_s == 0.0, "{lang:?}");
    // Malayalam a model called Turkish, Arabic and Japanese (the seed's first Malayalam words
    // after its English, and a run of short sentences) is Malayalam; a short word between
    // English sentences is English; speech with no neighbour to go by stays unknown
    let mut u = vec![
        utt(0.0, 3.0, "en", ""),
        utt(4.0, 4.8, "other", ""),
        utt(5.0, 8.0, "en", ""),
        utt(11.0, 13.2, "other", ""),
        utt(14.0, 16.0, "ml", ""),
        utt(17.0, 18.4, "other", ""),
        utt(19.0, 19.5, "other", ""),
        utt(20.0, 21.0, "ml", ""),
    ];
    smooth_languages(&mut u);
    assert_eq!(u.iter().map(|x| x.language.as_str()).collect::<Vec<_>>(), ["en", "en", "en", "ml", "ml", "ml", "ml", "ml"]);
    let mut alone = vec![utt(0.0, 5.0, "other", "")];
    smooth_languages(&mut alone);
    assert_eq!(alone[0].language, "other");
    // no speech in a language is 0 s, not −0
    assert!(language_seconds(&[], "ml").is_sign_positive() && format!("{:.0}", Languages::of(&alone).malayalam_s) == "0");
    // phrases join into utterances across short silences only, and never past the longest
    let phrases = [Span::new(0.0, 1.0), Span::new(1.2, 2.0), Span::new(2.6, 3.0), Span::new(3.1, 9.0)];
    assert_eq!(utterances(&phrases, 0.4, 20.0), [Span::new(0.0, 2.0), Span::new(2.6, 9.0)]);
    assert_eq!(utterances(&phrases, 0.4, 5.0), [Span::new(0.0, 2.0), Span::new(2.6, 3.0), Span::new(3.1, 9.0)]);
}

#[test]
fn another_speaker_is_a_no_go_and_a_new_room_is_not() {
    let l = Limits::DEFAULT;
    let sig = Signal { lufs: -20.0, snr_db: 40.0, bandwidth_hz: 16_000.0, ..Default::default() };
    let v = judge(&sig, None, None, Some(0.1), &l);
    assert!(!v.go && finding(&v, "speaker").is_some_and(|f| f.fix.contains("consent")), "{:?}", ids(&v));
    assert!(judge(&sig, None, None, Some(0.3), &l).go);
    assert!(judge(&sig, None, None, Some(0.5), &l).findings.is_empty());
    assert!(verdict_text(&v).starts_with("NO-GO"));
}

#[test]
fn hostile_utterances_never_panic() {
    let l = Limits::DEFAULT;
    let script = Script::builtin().unwrap();
    let long = "അ".repeat(40_000);
    let cases: Vec<Vec<Utterance>> = vec![
        vec![],
        vec![utt(f64::NAN, f64::INFINITY, "ml", &long), utt(-5.0, -9.0, "en", "")],
        vec![Utterance { span: Span::new(1.0, 0.0), speech_seconds: f64::NAN, language: "ml".into(), heard: vec![] }; 50],
        (0..3000).map(|k| utt(k as f64, k as f64 + 0.5, if k % 2 == 0 { "ml" } else { "en" }, "ഇത് hello")).collect(),
    ];
    for u in cases {
        let found = read_passages(&script, &u, &l);
        let sr = script_read(&script, &found, &l);
        let _ = judge(&Signal::default(), Some(&Languages::of(&u)), Some(&sr), Some(f64::NAN), &l);
        let _ = script_words(Span::new(f64::NAN, 3.0), &found, &l);
        for r in &found {
            let _ = reference_of(r, &Target::Indicf5.bounds());
        }
    }
}
