//! Subtitles and titles in other languages for a video already on YouTube: caption tracks
//! (`captions.list`, `captions.insert`, `captions.update`) and localized titles and descriptions
//! (`videos.list` + `videos.update` with `localizations`). Both need the `youtube.force-ssl`
//! permission (`filmcraft-cli youtube auth --captions`). The Data API has no call for audio
//! tracks in other languages (dubs): those go in through YouTube Studio.
//!
//! Costs: `captions.list` 50, `captions.insert` 400, `captions.update` 450, `videos.list` 1,
//! `videos.update` 50 units. A dub pack's 26 subtitle files are 26 × 400 + 50 = 10,450 units —
//! more than a day's quota, so the last ones go up on a second run the next day —
//! and [`CaptionsRequest::replace`] is off by default (a language that already has a track of
//! the same name is skipped) and every call is counted.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::api::{self, Ctx, Progress, Retry};
use crate::http::Method;
use crate::quota::Call;
use crate::{YtError, clean};

/// Largest caption file sent (YouTube's limit is far above any subtitle file).
pub const MAX_CAPTION_BYTES: u64 = 4 << 20;
/// Most caption files in one request.
pub const MAX_FILES: usize = 60;
/// Longest localized title and description (YouTube's limits).
pub const MAX_TITLE: usize = 100;
pub const MAX_DESCRIPTION: usize = 5000;
/// Longest caption track name.
pub const MAX_NAME: usize = 150;

/// A language tag YouTube takes: letters, digits and `-`, at most 16.
pub fn valid_language(l: &str) -> bool {
    !l.is_empty() && l.len() <= 16 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && l.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

/// A caption track already on a video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub language: String,
    pub name: String,
    /// `standard` (uploaded), `asr` (YouTube's automatic), `forced`.
    pub kind: String,
}

/// The tracks of a `captions.list` answer (hostile: ids checked, text cleaned, at most 200).
pub fn parse_tracks(body: &str) -> Result<Vec<Track>, YtError> {
    let v: Value = serde_json::from_str(body).map_err(|e| YtError::Api(format!("captions.list sent invalid JSON: {e}")))?;
    let mut out = Vec::new();
    for item in v["items"].as_array().into_iter().flatten().take(200) {
        let Some(id) = item["id"].as_str().filter(|i| i.len() <= 200 && i.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '=')))
        else {
            continue;
        };
        let s = &item["snippet"];
        out.push(Track {
            id: id.to_string(),
            language: clean(s["language"].as_str().unwrap_or_default(), 16),
            name: clean(s["name"].as_str().unwrap_or_default(), MAX_NAME),
            kind: clean(s["trackKind"].as_str().unwrap_or_default(), 16),
        });
    }
    Ok(out)
}

/// A `multipart/related` body: the JSON metadata, then the file. The boundary is chosen so it
/// occurs in neither part.
pub fn multipart(meta: &Value, file: &[u8], file_type: &str) -> (Vec<u8>, String) {
    let meta = meta.to_string();
    let mut boundary = "filmcraft-caption-boundary".to_string();
    let mut n = 0u32;
    while meta.contains(&boundary) || file.windows(boundary.len()).any(|w| w == boundary.as_bytes()) {
        n += 1;
        boundary = format!("filmcraft-caption-boundary-{n}");
        if n > 1000 {
            break;
        }
    }
    let mut body = Vec::with_capacity(file.len() + meta.len() + 256);
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: {file_type}\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/related; boundary={boundary}"))
}

/// The video's caption tracks (`captions.list`, 50 units).
pub fn list(ctx: &Ctx<'_>, video: &str, progress: Progress<'_>) -> Result<Vec<Track>, YtError> {
    let url = format!("{}/captions?part=snippet&videoId={}", ctx.endpoints.api, filmcraft_oauth::urlencode(video));
    let mut retry = Retry::new(3, ctx.backoff);
    let r = api::call(ctx, Method::Get, &url, &[], None, "listing the captions", Call::CaptionsList, &mut retry, progress)?;
    parse_tracks(&r.body)
}

/// Add a caption track (`captions.insert`, 400 units): `srt` in `language`, named `name`.
/// The new track's id.
pub fn insert(ctx: &Ctx<'_>, video: &str, language: &str, name: &str, srt: &[u8], progress: Progress<'_>) -> Result<String, YtError> {
    let url = format!("{}/captions?part=snippet&uploadType=multipart", ctx.endpoints.upload);
    let meta = json!({"snippet": {"videoId": video, "language": language, "name": name, "isDraft": false}});
    let (body, ct) = multipart(&meta, srt, "application/octet-stream");
    let mut retry = Retry::new(3, ctx.backoff);
    let r = api::call(ctx, Method::Post, &url, &body, Some(&ct), "adding the captions", Call::CaptionsInsert, &mut retry, progress)?;
    let v: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
    Ok(clean(v["id"].as_str().unwrap_or_default(), 200))
}

/// Replace a caption track's file (`captions.update`, 450 units).
pub fn update(ctx: &Ctx<'_>, track: &str, srt: &[u8], progress: Progress<'_>) -> Result<(), YtError> {
    let url = format!("{}/captions?part=snippet&uploadType=multipart", ctx.endpoints.upload);
    let meta = json!({"id": track, "snippet": {"isDraft": false}});
    let (body, ct) = multipart(&meta, srt, "application/octet-stream");
    let mut retry = Retry::new(3, ctx.backoff);
    api::call(ctx, Method::Put, &url, &body, Some(&ct), "replacing the captions", Call::CaptionsUpdate, &mut retry, progress).map(drop)
}

/// The video's snippet and localizations (`videos.list`, 1 unit).
pub fn video(ctx: &Ctx<'_>, video: &str, progress: Progress<'_>) -> Result<(Value, Value), YtError> {
    let url = format!("{}/videos?part=snippet,localizations&id={}", ctx.endpoints.api, filmcraft_oauth::urlencode(video));
    let mut retry = Retry::new(3, ctx.backoff);
    let r = api::call(ctx, Method::Get, &url, &[], None, "reading the video", Call::VideosList, &mut retry, progress)?;
    let v: Value = serde_json::from_str(&r.body).map_err(|e| YtError::Api(format!("videos.list sent invalid JSON: {e}")))?;
    let item = v["items"].get(0).ok_or_else(|| YtError::Invalid(format!("{} has no video {} (or it is not this channel's)", ctx.channel, clean(video, 40))))?;
    Ok((item["snippet"].clone(), item.get("localizations").cloned().unwrap_or_else(|| json!({}))))
}

/// The `videos.update` body: the snippet YouTube requires back (title, category, the default
/// language set when missing) and the localizations merged over the video's own.
pub fn update_body(
    video: &str,
    snippet: &Value,
    existing: &Value,
    default_language: Option<&str>,
    add: &BTreeMap<String, (String, String)>,
) -> Result<Value, YtError> {
    let title = snippet["title"].as_str().unwrap_or_default();
    let category = snippet["categoryId"].as_str().unwrap_or("22");
    let lang = default_language.map(str::to_string).or_else(|| snippet["defaultLanguage"].as_str().map(str::to_string)).ok_or_else(|| {
        YtError::Invalid(
            "the video has no language set: give the video's own language (--default-language, e.g. ml), which titles in other languages are kept beside"
                .into(),
        )
    })?;
    let mut s = json!({"title": title, "categoryId": category, "defaultLanguage": lang});
    for k in ["description", "tags", "defaultAudioLanguage"] {
        if let Some(v) = snippet.get(k).filter(|v| !v.is_null()) {
            s[k] = v.clone();
        }
    }
    let mut loc = existing.as_object().cloned().unwrap_or_default();
    for (l, (t, d)) in add {
        if l == &lang {
            continue;
        }
        loc.insert(
            l.clone(),
            json!({"title": t.chars().take(MAX_TITLE).collect::<String>(), "description": d.chars().take(MAX_DESCRIPTION).collect::<String>()}),
        );
    }
    Ok(json!({"id": video, "snippet": s, "localizations": loc}))
}

/// Set the video's localizations (`videos.update`, 50 units).
pub fn update_video(ctx: &Ctx<'_>, body: &Value, progress: Progress<'_>) -> Result<(), YtError> {
    let url = format!("{}/videos?part=snippet,localizations", ctx.endpoints.api);
    let mut retry = Retry::new(3, ctx.backoff);
    api::call(
        ctx,
        Method::Put,
        &url,
        body.to_string().as_bytes(),
        Some("application/json; charset=UTF-8"),
        "setting the titles",
        Call::VideosUpdate,
        &mut retry,
        progress,
    )
    .map(drop)
}

/// The caption files of a dub pack's `manifest.json` (`dub.make`): YouTube's language, the
/// track name, the file.
pub fn pack_files(dir: &std::path::Path) -> Result<Vec<(String, String, std::path::PathBuf)>, YtError> {
    let path = dir.join("manifest.json");
    let meta = std::fs::metadata(&path).map_err(|e| YtError::Invalid(format!("{}: {e}", path.display())))?;
    if meta.len() > 16 << 20 {
        return Err(YtError::Invalid(format!("{}: too large", path.display())));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| YtError::Invalid(format!("{}: {e}", path.display())))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| YtError::Invalid(format!("{}: not JSON: {e}", path.display())))?;
    let mut out = Vec::new();
    for l in v["languages"].as_array().into_iter().flatten().take(MAX_FILES) {
        let (Some(yt), Some(srt)) = (l["youtube"].as_str(), l["srt"].as_str()) else { continue };
        let name = std::path::Path::new(srt).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if !valid_language(yt) || name.is_empty() {
            continue;
        }
        let label = l["native"].as_str().or(l["name"].as_str()).unwrap_or(yt);
        out.push((yt.to_string(), clean(label, MAX_NAME), dir.join(name)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_are_read_carefully() {
        let t = parse_tracks(
            r#"{"items":[{"id":"AUieDa_1","snippet":{"language":"es","name":"Español\u0007","trackKind":"standard"}},{"id":"../x"},{"snippet":{}}]}"#,
        )
        .unwrap();
        assert_eq!(t, vec![Track { id: "AUieDa_1".into(), language: "es".into(), name: "Español".into(), kind: "standard".into() }]);
        assert!(parse_tracks("{").is_err());
        assert!(parse_tracks(r#"{"items":7}"#).unwrap().is_empty());
    }

    #[test]
    fn multipart_bodies_keep_their_boundary_out_of_the_parts() {
        let (b, ct) = multipart(&json!({"a": 1}), b"1\n00:00:00,000 --> 00:00:01,000\nhi\n", "application/octet-stream");
        let boundary = ct.split("boundary=").nth(1).unwrap();
        let text = String::from_utf8(b).unwrap();
        assert!(text.starts_with(&format!("--{boundary}\r\n")) && text.ends_with(&format!("--{boundary}--\r\n")));
        assert!(text.contains("{\"a\":1}") && text.contains("00:00:01,000"));
        let tricky = b"filmcraft-caption-boundary inside";
        let (_, ct) = multipart(&json!({}), tricky, "text/plain");
        assert!(ct.ends_with("boundary=filmcraft-caption-boundary-1"), "{ct}");
    }

    #[test]
    fn localizations_merge_and_need_a_language() {
        let snippet = json!({"title": "Video", "categoryId": "28", "description": "D", "defaultLanguage": "ml"});
        let mut add = BTreeMap::new();
        add.insert("es".to_string(), ("Título".to_string(), "Descripción".to_string()));
        add.insert("ml".to_string(), ("skip".to_string(), String::new()));
        let b = update_body("vid", &snippet, &json!({"hi": {"title": "T", "description": ""}}), None, &add).unwrap();
        assert_eq!(b["snippet"]["defaultLanguage"], "ml");
        assert_eq!(b["localizations"]["es"]["title"], "Título");
        assert_eq!(b["localizations"]["hi"]["title"], "T");
        assert!(b["localizations"].get("ml").is_none());
        assert!(update_body("vid", &json!({"title": "x"}), &json!({}), None, &add).is_err());
        let long: String = "x".repeat(500);
        add.insert("fr".into(), (long.clone(), long));
        let b = update_body("vid", &snippet, &json!(null), Some("ml"), &add).unwrap();
        assert_eq!(b["localizations"]["fr"]["title"].as_str().unwrap().len(), MAX_TITLE);
    }

    #[test]
    fn languages_are_checked() {
        assert!(valid_language("zh-Hans") && valid_language("fil") && valid_language("es"));
        assert!(!valid_language("") && !valid_language("../x") && !valid_language("1es") && !valid_language(&"a".repeat(20)));
    }
}
