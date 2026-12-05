//! Dubbing: a cloned voice reading one line of a video's voice-over in another language.
//!
//! The engine's dub packs (`dub.*`, `filmcraft_engine::dub`) translate a finished video's lines
//! into the languages its subtitles are published in and have the user's own cloned voice read
//! each one, timed to the picture. This module is the reading: which engine speaks a language,
//! the text each takes, and a [`Speaker`] that reads one line at a time with a given seed (so a
//! line can be read again alone, with the next seed, when a check rejects it).
//!
//! | engine | languages | how it clones |
//! |---|---|---|
//! | VoxCPM2 ([`Engine::VoxCpm`]) | ar, da, de, el, en, es, fi, fr, he, hi, id, it, ja, km, ko, lo, ms, my, nl, no, pl, pt, ru, sv, sw, th, tl, tr, vi, zh (its model card's 30) | the voice's sample as an isolated reference, or the sample and its words (continuation); English, or the voice's Malayalam reference clip ([`VoxPrompt`]) |
//! | IndicF5 ([`Engine::IndicF5`]) | as, bn, gu, hi, kn, ml, mr, or, pa, ta, te | after the voice's Malayalam reference clip and its words, as Malayalam narration |
//!
//! Neither engine documents cloning across languages (an English or Malayalam speaker reading
//! Spanish); the engine measures it (speaker similarity and what a recogniser hears) and the
//! dub pack reports it per language.
//!
//! **Text.** A line is cleaned ([`clean`]: one line, no quotes or brackets, dashes as commas,
//! whitespace collapsed), English goes through VoxCPM's English front end (numbers, years and
//! symbols spelled), every other language is read as written (the translation spells numbers
//! in words), and a line longer than one generation holds is split at sentence ends, then
//! clause marks, then spaces, else between characters (scripts written without spaces:
//! Chinese, Japanese, Thai, Lao, Khmer, Burmese) and read part by part with a short pause.
//!
//! Model weights are the ones narration already uses (`voxcpm-2`, `indicf5` under the data
//! directory's `models`); nothing is downloaded here. The VoxCPM release is the one narration
//! loads ([`crate::clone::natural_model`]), shared, so a dub and a narration never hold two.

use serde::Serialize;

#[cfg(feature = "voxcpm")]
use crate::TtsError;

/// Longest line read, characters (a line is one subtitle or narration sentence group).
pub const MAX_LINE_CHARS: usize = 2_000;
/// Silence between the parts of a line split for the model, milliseconds.
pub const PART_GAP_MS: u32 = 150;
/// The longest part VoxCPM reads in one generation, characters (as narration's utterances).
pub const VOXCPM_PART_CHARS: usize = 240;

/// Which model reads a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Engine {
    /// VoxCPM2 (OpenBMB, Apache-2.0).
    VoxCpm,
    /// IndicF5 (AI4Bharat, MIT).
    IndicF5,
}

impl Engine {
    pub const ALL: [Engine; 2] = [Engine::VoxCpm, Engine::IndicF5];

    pub fn id(self) -> &'static str {
        match self {
            Engine::VoxCpm => "voxcpm",
            Engine::IndicF5 => "indicf5",
        }
    }

    pub fn from_id(s: &str) -> Option<Engine> {
        Engine::ALL.into_iter().find(|e| e.id().eq_ignore_ascii_case(s.trim()))
    }

    /// The model's name as reports give it.
    pub fn name(self) -> &'static str {
        match self {
            Engine::VoxCpm => "VoxCPM2",
            Engine::IndicF5 => "IndicF5",
        }
    }

    /// The languages (ISO 639-1; Filipino as `tl`) the model's card lists, and for IndicF5
    /// Nepali (`ne`, Devanagari like Hindi): not on its card, but a cloned voice read it
    /// recognisably (character error 0.26 on four lines, 2026-12-05; the recogniser writes
    /// Hindi spellings, so the number is an upper bound).
    pub fn languages(self) -> &'static [&'static str] {
        match self {
            Engine::VoxCpm => &[
                "ar", "my", "zh", "da", "nl", "en", "fi", "fr", "de", "el", "he", "hi", "id", "it", "ja", "km", "ko", "lo", "ms", "no", "pl", "pt", "ru", "es",
                "sw", "sv", "tl", "th", "tr", "vi",
            ],
            Engine::IndicF5 => &["as", "bn", "gu", "hi", "kn", "ml", "mr", "ne", "or", "pa", "ta", "te"],
        }
    }

    /// The model speaks `language` (ISO 639-1; `fil` is read as `tl`).
    pub fn speaks(self, language: &str) -> bool {
        let l = model_code(language);
        self.languages().contains(&l.as_str())
    }
}

/// The code a model card uses for `language`: lower case, the region dropped, Filipino as
/// Tagalog (`fil` → `tl`), Norwegian Bokmål as `no`.
pub fn model_code(language: &str) -> String {
    let base = language.trim().split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    match base.as_str() {
        "fil" => "tl".into(),
        "nb" | "nn" => "no".into(),
        "iw" => "he".into(),
        _ => base,
    }
}

/// The engines that speak `language`, the better first where both do (measured per voice by the
/// engine: the dub pack picks between them).
pub fn engines_for(language: &str) -> Vec<Engine> {
    let mut v: Vec<Engine> = Vec::new();
    // Indian languages: IndicF5 was trained on them; VoxCPM2 lists only Hindi
    if Engine::IndicF5.speaks(language) {
        v.push(Engine::IndicF5);
    }
    if Engine::VoxCpm.speaks(language) {
        v.push(Engine::VoxCpm);
    }
    v
}

/// Scripts written without spaces between words: a long line is split between characters.
pub fn without_spaces(c: char) -> bool {
    let cp = c as u32;
    matches!(cp,
        0x3040..=0x30FF   // hiragana, katakana
        | 0x3400..=0x4DBF // CJK extension A
        | 0x4E00..=0x9FFF // CJK unified
        | 0xF900..=0xFAFF // CJK compatibility
        | 0x0E00..=0x0EFF // Thai, Lao
        | 0x1780..=0x17FF // Khmer
        | 0x1000..=0x109F // Myanmar
    )
}

/// Sentence ends across scripts (Latin, CJK full-width, Devanagari danda, Arabic, Urdu).
pub const SENTENCE_ENDS: &[char] = &['.', '!', '?', '。', '！', '？', '।', '॥', '؟', '۔', '…'];
/// Clause marks a long sentence is split at.
pub const CLAUSE_MARKS: &[char] = &[',', ';', ':', '、', '，', '；', '：', '،', '؛'];

/// `text` as one clean line: control characters and line breaks as spaces, quotes and brackets
/// dropped, dashes as commas, whitespace collapsed, at most [`MAX_LINE_CHARS`] characters.
pub fn clean(text: &str) -> String {
    let mapped: String = text
        .chars()
        .take(MAX_LINE_CHARS.saturating_mul(2))
        .filter_map(|c| match c {
            c if c.is_control() => Some(' '),
            '"' | '“' | '”' | '„' | '«' | '»' | '「' | '」' | '『' | '』' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '*' | '_' | '#' | '`' | '|' => {
                Some(' ')
            }
            '‘' | '’' => Some('\''),
            '—' | '–' | '―' => Some(','),
            '\u{200B}' | '\u{FEFF}' => None,
            c => Some(c),
        })
        .collect();
    let joined = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
    // a comma at the start or after another mark is no pause
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if c == ',' {
            let last = out.trim_end().chars().last();
            if last.is_none_or(|l| CLAUSE_MARKS.contains(&l) || SENTENCE_ENDS.contains(&l)) {
                continue;
            }
        }
        out.push(c);
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ").replace(" ,", ",");
    let out = out.trim_matches(|c: char| c == ',' || c.is_whitespace());
    out.chars().take(MAX_LINE_CHARS).collect()
}

/// The characters of `text` a listener hears: letters, digits and the marks of letters (no
/// spaces or punctuation). Length budgets and speaking rates count these.
pub fn spoken_chars(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric() || is_mark(*c)).count()
}

/// A combining mark (vowel signs, viramas, Arabic harakat, Thai vowels above and below).
fn is_mark(c: char) -> bool {
    let cp = c as u32;
    // the general combining ranges, and the dependent signs of the Brahmic and Arabic scripts
    // (alphanumeric covers most letters, not their signs)
    matches!(cp, 0x0300..=0x036F | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED)
        || ((0x0900..0x0E00).contains(&cp) && matches!(cp & 0x7F, 0x00..=0x03 | 0x3A..=0x4F | 0x55..=0x57 | 0x62 | 0x63))
        || matches!(cp, 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E)
}

/// `text` (cleaned) in parts of at most `max` characters: whole sentences packed together, a
/// long sentence split at clause marks, then at spaces, else between characters. Never empty
/// parts; at most `MAX_LINE_CHARS` parts.
pub fn parts(text: &str, max: usize) -> Vec<String> {
    let max = max.clamp(8, MAX_LINE_CHARS);
    let text = clean(text);
    if text.is_empty() {
        return Vec::new();
    }
    let sentences = split_after(&text, SENTENCE_ENDS);
    let mut pieces: Vec<String> = Vec::new();
    for s in sentences {
        if s.chars().count() <= max {
            pieces.push(s);
            continue;
        }
        for clause in split_after(&s, CLAUSE_MARKS) {
            if clause.chars().count() <= max {
                pieces.push(clause);
            } else {
                pieces.extend(split_long(&clause, max));
            }
        }
    }
    // pack neighbours into parts of at most `max`
    let mut out: Vec<String> = Vec::new();
    for p in pieces {
        let joined = match out.last() {
            Some(last) if last.chars().count() + 1 + p.chars().count() <= max => Some(format!("{last} {p}")),
            _ => None,
        };
        match joined {
            Some(j) => {
                if let Some(last) = out.last_mut() {
                    *last = j;
                }
            }
            None => out.push(p),
        }
        if out.len() >= MAX_LINE_CHARS {
            break;
        }
    }
    out.retain(|p| p.chars().any(char::is_alphanumeric));
    out
}

/// `s` split after each of `marks` (the mark kept with what it ends), trimmed, empties dropped.
fn split_after(s: &str, marks: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        cur.push(c);
        // a run of marks ends together ("?!", "...")
        if marks.contains(&c) && !chars.peek().is_some_and(|n| marks.contains(n)) {
            // a decimal point or a thousands separator is no end ("3.5", "1,600")
            let digit_before = cur.chars().rev().nth(1).is_some_and(|p| p.is_ascii_digit());
            let digit_after = chars.peek().is_some_and(char::is_ascii_digit);
            if matches!(c, '.' | ',') && digit_before && digit_after {
                continue;
            }
            let t = cur.trim().to_string();
            if !t.is_empty() {
                out.push(t);
            }
            cur.clear();
        }
    }
    let t = cur.trim().to_string();
    if !t.is_empty() {
        out.push(t);
    }
    out
}

/// A clause longer than `max`: between words, else between characters.
fn split_long(s: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let wlen = word.chars().count();
        if wlen > max {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            let chars: Vec<char> = word.chars().collect();
            out.extend(chars.chunks(max).map(|c| c.iter().collect::<String>()));
            continue;
        }
        if !cur.is_empty() && cur.chars().count() + 1 + wlen > max {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `x` without leading and trailing silence (below −50 dB from its peak), 40 ms kept.
pub fn trim_silence(x: &[f32], rate: u32) -> &[f32] {
    let peak = x.iter().fold(0f32, |m, v| if v.is_finite() { m.max(v.abs()) } else { m });
    if peak <= 0.0 {
        return &[];
    }
    let th = peak * 0.003;
    let margin = (rate / 25) as usize;
    let first = x.iter().position(|v| v.abs() > th).unwrap_or(0);
    let last = x.iter().rposition(|v| v.abs() > th).map_or(x.len(), |p| p + 1);
    x.get(first.saturating_sub(margin)..last.saturating_add(margin).min(x.len())).unwrap_or(x)
}

/// What VoxCPM speaks after (the dub pack's `voxPrompt`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum VoxPrompt {
    /// The voice's sample as its profile builds it (its mode: reference-only or continuation).
    Profile,
    /// The voice's sample alone: VoxCPM2's isolated reference.
    Reference,
    /// The voice's sample and these words (what it says): the model continues the speaker.
    Continuation(String),
    /// The voice's Malayalam reference clip (IndicF5's) alone.
    MalayalamReference,
    /// The voice's Malayalam reference clip and its words.
    MalayalamContinuation,
}

impl VoxPrompt {
    /// How reports name it.
    pub fn id(&self) -> &'static str {
        match self {
            VoxPrompt::Profile => "profile",
            VoxPrompt::Reference => "reference",
            VoxPrompt::Continuation(_) => "continuation",
            VoxPrompt::MalayalamReference => "malayalamReference",
            VoxPrompt::MalayalamContinuation => "malayalamContinuation",
        }
    }
}

#[cfg(feature = "voxcpm")]
pub use speaker::{Speaker, unknown_characters};

#[cfg(feature = "voxcpm")]
mod speaker {
    use std::path::Path;
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};

    use super::*;
    use crate::clone;
    use crate::voxcpm::{Prompt, Settings, VoxCpm};

    /// Prompts kept built (encoding a sample takes seconds).
    const PROMPTS: usize = 6;

    enum Inner {
        Vox {
            model: Arc<VoxCpm>,
            prompt: Arc<Prompt>,
            settings: Settings,
        },
        #[cfg(feature = "indicf5")]
        F5(Box<clone::MalayalamVoice>),
    }

    /// A cloned voice ready to read lines in other languages with one engine.
    pub struct Speaker {
        inner: Inner,
        engine: Engine,
        voice: String,
        prompt: String,
    }

    impl Speaker {
        /// The cloned voice `voice` (`clone:<name>`, a natural clone) reading through `engine`;
        /// `vox` says what VoxCPM speaks after (ignored by IndicF5, which reads after the
        /// voice's Malayalam reference). Loads the model (shared with narration) when it is not
        /// loaded yet.
        pub fn load(models_dir: &Path, voice: &str, engine: Engine, vox: &VoxPrompt) -> Result<Speaker, TtsError> {
            if !voice.starts_with(crate::CLONE_PREFIX) {
                return Err(TtsError::Invalid(format!("`{voice}` is not a cloned voice (`clone:<name>`)")));
            }
            match engine {
                Engine::VoxCpm => vox_speaker(models_dir, voice, vox),
                Engine::IndicF5 => {
                    #[cfg(feature = "indicf5")]
                    {
                        let v = clone::malayalam_voice(voice, models_dir, clone::Reading::default())?;
                        Ok(Speaker { inner: Inner::F5(Box::new(v)), engine, voice: voice.to_string(), prompt: "malayalamReference".into() })
                    }
                    #[cfg(not(feature = "indicf5"))]
                    {
                        Err(TtsError::Unavailable)
                    }
                }
            }
        }

        pub fn engine(&self) -> Engine {
            self.engine
        }

        /// The voice and what it speaks after, as reports name them.
        pub fn describe(&self) -> String {
            format!("{} via {} ({})", self.voice, self.engine.name(), self.prompt)
        }

        /// The rate of what [`Speaker::speak`] returns.
        pub fn rate(&self) -> u32 {
            match &self.inner {
                Inner::Vox { model, .. } => model.output_rate(),
                #[cfg(feature = "indicf5")]
                Inner::F5(_) => crate::f5::RATE,
            }
        }

        /// The longest part read in one generation, characters.
        pub fn max_chars(&self) -> usize {
            match &self.inner {
                Inner::Vox { .. } => VOXCPM_PART_CHARS,
                #[cfg(feature = "indicf5")]
                Inner::F5(v) => v.max_chars(),
            }
        }

        /// Read `text` (one line in `language`, ISO 639-1) with `seed`: mono at
        /// [`Speaker::rate`], silence trimmed at both ends, a long line read in parts with
        /// [`PART_GAP_MS`] between them. The same text and seed read the same.
        pub fn speak(&self, text: &str, language: &str, seed: u64) -> Result<Vec<f32>, TtsError> {
            let line = clean(text);
            if !line.chars().any(char::is_alphanumeric) {
                return Err(TtsError::Empty);
            }
            let line = match (&self.inner, model_code(language).as_str()) {
                (Inner::Vox { .. }, "en") => crate::voxcpm::text::sentences(&line)?.join(" "),
                _ => line,
            };
            let rate = self.rate();
            let gap = (u64::from(PART_GAP_MS) * u64::from(rate) / 1000) as usize;
            let max_samples = (crate::MAX_SECONDS * f64::from(rate)) as usize;
            let mut out: Vec<f32> = Vec::new();
            for (i, part) in parts(&line, self.max_chars()).iter().enumerate() {
                let s = seed.wrapping_add(i as u64);
                let a = match &self.inner {
                    Inner::Vox { model, prompt, settings } => {
                        let a = model.speak(part, Some(prompt), &Settings { seed: s, ..*settings }, &mut |_, _| true)?;
                        trim_silence(&a, rate).to_vec()
                    }
                    #[cfg(feature = "indicf5")]
                    Inner::F5(v) => v.read(part, 1.0, s)?,
                };
                if !out.is_empty() {
                    out.resize(out.len().saturating_add(gap), 0.0);
                }
                out.extend(a.iter().map(|v| if v.is_finite() { *v } else { 0.0 }));
                if out.len() > max_samples {
                    return Err(TtsError::AudioTooLong);
                }
            }
            if out.is_empty() {
                return Err(TtsError::Empty);
            }
            let peak = out.iter().fold(0f32, |m, v| m.max(v.abs()));
            if peak > 0.98 {
                let g = 0.98 / peak;
                out.iter_mut().for_each(|v| *v *= g);
            }
            Ok(out)
        }
    }

    /// The characters of `text` IndicF5's vocabulary does not have (read as silence), from the
    /// release in `models_dir`; empty when it is not installed.
    pub fn unknown_characters(models_dir: &Path, text: &str) -> Vec<char> {
        #[cfg(feature = "indicf5")]
        {
            let dir = crate::catalog::voxcpm_dir(models_dir, &crate::catalog::INDICF5);
            static VOCAB: OnceLock<Mutex<Option<(std::path::PathBuf, Arc<crate::f5::vocab::Vocab>)>>> = OnceLock::new();
            let mut g = VOCAB.get_or_init(Default::default).lock().unwrap_or_else(PoisonError::into_inner);
            let vocab = match g.as_ref() {
                Some((d, v)) if *d == dir => v.clone(),
                _ => match crate::f5::vocab::Vocab::read(&dir.join("vocab.txt")) {
                    Ok(v) => {
                        let v = Arc::new(v);
                        *g = Some((dir.clone(), v.clone()));
                        v
                    }
                    Err(_) => return Vec::new(),
                },
            };
            drop(g);
            let mut out: Vec<char> = Vec::new();
            for c in clean(text).chars().filter(|c| !c.is_whitespace()) {
                if !vocab.has(c) && !out.contains(&c) {
                    out.push(c);
                }
                if out.len() >= 32 {
                    break;
                }
            }
            out
        }
        #[cfg(not(feature = "indicf5"))]
        {
            let _ = (models_dir, text);
            Vec::new()
        }
    }

    /// A VoxCPM speaker after `vox`.
    fn vox_speaker(models_dir: &Path, voice: &str, vox: &VoxPrompt) -> Result<Speaker, TtsError> {
        let voices = clone::voices_dir(models_dir);
        let profile = clone::load_profile(&voices, voice)?;
        let n = profile.natural.clone().ok_or_else(|| TtsError::Invalid(format!("{voice} has no voice sample: dubbing needs a natural clone (VoxCPM)")))?;
        let model = clone::natural_model(models_dir, &n.model)?;
        let (clip, words): (std::path::PathBuf, Option<String>) = match vox {
            VoxPrompt::Profile => {
                let words = match n.mode {
                    clone::PromptMode::Continuation => Some(crate::voxcpm::text::sentences(&n.transcript)?.join(" ")),
                    clone::PromptMode::Reference => None,
                };
                (voices.join(&n.clip), words)
            }
            VoxPrompt::Reference => (voices.join(&n.clip), None),
            VoxPrompt::Continuation(words) => (voices.join(&n.clip), Some(clean(words)).filter(|w| w.chars().any(char::is_alphanumeric))),
            VoxPrompt::MalayalamReference | VoxPrompt::MalayalamContinuation => {
                let r = clone::cross_reference(models_dir, voice)?
                    .ok_or_else(|| TtsError::Invalid(format!("{voice} has no Malayalam reference yet (tts.voiceReference)")))?;
                let words = matches!(vox, VoxPrompt::MalayalamContinuation).then(|| clean(&r.transcript)).filter(|w| w.chars().any(char::is_alphanumeric));
                (voices.join(&r.clip), words)
            }
        };
        if matches!(vox, VoxPrompt::Continuation(_) | VoxPrompt::MalayalamContinuation) && words.is_none() {
            return Err(TtsError::Invalid("a continuation prompt needs the sample's words".into()));
        }
        let key = format!("{}|{}|r{}|{}|{}|{}", profile.id, profile.created, profile.revision, n.model, clip.display(), words.as_deref().unwrap_or_default());
        let prompt = cached_prompt(&key, || {
            let (x, rate) = crate::wav::read(&clip)?;
            let x = filmcraft_audio_dsp::resample::resample_sinc(&x, rate, model.encode_rate());
            // the prompt takes at most 40 s
            let max = (39.0 * f64::from(model.encode_rate())) as usize;
            let x = x.get(..x.len().min(max)).unwrap_or(&x);
            model.prompt(x, words.as_deref())
        })?;
        let settings = Settings { cfg: n.cfg, timesteps: n.timesteps, ..Settings::default() };
        settings.check()?;
        Ok(Speaker { inner: Inner::Vox { model, prompt, settings }, engine: Engine::VoxCpm, voice: voice.to_string(), prompt: vox.id().to_string() })
    }

    /// The prompt keyed `key`, built by `build` the first time (the last few kept).
    fn cached_prompt(key: &str, build: impl FnOnce() -> Result<Prompt, TtsError>) -> Result<Arc<Prompt>, TtsError> {
        type Prompts = Vec<(String, Arc<Prompt>)>;
        static P: OnceLock<Mutex<Prompts>> = OnceLock::new();
        let cache = P.get_or_init(Default::default);
        if let Some(found) = cache.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()) {
            return Ok(found);
        }
        let built = Arc::new(build()?);
        let mut c = cache.lock().unwrap_or_else(PoisonError::into_inner);
        c.retain(|(k, _)| k != key);
        c.push((key.to_string(), built.clone()));
        let extra = c.len().saturating_sub(PROMPTS);
        c.drain(..extra);
        Ok(built)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_cover_the_languages_their_cards_list() {
        assert_eq!(engines_for("hi"), vec![Engine::IndicF5, Engine::VoxCpm]);
        assert_eq!(engines_for("ta"), vec![Engine::IndicF5]);
        assert_eq!(engines_for("es"), vec![Engine::VoxCpm]);
        assert_eq!(engines_for("fil"), vec![Engine::VoxCpm]);
        assert_eq!(engines_for("ne"), vec![Engine::IndicF5]);
        assert_eq!(engines_for("pt-BR"), vec![Engine::VoxCpm]);
        assert!(engines_for("xx").is_empty());
        assert!(engines_for("").is_empty());
        assert_eq!(Engine::VoxCpm.languages().len(), 30);
        assert_eq!(Engine::IndicF5.languages().len(), 12);
        assert_eq!(Engine::from_id("IndicF5"), Some(Engine::IndicF5));
        assert_eq!(Engine::from_id("nope"), None);
    }

    #[test]
    fn lines_are_cleaned_to_one_readable_line() {
        assert_eq!(clean("  \"Hello\" —\n world (really)!  "), "Hello, world really !");
        assert_eq!(clean("a\u{200B}b\tc"), "ab c");
        assert_eq!(clean(", , ,"), "");
        assert_eq!(clean("「こんにちは」"), "こんにちは");
        assert_eq!(clean("Hi. , there"), "Hi. there");
        assert!(clean(&"x".repeat(10 * MAX_LINE_CHARS)).chars().count() <= MAX_LINE_CHARS);
    }

    #[test]
    fn spoken_characters_skip_spaces_and_punctuation() {
        assert_eq!(spoken_chars("Hi, you!"), 5);
        assert_eq!(spoken_chars("नमस्ते"), 6);
        assert_eq!(spoken_chars("こんにちは。"), 5);
        assert_eq!(spoken_chars(""), 0);
    }

    #[test]
    fn long_lines_split_at_sentences_then_clauses_then_characters() {
        let p = parts("One two three. Four five six. Seven.", 20);
        assert_eq!(p, vec!["One two three.", "Four five six.", "Seven."]);
        // packed when they fit
        assert_eq!(parts("A b. C d.", 100), vec!["A b. C d."]);
        // a decimal and a thousands separator are not ends
        assert_eq!(parts("It costs 3.5 or 1,600 now.", 100), vec!["It costs 3.5 or 1,600 now."]);
        // a sentence without spaces (Japanese) splits between characters
        let ja = "これはとても長い日本語の文で空白がありませんがきちんと分ける必要があります";
        let p = parts(ja, 10);
        assert!(p.iter().all(|x| x.chars().count() <= 10), "{p:?}");
        assert_eq!(p.concat(), ja);
        // clauses first
        let p = parts("ఇది ఒక వాక్యం, ఇది మరొకటి, మూడవది ఇక్కడ", 16);
        assert!(p.len() >= 2 && p.iter().all(|x| x.chars().count() <= 16), "{p:?}");
        assert!(parts("", 10).is_empty());
        assert!(parts("...", 10).is_empty());
        // a hostile maximum is held in range
        assert!(!parts("word", 0).is_empty());
    }

    #[test]
    fn silence_is_trimmed_and_silence_alone_is_nothing() {
        let rate = 1000;
        let mut x = vec![0.0f32; 500];
        x.extend(vec![0.5f32; 100]);
        x.extend(vec![0.0f32; 500]);
        let t = trim_silence(&x, rate);
        assert_eq!(t.len(), 100 + 2 * 40);
        assert!(trim_silence(&[0.0; 100], rate).is_empty());
        assert!(trim_silence(&[], rate).is_empty());
        assert!(trim_silence(&[f32::NAN, 0.2, f32::INFINITY], rate).len() <= 3);
    }

    #[test]
    fn model_codes_follow_the_cards() {
        assert_eq!(model_code("fil"), "tl");
        assert_eq!(model_code("zh-Hans"), "zh");
        assert_eq!(model_code("NB"), "no");
        assert_eq!(model_code(""), "");
    }

    #[test]
    fn scripts_without_spaces_are_known() {
        assert!(without_spaces('日'));
        assert!(without_spaces('ก'));
        assert!(!without_spaces('a'));
        assert!(!without_spaces('ക'));
    }
}
