//! The pronunciation lexicon: words a cloned voice says wrongly, and how to write them so it
//! says them right.
//!
//! A cloned voice reads characters, not a dictionary. IndicF5 was trained on Indian-language
//! text, so a Latin word left in a Malayalam script ("Anycubic", "WiFi") comes out as a guess,
//! and a long brand name written as one Malayalam word can blur. The lexicon rewrites such words
//! before the voice reads them:
//!
//! - **Malayalam** ([`Lexicon::ml`]): a word as the script writes it — in Latin letters
//!   ("Anycubic") or in Malayalam script ("എനിക്യൂബിക്") — and how the voice should read it, in
//!   Malayalam script ("എനി ക്യൂബിക്"). A small built-in table ([`builtin`]) covers common
//!   English tech words and names written in Latin letters; the user's entries win over it.
//! - **English** ([`Lexicon::en`]): a word and its respelling ("GITEX" → "Jai-tex").
//!
//! [`apply`] rewrites a script: Latin entries match whole words whatever their case, and a
//! Malayalam suffix written after one (`Anycubic-ന്റെ`, `WiFi-യിൽ`) joins the respelling with the
//! sandhi Malayalam writes; an entry in Malayalam script matches at the start of a word and
//! keeps the rest of the word (its suffix). Pause markers and style tags (`[pause 1s]`,
//! `[excited]`) are never touched. The subtitles keep the script as written: only the voice
//! reads the respelling.
//!
//! The engine keeps the user's lexicon in `<data>/pronunciation.json` (`tts.pronunciation`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::TtsError;

/// The file format's version.
pub const VERSION: u32 = 1;
/// Most entries a language holds.
pub const MAX_ENTRIES: usize = 2000;
/// Longest word, characters.
pub const MAX_WORD: usize = 48;
/// Longest respelling, characters.
pub const MAX_SAY: usize = 160;
/// Shortest entry written in Malayalam script, characters (it matches the start of a word).
pub const MIN_MALAYALAM_WORD: usize = 3;
/// A bracketed marker is at most this long (as `crate::script` scans them).
const MARKER_CHARS: usize = 64;

/// The user's pronunciation lexicon (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lexicon {
    pub version: u32,
    /// Malayalam narration: a word as written → how the voice reads it, in Malayalam script.
    pub ml: BTreeMap<String, String>,
    /// English narration: a word → its respelling.
    pub en: BTreeMap<String, String>,
}

/// The lexicon's languages.
pub const LANGUAGES: [&str; 2] = ["ml", "en"];

/// `language` as the lexicon names it: `ml` for a Malayalam tag, `en` for an English one.
pub fn language_of(tag: &str) -> Option<&'static str> {
    let t = tag.trim().to_ascii_lowercase().replace('_', "-");
    if crate::malayalam::is_tag(&t) {
        Some("ml")
    } else if t == "en" || t.starts_with("en-") {
        Some("en")
    } else {
        None
    }
}

fn is_malayalam(c: char) -> bool {
    ('\u{0D00}'..='\u{0D7F}').contains(&c)
}

/// A character of a word: a letter or digit of any script, or a Malayalam sign.
fn wordish(c: char) -> bool {
    c.is_alphanumeric() || is_malayalam(c)
}

/// `word` as entries are keyed: trimmed, canonical Malayalam spelling, ASCII in lower case.
pub fn key(word: &str) -> String {
    crate::malayalam::canonical(word.trim()).chars().map(|c| c.to_ascii_lowercase()).collect()
}

/// An entry checked: the word and the respelling as they are kept.
fn checked(language: &str, word: &str, say: &str) -> Result<(String, String), TtsError> {
    let bad = |m: String| Err(TtsError::Invalid(m));
    if !LANGUAGES.contains(&language) {
        return bad(format!("the pronunciation lexicon has `ml` and `en`, not `{language}`"));
    }
    let (word, say) = (key(word), say.trim().to_string());
    let plain = |s: &str| !s.chars().any(|c| c.is_control() || matches!(c, '[' | ']'));
    if word.is_empty() || word.chars().count() > MAX_WORD || !word.chars().any(char::is_alphanumeric) || !plain(&word) {
        return bad(format!("a lexicon word is 1–{MAX_WORD} characters with a letter or digit, without brackets"));
    }
    if say.is_empty() || say.chars().count() > MAX_SAY || !say.chars().any(char::is_alphanumeric) || !plain(&say) {
        return bad(format!("how a word is said is 1–{MAX_SAY} characters with a letter, without brackets"));
    }
    if language == "ml" {
        if say.chars().any(|c| c.is_ascii_alphabetic()) || !say.chars().any(|c| is_malayalam(c) && c.is_alphabetic()) {
            return bad("a Malayalam respelling is written in Malayalam script (the voice reads no Latin letters)".into());
        }
        let latin = word.chars().any(|c| c.is_ascii_alphabetic());
        if !latin && word.chars().count() < MIN_MALAYALAM_WORD {
            return bad(format!("a word in Malayalam script needs at least {MIN_MALAYALAM_WORD} characters (it matches the start of a word)"));
        }
        if latin && word.chars().any(is_malayalam) {
            return bad("a lexicon word is written in one script".into());
        }
    }
    Ok((word, say))
}

impl Lexicon {
    /// The entries of `language` (`ml` or `en`).
    pub fn table(&self, language: &str) -> Option<&BTreeMap<String, String>> {
        match language {
            "ml" => Some(&self.ml),
            "en" => Some(&self.en),
            _ => None,
        }
    }

    /// Every entry checked (a file read from disk): a bad one is an error that names it.
    pub fn check(&self) -> Result<(), TtsError> {
        if self.version > VERSION {
            return Err(TtsError::Invalid(format!("the pronunciation lexicon is version {} (this build reads up to {VERSION})", self.version)));
        }
        for language in LANGUAGES {
            let Some(t) = self.table(language) else { continue };
            if t.len() > MAX_ENTRIES {
                return Err(TtsError::Invalid(format!("the pronunciation lexicon holds at most {MAX_ENTRIES} words a language")));
            }
            for (w, s) in t {
                let (k, _) = checked(language, w, s).map_err(|e| TtsError::Invalid(format!("lexicon word `{w}`: {e}")))?;
                if k != *w {
                    return Err(TtsError::Invalid(format!("lexicon word `{w}` is not in its key form (`{k}`)")));
                }
            }
        }
        Ok(())
    }

    /// Add or replace an entry; the word as it is keyed.
    pub fn set(&mut self, language: &str, word: &str, say: &str) -> Result<String, TtsError> {
        let (k, say) = checked(language, word, say)?;
        let table = if language == "ml" { &mut self.ml } else { &mut self.en };
        if !table.contains_key(&k) && table.len() >= MAX_ENTRIES {
            return Err(TtsError::Invalid(format!("the pronunciation lexicon holds at most {MAX_ENTRIES} words a language")));
        }
        table.insert(k.clone(), say);
        self.version = VERSION;
        Ok(k)
    }

    /// Remove an entry; whether it was there.
    pub fn remove(&mut self, language: &str, word: &str) -> bool {
        let k = key(word);
        match language {
            "ml" => self.ml.remove(&k).is_some(),
            "en" => self.en.remove(&k).is_some(),
            _ => false,
        }
    }
}

/// Common English tech words and names, written in Latin letters, as a Malayalam voice should
/// read them (original transliterations by sound, lower-case keys). The user's lexicon wins.
pub fn builtin() -> &'static [(&'static str, &'static str)] {
    &[
        ("amazon", "ആമസോൺ"),
        ("android", "ആൻഡ്രോയിഡ്"),
        ("anycubic", "എനി ക്യൂബിക്"),
        ("app", "ആപ്പ്"),
        ("apple", "ആപ്പിൾ"),
        ("bambu", "ബാംബു"),
        ("batman", "ബാറ്റ്മാൻ"),
        ("battery", "ബാറ്ററി"),
        ("bluetooth", "ബ്ലൂടൂത്ത്"),
        ("camera", "ക്യാമറ"),
        ("channel", "ചാനൽ"),
        ("charger", "ചാർജർ"),
        ("comment", "കമന്റ്"),
        ("creality", "ക്രിയാലിറ്റി"),
        ("design", "ഡിസൈൻ"),
        ("display", "ഡിസ്പ്ലേ"),
        ("drone", "ഡ്രോൺ"),
        ("dubai", "ദുബായ്"),
        ("facebook", "ഫേസ്ബുക്ക്"),
        ("filament", "ഫിലമെന്റ്"),
        ("google", "ഗൂഗിൾ"),
        ("hardware", "ഹാർഡ്വെയർ"),
        ("instagram", "ഇൻസ്റ്റഗ്രാം"),
        ("ipad", "ഐപാഡ്"),
        ("iphone", "ഐഫോൺ"),
        ("laptop", "ലാപ്ടോപ്പ്"),
        ("max", "മാക്സ്"),
        ("microsoft", "മൈക്രോസോഫ്റ്റ്"),
        ("mini", "മിനി"),
        ("model", "മോഡൽ"),
        ("online", "ഓൺലൈൻ"),
        ("phone", "ഫോൺ"),
        ("plus", "പ്ലസ്"),
        ("print", "പ്രിന്റ്"),
        ("printer", "പ്രിന്റർ"),
        ("pro", "പ്രോ"),
        ("prusa", "പ്രൂസ"),
        ("quality", "ക്വാളിറ്റി"),
        ("robot", "റോബോട്ട്"),
        ("samsung", "സാംസങ്"),
        ("screen", "സ്ക്രീൻ"),
        ("software", "സോഫ്റ്റ്വെയർ"),
        ("speed", "സ്പീഡ്"),
        ("subscribe", "സബ്സ്ക്രൈബ്"),
        ("tesla", "ടെസ്ല"),
        ("update", "അപ്ഡേറ്റ്"),
        ("video", "വീഡിയോ"),
        ("whatsapp", "വാട്സാപ്പ്"),
        ("wi-fi", "വൈഫൈ"),
        ("wifi", "വൈഫൈ"),
        ("windows", "വിൻഡോസ്"),
        ("youtube", "യൂട്യൂബ്"),
    ]
}

/// A script rewritten by the lexicon, and the entries used (word → respelling, each once).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub text: String,
    pub used: Vec<(String, String)>,
}

/// `text` with the words of the lexicon respelled for a voice speaking `language` (`ml` or `en`;
/// any other language: unchanged). See the module docs for how entries match.
pub fn apply(text: &str, language: &str, user: &Lexicon) -> Applied {
    apply_with(text, language, user, None)
}

/// A run of ASCII letters and digits is an English word a transliterator may write in another
/// script: letters only, 2 to [`MAX_LATIN_WORD`] of them, and not an acronym (all capitals, at
/// most eight: the voices' front ends spell those letter by letter; a run with a digit is a
/// code, spelled too).
pub fn latin_word(run: &str) -> bool {
    let n = run.chars().count();
    let acronym = n <= 8 && run.chars().all(|c| c.is_ascii_uppercase());
    run.chars().all(|c| c.is_ascii_alphabetic()) && (2..=MAX_LATIN_WORD).contains(&n) && !acronym
}

/// Longest Latin word handed to a transliterator, letters.
pub const MAX_LATIN_WORD: usize = 40;

/// [`apply`], and for a Malayalam voice every Latin word the lexicon does not know
/// ([`latin_word`]) written as `other` writes it (a transliterator: `crate::xlit`), its
/// Malayalam suffix joined as a lexicon word's is. A word `other` returns nothing for, or
/// anything but Malayalam script, is left as it is. The words `other` wrote are in `used` too.
pub fn apply_with(text: &str, language: &str, user: &Lexicon, other: Option<&dyn Fn(&str) -> Option<String>>) -> Applied {
    let other = other.filter(|_| language == "ml");
    let Some(table) = user.table(language) else { return Applied { text: text.to_string(), used: Vec::new() } };
    // the entries by their first character, longest first (the user's over the built-in)
    let mut entries: Vec<(Vec<char>, &str)> = table.iter().map(|(w, s)| (w.chars().collect(), s.as_str())).collect();
    if language == "ml" {
        entries.extend(builtin().iter().filter(|(w, _)| !table.contains_key(*w)).map(|(w, s)| (w.chars().collect(), *s)));
    }
    if entries.is_empty() && other.is_none() {
        return Applied { text: text.to_string(), used: Vec::new() };
    }
    entries.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    let mut by_first: BTreeMap<char, Vec<usize>> = BTreeMap::new();
    for (i, (w, _)) in entries.iter().enumerate() {
        if let Some(c) = w.first() {
            by_first.entry(*c).or_default().push(i);
        }
    }
    // Malayalam is matched in its canonical spelling (as the entries are keyed)
    let chars: Vec<char> = if language == "ml" { crate::malayalam::canonical(text).chars().collect() } else { text.chars().collect() };
    let mut out = String::with_capacity(text.len());
    let mut used: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        // a marker is copied as it is
        if c == '[' {
            let close = chars.iter().skip(i).take(MARKER_CHARS + 1).position(|x| *x == ']');
            if let Some(n) = close {
                out.extend(chars.iter().skip(i).take(n + 1));
                i += n + 1;
                continue;
            }
        }
        let starts_word = wordish(c) && !i.checked_sub(1).and_then(|p| chars.get(p)).is_some_and(|p| wordish(*p));
        let found = if starts_word { by_first.get(&c.to_ascii_lowercase()) } else { None }.and_then(|candidates| {
            candidates.iter().find_map(|k| {
                let (word, say) = entries.get(*k)?;
                let end = i.checked_add(word.len())?;
                let matches = chars.get(i..end)?.iter().zip(word).all(|(a, b)| a.to_ascii_lowercase() == *b);
                let latin = word.iter().any(char::is_ascii_alphabetic);
                let next = chars.get(end).copied();
                // a Latin word ends where its letters and digits end; a Malayalam one keeps its suffix
                (matches && !(latin && next.is_some_and(|n| n.is_ascii_alphanumeric()))).then_some((word, *say, end, latin))
            })
        });
        // a Latin word the lexicon does not know, as the transliterator writes it
        let written = match (&found, other) {
            (None, Some(write)) if starts_word && c.is_ascii_alphabetic() => {
                let run: String = chars.iter().skip(i).take_while(|x| x.is_ascii_alphanumeric()).collect();
                Some(run).filter(|r| latin_word(r)).and_then(|r| {
                    let say = write(&r).filter(|s| {
                        !s.is_empty() && s.chars().count() <= MAX_SAY && s.chars().all(|x| is_malayalam(x) || x == '\u{200c}' || x == '\u{200d}')
                    })?;
                    Some((r, say))
                })
            }
            _ => None,
        };
        let (word, say, mut end, latin): (String, String, usize, bool) = match (found, written) {
            (Some((word, say, end, latin)), _) => (word.iter().collect(), say.to_string(), end, latin),
            (None, Some((run, say))) => {
                let end = i + run.chars().count();
                (run.to_ascii_lowercase(), say, end, true)
            }
            (None, None) => {
                out.push(c);
                i += 1;
                continue;
            }
        };
        let mut said = say.clone();
        if latin && language == "ml" {
            // a Malayalam suffix written after the word, with or without a hyphen
            let hyphen = usize::from(chars.get(end).is_some_and(|h| matches!(h, '-' | '\u{2010}' | '\u{2011}')));
            let suffix: String = chars.iter().skip(end + hyphen).take_while(|x| is_malayalam(**x)).collect();
            if !suffix.is_empty() {
                said = crate::malayalam::attach_word(&say, &suffix);
                end += hyphen + suffix.chars().count();
            }
        }
        out.push_str(&said);
        let entry = (word, say);
        if !used.contains(&entry) {
            used.push(entry);
        }
        i = end;
    }
    Applied { text: out, used }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(ml: &[(&str, &str)], en: &[(&str, &str)]) -> Lexicon {
        let mut l = Lexicon::default();
        for (w, s) in ml {
            l.set("ml", w, s).unwrap();
        }
        for (w, s) in en {
            l.set("en", w, s).unwrap();
        }
        l
    }

    #[test]
    fn latin_words_are_respelled_whole_and_whatever_their_case() {
        let l = lex(&[("Neolix", "നിയോലിക്സ്")], &[]);
        let a = apply("ഇത് NEOLIX ആണ്, neolix അല്ല Neolixx.", "ml", &l);
        assert_eq!(a.text, "ഇത് നിയോലിക്സ് ആണ്, നിയോലിക്സ് അല്ല Neolixx.");
        assert_eq!(a.used, vec![("neolix".to_string(), "നിയോലിക്സ്".to_string())]);
        // inside another word it is left alone
        assert_eq!(apply("preneolix", "ml", &l).text, "preneolix");
    }

    /// A transliterator writes the Latin words the lexicon does not know, and only those.
    #[test]
    fn unknown_latin_words_go_to_the_transliterator() {
        let l = lex(&[("Neolix", "നിയോലിക്സ്")], &[]);
        let asked = std::cell::RefCell::new(Vec::new());
        let write = |w: &str| {
            asked.borrow_mut().push(w.to_string());
            match w.to_ascii_lowercase().as_str() {
                "nozzle" => Some("നോസിൽ".to_string()),
                "sensor" => Some("സെൻസർ".to_string()),
                "latin" => Some("latin".to_string()),
                "long" => Some("ക".repeat(MAX_SAY + 1)),
                _ => None,
            }
        };
        let text = "ഈ Nozzle, Neolix-ന്റെ sensor-ൽ AI K1 printer [pause 1s] latin long zzz a nozzle";
        let a = apply_with(text, "ml", &l, Some(&write));
        // the lexicon's words (the user's and the built-in "printer") are the lexicon's; the
        // suffix joins the transliterated word; acronyms, codes, markers and one letter are left;
        // an answer that is not Malayalam script, or too long, is not used
        assert_eq!(a.text, "ഈ നോസിൽ, നിയോലിക്സിന്റെ സെൻസറിൽ AI K1 പ്രിന്റർ [pause 1s] latin long zzz a നോസിൽ");
        assert_eq!(*asked.borrow(), ["Nozzle", "sensor", "latin", "long", "zzz", "nozzle"]);
        assert!(a.used.contains(&("nozzle".to_string(), "നോസിൽ".to_string())) && a.used.contains(&("sensor".to_string(), "സെൻസർ".to_string())));
        assert_eq!(a.used.iter().filter(|(w, _)| w == "nozzle").count(), 1);
        // without one, and for English, nothing changes
        assert_eq!(apply_with(text, "ml", &l, None), apply(text, "ml", &l));
        assert_eq!(apply_with("a nozzle", "en", &l, Some(&write)).text, "a nozzle");
        assert!(latin_word("nozzle") && latin_word("iPhone") && !latin_word("AI") && !latin_word("K1") && !latin_word("a"));
        assert!(!latin_word(&"a".repeat(MAX_LATIN_WORD + 1)));
    }

    #[test]
    fn a_suffix_joins_with_sandhi() {
        let l = Lexicon::default();
        // the built-in table: a chillu takes its consonant back, a vowel takes a glide
        assert_eq!(apply("Anycubic-ന്റെ മെഷീൻ", "ml", &l).text, "എനി ക്യൂബിക്കിന്റെ മെഷീൻ");
        assert_eq!(apply("WiFiയിൽ", "ml", &l).text, "വൈഫൈയിൽ");
        assert_eq!(apply("iPhone-ൽ", "ml", &l).text, "ഐഫോണിൽ");
        assert_eq!(apply("Tesla-ൽ, Tesla-യുടെ, Tesla-ന്റെ", "ml", &l).text, "ടെസ്ലയിൽ, ടെസ്ലയുടെ, ടെസ്ലയുടെ");
        assert_eq!(apply("printൽ, Facebook-ൽ, speed-ാണ്", "ml", &l).text, "പ്രിന്റിൽ, ഫേസ്ബുക്കിൽ, സ്പീഡാണ്");
        assert_eq!(apply("Creality-യുടെ K1 Max", "ml", &l).text, "ക്രിയാലിറ്റിയുടെ K1 മാക്സ്");
    }

    #[test]
    fn the_users_entries_win_and_the_longest_matches() {
        let l = lex(&[("max", "മാക്സിമം"), ("K1 Max", "കെ വൺ മാക്സ്")], &[]);
        assert_eq!(apply("K1 Max, Max", "ml", &l).text, "കെ വൺ മാക്സ്, മാക്സിമം");
    }

    #[test]
    fn malayalam_words_keep_their_suffix() {
        let l = lex(&[("എനിക്യൂബിക്", "എനി ക്യൂബിക്")], &[]);
        assert_eq!(apply("അത് എനിക്യൂബിക്കിന്റെ മെഷീനാണ്. എനിക്യൂബിക്.", "ml", &l).text, "അത് എനി ക്യൂബിക്കിന്റെ മെഷീനാണ്. എനി ക്യൂബിക്.");
        // only at the start of a word
        assert_eq!(apply("പുതിയഎനിക്യൂബിക്", "ml", &l).text, "പുതിയഎനിക്യൂബിക്");
        // old-style chillus and ZWJ spellings match the canonical key
        let l = lex(&[("സോഫ്റ്റ്\u{200c}വെയർ", "സോഫ്റ്റ് വെയർ")], &[]);
        assert_eq!(apply("സോഫ്റ്റ്വെയർ, സോഫ്റ്റ്\u{200c}വെയർ", "ml", &l).text, "സോഫ്റ്റ് വെയർ, സോഫ്റ്റ് വെയർ");
        // a form whose final chillu turned back into its consonant is another word: key the stem
        assert_eq!(apply("സോഫ്റ്റ്വെയറിൽ", "ml", &l).text, "സോഫ്റ്റ്വെയറിൽ");
    }

    #[test]
    fn english_respellings() {
        let l = lex(&[], &[("GITEX", "Jai-tex")]);
        assert_eq!(apply("At gitex and GITEX2 in 2021.", "en", &l).text, "At Jai-tex and GITEX2 in 2021.");
        // the built-in Malayalam table is not for English
        assert_eq!(apply("My iPhone.", "en", &l).text, "My iPhone.");
        // another language: unchanged
        assert_eq!(apply("GITEX", "fr", &l).text, "GITEX");
    }

    #[test]
    fn markers_are_never_touched() {
        let l = lex(&[("pause", "പോസ്"), ("excited", "എക്സൈറ്റഡ്")], &[]);
        let a = apply("[pause 1s] pause [excited] excited [breath]", "ml", &l);
        assert_eq!(a.text, "[pause 1s] പോസ് [excited] എക്സൈറ്റഡ് [breath]");
        // an unclosed bracket is text
        assert_eq!(apply("[pause", "ml", &l).text, "[പോസ്");
    }

    #[test]
    fn entries_are_checked() {
        let mut l = Lexicon::default();
        assert!(l.set("ml", "Anycubic", "Any cubic").is_err(), "Latin respelling for Malayalam");
        assert!(l.set("ml", "", "എ").is_err());
        assert!(l.set("ml", "എ", "എനി").is_err(), "too short in Malayalam script");
        assert!(l.set("ml", "abcക", "എനി").is_err(), "two scripts");
        assert!(l.set("ml", "x", &"ക".repeat(MAX_SAY + 1)).is_err());
        assert!(l.set("ml", &"x".repeat(MAX_WORD + 1), "ക").is_err());
        assert!(l.set("ml", "[pause]", "ക").is_err());
        assert!(l.set("fr", "mot", "mo").is_err());
        assert!(l.set("en", "GITEX", "  ").is_err());
        assert_eq!(l, Lexicon::default());
        assert_eq!(l.set("ml", "  Anycubic ", " എനി ക്യൂബിക് ").unwrap(), "anycubic");
        assert_eq!(l.ml.get("anycubic").map(String::as_str), Some("എനി ക്യൂബിക്"));
        assert!(l.remove("ml", "ANYCUBIC") && !l.remove("ml", "anycubic") && !l.remove("xx", "a"));
        l.check().unwrap();
        // a file edited by hand is checked too
        let mut bad = Lexicon::default();
        bad.ml.insert("Upper".into(), "അപ്പർ".into());
        assert!(bad.check().is_err());
        bad.ml.clear();
        bad.en.insert("ok".into(), "\u{7}".into());
        assert!(bad.check().is_err());
        assert!(Lexicon { version: 99, ..Default::default() }.check().is_err());
    }

    #[test]
    fn the_built_in_table_is_sound() {
        let mut seen = std::collections::BTreeSet::new();
        for (w, s) in builtin() {
            assert!(seen.insert(*w), "{w} twice");
            assert_eq!(key(w), *w, "{w} is not in key form");
            assert!(checked("ml", w, s).is_ok(), "{w} → {s}");
            assert!(crate::malayalam::report(s).is_empty(), "{w} → {s} reads with notes");
        }
        assert!(language_of("ml-IN") == Some("ml") && language_of("en_US") == Some("en") && language_of("fr").is_none());
    }

    #[test]
    fn hostile_text_is_harmless() {
        let l = lex(&[("a", "എ"), ("ക്ക്ക്", "ക")], &[("a", "ay")]);
        for t in ["", "[", "]]]][[[[", "a".repeat(5000).as_str(), "[".repeat(5000).as_str(), "a-", "a-\u{0D4D}", "\u{0D4D}\u{200d}a", "a\u{0}b"] {
            for lang in ["ml", "en", "xx"] {
                let _ = apply(t, lang, &l);
            }
        }
        assert_eq!(apply("a a", "en", &l).text, "ay ay");
    }
}
