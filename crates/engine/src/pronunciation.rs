//! The pronunciation lexicon of cloned narration: words a voice says wrongly, and how to write
//! them so it says them right ([`filmcraft_tts::lexicon`]).
//!
//! | command | does |
//! |---|---|
//! | `tts.pronunciation` | `{}`: the lexicon (the user's words per language, how many the built-in Malayalam table has, where the file is). `set: {"word", "say"}` with `language` (`ml`, the default, or `en`) adds or replaces a word; `remove: "<word>"` removes one; `text` (with `language`) shows how a script would be read and which words were respelled. Narrations read after a change use it; their subtitles keep the script as written |
//!
//! The user's words are kept in `<data dir>/pronunciation.json`
//! (`{"version": 1, "ml": {"anycubic": "എനി ക്യൂബിക്"}, "en": {"gitex": "Jai-tex"}}`), read again
//! whenever the file changes, so it can be edited by hand too. A file that cannot be read or has
//! a bad entry is not used (narration goes on with the built-in table) and `tts.pronunciation`
//! says what is wrong with it.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use filmcraft_tts::lexicon::{self, Lexicon};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{Result, Session};

const CMD: &str = "tts.pronunciation";
/// The lexicon's file in the data directory.
pub const FILE: &str = "pronunciation.json";
/// Largest lexicon file read (2 000 words a language of at most 48 + 160 characters fit well).
const MAX_BYTES: u64 = 4 << 20;

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: CMD,
        label: "Pronunciation Lexicon",
        menu: &[],
        shortcut: None,
        params: r#"{"language":"ml|en"? (default ml),"set":{"word":str,"say":str}? (how a cloned voice reads a word: Malayalam script for ml, a respelling for en),"remove":str?,"text":str? (show how a script would be read)}"#,
        enabled: always,
        run,
        journal: false,
    }]
}

/// Where the user's lexicon is kept.
pub fn path() -> Option<PathBuf> {
    crate::autosave::default_data_dir().map(|d| d.join(FILE))
}

/// The lexicon in `path`: `Ok(default)` when there is no file, an error for one that cannot be
/// used.
fn read(path: &std::path::Path) -> std::result::Result<Lexicon, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Lexicon::default()),
        Err(e) => return Err(format!("{FILE}: {e}")),
    };
    if meta.len() > MAX_BYTES {
        return Err(format!("{FILE} is too large for a lexicon"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{FILE}: {e}"))?;
    let lex: Lexicon = serde_json::from_slice(&bytes).map_err(|e| format!("{FILE}: {e}"))?;
    lex.check().map_err(|e| format!("{FILE}: {e}"))?;
    Ok(lex)
}

type Cached = (PathBuf, Option<(SystemTime, u64)>, Arc<Lexicon>, Option<String>);

fn cache() -> &'static Mutex<Option<Cached>> {
    static C: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// The user's lexicon (empty without a data directory or a usable file) and what is wrong with
/// its file, if anything. Read again when the file's time or size changes.
fn current() -> (Arc<Lexicon>, Option<String>) {
    let Some(path) = path() else { return (Arc::new(Lexicon::default()), None) };
    let stamp = std::fs::metadata(&path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    let mut g = cache().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((p, s, lex, problem)) = g.as_ref()
        && *p == path
        && *s == stamp
    {
        return (lex.clone(), problem.clone());
    }
    let (lex, problem) = match read(&path) {
        Ok(l) => (l, None),
        Err(e) => (Lexicon::default(), Some(e)),
    };
    let lex = Arc::new(lex);
    *g = Some((path, stamp, lex.clone(), problem.clone()));
    (lex, problem)
}

/// `text` as a cloned voice speaking `language` (a narration's tag) should read it: the words
/// of the lexicon respelled. Other languages, and texts with no such word, come back unchanged.
pub(crate) fn respelled(text: &str, language: &str) -> String {
    match lexicon::language_of(language) {
        Some(l) => applied(text, l, &current().0).text,
        None => text.to_string(),
    }
}

/// [`lexicon::apply`], and for Malayalam the Latin words the lexicon does not know written by
/// IndicXlit when it is installed (`tts.downloadCloneModel {"model": "indicxlit-en-indic"}`):
/// IndicF5 cannot read Latin letters. Only looked for when a word is left to write.
fn applied(text: &str, language: &str, lex: &Lexicon) -> lexicon::Applied {
    let a = lexicon::apply(text, language, lex);
    if language != "ml" || !a.text.chars().any(|c| c.is_ascii_alphabetic()) {
        return a;
    }
    match transliterator() {
        Some(write) => lexicon::apply_with(text, language, lex, Some(&*write)),
        None => a,
    }
}

/// How IndicXlit writes an English word in Malayalam script, when the model is installed.
#[cfg(feature = "neural-voices")]
fn transliterator() -> Option<Box<dyn Fn(&str) -> Option<String>>> {
    let x = filmcraft_tts::xlit::installed(&crate::transcript::models_dir()?)?;
    Some(Box::new(move |word: &str| x.word(word, "ml").ok()))
}

#[cfg(not(feature = "neural-voices"))]
fn transliterator() -> Option<Box<dyn Fn(&str) -> Option<String>>> {
    None
}

/// Whether IndicXlit is installed (without loading it).
fn transliteration_installed() -> bool {
    #[cfg(feature = "neural-voices")]
    {
        crate::transcript::models_dir().is_some_and(|d| filmcraft_tts::xlit::present(&d))
    }
    #[cfg(not(feature = "neural-voices"))]
    {
        false
    }
}

fn save(path: &std::path::Path, lex: &Lexicon) -> std::result::Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(lex).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(o) = p.as_object() {
        for k in o.keys() {
            if !["language", "set", "remove", "text"].contains(&k.as_str()) {
                return Err(bad(CMD, format!("unknown parameter `{k}` (language, set, remove, text)")));
            }
        }
    } else if !p.is_null() {
        return Err(bad(CMD, "parameters are an object"));
    }
    let language = match p.get("language") {
        None | Some(Value::Null) => "ml",
        Some(v) => v.as_str().and_then(lexicon::language_of).ok_or_else(|| bad(CMD, "`language` is \"ml\" or \"en\""))?,
    };
    let set = match p.get("set") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let (Some(word), Some(say)) = (str_p(v, "word"), str_p(v, "say")) else { return Err(bad(CMD, "`set` is {\"word\": …, \"say\": …}")) };
            Some((word, say))
        }
    };
    let remove = match p.get("remove") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad(CMD, "`remove` is a word"))?),
    };
    let text = match p.get("text") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().filter(|t| t.len() <= filmcraft_tts::MAX_TEXT_BYTES).ok_or_else(|| bad(CMD, "`text` is a script (at most 64 KB)"))?),
    };
    if set.is_some() && remove.is_some() {
        return Err(bad(CMD, "`set` or `remove`, not both"));
    }
    let path = path();
    let (mut lex, mut problem) = current();
    let mut changed = Value::Null;
    if set.is_some() || remove.is_some() {
        let path = path.as_ref().ok_or_else(|| bad(CMD, "no data directory to keep the lexicon in"))?;
        if let Some(why) = &problem {
            // never write over a file that could not be read: its words would be lost
            return Err(bad(CMD, format!("the lexicon file cannot be used, so it is not changed ({why}): fix or remove it")));
        }
        let mut next = (*lex).clone();
        if let Some((word, say)) = set {
            let key = next.set(language, word, say).map_err(|e| bad(CMD, e.to_string()))?;
            changed = json!({"set": key, "say": say.trim()});
        }
        if let Some(word) = remove {
            if !next.remove(language, word) {
                return Err(bad(CMD, format!("`{word}` is not in the {language} lexicon")));
            }
            changed = json!({"removed": lexicon::key(word)});
        }
        save(path, &next).map_err(|e| bad(CMD, format!("the lexicon could not be saved: {e}")))?;
        // read it again whatever the file's time says
        *cache().lock().unwrap_or_else(PoisonError::into_inner) = None;
        // readings kept in memory were made with the old words
        crate::narration::forget_readings(s);
        (lex, problem) = current();
    }
    let mut out = json!({
        "path": path.as_ref().map(|p| p.display().to_string()),
        "ml": lex.ml,
        "en": lex.en,
        "builtIn": {"ml": lexicon::builtin().len()},
        "limits": {"words": lexicon::MAX_ENTRIES, "wordChars": lexicon::MAX_WORD, "sayChars": lexicon::MAX_SAY},
        // Latin words neither table knows are written by IndicXlit when it is installed
        "transliteration": {"model": filmcraft_tts::catalog::INDICXLIT.id, "installed": transliteration_installed()},
    });
    if let Some(why) = problem {
        out["problem"] = json!(why);
    }
    if !changed.is_null() {
        out["changed"] = changed;
    }
    if let Some(t) = text {
        let a = applied(t, language, &lex);
        out["read"] = json!({"language": language, "text": a.text, "respelled": a.used.iter().map(|(w, s)| json!({"word": w, "say": s})).collect::<Vec<_>>()});
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lexicon_is_listed_set_used_and_removed() {
        // a test binary has its own temporary data directory
        let mut s = Session::default();
        let file = path().unwrap();
        let _ = std::fs::remove_file(&file);
        let v = run(&mut s, &json!({})).unwrap();
        assert!(v["ml"].as_object().unwrap().is_empty() && v["builtIn"]["ml"].as_u64().unwrap() > 20, "{v}");
        // the built-in table reads Latin tech words without any file
        assert_eq!(respelled("ഇത് Anycubic-ന്റെ printer ആണ്.", "ml-IN"), "ഇത് എനി ക്യൂബിക്കിന്റെ പ്രിന്റർ ആണ്.");
        assert_eq!(respelled("An Anycubic printer.", "en-US"), "An Anycubic printer.");
        assert_eq!(respelled("Anycubic", "fr-FR"), "Anycubic");

        let v = run(&mut s, &json!({"set": {"word": "Zzqlix", "say": "സിക്ലിക്സ്"}, "text": "Zzqlix-ന്റെ വണ്ടി"})).unwrap();
        assert_eq!(v["changed"]["set"], "zzqlix");
        assert_eq!(v["read"]["text"], "സിക്ലിക്സിന്റെ വണ്ടി");
        assert_eq!(v["read"]["respelled"][0]["word"], "zzqlix");
        assert_eq!(respelled("ZZQLIX വന്നു", "ml"), "സിക്ലിക്സ് വന്നു");
        run(&mut s, &json!({"language": "en", "set": {"word": "QQTEX", "say": "Cue-tex"}})).unwrap();
        assert_eq!(respelled("At QQTEX.", "en-US"), "At Cue-tex.");
        // the file is plain JSON, and an edit by hand is picked up
        let on_disk: Lexicon = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(on_disk.en.get("qqtex").map(String::as_str), Some("Cue-tex"));

        let v = run(&mut s, &json!({"remove": "zzqlix"})).unwrap();
        assert_eq!(v["changed"]["removed"], "zzqlix");
        assert_eq!(respelled("Zzqlix", "ml"), "Zzqlix");
        assert!(run(&mut s, &json!({"remove": "zzqlix"})).is_err());

        // hostile requests are refused and change nothing
        let before = std::fs::read(&file).unwrap();
        for bad in [
            json!({"language": "fr"}),
            json!({"language": 3}),
            json!({"set": "x"}),
            json!({"set": {"word": "x"}}),
            json!({"set": {"word": "x", "say": "latin"}}),
            json!({"set": {"word": "", "say": "ക"}}),
            json!({"set": {"word": "x".repeat(500), "say": "ക"}}),
            json!({"set": {"word": "a", "say": "ക"}, "remove": "a"}),
            json!({"remove": 7}),
            json!({"text": 7}),
            json!({"nope": true}),
            json!([1]),
        ] {
            assert!(run(&mut s, &bad).is_err(), "{bad}");
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);

        // a broken file is reported, not used and never written over
        std::fs::write(&file, b"{ not json").unwrap();
        let v = run(&mut s, &json!({})).unwrap();
        assert!(v["problem"].as_str().is_some_and(|p| p.contains(FILE)), "{v}");
        assert_eq!(respelled("At QQTEX.", "en"), "At QQTEX.");
        assert!(run(&mut s, &json!({"set": {"word": "x", "say": "ക"}})).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"{ not json");
        std::fs::write(&file, r#"{"version": 1, "ml": {"Upper": "അപ്പർ"}}"#).unwrap();
        assert!(run(&mut s, &json!({})).unwrap()["problem"].is_string());
        let _ = std::fs::remove_file(&file);
        assert!(run(&mut s, &json!({})).unwrap().get("problem").is_none());
    }
}
