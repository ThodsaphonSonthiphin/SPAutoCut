//! `audio.separateVoices`, `audio.separationModelStatus`, `audio.downloadSeparationModel`:
//! the status, hostile parameters, the model missing, and (with `FILMCRAFT_SEPARATION_LIVE` and a
//! data folder holding the model) two voices of a file written beside it, never over a file.

use serde_json::json;

use super::*;

const SR: u32 = 48_000;

/// A voice-like sound: a pulse train at `f0` through two resonances, syllables and pauses.
fn voice(f0: f64, formants: (f64, f64), secs: f64, seed: u64) -> Vec<f32> {
    let fs = f64::from(SR);
    let n = (secs * fs) as usize;
    let mut x = vec![0f32; n];
    let mut state = seed.max(1);
    let mut rnd = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let res = |f: f64, bw: f64| {
        let r = (-std::f64::consts::PI * bw / fs).exp();
        (2.0 * r * (2.0 * std::f64::consts::PI * f / fs).cos(), -r * r)
    };
    let ((a1, a2), (b1, b2)) = (res(formants.0, 90.0), res(formants.1, 140.0));
    let mut at = (0.05 * fs) as usize;
    while at < n {
        let len = ((0.15 + 0.25 * rnd()) * fs) as usize;
        let (mut s1, mut s2, mut u1, mut u2, mut ph) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let glide = 0.9 + 0.2 * rnd();
        for i in 0..len {
            let Some(slot) = x.get_mut(at + i) else { break };
            ph += f0 * glide / fs;
            let src = if ph >= 1.0 {
                ph -= 1.0;
                1.0
            } else {
                0.0
            };
            let v = src + a1 * s1 + a2 * s2;
            (s2, s1) = (s1, v);
            let w = v + b1 * u1 + b2 * u2;
            (u2, u1) = (u1, w);
            *slot = (0.02 * (v + 0.6 * w) * (std::f64::consts::PI * i as f64 / len as f64).sin()) as f32;
        }
        at += len + ((0.05 + 0.15 * rnd()) * fs) as usize;
    }
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-9);
    x.iter().map(|v| v * 0.3 / peak).collect()
}

/// A fresh folder of the system's temporary directory.
fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("filmcraft-separate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_wav(path: &Path, mono: &[f32]) {
    std::fs::write(path, crate::previews::write_wav_f32(&mono.iter().flat_map(|v| [*v, *v]).collect::<Vec<_>>(), SR)).unwrap();
}

#[test]
fn the_status_says_what_the_model_is() {
    let mut s = Session::default();
    let v = s.execute(STATUS, json!({})).unwrap();
    assert_eq!(v["model"], filmcraft_speech::models::SEPFORMER_MODEL);
    assert_eq!(v["size"], 1471 + 17272 + 113_112_646 + 17272);
    assert_eq!(v["rate"], 8000);
    assert!(v["license"].as_str().unwrap().starts_with("Apache-2.0"), "{v}");
    assert_eq!(v["available"], cfg!(feature = "separation"));
    if v["installed"] == false {
        assert!(v["hint"].as_str().unwrap().contains(DOWNLOAD), "{v}");
        assert!(v["missingBytes"].as_u64().unwrap() > 0);
    }
    assert!(s.is_enabled(CMD) && s.is_enabled(STATUS) && s.is_enabled(DOWNLOAD));
}

#[test]
fn hostile_parameters_and_a_missing_model_are_errors() {
    let dir = temp("hostile");
    let input = dir.join("talk.wav");
    write_wav(&input, &voice(120.0, (700.0, 1200.0), 1.0, 3));
    let mut s = Session::default();
    let path = input.to_string_lossy().into_owned();
    assert!(s.execute(CMD, json!({})).is_err(), "nothing selected");
    assert!(s.execute(CMD, json!({"clips": [987_654]})).is_err());
    assert!(s.execute(CMD, json!({"path": path, "band": "wide"})).is_err());
    assert!(s.execute(CMD, json!({"path": dir.join("missing.wav").to_string_lossy()})).is_err());
    assert!(s.execute(CMD, json!({"path": dir.to_string_lossy()})).is_err(), "a folder");
    // a file of noise bytes is no media
    let junk = dir.join("junk.wav");
    std::fs::write(&junk, (0..4000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect::<Vec<u8>>()).unwrap();
    assert!(s.execute(CMD, json!({"path": junk.to_string_lossy()})).is_err());
    if !installed() {
        let e = s.execute(CMD, json!({"path": path})).unwrap_err().to_string();
        assert!(e.contains(DOWNLOAD), "{e}");
        // nothing written
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    }
    if !cfg!(feature = "speech-download") && !installed() {
        assert!(s.execute(DOWNLOAD, json!({})).is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real model (`FILMCRAFT_SEPARATION_LIVE`, with `FILMCRAFT_DATA_DIR` holding it): two voices
/// of a file come out beside it as two files of its length, and a second run never writes over
/// them.
#[test]
fn a_file_s_voices_are_written_beside_it_when_live() {
    if std::env::var_os("FILMCRAFT_SEPARATION_LIVE").is_none() || !installed() || !cfg!(feature = "separation") {
        return;
    }
    let dir = temp("live");
    let a = voice(110.0, (600.0, 1100.0), 6.0, 1);
    let b = voice(230.0, (400.0, 2600.0), 6.0, 7);
    let mix: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
    let input = dir.join("talk.wav");
    write_wav(&input, &mix);
    let mut s = Session::default();
    let r = s.execute(CMD, json!({"path": input.to_string_lossy(), "wait": true})).unwrap();
    let made = &r["outcome"]["made"][0];
    let files: Vec<String> = made["voices"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert!(files[0].ends_with("talk (voice 1).wav") && files[1].ends_with("talk (voice 2).wav"), "{files:?}");
    let read = |p: &str| -> Vec<f32> {
        let bytes = std::fs::read(p).unwrap();
        bytes[44..].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
    };
    let (x, y) = (read(&files[0]), read(&files[1]));
    assert_eq!((x.len(), y.len()), (mix.len(), mix.len()));
    let (sa, sb, _) = filmcraft_speech::separate::si_snr_pair([&x, &y], [&a, &b]);
    let (ma, mb) = (filmcraft_speech::separate::si_snr(&mix, &a), filmcraft_speech::separate::si_snr(&mix, &b));
    assert!(sa - ma > 3.0 && sb - mb > 3.0, "{ma} → {sa}, {mb} → {sb}");
    // again: new names, the first files untouched
    let r2 = s.execute(CMD, json!({"path": input.to_string_lossy(), "wait": true, "band": "masks"})).unwrap();
    let again = r2["outcome"]["made"][0]["voices"][0].as_str().unwrap().to_string();
    assert!(again.ends_with("talk (voice 1) 2.wav"), "{again}");
    assert_eq!(read(&files[0]), x);
    // the masks add up to the sound
    let (p, q) = (read(&again), read(r2["outcome"]["made"][0]["voices"][1].as_str().unwrap()));
    let worst = p.iter().zip(&q).zip(&mix).skip(4800).take(mix.len() - 9600).map(|((u, v), m)| (u + v - m).abs()).fold(0f32, f32::max);
    assert!(worst < 1e-3, "{worst}");
    let _ = std::fs::remove_dir_all(&dir);
}
