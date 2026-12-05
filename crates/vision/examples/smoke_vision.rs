//! A smoke run of the vision networks, for comparing two builds (a candle upgrade): each model
//! that is installed runs on a drawn picture on the GPU and on the CPU (candle), and the masks,
//! maps, pictures, detections and times go to `<out>`. Measurement only.
//!
//! ```sh
//! cargo run --release -p filmcraft-vision --features model --example smoke_vision -- <models dir> <out dir>
//! ```

use std::path::{Path, PathBuf};
use std::time::Instant;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const W: usize = 640;
const H: usize = 360;

/// A drawn picture: a soft-noise ground, a figure (head and body) and a face on it (an oval with
/// eyes, brows, a nose shadow and a mouth), shifted right by `dx` pixels.
fn picture(dx: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            let i = (y * W + x) * 4;
            let g = (((x * 7 + y * 13) % 23) as u8).saturating_add(30);
            let (fx, fy) = (x as f32 - dx as f32, y as f32);
            let head = ((fx - 320.0).powi(2) + (fy - 90.0).powi(2)).sqrt() < 30.0;
            let body = (270.0..370.0).contains(&fx) && (120.0..330.0).contains(&fy);
            // the face, right of the figure
            let (u, v) = ((fx - 500.0) / 55.0, (fy - 170.0) / 72.0);
            let face = u * u + v * v < 1.0;
            let eye = |cx: f32| ((fx - cx).powi(2) / 64.0 + (fy - 150.0).powi(2) / 16.0) < 1.0;
            let brow = |cx: f32| (fx - cx).abs() < 12.0 && (fy - 136.0).abs() < 2.5;
            let nose = (fx - 500.0).abs() < 4.0 && (155.0..190.0).contains(&fy);
            let mouth = ((fx - 500.0).powi(2) / 400.0 + (fy - 208.0).powi(2) / 25.0) < 1.0;
            let hair = ((fx - 500.0) / 60.0).powi(2) + ((fy - 140.0) / 80.0).powi(2) < 1.0 && fy < 115.0;
            let v = if eye(480.0) || eye(520.0) {
                [40, 30, 30]
            } else if brow(480.0) || brow(520.0) || hair {
                [60, 40, 30]
            } else if mouth {
                [170, 70, 70]
            } else if nose {
                [190, 140, 115]
            } else if face {
                [225, 180, 150]
            } else if head || body {
                [220, 180, 150]
            } else {
                [g, g.saturating_add(10), g.saturating_add(20)]
            };
            rgba[i..i + 4].copy_from_slice(&[v[0], v[1], v[2], 255]);
        }
    }
    rgba
}

fn crop(rgba: &[u8], x0: usize, y0: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for y in y0..y0 + h {
        let i = (y * W + x0) * 4;
        out.extend_from_slice(&rgba[i..i + w * 4]);
    }
    out
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `f` three times (the first compiles the GPU's kernels): the last result and the times.
fn timed<T>(mut f: impl FnMut() -> Result<T, filmcraft_vision::VisionError>) -> Res<(T, Vec<f64>)> {
    let mut runs = Vec::new();
    let mut last = None;
    for _ in 0..3 {
        let t = Instant::now();
        last = Some(f()?);
        runs.push(t.elapsed().as_secs_f64());
    }
    Ok((last.ok_or("no run")?, runs))
}

fn main() -> Res<()> {
    use filmcraft_vision::*;
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (Some(models), Some(out)) = (a.first(), a.get(1)) else {
        eprintln!("usage: smoke_vision <models dir> <out dir>");
        std::process::exit(2);
    };
    let (models, out) = (PathBuf::from(models), PathBuf::from(out));
    let models: &Path = &models;
    std::fs::create_dir_all(&out)?;
    let pic = picture(0);
    let moved = picture(12);
    let mut report = serde_json::Map::new();
    let mut put = |k: String, v: serde_json::Value| {
        eprintln!("{k}: {v}");
        report.insert(k, v);
    };
    for gpu in [true, false] {
        let on = if gpu { "gpu" } else { "cpu" };

        // MobileSAM: the figure from two points inside and two outside
        let t = Instant::now();
        match segment::Segmenter::load(models, gpu) {
            Ok(seg) => {
                let load = t.elapsed().as_secs_f64();
                let (m, runs) = timed(|| {
                    let e = seg.embed(&pic, W, H)?;
                    seg.cut(&e, &[(320.0, 90.0), (320.0, 220.0)], &[(150.0, 200.0), (500.0, 170.0)])
                })?;
                std::fs::write(out.join(format!("sam_{on}.u8")), &m.alpha)?;
                put(
                    format!("sam_{on}"),
                    serde_json::json!({"device": seg.device_name(), "load_s": load, "run_s": runs, "w": m.w, "h": m.h, "score": m.score, "area": m.area()}),
                );
            }
            Err(e) => eprintln!("MobileSAM: {e}"),
        }

        // YuNet faces and LPD-YuNet plates
        match Detectors::load_on(models, true, true, gpu) {
            Ok(d) => {
                let mut found = Vec::new();
                let mut runs = Vec::new();
                if let Some(f) = &d.face {
                    let (v, r) = timed(|| f.detect(&pic, W, H, FACE_SIDE, 0.3))?;
                    found.extend(v);
                    runs.extend(r);
                }
                if let Some(p) = &d.plate {
                    let (v, r) = timed(|| p.detect(&pic, W, H, PLATE_SIDE, 0.3))?;
                    found.extend(v);
                    runs.extend(r);
                }
                put(format!("detect_{on}"), serde_json::json!({"device": d.device_name(), "run_s": runs, "found": serde_json::to_value(&found)?}));
            }
            Err(e) => eprintln!("detectors: {e}"),
        }

        // D-FINE people and RTMPose poses
        match ProfileDetector::load_on(models, gpu) {
            Ok(p) => {
                let (people, runs) = timed(|| p.people(&pic, W, H))?;
                let people: Vec<_> = people
                    .iter()
                    .map(|q| serde_json::json!({"bbox": q.bbox, "score": q.score, "keypoints": q.keypoints.iter().map(|k| [k.x, k.y, k.score]).collect::<Vec<_>>()}))
                    .collect();
                put(format!("people_{on}"), serde_json::json!({"device": p.device_name(), "run_s": runs, "people": people}));
            }
            Err(e) => eprintln!("profile detector: {e}"),
        }

        // Depth Anything V2
        match depth::DepthEstimator::load(models, gpu) {
            Ok(d) => {
                let (m, runs) = timed(|| d.estimate(&pic, W, H))?;
                std::fs::write(out.join(format!("depth_{on}.f32")), f32s(&m.near))?;
                put(format!("depth_{on}"), serde_json::json!({"device": d.device_name(), "run_s": runs, "w": m.w, "h": m.h}));
            }
            Err(e) => eprintln!("depth: {e}"),
        }

        // Real-ESRGAN on the face (96 × 64)
        match upscale::Upscaler::load(models, gpu) {
            Ok(u) => {
                let small = crop(&pic, 452, 138, 96, 64);
                let ((big, bw, bh), runs) = timed(|| u.upscale(&small, 96, 64, 0.0, &mut |_, _| true))?;
                std::fs::write(out.join(format!("upscale_{on}.u8")), &big)?;
                put(format!("upscale_{on}"), serde_json::json!({"device": u.device_name(), "run_s": runs, "w": bw, "h": bh}));
            }
            Err(e) => eprintln!("upscale: {e}"),
        }

        // RIFE between the picture and the picture moved
        match interp::Interpolator::load(models, gpu) {
            Ok(r) => {
                let (mid, runs) = timed(|| r.between(&pic, &moved, W, H, 0.5))?;
                std::fs::write(out.join(format!("interp_{on}.u8")), &mid)?;
                put(format!("interp_{on}"), serde_json::json!({"device": r.device_name(), "run_s": runs}));
            }
            Err(e) => eprintln!("interp: {e}"),
        }

        // MI-GAN filling the figure's body
        match inpaint::Inpainter::load(models, gpu) {
            Ok(m) => {
                let hole: Vec<u8> = (0..W * H).map(|i| if (260..380).contains(&(i % W)) && (110..340).contains(&(i / W)) { 255 } else { 0 }).collect();
                let (filled, runs) = timed(|| m.inpaint(&pic, W, H, &hole))?;
                std::fs::write(out.join(format!("inpaint_{on}.u8")), &filled)?;
                put(format!("inpaint_{on}"), serde_json::json!({"device": m.device_name(), "run_s": runs}));
            }
            Err(e) => eprintln!("inpaint: {e}"),
        }

        // AuraFace on the drawn face, aligned by its eyes, nose and mouth corners
        if catalog::face_id_installed(models) {
            let mut f = face_id::FaceEmbedder::load(&catalog::face_id_dir(models).join(catalog::FACE_ID.name))?;
            if gpu {
                f.use_gpu();
            }
            let marks = [[480.0, 150.0], [520.0, 150.0], [500.0, 185.0], [482.0, 208.0], [518.0, 208.0]];
            let face = face_id::align(&pic, W, H, &marks).ok_or("the face does not align")?;
            let (v, runs) = timed(|| f.embed(std::slice::from_ref(&face)))?;
            let v = v.first().ok_or("no fingerprint")?;
            std::fs::write(out.join(format!("faceid_{on}.f32")), f32s(v))?;
            put(format!("faceid_{on}"), serde_json::json!({"gpu": f.on_gpu(), "run_s": runs}));
        }
    }
    std::fs::write(out.join("vision.json"), serde_json::to_vec_pretty(&serde_json::Value::Object(report))?)?;
    Ok(())
}
