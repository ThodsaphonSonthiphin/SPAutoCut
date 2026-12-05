//! A smoke run of the speech models on candle, for comparing two builds (a candle upgrade):
//! Whisper transcribes a fixed clip with word times on the GPU (where there is one), and the
//! ECAPA speaker model embeds it; transcripts, embeddings and times go to `<out>`. Measurement
//! only.
//!
//! ```sh
//! cargo run --release -p filmcraft-speech --features whisper --example smoke_speech -- <models dir> <out dir> <clip.f32 (mono 16 kHz)>
//! ```

use std::path::PathBuf;
use std::time::Instant;

use filmcraft_speech::{Options, Transcriber};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Res<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (Some(models), Some(out), Some(clip)) = (a.first(), a.get(1), a.get(2)) else {
        eprintln!("usage: smoke_speech <models dir> <out dir> <clip.f32>");
        std::process::exit(2);
    };
    let (models, out) = (PathBuf::from(models), PathBuf::from(out));
    std::fs::create_dir_all(&out)?;
    let bytes = std::fs::read(clip)?;
    let audio: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
    let mut report = serde_json::Map::new();
    for id in ["whisper-base", "whisper-large-v3-turbo"] {
        let dir = models.join(id);
        if !dir.join("model.safetensors").is_file() {
            eprintln!("{id}: not installed; skipped");
            continue;
        }
        let t = Instant::now();
        let w = filmcraft_speech::whisper::Whisper::load_on(&dir, id, true)?;
        let load = t.elapsed().as_secs_f64();
        let opts = Options { language: Some("en".into()), diarize: false, ..Default::default() };
        let mut runs = Vec::new();
        let mut last = None;
        // the first run compiles the GPU's kernels
        for _ in 0..3 {
            let t = Instant::now();
            last = Some(w.transcribe(&audio, &opts, &mut |_, _| true)?);
            runs.push(t.elapsed().as_secs_f64());
        }
        let tr = last.ok_or("no transcript")?;
        let t = Instant::now();
        let heard = w.hear(&audio, "en")?;
        let hear_s = t.elapsed().as_secs_f64();
        eprintln!("{id}: {:?} in {runs:?}", tr.text());
        report.insert(
            id.into(),
            serde_json::json!({"load_s": load, "transcribe_s": runs, "hear_s": hear_s, "text": tr.text(), "heard": heard, "transcript": serde_json::to_value(&tr)?}),
        );
    }
    let ckpt = models.join("ecapa-voxceleb").join("embedding_model.ckpt");
    if ckpt.is_file() {
        let mut e = serde_json::Map::new();
        for gpu in [true, false] {
            let t = Instant::now();
            let m = filmcraft_speech::ecapa::Ecapa::load(&ckpt, gpu)?;
            let load = t.elapsed().as_secs_f64();
            let mut runs = Vec::new();
            let mut v = Vec::new();
            for _ in 0..3 {
                let t = Instant::now();
                v = m.embed(&audio)?;
                runs.push(t.elapsed().as_secs_f64());
            }
            let name = if gpu { "gpu" } else { "cpu" };
            std::fs::write(out.join(format!("ecapa_{name}.f32")), v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())?;
            e.insert(name.into(), serde_json::json!({"load_s": load, "embed_s": runs, "dim": v.len()}));
        }
        report.insert("ecapa".into(), serde_json::Value::Object(e));
    }
    std::fs::write(out.join("speech.json"), serde_json::to_vec_pretty(&serde_json::Value::Object(report))?)?;
    Ok(())
}
