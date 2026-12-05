//! `dub …`: dub packs for YouTube's multi-language audio ([`filmcraft_engine::dub`]:
//! `dub.languages`, `dub.settings`, `dub.plan`, `dub.make`, `dub.check`).

use serde_json::{Value, json};

use crate::args::Args;
use crate::{Backend, absolute, diag, fail, print, usage};

const USAGE: &str = "\
dub languages
dub settings [--languages hi,ta,…] [--voice clone:<name>] [--engine hi=auto|indicf5|voxcpm]… [--vox-prompt profile|reference|continuation|malayalamReference|malayalamContinuation] [--reset]
dub plan [--project p.fcproj] [--languages hi,ta,…] [--from S] [--to S] [--source auto|narration|captions|transcript]
         [--caption-track ID] [--source-language ml] [--glossary g.json] [--title T] [--out <folder>]
dub make --out <folder> [the plan options] [--plan plan.json] [--voice clone:<name>] [--engine hi=auto]… [--vox-prompt P]
         [--format m4a|wav] [--takes 1-6] [--no-check] [--dialogue auto|remove|mute|keep] [--max-stretch 1.15] [--loudness LUFS] [--original]
dub check <folder>";

/// The options shared by `plan` and `make`, as engine params.
fn pack_params(a: &Args, what: &str) -> Value {
    let mut p = json!({});
    if let Some(l) = a.opt("--languages") {
        p["languages"] = json!(l.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>());
    }
    for (opt, key) in [("--from", "from"), ("--to", "to"), ("--max-stretch", "maxStretch"), ("--loudness", "loudness")] {
        if let Some(v) = a.opt(opt) {
            p[key] = json!(v.parse::<f64>().ok().filter(|x| x.is_finite()).unwrap_or_else(|| usage(format!("dub {what}: {opt} wants a number, not {v}"))));
        }
    }
    for (opt, key) in [("--caption-track", "captionTrack"), ("--takes", "takes")] {
        if let Some(v) = a.opt(opt) {
            p[key] = json!(v.parse::<u64>().unwrap_or_else(|_| usage(format!("dub {what}: {opt} wants a whole number, not {v}"))));
        }
    }
    for (opt, key) in [
        ("--source", "source"),
        ("--source-language", "sourceLanguage"),
        ("--title", "title"),
        ("--voice", "voice"),
        ("--vox-prompt", "voxPrompt"),
        ("--format", "format"),
        ("--dialogue", "dialogue"),
    ] {
        if let Some(v) = a.opt(opt) {
            p[key] = json!(v);
        }
    }
    for (opt, key) in [("--out", "out"), ("--glossary", "glossaryPath"), ("--plan", "plan")] {
        if let Some(v) = a.opt(opt) {
            p[key] = json!(absolute(v));
        }
    }
    let engines = engines(a, what);
    if !engines.is_empty() {
        p["engines"] = Value::Object(engines);
    }
    if a.flag("--no-check") {
        p["check"] = json!("off");
    }
    if a.flag("--original") {
        p["original"] = json!(true);
    }
    p
}

/// `--engine hi=indicf5` (repeatable, or comma-separated).
fn engines(a: &Args, what: &str) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    for v in a.all("--engine") {
        for pair in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (k, e) = pair.split_once('=').unwrap_or_else(|| usage(format!("dub {what}: --engine is <code>=auto|indicf5|voxcpm, not {pair}")));
            m.insert(k.trim().to_string(), json!(e.trim()));
        }
    }
    m
}

pub async fn run(a: &Args) {
    let what = a.pos(1).unwrap_or_else(|| usage(format!("dub: what?\n{USAGE}")));
    let allowed = [
        "--languages",
        "--from",
        "--to",
        "--source",
        "--caption-track",
        "--source-language",
        "--glossary",
        "--title",
        "--out",
        "--plan",
        "--voice",
        "--engine",
        "--vox-prompt",
        "--format",
        "--takes",
        "--no-check",
        "--dialogue",
        "--max-stretch",
        "--loudness",
        "--original",
        "--reset",
        "--project",
        "--demo",
        "--json",
        "--compact",
        "--data-dir",
        "--bridge",
    ];
    if let Some(o) = a.unknown_opt(&allowed) {
        usage(format!("dub: unknown option {o}\n{USAGE}"));
    }
    let mut b = Backend::open(a);
    match what {
        "languages" => match b.exec("dub.languages", json!({})).await {
            Ok(v) => {
                for l in v["languages"].as_array().into_iter().flatten() {
                    let engines: Vec<String> = l["engines"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|e| format!("{}{}", e["name"].as_str().unwrap_or(""), if e["installed"] == json!(true) { "" } else { " (not installed)" }))
                        .collect();
                    let rec = &l["recogniser"];
                    diag(format_args!(
                        "{}{:<4} {:<22} {:<28} check: {}",
                        if l["default"] == json!(true) { "* " } else { "  " },
                        l["code"].as_str().unwrap_or(""),
                        l["name"].as_str().unwrap_or(""),
                        if engines.is_empty() { "no engine".to_string() } else { engines.join(" + ") },
                        if rec.is_null() {
                            "speaker only".to_string()
                        } else {
                            format!(
                                "{}{}{}",
                                rec["model"].as_str().unwrap_or(""),
                                if rec["retakes"] == json!(true) { "" } else { " (reported only)" },
                                if rec["installed"] == json!(true) { "" } else { " (not installed)" }
                            )
                        }
                    ));
                }
                print(a, &v);
            }
            Err(e) => fail(format!("dub languages: {e}")),
        },
        "settings" => {
            let mut p = json!({});
            if let Some(l) = a.opt("--languages") {
                p["languages"] = json!(l.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>());
            }
            if let Some(v) = a.opt("--voice") {
                p["voice"] = json!(v);
            }
            if let Some(v) = a.opt("--vox-prompt") {
                p["voxPrompt"] = json!(v);
            }
            let e = engines(a, "settings");
            if !e.is_empty() {
                p["engines"] = Value::Object(e);
            }
            if a.flag("--reset") {
                p["reset"] = json!(true);
            }
            match b.exec("dub.settings", p).await {
                Ok(v) => print(a, &v),
                Err(e) => fail(format!("dub settings: {e}")),
            }
        }
        "plan" | "make" => {
            let mut p = pack_params(a, what);
            if what == "make" && p.get("out").is_none() {
                usage(format!("dub make: --out <folder> is required\n{USAGE}"));
            }
            p["wait"] = json!(true);
            diag(format_args!("dub {what}: running (translation, then {}) …", if what == "make" { "the voices and the mix" } else { "the budgets" }));
            match b.exec(&format!("dub.{what}"), p).await {
                Ok(v) => {
                    let o = if v["outcome"].is_null() { &v } else { &v["outcome"] };
                    diag(format_args!("dub {what}: {}", o["summary"].as_str().unwrap_or("done")));
                    for w in o["warnings"].as_array().into_iter().flatten().take(40) {
                        diag(format_args!("  warning: {}", w.as_str().unwrap_or("")));
                    }
                    print(a, o);
                }
                Err(e) => fail(format!("dub {what}: {e}")),
            }
        }
        "check" => {
            let dir = a.pos(2).or(a.opt("--out")).unwrap_or_else(|| usage(format!("dub check: which folder?\n{USAGE}")));
            match b.exec("dub.check", json!({"out": absolute(dir)})).await {
                Ok(v) => {
                    for p in v["problems"].as_array().into_iter().flatten() {
                        diag(format_args!("  problem: {}", p.as_str().unwrap_or("")));
                    }
                    print(a, &v);
                    if v["ok"] != json!(true) {
                        fail("dub check: the pack has problems");
                    }
                }
                Err(e) => fail(format!("dub check: {e}")),
            }
        }
        other => usage(format!("dub: unknown {other}\n{USAGE}")),
    }
    b.finish(a).await;
}
