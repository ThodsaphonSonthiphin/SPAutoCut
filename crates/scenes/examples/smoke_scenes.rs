//! A smoke run of the scene models on candle, for comparing two builds (a candle upgrade):
//! TransNetV2 on a clip's frames (its probabilities and cuts), SigLIP 2 embeddings of its
//! keyframes and of a query, the CLIP aesthetic score, and Qwen3-VL's description of one
//! keyframe; results and times go to `<out>`. Measurement only.
//!
//! ```sh
//! cargo run --release -p filmcraft-scenes --features model --example smoke_scenes -- <models dir> <out dir> <frames.rgb (48×27 RGB)> <keyframe.png>…
//! ```

use std::path::PathBuf;
use std::time::Instant;

use filmcraft_scenes::boundaries::cuts_from_probabilities;
use filmcraft_scenes::catalog;
use filmcraft_scenes::model::qwen3vl::{Frame, Options, Qwen3Vl};
use filmcraft_scenes::model::transnet::{FRAME_BYTES, TransNet};
use filmcraft_scenes::model::{aesthetic::Aesthetic, device, siglip::Siglip};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn main() -> Res<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (Some(models), Some(out), Some(frames)) = (a.first(), a.get(1), a.get(2)) else {
        eprintln!("usage: smoke_scenes <models dir> <out dir> <frames.rgb> <keyframe.png>…");
        std::process::exit(2);
    };
    let (models, out) = (PathBuf::from(models), PathBuf::from(out));
    std::fs::create_dir_all(&out)?;
    let dev = device();
    let mut report = serde_json::Map::new();
    report.insert("device".into(), format!("{:?}", dev.location()).into());

    // TransNetV2: every frame of the clip
    let raw = std::fs::read(frames)?;
    let frames: Vec<Vec<u8>> = raw.as_chunks::<FRAME_BYTES>().0.iter().map(|f| f.to_vec()).collect();
    let t = Instant::now();
    let net = TransNet::load(&models.join(catalog::TRANSNET), &dev)?;
    let load = t.elapsed().as_secs_f64();
    let mut runs = Vec::new();
    let mut p = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        p = net.predict(&frames, &|| false)?;
        runs.push(t.elapsed().as_secs_f64());
    }
    drop(net);
    std::fs::write(out.join("transnet.f32"), f32s(&p))?;
    let cuts = cuts_from_probabilities(&p, 0.5);
    report.insert("transnet".into(), serde_json::json!({"load_s": load, "predict_s": runs, "frames": frames.len(), "cuts": cuts}));

    // the keyframes
    let imgs: Vec<(Vec<u8>, usize, usize)> = a
        .iter()
        .skip(3)
        .map(|p| {
            let i = image::open(p).map(|i| i.to_rgba8()).map_err(|e| format!("{p}: {e}"))?;
            let (w, h) = (i.width() as usize, i.height() as usize);
            Ok::<_, String>((i.into_raw(), w, h))
        })
        .collect::<Result<_, _>>()?;
    let pics: Vec<(&[u8], usize, usize)> = imgs.iter().map(|(p, w, h)| (p.as_slice(), *w, *h)).collect();

    // SigLIP 2
    let t = Instant::now();
    let s = Siglip::load(&models.join(catalog::SIGLIP), &dev)?;
    let load = t.elapsed().as_secs_f64();
    let mut runs = Vec::new();
    let mut e = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        e = s.embed_images(&pics)?;
        runs.push(t.elapsed().as_secs_f64());
    }
    let t = Instant::now();
    let q = s.embed_text("colourful bars on a test card")?;
    let text_s = t.elapsed().as_secs_f64();
    drop(s);
    let flat: Vec<f32> = e.iter().flatten().copied().chain(q.iter().copied()).collect();
    std::fs::write(out.join("siglip.f32"), f32s(&flat))?;
    let query: Vec<f32> = e.iter().map(|v| v.iter().zip(&q).map(|(a, b)| a * b).sum()).collect();
    report.insert("siglip".into(), serde_json::json!({"load_s": load, "embed_s": runs, "text_s": text_s, "dim": q.len(), "query_cos": query}));

    // the CLIP aesthetic head
    let t = Instant::now();
    let am = Aesthetic::load(&models.join(catalog::AESTHETIC), &dev)?;
    let load = t.elapsed().as_secs_f64();
    let mut runs = Vec::new();
    let mut scores = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        scores = am.score(&pics)?;
        runs.push(t.elapsed().as_secs_f64());
    }
    drop(am);
    report.insert("aesthetic".into(), serde_json::json!({"load_s": load, "score_s": runs, "scores": scores}));

    // Qwen3-VL on the first keyframe
    if let Some((p, w, h)) = imgs.first()
        && catalog::installed_id(&models, catalog::QWEN_2B)
    {
        let t = Instant::now();
        let mut vlm = Qwen3Vl::load(&models.join(catalog::QWEN_2B), catalog::QWEN_2B, &dev)?;
        let load = t.elapsed().as_secs_f64();
        let o = Options { max_pixels: 448 * 448, max_new: 160 };
        let mut runs = Vec::new();
        let mut answer = String::new();
        let mut generated = 0;
        for _ in 0..2 {
            let shots = vec![vec![Frame { rgba: p, w: *w, h: *h }]];
            let t = Instant::now();
            let (answers, stats) = vlm.generate(
                &shots,
                filmcraft_scenes::prompt::SYSTEM,
                &filmcraft_scenes::prompt::shot_prompt(1, false),
                filmcraft_scenes::prompt::PREFILL,
                &o,
                &|| false,
            )?;
            runs.push(t.elapsed().as_secs_f64());
            answer = answers.into_iter().next().unwrap_or_default();
            generated = stats.generated;
        }
        report.insert("qwen3vl".into(), serde_json::json!({"load_s": load, "generate_s": runs, "tokens": generated, "answer": answer}));
    }
    std::fs::write(out.join("scenes.json"), serde_json::to_vec_pretty(&serde_json::Value::Object(report))?)?;
    eprintln!("wrote {}", out.join("scenes.json").display());
    Ok(())
}
