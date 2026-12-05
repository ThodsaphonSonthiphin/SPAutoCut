//! `audio …`: voice isolation, the one-knob voice boost and the room's echo taken out straight on
//! a file ([`filmcraft_engine::voice_fx`]: `audio.enhanceFile`, `audio.voiceModelStatus`,
//! `audio.downloadVoiceModel`), speakers kept or silenced in a file
//! ([`filmcraft_engine::keep_speakers`]: `audio.keepSpeakers`, `audio.removeSpeakers`), and two
//! voices talking at once separated into a file each ([`filmcraft_engine::separate_voices`]:
//! `audio.separateVoices`, `audio.separationModelStatus`, `audio.downloadSeparationModel`).

use serde_json::{Value, json};

use crate::args::Args;
use crate::{Backend, absolute, diag, fail, print, usage};

const USAGE: &str = "\
audio enhance <media file> --out <file.wav|file.m4a> [--amount 0-100] [--lufs -16|mix|none] [--bitrate 160] [--download]
audio isolate <media file> --out <file.wav|file.m4a> [--amount 0-100] [--lufs -16|mix|none] [--bitrate 160] [--download]
audio dereverb <media file> --out <file.wav|file.m4a> [--isolate|--enhance] [--lufs -16|mix|none] [--bitrate 160]
audio speakers <media file> (--out <file.wav> | --analyse) [--keep main|1,2|name | --remove 2] [--depth -60] [--overlaps separate|keep|silence]
audio separate <media file> [--folder <dir>] [--dereverb] [--band hybrid|masks|upsampled] [--download]
audio model [--download]";

fn model_line(st: &Value) -> String {
    format!(
        "{} ({:.1} MB, {}; from {})",
        st["package"].as_str().unwrap_or("the voice model"),
        st["missingBytes"].as_f64().unwrap_or(0.0) / 1e6,
        st["license"].as_str().unwrap_or(""),
        st["source"].as_str().unwrap_or("")
    )
}

pub async fn run(a: &Args) {
    let what = a.pos(1).unwrap_or_else(|| usage(format!("audio: what?\n{USAGE}")));
    let allowed = [
        "--out",
        "--amount",
        "--lufs",
        "--bitrate",
        "--download",
        "--json",
        "--compact",
        "--data-dir",
        "--bridge",
        "--isolate",
        "--enhance",
        "--keep",
        "--remove",
        "--depth",
        "--overlaps",
        "--analyse",
        "--folder",
        "--dereverb",
        "--band",
    ];
    if let Some(o) = a.unknown_opt(&allowed) {
        usage(format!("audio: unknown option {o}\n{USAGE}"));
    }
    let mut b = Backend::open(a);
    if what == "speakers" {
        return speakers(a, &mut b).await;
    }
    if what == "separate" {
        return separate(a, &mut b).await;
    }
    let mut st = b.exec("audio.voiceModelStatus", json!({})).await.unwrap_or_else(|e| fail(format!("audio: {e}")));
    if st["installed"] != json!(true) && a.flag("--download") {
        diag(format_args!("audio: downloading {}", model_line(&st)));
        b.exec("audio.downloadVoiceModel", json!({"wait": true})).await.unwrap_or_else(|e| fail(format!("audio: download: {e}")));
        st = b.exec("audio.voiceModelStatus", json!({})).await.unwrap_or_else(|e| fail(format!("audio: {e}")));
    }
    match what {
        "model" => {
            diag(format_args!(
                "audio: the effects run {}{}",
                st["model"].as_str().unwrap_or(""),
                if st["neural"] == json!(true) { "" } else { "; add --download for the neural model" }
            ));
            print(a, &st);
        }
        "enhance" | "isolate" | "dereverb" => {
            let input = a.pos(2).unwrap_or_else(|| usage(format!("audio {what}: which file?\n{USAGE}")));
            let out = a.opt("--out").unwrap_or_else(|| usage(format!("audio {what}: --out <file.wav|file.m4a> is required\n{USAGE}")));
            // dereverb: WPE alone, or then --isolate / --enhance
            let mode = match (what, a.flag("--isolate"), a.flag("--enhance")) {
                ("dereverb", true, true) => usage(format!("audio dereverb: --isolate or --enhance, not both\n{USAGE}")),
                ("dereverb", true, false) => "isolate",
                ("dereverb", false, true) => "enhance",
                (m, _, _) => m,
            };
            if mode != "dereverb" && st["neural"] != json!(true) {
                diag(format_args!("audio: the voice model is not installed, so this runs the DSP fallback; add --download for {}", model_line(&st)));
            }
            let mut p = json!({"path": absolute(input), "out": absolute(out), "mode": mode, "dereverb": what == "dereverb"});
            if let Some(v) = a.opt("--amount") {
                p["amount"] =
                    json!(v.parse::<f64>().ok().filter(|x| x.is_finite()).unwrap_or_else(|| usage(format!("audio: --amount wants a number, not {v}"))));
            }
            if let Some(v) = a.opt("--lufs") {
                p["lufs"] = v.parse::<f64>().ok().filter(|x| x.is_finite()).map_or_else(|| json!(v), |x| json!(x));
            }
            if let Some(v) = a.opt("--bitrate") {
                p["bitrate"] = json!(v.parse::<u64>().unwrap_or_else(|_| usage(format!("audio: --bitrate wants kbps, not {v}"))));
            }
            match b.exec("audio.enhanceFile", p).await {
                Ok(v) => {
                    let (x, y) = (&v["before"], &v["after"]);
                    diag(format_args!(
                        "audio: {} ({:.1} s) with {}: {} LUFS → {} LUFS, noise floor {} → {} dBFS, 1–4 kHz share {} → {}, {:.0}× real time",
                        v["out"].as_str().unwrap_or(""),
                        v["seconds"].as_f64().unwrap_or(0.0),
                        v["model"].as_str().unwrap_or(""),
                        x["lufs"],
                        y["lufs"],
                        x["noiseFloorDbfs"],
                        y["noiseFloorDbfs"],
                        x["speechBandShare"],
                        y["speechBandShare"],
                        1.0 / v["realTimeFactor"].as_f64().unwrap_or(1.0).max(1e-6)
                    ));
                    print(a, &v);
                }
                Err(e) => fail(format!("audio {what}: {e}")),
            }
        }
        other => usage(format!("audio: unknown {other:?}\n{USAGE}")),
    }
}

/// `audio separate <file>`: the file's two voices, each to a file beside it (or in `--folder`).
/// The separation model is downloaded only with `--download`.
async fn separate(a: &Args, b: &mut Backend) {
    let input = a.pos(2).unwrap_or_else(|| usage(format!("audio separate: which file?\n{USAGE}")));
    let st = b.exec("audio.separationModelStatus", json!({})).await.unwrap_or_else(|e| fail(format!("audio separate: {e}")));
    if st["installed"] != json!(true) {
        let what = format!(
            "{} ({:.0} MB, {}; from {})",
            st["name"].as_str().unwrap_or("the separation model"),
            st["missingBytes"].as_f64().unwrap_or(0.0) / 1e6,
            st["license"].as_str().unwrap_or(""),
            st["source"].as_str().unwrap_or("")
        );
        if !a.flag("--download") {
            fail(format!("audio separate: the separation model is not installed; add --download for {what}"));
        }
        diag(format_args!("audio separate: downloading {what}"));
        b.exec("audio.downloadSeparationModel", json!({"wait": true})).await.unwrap_or_else(|e| fail(format!("audio separate: download: {e}")));
    }
    let mut p = json!({"path": absolute(input), "wait": true, "dereverb": a.flag("--dereverb")});
    if let Some(f) = a.opt("--folder") {
        p["folder"] = json!(absolute(f));
    }
    if let Some(band) = a.opt("--band") {
        p["band"] = json!(band);
    }
    match b.exec("audio.separateVoices", p).await {
        Ok(v) => {
            for m in v["outcome"]["made"].as_array().into_iter().flatten() {
                let files: Vec<&str> = m["voices"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                diag(format_args!(
                    "audio separate: {} in {:.1} s on the {} ({} windows)",
                    files.join(" and "),
                    m["seconds"].as_f64().unwrap_or(0.0),
                    if m["gpu"] == json!(true) { "GPU" } else { "CPU" },
                    m["windows"]
                ));
            }
            print(a, &v);
        }
        Err(e) => fail(format!("audio separate: {e}")),
    }
}

/// `audio speakers <file>`: keep (`--keep`, default the main speaker) or silence (`--remove`)
/// speakers of a file's sound, or only say who speaks (`--analyse`).
async fn speakers(a: &Args, b: &mut Backend) {
    let input = a.pos(2).unwrap_or_else(|| usage(format!("audio speakers: which file?\n{USAGE}")));
    let list = |v: &str| -> serde_json::Value {
        let picks: Vec<serde_json::Value> =
            v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| s.parse::<u64>().map_or_else(|_| json!(s), |n| json!(n))).collect();
        json!(picks)
    };
    let (cmd, speakers) = match (a.opt("--keep"), a.opt("--remove")) {
        (Some(_), Some(_)) => usage(format!("audio speakers: --keep or --remove, not both\n{USAGE}")),
        (None, Some(r)) => ("audio.removeSpeakers", list(r)),
        (Some(k), None) => ("audio.keepSpeakers", list(k)),
        (None, None) => ("audio.keepSpeakers", json!(["main"])),
    };
    let analyse = a.flag("--analyse");
    let mut p = json!({"path": absolute(input), "speakers": speakers, "analyse": analyse});
    match a.opt("--out") {
        Some(o) => p["out"] = json!(absolute(o)),
        None if !analyse => usage(format!("audio speakers: --out <file.wav> or --analyse\n{USAGE}")),
        None => {}
    }
    if let Some(v) = a.opt("--depth") {
        p["depth"] = json!(v.parse::<f64>().ok().filter(|x| x.is_finite()).unwrap_or_else(|| usage(format!("audio: --depth wants dB, not {v}"))));
    }
    if let Some(v) = a.opt("--overlaps") {
        p["overlaps"] = json!(v);
    }
    match b.exec(cmd, p).await {
        Ok(v) => {
            for m in v["media"].as_array().into_iter().flatten() {
                let who: Vec<String> = m["speakers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        format!(
                            "{} {:.1} s{}",
                            s["name"].as_str().unwrap_or(""),
                            s["seconds"].as_f64().unwrap_or(0.0),
                            if s["kept"] == json!(true) { " (kept)" } else { "" }
                        )
                    })
                    .collect();
                diag(format_args!(
                    "audio speakers: {} ({}); {:.1} s silenced; {} stretches where two talk at once",
                    who.join(", "),
                    m["method"].as_str().unwrap_or(""),
                    m["silencedSeconds"].as_f64().unwrap_or(0.0),
                    m["overlaps"].as_array().map_or(0, Vec::len)
                ));
            }
            print(a, &v);
        }
        Err(e) => fail(format!("audio speakers: {e}")),
    }
}
