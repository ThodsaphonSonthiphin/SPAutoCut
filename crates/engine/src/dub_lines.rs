//! Dub packs, the pure part ([`crate::dub`]): the languages, the settings, the lines of a
//! sequence and their slots, length budgets, and the subtitle files.
//!
//! **Languages** are data ([`dub_languages.tsv`](dub_languages.tsv)): code, name, the code
//! YouTube takes, the recogniser's language for the back-check, a narrator's speaking rate
//! (spoken characters a second) and the back-check's threshold. Which model speaks a language
//! is `filmcraft_tts::dub`'s (VoxCPM2's and IndicF5's model cards). The default list is
//! [`DEFAULT_LANGUAGES`]; the user's own is `languages` in `<data dir>/dub.json`
//! ([`Settings`]), and a run's is its `languages` parameter.
//!
//! **Lines** come from, in order of preference ([`Origin`]): the sequence's narration clips
//! (each clip's script, from where it starts to where its speech ends), a caption track (cues
//! joined into sentences), or transcripts (the stored transcripts of the clips on the audio
//! tracks, words grouped into sentences at sentence ends and pauses). A line's **slot** runs
//! from its start to the next line's start (the last: the end of the range); its **budget** is
//! the slot less a [`GAP`], and in characters that time at the language's rate.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use filmcraft_project::{Project, Sequence};
use filmcraft_time::Tick;
use filmcraft_tts::dub::{self as tdub, Engine};

/// The languages a pack is made in when neither the run nor the settings name any (the
/// languages the user publishes subtitles in, and the widest-reaching ones; confirmed by the
/// user 2026-12-04; Nepali added 2026-12-05, as the user publishes subtitles in it).
pub const DEFAULT_LANGUAGES: [&str; 26] = [
    "en", "ml", "hi", "ta", "te", "kn", "bn", "mr", "ne", "ar", "es", "pt", "fr", "de", "it", "ru", "ja", "ko", "zh", "id", "tr", "vi", "th", "pl", "nl", "fil",
];
/// Most languages one pack makes.
pub const MAX_LANGUAGES: usize = 40;
/// Most lines one pack voices.
pub const MAX_LINES: usize = 2_000;
/// Longest stretch of a sequence one pack covers, seconds (the bed is held in memory).
pub const MAX_SECONDS: f64 = 3_600.0;
/// Silence kept before the next line, seconds.
pub const GAP: f64 = 0.12;
/// The shortest budget a line gets, seconds.
pub const MIN_BUDGET: f64 = 0.4;
/// Longest line read, characters.
pub const MAX_LINE_CHARS: usize = tdub::MAX_LINE_CHARS;
/// Longest glossary: entries, and characters a term.
pub const MAX_GLOSSARY: usize = 400;
pub const MAX_TERM_CHARS: usize = 120;
/// Captions or words further apart than this start a new line, seconds.
const JOIN_GAP: f64 = 0.6;
/// A joined line is cut once it is this long, seconds.
const MAX_JOINED: f64 = 14.0;

/// A language a pack can be made in.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Language {
    /// The pack's id (ISO 639-1; `fil` for Filipino).
    pub code: String,
    pub name: String,
    pub native: String,
    /// The language YouTube Studio and `captions.insert` take.
    pub youtube: String,
    /// The recogniser's language for the back-check (none: not checked by ear).
    pub whisper: Option<String>,
    /// A narrator's speaking rate, spoken characters a second.
    pub rate: f64,
    /// The back-check's highest character error rate that passes (none: reported only).
    pub max_cer: Option<f64>,
    /// The models that speak it, the preferred first.
    pub engines: Vec<Engine>,
}

impl Language {
    pub fn speakable(&self) -> bool {
        !self.engines.is_empty()
    }
}

/// Every language in the table, in its order (parsed once; a malformed row is skipped).
pub fn languages() -> &'static [Language] {
    static L: OnceLock<Vec<Language>> = OnceLock::new();
    L.get_or_init(|| parse_table(include_str!("dub_languages.tsv")))
}

/// The table's rows (`#` comments and the header skipped; a row that does not parse is left out).
pub fn parse_table(text: &str) -> Vec<Language> {
    let mut out: Vec<Language> = Vec::new();
    for line in text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').map(str::trim).collect();
        let (Some(code), Some(name), Some(native), Some(youtube), Some(whisper), Some(rate), Some(cer)) =
            (f.first(), f.get(1), f.get(2), f.get(3), f.get(4), f.get(5), f.get(6))
        else {
            continue;
        };
        if *code == "code" || code.is_empty() || code.len() > 8 || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            continue;
        }
        let Some(rate) = rate.parse::<f64>().ok().filter(|r| r.is_finite() && (1.0..=40.0).contains(r)) else { continue };
        let max_cer = cer.parse::<f64>().ok().filter(|c| c.is_finite() && (0.0..=1.0).contains(c));
        if out.iter().any(|l| l.code == *code) {
            continue;
        }
        out.push(Language {
            code: code.to_string(),
            name: name.to_string(),
            native: native.to_string(),
            youtube: youtube.to_string(),
            whisper: (*whisper != "-" && !whisper.is_empty()).then(|| whisper.to_string()),
            rate,
            max_cer,
            engines: tdub::engines_for(code),
        });
    }
    out
}

/// The language `code` names: its code, YouTube's, the recogniser's or a model card's (`tl`),
/// or a tag with a region (`pt-BR`, `zh-Hans`), case ignored.
pub fn language(code: &str) -> Option<&'static Language> {
    let c = code.trim();
    if c.is_empty() || c.len() > 16 {
        return None;
    }
    let all = languages();
    all.iter()
        .find(|l| l.code.eq_ignore_ascii_case(c) || l.youtube.eq_ignore_ascii_case(c))
        .or_else(|| all.iter().find(|l| l.whisper.as_deref().is_some_and(|w| w.eq_ignore_ascii_case(c))))
        .or_else(|| {
            let base = c.split(['-', '_']).next().unwrap_or_default();
            all.iter().find(|l| l.code.eq_ignore_ascii_case(base) || tdub::model_code(&l.code) == tdub::model_code(base))
        })
}

/// The language of a narration or caption tag (`en-US`, `ml-IN`, `ml`): its code, else the
/// tag's first part in lower case.
pub fn code_of_tag(tag: &str) -> String {
    match language(tag) {
        Some(l) => l.code.clone(),
        None => tag.trim().split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase(),
    }
}

/// `list` as languages: each known (else an error naming it), each once, at most
/// [`MAX_LANGUAGES`].
pub fn pick(list: &[String]) -> Result<Vec<&'static Language>, String> {
    if list.len() > MAX_LANGUAGES {
        return Err(format!("at most {MAX_LANGUAGES} languages in one pack"));
    }
    let mut out: Vec<&'static Language> = Vec::new();
    for code in list {
        let l = language(code).ok_or_else(|| format!("unknown language `{}` (dub.languages lists them)", code.chars().take(16).collect::<String>()))?;
        if !out.iter().any(|o| o.code == l.code) {
            out.push(l);
        }
    }
    if out.is_empty() {
        return Err("no languages: name at least one (dub.languages lists them)".into());
    }
    Ok(out)
}

/// The user's dub settings (`<data dir>/dub.json`; [`Settings::load`]). Every field is optional:
/// missing ones are the defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// The languages a pack is made in (codes); empty: [`DEFAULT_LANGUAGES`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    /// The cloned voice (`clone:<name>`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// The engine per language where two speak it (`{"hi": "indicf5"}`); `auto` measures both.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub engines: BTreeMap<String, String>,
    /// What VoxCPM speaks after (`profile`, `reference`, `continuation`, `malayalamReference`,
    /// `malayalamContinuation`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vox_prompt: Option<String>,
}

/// Largest settings file read.
const MAX_SETTINGS_BYTES: u64 = 1 << 20;

impl Settings {
    /// Where the settings live: `<data dir>/dub.json`.
    pub fn path() -> Option<std::path::PathBuf> {
        crate::autosave::default_data_dir().map(|d| d.join("dub.json"))
    }

    /// The settings at `path` (missing or unreadable: the defaults, with why in the second field).
    pub fn load_from(path: &std::path::Path) -> (Settings, Option<String>) {
        let read = || -> Result<Settings, String> {
            let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
            if meta.len() > MAX_SETTINGS_BYTES {
                return Err("larger than 1 MB".into());
            }
            let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            let s: Settings = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            s.checked()
        };
        if !path.exists() {
            return (Settings::default(), None);
        }
        match read() {
            Ok(s) => (s, None),
            Err(e) => (Settings::default(), Some(format!("{}: {e}; the defaults are used", path.display()))),
        }
    }

    /// The user's settings (or the defaults).
    pub fn load() -> (Settings, Option<String>) {
        match Self::path() {
            Some(p) => Self::load_from(&p),
            None => (Settings::default(), None),
        }
    }

    /// These settings with every value checked (an error names the first bad one).
    pub fn checked(self) -> Result<Settings, String> {
        if !self.languages.is_empty() {
            pick(&self.languages)?;
        }
        if let Some(v) = &self.voice {
            check_voice(v)?;
        }
        if self.engines.len() > MAX_LANGUAGES {
            return Err("too many engine choices".into());
        }
        for (code, e) in &self.engines {
            language(code).ok_or_else(|| format!("engines: unknown language `{}`", code.chars().take(16).collect::<String>()))?;
            if e != "auto" && Engine::from_id(e).is_none() {
                return Err(format!("engines: `{}` is voxcpm, indicf5 or auto", e.chars().take(16).collect::<String>()));
            }
        }
        if let Some(p) = &self.vox_prompt {
            vox_prompt_id(p)?;
        }
        Ok(self)
    }

    /// The languages to use: these settings', else the defaults.
    pub fn language_codes(&self) -> Vec<String> {
        if self.languages.is_empty() { DEFAULT_LANGUAGES.iter().map(|s| s.to_string()).collect() } else { self.languages.clone() }
    }

    /// Write the settings to `path` (atomically).
    pub fn save_to(&self, path: &std::path::Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        filmcraft_format::atomic_write(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// A cloned voice id: `clone:<name>`, one short line.
pub fn check_voice(v: &str) -> Result<(), String> {
    let ok = v.starts_with(filmcraft_tts::CLONE_PREFIX) && v.len() > filmcraft_tts::CLONE_PREFIX.len() && v.len() <= 120 && !v.chars().any(char::is_control);
    if ok { Ok(()) } else { Err(format!("`voice` is a cloned voice, `clone:<name>` (tts.clonedVoices), not {:?}", v.chars().take(40).collect::<String>())) }
}

/// The VoxCPM prompt names (see [`filmcraft_tts::dub::VoxPrompt`]).
pub const VOX_PROMPTS: [&str; 5] = ["profile", "reference", "continuation", "malayalamReference", "malayalamContinuation"];

pub fn vox_prompt_id(s: &str) -> Result<&'static str, String> {
    VOX_PROMPTS.iter().copied().find(|p| *p == s).ok_or_else(|| format!("`voxPrompt` is one of {}", VOX_PROMPTS.join(", ")))
}

/// Where a pack's lines came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// The narration clips' scripts.
    Narration,
    /// A caption track's cues.
    Captions,
    /// Transcripts of the audio (stored, or made by the job).
    Transcript,
}

impl Origin {
    pub fn id(self) -> &'static str {
        match self {
            Origin::Narration => "narration",
            Origin::Captions => "captions",
            Origin::Transcript => "transcript",
        }
    }
}

/// One line of the voice-over, in the sequence's time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub index: usize,
    /// Where it is said, and where the speech ends.
    pub start: Tick,
    pub end: Tick,
    /// Where the next line starts (or the range ends): the line's room.
    pub slot_end: Tick,
    /// What is said (one line, tags and pause marks taken out).
    pub text: String,
    /// The language it is said in (a pack code; empty: unknown).
    pub language: String,
    /// The narration's delivery (`warm`, `excited`…), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
    /// The clip it comes from (narration, transcript).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<u64>,
}

impl Line {
    /// The room before the next line, seconds, less [`GAP`] (at least [`MIN_BUDGET`]).
    pub fn budget_seconds(&self) -> f64 {
        ((self.slot_end - self.start).seconds() - GAP).max(MIN_BUDGET)
    }

    /// The characters the budget holds at `rate` (spoken characters a second), at least 4.
    pub fn budget_chars(&self, rate: f64) -> usize {
        let r = if rate.is_finite() && rate > 0.0 { rate } else { 12.0 };
        ((self.budget_seconds() * r * 0.95).floor() as usize).max(4)
    }
}

/// `text` without pause marks and style tags (`[pause 1s]`, `[excited]`, `[breath]`), as one line.
pub fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '[' {
            // a short bracketed tag is dropped; a long bracket is text
            let rest: String = chars.clone().take(41).collect();
            if let Some(close) = rest.find(']')
                && rest.get(..close).is_some_and(|t| t.chars().count() <= 40)
            {
                let n = rest.get(..close).map_or(0, |t| t.chars().count());
                for _ in 0..=n {
                    chars.next();
                }
                out.push(' ');
                continue;
            }
        }
        out.push(c);
    }
    let one = out.split_whitespace().collect::<Vec<_>>().join(" ");
    one.replace(" ,", ",").replace(" .", ".")
}

/// The sequence's narration clips as lines (enabled clips of the audio tracks whose items are
/// narrations), in time order.
pub fn narration_lines(project: &Project, seq: &Sequence) -> Vec<Line> {
    let mut out = Vec::new();
    for t in seq.audio_tracks.iter().filter(|t| !t.muted) {
        for it in t.items.iter().filter(|i| i.enabled) {
            let Some(n) = project.narrations.get(&it.item) else { continue };
            let text = strip_tags(&n.text);
            if !text.chars().any(char::is_alphanumeric) {
                continue;
            }
            let speed = if it.speed.is_finite() && it.speed.abs() > 1e-6 { it.speed.abs() } else { 1.0 };
            let spoken = (n.speech_duration - it.source_in).max(Tick::ZERO);
            let spoken = Tick::from_seconds_f64(spoken.seconds() / speed);
            let end = it.start + spoken.min(it.duration).max(Tick::ZERO);
            out.push(Line {
                index: 0,
                start: it.start,
                end: if end > it.start { end } else { it.end() },
                slot_end: Tick::ZERO,
                text: text.chars().take(MAX_LINE_CHARS).collect(),
                language: code_of_tag(&n.language),
                delivery: Some(n.delivery.id().to_string()).filter(|d| *d != "plain"),
                clip: Some(it.id.0),
            });
            if out.len() >= MAX_LINES {
                break;
            }
        }
    }
    out.sort_by_key(|l| l.start);
    out
}

/// The caption track `track` (else the first enabled caption track with captions) as lines:
/// cues joined into sentences (a cue that does not end a sentence runs on into the next when it
/// follows within [`JOIN_GAP`], up to [`MAX_JOINED`]).
pub fn caption_lines(seq: &Sequence, track: Option<u64>) -> Vec<Line> {
    let t = match track {
        Some(id) => seq.caption_tracks.iter().find(|t| t.id.0 == id),
        None => seq.caption_tracks.iter().find(|t| t.enabled && t.captions.iter().any(|c| c.text.chars().any(char::is_alphanumeric))),
    };
    let Some(t) = t else { return Vec::new() };
    let lang = code_of_tag(&t.language);
    let mut cues: Vec<(Tick, Tick, String)> = t
        .captions
        .iter()
        .filter(|c| c.text.chars().any(char::is_alphanumeric))
        .map(|c| (c.start, c.end(), strip_tags(&c.text.replace(['\n', '\r'], " "))))
        .collect();
    cues.sort_by_key(|c| c.0);
    join_runs(cues, &lang, None)
}

/// Stored transcripts of the enabled clips on the sequence's audio tracks (unmuted), as lines:
/// words in sequence time, grouped into sentences at sentence ends and pauses of [`JOIN_GAP`].
/// `only`: just these tracks (indexes into the audio tracks).
pub fn transcript_lines(project: &Project, seq: &Sequence, only: Option<&[usize]>) -> Vec<Line> {
    let mut words: Vec<(Tick, Tick, String)> = Vec::new();
    let mut lang = String::new();
    for (k, t) in seq.audio_tracks.iter().enumerate() {
        if t.muted || only.is_some_and(|o| !o.contains(&k)) {
            continue;
        }
        for it in t.items.iter().filter(|i| i.enabled && !i.reverse) {
            let Some(tr) = project.transcripts.get(&it.item) else { continue };
            if lang.is_empty() && !tr.language.is_empty() {
                lang = code_of_tag(&tr.language);
            }
            let speed = if it.speed.is_finite() && it.speed > 1e-6 { it.speed } else { 1.0 };
            let src_end = it.source_in + Tick::from_seconds_f64(it.duration.seconds() * speed);
            for w in tr.words.iter().filter(|w| w.start >= it.source_in && w.end <= src_end && !w.text.trim().is_empty()) {
                let at = |m: Tick| it.start + Tick::from_seconds_f64((m - it.source_in).seconds() / speed);
                words.push((at(w.start), at(w.end.max(w.start)), w.text.trim().to_string()));
                if words.len() > MAX_LINES * 60 {
                    break;
                }
            }
        }
    }
    words.sort_by_key(|w| w.0);
    join_runs(words, &lang, Some(' '))
}

/// Words or cues joined into lines (see [`caption_lines`]); `sep` joins words (cues: a space).
pub fn join_runs(parts: Vec<(Tick, Tick, String)>, language: &str, sep: Option<char>) -> Vec<Line> {
    let sep = sep.unwrap_or(' ');
    let mut out: Vec<Line> = Vec::new();
    let mut cur: Option<(Tick, Tick, String)> = None;
    for (s, e, text) in parts {
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        cur = match cur.take() {
            Some((cs, ce, ct)) => {
                let ends = ct.trim_end().ends_with(tdub::SENTENCE_ENDS);
                let far = (s - ce).seconds() > JOIN_GAP;
                let long = (e - cs).seconds() > MAX_JOINED;
                if ends || far || long {
                    push_line(&mut out, cs, ce, ct, language);
                    Some((s, e, text))
                } else {
                    // scripts without spaces join without one
                    let glue = if ct.ends_with(tdub::without_spaces) && text.starts_with(tdub::without_spaces) { String::new() } else { sep.to_string() };
                    Some((cs, e.max(ce), format!("{ct}{glue}{text}")))
                }
            }
            None => Some((s, e, text)),
        };
        if out.len() >= MAX_LINES {
            return out;
        }
    }
    if let Some((cs, ce, ct)) = cur {
        push_line(&mut out, cs, ce, ct, language);
    }
    out
}

fn push_line(out: &mut Vec<Line>, start: Tick, end: Tick, text: String, language: &str) {
    if out.len() >= MAX_LINES || !text.chars().any(char::is_alphanumeric) {
        return;
    }
    out.push(Line {
        index: 0,
        start,
        end: end.max(start),
        slot_end: Tick::ZERO,
        text: text.chars().take(MAX_LINE_CHARS).collect(),
        language: language.to_string(),
        delivery: None,
        clip: None,
    });
}

/// Keep the lines that start in `[from, to)`, number them and give each its slot (up to the next
/// line's start, the last up to `to`); a line that starts before the last one's speech ends
/// (overlapping narration) is kept, its slot as long as its own speech.
pub fn slot(mut lines: Vec<Line>, from: Tick, to: Tick) -> Vec<Line> {
    lines.retain(|l| l.start >= from && l.start < to);
    lines.sort_by_key(|l| l.start);
    lines.truncate(MAX_LINES);
    let starts: Vec<Tick> = lines.iter().map(|l| l.start).collect();
    for (i, l) in lines.iter_mut().enumerate() {
        l.index = i;
        let next = starts.get(i + 1).copied().unwrap_or(to).min(to);
        l.end = l.end.min(to).max(l.start);
        l.slot_end = if next > l.start { next } else { l.end.max(l.start + Tick::from_seconds_f64(MIN_BUDGET)) };
    }
    lines
}

/// The SubRip file of `cues` (`(start, end, text)` in the pack's time, from 0).
pub fn srt(cues: &[(Tick, Tick, String)]) -> String {
    let doc = filmcraft_captions::Document {
        cues: cues
            .iter()
            .filter(|(_, _, t)| !t.trim().is_empty())
            .map(|(s, e, t)| filmcraft_captions::Cue { start: *s, end: (*e).max(*s), text: wrap(t, 42), ..Default::default() })
            .collect(),
        ..Default::default()
    };
    filmcraft_captions::srt::write(&doc)
}

/// `text` on at most two lines of about `width` characters (a subtitle's), split between words
/// near the middle; scripts without spaces stay on one line.
pub fn wrap(text: &str, width: usize) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = t.chars().count();
    if n <= width || !t.contains(' ') {
        return t;
    }
    let mid = n / 2;
    let mut best: Option<(usize, usize)> = None;
    for (i, (b, c)) in t.char_indices().enumerate() {
        if c == ' ' {
            let d = i.abs_diff(mid);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((b, d));
            }
        }
    }
    match best {
        Some((b, _)) => format!("{}\n{}", t.get(..b).unwrap_or(&t), t.get(b + 1..).unwrap_or_default()),
        None => t,
    }
}

/// The glossary of a run: `{"term": "how it is written", …}` or `["term", …]` (kept as written),
/// checked and capped. Terms are names and brand names the translation keeps.
pub fn glossary(v: &Value) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |k: &str, w: &str| -> Result<(), String> {
        let (k, w) = (k.trim(), w.trim());
        if k.is_empty() {
            return Ok(());
        }
        if k.chars().count() > MAX_TERM_CHARS || w.chars().count() > MAX_TERM_CHARS || k.chars().any(char::is_control) || w.chars().any(char::is_control) {
            return Err(format!("glossary terms are one line of at most {MAX_TERM_CHARS} characters"));
        }
        if out.len() >= MAX_GLOSSARY {
            return Err(format!("at most {MAX_GLOSSARY} glossary terms"));
        }
        if !out.iter().any(|(o, _)| o == k) {
            out.push((k.to_string(), if w.is_empty() { k.to_string() } else { w.to_string() }));
        }
        Ok(())
    };
    match v {
        Value::Null => {}
        Value::Array(a) => {
            for t in a {
                add(t.as_str().ok_or("glossary terms are strings")?, "")?;
            }
        }
        Value::Object(o) => {
            for (k, w) in o {
                match w {
                    Value::String(w) => add(k, w)?,
                    Value::Object(per) => {
                        // {"term": {"keep": true}} or per-language spellings are kept as the term
                        let _ = per;
                        add(k, "")?;
                    }
                    Value::Null | Value::Bool(_) => add(k, "")?,
                    _ => return Err("a glossary is {\"term\": \"spelling\"} or [\"term\"]".into()),
                }
            }
        }
        _ => return Err("a glossary is {\"term\": \"spelling\"} or [\"term\"]".into()),
    }
    Ok(out)
}

/// Names and brand names in `lines` the translation should keep: words written in Latin letters
/// with a capital or a digit inside a line in another script, and capitalised words not at a
/// sentence's start in a Latin-script line (at most 60, the most frequent first).
pub fn names_in(lines: &[Line]) -> Vec<String> {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for l in lines {
        let latin_line = l.text.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_ascii_alphabetic() || ('\u{00C0}'..='\u{024F}').contains(&c));
        let words: Vec<&str> = l.text.split_whitespace().collect();
        for (i, w) in words.iter().enumerate() {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            if w.chars().count() < 2 || w.chars().count() > 40 {
                continue;
            }
            let ascii = w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
            let capital = w.chars().next().is_some_and(char::is_uppercase);
            let inner = w.chars().skip(1).any(|c| c.is_uppercase() || c.is_ascii_digit());
            let after_end = i == 0 || words.get(i - 1).is_some_and(|p| p.ends_with(tdub::SENTENCE_ENDS));
            let keep = if latin_line { ascii && (inner || (capital && !after_end)) } else { ascii && w.chars().any(|c| c.is_ascii_alphabetic()) };
            if keep {
                *count.entry(w.to_string()).or_default() += 1;
            }
        }
    }
    let mut v: Vec<(String, usize)> = count.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().take(60).map(|(w, _)| w).collect()
}

/// A language as `dub.languages` lists it (`installed`: which of its models and recognisers
/// this machine has).
pub fn language_json(l: &Language, default: bool, engine_installed: &dyn Fn(Engine) -> bool, recogniser: Option<(&str, bool)>) -> Value {
    json!({
        "code": l.code,
        "name": l.name,
        "native": l.native,
        "youtube": l.youtube,
        "default": default,
        "engines": l.engines.iter().map(|e| json!({"id": e.id(), "name": e.name(), "installed": engine_installed(*e)})).collect::<Vec<_>>(),
        "recogniser": recogniser.map(|(m, ok)| json!({"model": m, "language": l.whisper, "installed": ok, "maxCer": l.max_cer, "retakes": l.max_cer.is_some()})),
        "speakingRate": l.rate,
    })
}
