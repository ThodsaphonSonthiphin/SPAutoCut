//! The translator of dub packs (`dub.plan`, `dub.make`; `filmcraft_engine::dub`): a video's
//! voice-over lines into the languages of its subtitles, for the user's cloned voice to read.
//!
//! **Models.** Local only: an Ollama model already installed (never pulled). The first of
//! `AUTOCUT_DUB_MODEL`, the script model (`AUTOCUT_SCRIPT_MODEL`), then [`PREFERRED`] that
//! `ollama list` shows; the choice is made at the first request, not when the host starts. No
//! text goes to a cloud model: AutoCut has no cloud chat model for this call.
//!
//! **How.** Lines go in batches with the video's title for context, each with its budget —
//! the spoken characters its slot holds at a narrator's pace — and the glossary terms that
//! occur in them (names and brand names, kept as written or as the glossary spells them).
//! The model is asked for natural spoken language, numbers and symbols written as words (the
//! voice reads them as written), one line out per line in; an answer in the wrong script or
//! the wrong count is asked for again line by line. A line that came out too long to say in
//! its slot is asked for again with its translation and a smaller budget ([`Ask::previous`]).
//! English into Malayalam goes through [`crate::ml_translate`] (the spoken-Malayalam style,
//! the user's approved pairs and the lint), as the showcase's Malayalam script does.

use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_engine::dub::{Ask, Request, Translator};
use serde_json::{Value, json};

use crate::config::Config;
use crate::llm::ChatModel;
use crate::ollama::Ollama;
use crate::{AutoCutError, ml_translate};

/// Installed models tried after the configured ones, the better translators first.
pub const PREFERRED: &[&str] = &["gemma3:27b", "gemma3:12b", "qwen3:14b", "qwen3:8b", "qwen2.5:14b", "qwen2.5:7b", "llama3.1:8b", "gemma3:4b"];
/// Lines per request.
pub const BATCH: usize = 6;
/// Context window asked for (scripts like Malayalam and Tamil take many tokens).
const CONTEXT: u32 = 16_384;
/// Glossary terms shown with one batch.
const MAX_TERMS: usize = 40;

/// How a language is spoken in a voice-over: hints for the model.
pub fn style_hint(code: &str) -> &'static str {
    match code {
        "hi" => {
            "Everyday spoken Hindi (Hindustani) in Devanagari, as a Hindi tech YouTuber talks: common English tech words stay English, written in Devanagari (कैमरा, वीडियो, ऐप)."
        }
        "mr" => "Everyday spoken Marathi in Devanagari; common English tech words as Marathi speakers say them, in Devanagari.",
        "ne" => "Everyday spoken Nepali in Devanagari, as a Nepali tech YouTuber talks; common English tech words as Nepali speakers say them, in Devanagari.",
        "bn" => "Everyday spoken Bengali in Bengali script; common English tech words as Bengali speakers say them, in Bengali script.",
        "ta" => "Everyday spoken Tamil in Tamil script, as a Tamil tech YouTuber talks (not formal written Tamil); common English tech words in Tamil script.",
        "te" => "Everyday spoken Telugu in Telugu script, as a Telugu tech YouTuber talks; common English tech words in Telugu script.",
        "kn" => "Everyday spoken Kannada in Kannada script, as a Kannada tech YouTuber talks; common English tech words in Kannada script.",
        "ml" => "Natural spoken Malayalam in Malayalam script, as a Malayali tech YouTuber talks to friends; common English tech words in Malayalam script.",
        "ar" => "Modern Standard Arabic as a friendly YouTube narrator speaks it, in Arabic script, without diacritics.",
        "ja" => "Natural spoken Japanese (polite です/ます style) as a YouTube narrator speaks; katakana for foreign tech words.",
        "zh" => "Natural spoken Mandarin in Simplified Chinese characters, as a YouTube narrator speaks.",
        "ko" => "Natural spoken Korean (polite 해요 style) in Hangul, as a YouTube narrator speaks.",
        "th" => "Natural spoken Thai in Thai script, as a friendly YouTube narrator speaks.",
        "vi" => "Natural spoken Vietnamese with full diacritics, as a YouTube narrator speaks.",
        "fil" => "Natural spoken Filipino (Tagalog, Taglish where Filipinos would use English tech words), as a YouTube narrator speaks.",
        "id" => "Natural spoken Indonesian, as a friendly YouTube narrator speaks.",
        "ru" => "Natural spoken Russian, as a YouTube narrator speaks.",
        "es" => "Natural, neutral spoken Spanish (understood across Latin America and Spain), as a YouTube narrator speaks.",
        "pt" => "Natural spoken Brazilian Portuguese, as a YouTube narrator speaks.",
        _ => "Natural spoken language, as a friendly YouTube narrator speaks it.",
    }
}

/// The Unicode blocks a language's text is mostly in (`None`: Latin or any).
pub fn script_of(code: &str) -> Option<&'static [(u32, u32)]> {
    Some(match code {
        "hi" | "mr" | "ne" => &[(0x0900, 0x097F)],
        "bn" | "as" => &[(0x0980, 0x09FF)],
        "pa" => &[(0x0A00, 0x0A7F)],
        "gu" => &[(0x0A80, 0x0AFF)],
        "or" => &[(0x0B00, 0x0B7F)],
        "ta" => &[(0x0B80, 0x0BFF)],
        "te" => &[(0x0C00, 0x0C7F)],
        "kn" => &[(0x0C80, 0x0CFF)],
        "ml" => &[(0x0D00, 0x0D7F)],
        "ar" => &[(0x0600, 0x06FF), (0x0750, 0x077F)],
        "he" => &[(0x0590, 0x05FF)],
        "ru" => &[(0x0400, 0x04FF)],
        "el" => &[(0x0370, 0x03FF)],
        "th" => &[(0x0E00, 0x0E7F)],
        "lo" => &[(0x0E80, 0x0EFF)],
        "km" => &[(0x1780, 0x17FF)],
        "my" => &[(0x1000, 0x109F)],
        "ja" => &[(0x3040, 0x30FF), (0x4E00, 0x9FFF), (0x3400, 0x4DBF)],
        "zh" => &[(0x4E00, 0x9FFF), (0x3400, 0x4DBF)],
        "ko" => &[(0xAC00, 0xD7AF), (0x1100, 0x11FF), (0x3130, 0x318F)],
        _ => return None,
    })
}

/// `text` is written in `code`'s script: at least half of its letters (outside the glossary's
/// Latin terms) are in its blocks. Languages written in Latin letters pass when most letters
/// are Latin.
pub fn in_script(text: &str, code: &str, glossary: &[(String, String)]) -> bool {
    let mut t = text.to_string();
    for (k, w) in glossary {
        t = t.replace(k.as_str(), " ").replace(w.as_str(), " ");
    }
    let letters: Vec<char> = t.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        // only glossary terms: fine
        return text.chars().any(char::is_alphanumeric);
    }
    let inside = match script_of(code) {
        Some(blocks) => letters.iter().filter(|c| blocks.iter().any(|(a, b)| (*a..=*b).contains(&(**c as u32)))).count(),
        None => letters.iter().filter(|c| c.is_ascii_alphabetic() || ('\u{00C0}'..='\u{024F}').contains(*c) || ('\u{1E00}'..='\u{1EFF}').contains(*c)).count(),
    };
    inside * 2 >= letters.len()
}

/// The system prompt for translating into `target`.
fn system(req: &Request<'_>) -> String {
    let t = req.target;
    format!(
        "You translate the voice-over of a YouTube video into {name} ({native}) for a dub: the same narrator will read your lines aloud over the video, each in the time its line had.\n\
         - {hint}\n\
         - Keep the meaning and every fact: names, numbers, units, places. Add nothing.\n\
         - Keep names and brand names exactly as the glossary writes them; others in their usual form for {name} listeners.\n\
         - Write numbers, years, units and symbols as words, the way they are said in {name}: no digits.\n\
         - Fit the time: each line has a budget of spoken characters (letters, not spaces or punctuation). Stay within it; say it more briefly rather than run over.\n\
         - One line out for each line in, in order. No notes, quotes, numbering or explanations.\n\
         Answer with JSON only: {{\"lines\": [\"...\", ...]}}.",
        name = t.name,
        native = t.native,
        hint = style_hint(&t.code),
    )
}

/// The glossary terms of a batch: those its lines contain; when the lines are written in another
/// script than the terms (a Malayalam line saying a product's name in Malayalam letters), every
/// term, as names that may be said in them.
fn glossary_block(req: &Request<'_>, texts: &[&str]) -> String {
    let fmt = |(k, w): &(String, String)| if k == w { k.to_string() } else { format!("{k} = {w}") };
    let used: Vec<String> = req.glossary.iter().filter(|(k, _)| texts.iter().any(|t| t.contains(k.as_str()))).take(MAX_TERMS).map(fmt).collect();
    let other_script = texts.iter().any(|t| t.chars().filter(|c| c.is_alphabetic()).any(|c| !c.is_ascii() && !('\u{00C0}'..='\u{024F}').contains(&c)));
    if used.is_empty() && other_script && !req.glossary.is_empty() {
        let all: Vec<String> = req.glossary.iter().take(MAX_TERMS).map(fmt).collect();
        return format!("Names that may be said in these lines (written in another script there): write them exactly as {}\n\n", all.join("; "));
    }
    if used.is_empty() { String::new() } else { format!("Glossary (keep as written): {}\n\n", used.join("; ")) }
}

/// The lines of an answer (`{"lines": [...]}`, a bare list, or `{"1": …}`), each tidied.
pub fn answer_lines(v: &Value, n: usize) -> Vec<Option<String>> {
    let list: Vec<Value> = match v.get("lines").or(v.get("translations")) {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(o)) => (1..=n).map(|i| o.get(&i.to_string()).cloned().unwrap_or(Value::Null)).collect(),
        _ => match v {
            Value::Array(a) => a.clone(),
            Value::Object(o) => (1..=n).map(|i| o.get(&i.to_string()).cloned().unwrap_or(Value::Null)).collect(),
            _ => Vec::new(),
        },
    };
    (0..n)
        .map(|i| {
            let item = list.get(i)?;
            let s = item.as_str().map(str::to_string).or_else(|| item.get("text").and_then(Value::as_str).map(str::to_string))?;
            let s = tidy(&s);
            s.chars().any(char::is_alphanumeric).then_some(s)
        })
        .collect()
}

/// One clean line: no quotes, list numbers, labels or line breaks.
fn tidy(s: &str) -> String {
    let s = s.replace(['\n', '\r', '"', '“', '”', '«', '»'], " ");
    let mut t = s.trim();
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if (1..=2).contains(&digits)
        && let Some(rest) = t.get(digits..).and_then(|r| r.strip_prefix(['.', ')']))
        && rest.starts_with(char::is_whitespace)
    {
        t = rest.trim();
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// AutoCut's translator for dub packs (see the module docs).
pub struct DubTranslator {
    config: Config,
    /// The model, once chosen (tests: given).
    model: Mutex<Option<Arc<dyn ChatModel>>>,
    /// The Ollama client behind it, to unload.
    ollama: Mutex<Option<Ollama>>,
    /// The user's approved English → Malayalam pairs.
    examples: Vec<ml_translate::Pair>,
}

impl DubTranslator {
    /// The translator for the host: models from `config`, chosen at the first request.
    pub fn new(config: Config) -> Self {
        let examples = ml_translate::examples_path().and_then(|p| ml_translate::load_examples(&p).ok()).unwrap_or_default();
        Self { config, model: Mutex::new(None), ollama: Mutex::new(None), examples }
    }

    /// A translator with this model (tests, scripting).
    pub fn with_model(model: Arc<dyn ChatModel>) -> Self {
        Self { config: Config::default(), model: Mutex::new(Some(model)), ollama: Mutex::new(None), examples: Vec::new() }
    }

    /// The model: chosen once from what Ollama has installed.
    fn model(&self) -> Result<Arc<dyn ChatModel>, AutoCutError> {
        let mut g = self.model.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(m) = g.as_ref() {
            return Ok(m.clone());
        }
        let probe = Ollama::new(&self.config.ollama_host, &self.config.script_model, self.config.http_timeout);
        let have = probe.models()?;
        let wanted: Vec<String> = std::env::var("AUTOCUT_DUB_MODEL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .into_iter()
            .chain([self.config.script_model.clone()])
            .chain(PREFERRED.iter().map(|s| s.to_string()))
            .collect();
        let name = wanted.iter().find(|w| have.iter().any(|h| h == *w || h.trim_end_matches(":latest") == w.as_str())).cloned().ok_or_else(|| {
            AutoCutError::Llm(format!(
                "no translation model in Ollama: install one yourself (e.g. `ollama pull gemma3:12b`) or set AUTOCUT_DUB_MODEL; installed: {}",
                if have.is_empty() { "none".to_string() } else { have.join(", ") }
            ))
        })?;
        let o = Ollama::new(&self.config.ollama_host, &name, self.config.http_timeout.max(std::time::Duration::from_secs(300))).with_context(CONTEXT);
        let m: Arc<dyn ChatModel> = Arc::new(o.clone());
        *self.ollama.lock().unwrap_or_else(PoisonError::into_inner) = Some(o);
        *g = Some(m.clone());
        Ok(m)
    }

    fn run<T>(fut: impl std::future::Future<Output = T>) -> Result<T, AutoCutError> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| AutoCutError::Other(format!("runtime: {e}")))?;
        Ok(rt.block_on(fut))
    }

    /// One batch through the general prompt; `None` where the model wrote nothing usable.
    fn batch(&self, model: &dyn ChatModel, req: &Request<'_>, asks: &[&Ask]) -> Vec<Option<String>> {
        let texts: Vec<&str> = asks.iter().map(|a| a.text.as_str()).collect();
        let items = asks
            .iter()
            .enumerate()
            .map(|(i, a)| match &a.previous {
                Some(p) => format!(
                    "{}. ({}) \"{}\"\n   Your last line was too long to say in its time: \"{}\". Rewrite it in at most {} spoken characters, keeping the core meaning.",
                    i + 1,
                    req.source_name,
                    a.text,
                    p,
                    a.max_chars
                ),
                None => format!("{}. \"{}\"\n   budget: {} spoken characters", i + 1, a.text, a.max_chars),
            })
            .collect::<Vec<_>>()
            .join("\n");
        let user = format!(
            "Video: \"{}\"\n\n{}Translate each {} line below into spoken {}.\n\n{items}\n\nJSON: {{\"lines\": [\"<{} of 1>\", …]}} with exactly {} lines, in order.",
            req.title,
            glossary_block(req, &texts),
            if req.source_name.is_empty() { "voice-over" } else { req.source_name },
            req.target.name,
            req.target.name,
            asks.len()
        );
        let answer = Self::run(model.complete_json(&system(req), &user, &[]));
        let got = match answer {
            Ok(Ok(v)) => answer_lines(&v, asks.len()),
            _ => vec![None; asks.len()],
        };
        got.into_iter().map(|g| g.filter(|t| in_script(t, &req.target.code, req.glossary))).collect()
    }
}

impl Translator for DubTranslator {
    fn id(&self) -> String {
        match self.model.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            Some(m) => m.id(),
            None => "ollama (chosen at the first request)".into(),
        }
    }

    fn translate(&self, req: &Request<'_>, progress: &mut dyn FnMut(&str)) -> Result<Vec<Option<String>>, String> {
        let model = self.model().map_err(|e| e.to_string())?;
        let n = req.lines.len();
        let mut out: Vec<Option<String>> = vec![None; n];
        // English into Malayalam: the spoken-Malayalam writer, with the user's pairs and the lint
        if req.target.code == "ml" && req.source == "en" && req.lines.iter().all(|a| a.previous.is_none()) {
            let plan = json!({
                "entries": (0..n).map(|i| json!({"label": format!("L{}", i + 1)})).collect::<Vec<_>>(),
                "script": {"lines": req.lines.iter().map(|a| a.text.clone()).collect::<Vec<_>>()},
            });
            let settings = ml_translate::Settings { examples: self.examples.clone(), ..Default::default() };
            let mut say = |m: &str| progress(m);
            if let Ok(Ok(t)) = Self::run(ml_translate::translate(model.as_ref(), &plan, &settings, &mut say)) {
                for l in t.lines.into_iter().filter(|l| l.error.is_none() && !l.malayalam.is_empty()) {
                    if let Some(slot) =
                        l.part.strip_prefix('L').and_then(|k| k.parse::<usize>().ok()).and_then(|k| k.checked_sub(1)).and_then(|i| out.get_mut(i))
                    {
                        *slot = Some(l.malayalam);
                    }
                }
            }
        } else {
            let asks: Vec<&Ask> = req.lines.iter().collect();
            for (b, chunk) in asks.chunks(BATCH).enumerate() {
                progress(&format!("{}/{n}", (b * BATCH + chunk.len()).min(n)));
                for (k, got) in self.batch(model.as_ref(), req, chunk).into_iter().enumerate() {
                    if let Some(slot) = out.get_mut(b * BATCH + k) {
                        *slot = got;
                    }
                }
            }
        }
        // what did not come (or came in the wrong script): once more, line by line
        for i in 0..n {
            if out.get(i).is_some_and(Option::is_some) {
                continue;
            }
            let Some(a) = req.lines.get(i) else { continue };
            progress(&format!("line {} again", i + 1));
            if let Some(t) = self.batch(model.as_ref(), req, &[a]).into_iter().next().flatten()
                && let Some(slot) = out.get_mut(i)
            {
                *slot = Some(t);
            }
        }
        Ok(out)
    }

    fn release(&self) {
        if let Some(o) = self.ollama.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            let _ = o.unload();
        }
    }
}

/// The translator hosts install as the session's `dub.translator` (cheap: no network until the
/// first request).
pub fn translator() -> Arc<dyn Translator> {
    Arc::new(DubTranslator::new(Config::from_env()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::FnModel;

    fn lang(code: &str) -> &'static filmcraft_engine::dub::Language {
        filmcraft_engine::dub::language(code).unwrap()
    }

    #[test]
    fn scripts_are_told_apart() {
        assert!(in_script("यह एक परीक्षण है", "hi", &[]));
        assert!(!in_script("This is a test", "hi", &[]));
        assert!(in_script("AutoCut है", "hi", &[("AutoCut".into(), "AutoCut".into())]));
        assert!(in_script("Hola amigos", "es", &[]));
        assert!(!in_script("नमस्ते दोस्तों", "es", &[]));
        assert!(in_script("これはテストです", "ja", &[]));
        assert!(in_script("Xin chào các bạn", "vi", &[]));
        assert!(!in_script("", "vi", &[]));
    }

    #[test]
    fn answers_are_read_in_every_shape() {
        assert_eq!(answer_lines(&json!({"lines": ["1. Hola", "Adiós"]}), 2), vec![Some("Hola".into()), Some("Adiós".into())]);
        assert_eq!(answer_lines(&json!({"1": "a", "2": "b"}), 2), vec![Some("a".into()), Some("b".into())]);
        assert_eq!(answer_lines(&json!(["x"]), 2), vec![Some("x".into()), None]);
        assert_eq!(answer_lines(&json!("nonsense"), 1), vec![None]);
        assert_eq!(answer_lines(&json!({"lines": [{"text": "hi\nthere"}]}), 1), vec![Some("hi there".into())]);
    }

    #[test]
    fn lines_are_translated_with_budgets_and_the_glossary_and_retried_one_by_one() {
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let a2 = asked.clone();
        let model = FnModel::new("fake", move |_sys, user, _| {
            a2.lock().unwrap().push(user.to_string());
            // the batch answers in the wrong script; the single retry in Spanish
            if user.contains("exactly 2 lines") {
                Ok(json!({"lines": ["नमस्ते", "Segunda línea con AutoCut"]}))
            } else {
                Ok(json!({"lines": ["Primera línea"]}))
            }
        });
        let t = DubTranslator::with_model(Arc::new(model));
        let asks = vec![
            Ask { text: "First line.".into(), max_chars: 20, previous: None },
            Ask { text: "Second line with AutoCut.".into(), max_chars: 30, previous: None },
        ];
        let glossary = vec![("AutoCut".to_string(), "AutoCut".to_string())];
        let req = Request { source: "en", source_name: "English", target: lang("es"), lines: &asks, glossary: &glossary, title: "A video" };
        let got = t.translate(&req, &mut |_| {}).unwrap();
        assert_eq!(got, vec![Some("Primera línea".into()), Some("Segunda línea con AutoCut".into())]);
        let asked = asked.lock().unwrap();
        assert!(asked[0].contains("budget: 20 spoken characters") && asked[0].contains("Glossary (keep as written): AutoCut"), "{}", asked[0]);
        assert_eq!(asked.len(), 2, "one batch, one retry");
        assert_eq!(t.id(), "fake");
    }

    #[test]
    fn names_reach_lines_written_in_another_script() {
        let g = vec![("FilmCraft".to_string(), "FilmCraft".to_string()), ("Premiere Pro".to_string(), "Premiere Pro".to_string())];
        let asks = vec![Ask { text: "ഇത് ഫിലിംക്രാഫ്റ്റ് ആണ്".into(), max_chars: 30, previous: None }];
        let req = Request { source: "ml", source_name: "Malayalam", target: lang("es"), lines: &asks, glossary: &g, title: "" };
        let b = glossary_block(&req, &["ഇത് ഫിലിംക്രാഫ്റ്റ് ആണ്"]);
        assert!(b.contains("Names that may be said") && b.contains("FilmCraft") && b.contains("Premiere Pro"), "{b}");
        // a Latin line gets only the terms it has
        assert_eq!(glossary_block(&req, &["Hello FilmCraft"]), "Glossary (keep as written): FilmCraft\n\n");
        assert_eq!(glossary_block(&req, &["Hello there"]), "");
    }

    #[test]
    fn a_shorter_line_is_asked_with_the_old_one() {
        let asked = Arc::new(Mutex::new(String::new()));
        let a2 = asked.clone();
        let model = FnModel::new("fake", move |_, user, _| {
            *a2.lock().unwrap() = user.to_string();
            Ok(json!({"lines": ["Corta"]}))
        });
        let t = DubTranslator::with_model(Arc::new(model));
        let asks = vec![Ask { text: "A long English line.".into(), max_chars: 8, previous: Some("Una línea muy larga".into()) }];
        let req = Request { source: "en", source_name: "English", target: lang("es"), lines: &asks, glossary: &[], title: "" };
        assert_eq!(t.translate(&req, &mut |_| {}).unwrap(), vec![Some("Corta".into())]);
        let u = asked.lock().unwrap();
        assert!(u.contains("too long") && u.contains("Una línea muy larga") && u.contains("at most 8"), "{u}");
    }

    #[test]
    fn a_model_that_fails_leaves_lines_untranslated_not_a_crash() {
        let model = FnModel::new("broken", |_, _, _| Err(AutoCutError::Llm("down".into())));
        let t = DubTranslator::with_model(Arc::new(model));
        let asks = vec![Ask { text: "x".into(), max_chars: 4, previous: None }];
        let req = Request { source: "en", source_name: "English", target: lang("ja"), lines: &asks, glossary: &[], title: "" };
        assert_eq!(t.translate(&req, &mut |_| {}).unwrap(), vec![None]);
        t.release();
    }
}
