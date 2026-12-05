//! SepFormer's plumbing with random weights (shapes, windows, hostile audio), the checks that
//! refuse files that are not the model's, and (with `FILMCRAFT_SEPFORMER_DIR` naming the
//! release's folder) the real model.

use super::*;
use crate::separate::{Separator, WindowParams, si_snr, si_snr_pair};

/// A configuration written like the release's (the same settings, our own text).
const YAML: &str = "num_spks: 2
sample_rate: 8000
kernel_stride: 8
Encoder: !new:speechbrain.lobes.models.dual_path.Encoder
  kernel_size: 16
  out_channels: 256
SBtfintra: !new:speechbrain.lobes.models.dual_path.SBTransformerBlock
  num_layers: 8
  d_model: 256
  nhead: 8
  d_ffn: 1024
  dropout: 0
  use_positional_encoding: true
  norm_before: true
SBtfinter: !new:speechbrain.lobes.models.dual_path.SBTransformerBlock
  num_layers: 8
  d_model: 256
  nhead: 8
  d_ffn: 1024
  dropout: 0
  use_positional_encoding: true
  norm_before: true
MaskNet: !new:speechbrain.lobes.models.dual_path.Dual_Path_Model
  num_spks: 2
  in_channels: 256
  out_channels: 256
  num_layers: 2
  K: 250
  intra_model: !ref <SBtfintra>
  inter_model: !ref <SBtfinter>
  norm: ln
  linear_layer_after_inter_intra: false
  skip_around_intra: true
Decoder: !new:speechbrain.lobes.models.dual_path.Decoder
  in_channels: 256
  out_channels: 1
  kernel_size: 16
  stride: 8
  bias: false
modules:
  encoder: !ref <Encoder>
";

#[test]
fn the_configuration_must_be_this_network() {
    check_hyperparams(YAML).unwrap();
    for (from, to) in [
        ("K: 250", "K: 200"),
        ("norm: ln", "norm: gln"),
        ("num_spks: 2\nsample_rate", "num_spks: 3\nsample_rate"),
        ("sample_rate: 8000", "sample_rate: 16000"),
        ("  num_layers: 2", "  num_layers: 4"),
        ("linear_layer_after_inter_intra: false", "linear_layer_after_inter_intra: true"),
        ("  stride: 8", "  stride: 4"),
        ("  bias: false", "  bias: false\n  extra: 1"),
        ("  skip_around_intra: true", "  skip_around_intra: true\n  use_global_pos_enc: true"),
        ("dual_path.Decoder", "dual_path.Other"),
        ("  norm_before: true\nSBtfinter", "  norm_before: false\nSBtfinter"),
        ("kernel_stride: 8", "kernel_stride: 4"),
    ] {
        let y = YAML.replacen(from, to, 1);
        assert_ne!(y, YAML, "{from}");
        assert!(check_hyperparams(&y).is_err(), "accepted {to:?}");
    }
    for junk in ["", "\0\0\0", "num_spks: 2", &"x: y\n".repeat(20_000)] {
        assert!(check_hyperparams(junk).is_err());
    }
}

#[test]
fn the_expected_tensors_are_the_release_s() {
    let m = masknet_tensors();
    assert_eq!(m.len(), 415);
    let params: usize = m.iter().filter(|(n, _)| !n.ends_with(".pe")).map(|(_, s)| s.iter().product::<usize>()).sum();
    // about 25.7 M weights in the mask network (the paper's 26 M with the encoder and decoder)
    assert!((25_000_000..26_500_000).contains(&params), "{params}");
    let mut names: Vec<&String> = m.iter().map(|(n, _)| n).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 415);
}

#[test]
fn positions_are_sinusoids() {
    let p = positions(3);
    assert_eq!(p.len(), 3 * N);
    assert_eq!((p[0], p[1], p[2], p[3]), (0.0, 1.0, 0.0, 1.0));
    assert!((p[N] - 1f32.sin()).abs() < 1e-6 && (p[N + 1] - 1f32.cos()).abs() < 1e-6);
}

/// Deterministic small weights of the right shapes (layer norms 1 and 0, real positions).
fn random_net() -> SepFormer {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.1
    };
    let mut all = HashMap::new();
    let mut tensors = masknet_tensors();
    tensors.push(("encoder.conv1d.weight".into(), vec![N, 1, KERNEL]));
    tensors.push(("decoder.weight".into(), vec![N, 1, KERNEL]));
    for (name, shape) in tensors {
        let n: usize = shape.iter().product();
        let v: Vec<f32> = if name.ends_with(".pe") {
            positions(MAX_POS)
        } else if name.contains("norm") && name.ends_with("weight") {
            vec![1.0; n]
        } else if name.contains("norm") && name.ends_with("bias") {
            vec![0.0; n]
        } else if name == "prelu.weight" {
            vec![0.25]
        } else {
            (0..n).map(|_| rand()).collect()
        };
        all.insert(name, Tensor::from_vec(v, shape, &Device::Cpu).unwrap());
    }
    SepFormer::from_tensors(&all, Device::Cpu).unwrap()
}

#[test]
fn random_weights_keep_shapes_and_survive_hostile_audio() {
    let mut net = random_net();
    net.set_batch(2);
    assert!(!net.on_gpu());
    let a: Vec<f32> = (0..8000).map(|i| (i as f32 * 0.07).sin() * 0.2).collect();
    let b: Vec<f32> = (0..8000).map(|i| (i as f32 * 0.31).sin() * 0.05).collect();
    let short = vec![0.1f32; 1234];
    let tiny = vec![0.3f32; 10];
    let wins: Vec<&[f32]> = vec![&a, &short, &b, &tiny, &[]];
    let out = net.separate_windows(&wins).unwrap();
    assert_eq!(out.len(), 5);
    for (w, [x, y]) in wins.iter().zip(&out) {
        assert_eq!((x.len(), y.len()), (w.len(), w.len()));
        assert!(x.iter().chain(y).all(|v| v.is_finite()));
    }
    // a batch gives what each window gives alone
    let alone = net.separate_windows(&[&b]).unwrap();
    let worst = alone[0][0].iter().zip(&out[2][0]).map(|(p, q)| (p - q).abs()).fold(0f32, f32::max);
    assert!(worst < 1e-4, "{worst}");
    // the level does not matter (scaled in and out)
    let loud: Vec<f32> = a.iter().map(|v| v * 40.0).collect();
    let l = net.separate_windows(&[&loud]).unwrap();
    let worst = l[0][0].iter().zip(&out[0][0]).map(|(p, q)| (p / 40.0 - q).abs()).fold(0f32, f32::max);
    assert!(worst < 1e-4, "{worst}");
    // hostile samples
    let mut bad = a.clone();
    bad[10] = f32::NAN;
    bad[20] = f32::INFINITY;
    bad[30] = 1e30;
    let r = net.separate_windows(&[&bad, &vec![0.0; 3000]]).unwrap();
    assert!(r.iter().flat_map(|p| p.iter().flatten()).all(|v| v.is_finite()));
    // too long a window is an error
    let long = vec![0.0f32; MAX_WINDOW + 1];
    assert!(net.separate_windows(&[&long]).is_err());
    // long audio through the windows
    let mix: Vec<f32> = (0..8000 * 5).map(|i| (i as f32 * 0.05).sin() * 0.1).collect();
    let ([x, y], st) = crate::separate::separate(&net, &mix, &WindowParams { window: 2.0, overlap: 0.5 }, &mut |_| true).unwrap();
    assert_eq!((x.len(), y.len(), st.windows), (mix.len(), mix.len(), 3));
    assert_eq!(Separator::rate(&net), RATE);
}

// ------------------------------------------------------------------ checkpoint files by hand

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// A zip archive of stored (uncompressed) entries.
fn zip(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let off = out.len() as u32;
        let crc = crc32(data);
        let le16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
        let le32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        le32(&mut out, 0x0403_4b50);
        for x in [20u16, 0, 0, 0, 0] {
            le16(&mut out, x);
        }
        for x in [crc, data.len() as u32, data.len() as u32] {
            le32(&mut out, x);
        }
        le16(&mut out, name.len() as u16);
        le16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        le32(&mut central, 0x0201_4b50);
        for x in [20u16, 20, 0, 0, 0, 0] {
            le16(&mut central, x);
        }
        for x in [crc, data.len() as u32, data.len() as u32] {
            le32(&mut central, x);
        }
        for x in [name.len() as u16, 0, 0, 0, 0] {
            le16(&mut central, x);
        }
        le32(&mut central, 0);
        le32(&mut central, off);
        central.extend_from_slice(name.as_bytes());
    }
    let (cd_off, cd_len) = (out.len() as u32, central.len() as u32);
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for x in [0u16, 0, entries.len() as u16, entries.len() as u16] {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// A PyTorch checkpoint (state dict of float tensors filled with `fill`) as `torch.save` writes
/// one; `short` leaves the tensors' rebuild arguments out (a malformed file).
fn checkpoint(tensors: &[(&str, Vec<usize>)], fill: f32, short: bool) -> Vec<u8> {
    fn text(p: &mut Vec<u8>, s: &str) {
        p.push(b'X');
        p.extend_from_slice(&(s.len() as u32).to_le_bytes());
        p.extend_from_slice(s.as_bytes());
    }
    fn int(p: &mut Vec<u8>, v: usize) {
        p.push(b'J');
        p.extend_from_slice(&(v as i32).to_le_bytes());
    }
    fn global(p: &mut Vec<u8>, module: &str, name: &str) {
        p.push(b'c');
        p.extend_from_slice(format!("{module}\n{name}\n").as_bytes());
    }
    let mut p = vec![0x80, 2, b'}', b'('];
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (i, (name, shape)) in tensors.iter().enumerate() {
        let n: usize = shape.iter().product();
        text(&mut p, name);
        global(&mut p, "torch._utils", "_rebuild_tensor_v2");
        p.extend_from_slice(b"((");
        text(&mut p, "storage");
        global(&mut p, "torch", "FloatStorage");
        text(&mut p, &i.to_string());
        text(&mut p, "cpu");
        int(&mut p, n);
        p.extend_from_slice(b"tQ");
        if !short {
            int(&mut p, 0);
            p.push(b'(');
            for d in shape {
                int(&mut p, *d);
            }
            p.push(b't');
            p.push(b'(');
            let mut stride = 1;
            let mut strides = vec![0; shape.len()];
            for (k, d) in shape.iter().enumerate().rev() {
                strides[k] = stride;
                stride *= d;
            }
            for s in strides {
                int(&mut p, s);
            }
            p.extend_from_slice(b"t\x89");
        }
        p.extend_from_slice(b"tR");
        files.push((format!("archive/data/{i}"), std::iter::repeat_n(fill, n).flat_map(f32::to_le_bytes).collect()));
    }
    p.extend_from_slice(b"u.");
    let mut entries: Vec<(&str, Vec<u8>)> = vec![("archive/data.pkl", p)];
    for (name, data) in &files {
        entries.push((name.as_str(), data.clone()));
    }
    entries.push(("archive/version", b"3\n".to_vec()));
    zip(&entries)
}

#[test]
fn files_that_are_not_the_model_are_refused_without_panics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("encoder.ckpt");
    let want = encoder_tensors();
    let write = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        read_checked(&path, MAX_SMALL, &want)
    };
    // the real layout loads
    let ok = write(&checkpoint(&[("conv1d.weight", vec![N, 1, KERNEL])], 0.5, false)).unwrap();
    assert_eq!(ok["conv1d.weight"].dims(), &[N, 1, KERNEL]);
    // garbage, empty, truncated, wrong names, shapes, extra or missing tensors, non-finite values,
    // a malformed pickle (candle's reader panics on it: caught)
    let good = checkpoint(&[("conv1d.weight", vec![N, 1, KERNEL])], 0.5, false);
    let mut flipped = good.clone();
    for i in (0..flipped.len()).step_by(97) {
        flipped[i] ^= 0x5a;
    }
    for (what, bytes) in [
        ("garbage", (0..5000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect::<Vec<u8>>()),
        ("empty", Vec::new()),
        ("truncated", good[..good.len() / 2].to_vec()),
        ("bit flips", flipped),
        ("wrong name", checkpoint(&[("conv.weight", vec![N, 1, KERNEL])], 0.5, false)),
        ("wrong shape", checkpoint(&[("conv1d.weight", vec![N, 1, 8])], 0.5, false)),
        ("extra tensor", checkpoint(&[("conv1d.weight", vec![N, 1, KERNEL]), ("bias", vec![N])], 0.5, false)),
        ("nothing", checkpoint(&[], 0.5, false)),
        ("not finite", checkpoint(&[("conv1d.weight", vec![N, 1, KERNEL])], f32::NAN, false)),
        ("malformed", checkpoint(&[("conv1d.weight", vec![N, 1, KERNEL])], 0.5, true)),
    ] {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write(&bytes)));
        assert!(matches!(r, Ok(Err(_))), "{what}: {:?}", r.map(|x| x.map(|m| m.len())));
    }
    // a file larger than the cap is not even opened
    std::fs::write(&path, vec![0u8; (MAX_SMALL + 1) as usize]).unwrap();
    assert!(read_checked(&path, MAX_SMALL, &want).is_err());
    assert!(read_checked(&dir.path().join("missing.ckpt"), MAX_SMALL, &want).is_err());
    // a folder without the release, or with another configuration
    assert!(SepFormer::load(dir.path(), false).is_err());
    std::fs::write(dir.path().join("hyperparams.yaml"), YAML.replace("K: 250", "K: 100")).unwrap();
    assert!(SepFormer::load(dir.path(), false).is_err());
    std::fs::write(dir.path().join("hyperparams.yaml"), YAML).unwrap();
    std::fs::write(dir.path().join("encoder.ckpt"), &good).unwrap();
    std::fs::write(dir.path().join("decoder.ckpt"), checkpoint(&[("weight", vec![N, 1, KERNEL])], 0.1, false)).unwrap();
    std::fs::write(dir.path().join("masknet.ckpt"), checkpoint(&[("norm.weight", vec![N])], 1.0, false)).unwrap();
    let e = SepFormer::load(dir.path(), false).err().unwrap().to_string();
    assert!(e.contains("masknet.ckpt"), "{e}");
    assert!(files_present(dir.path()));
    assert!(load_cached(dir.path()).is_none(), "not the catalogue's files");
}

// ---------------------------------------------------------------------------- the real model

/// A voice-like sound at 8 kHz: a pulse train through two resonances.
fn voice8(f0: f32, formants: [(f32, f32); 2], secs: f32, seed: u32) -> Vec<f32> {
    let x16 = crate::diarize::tests::voice(f0, formants, secs, seed);
    filmcraft_audio_dsp::resample::resample_sinc(&x16, 16_000, RATE)
}

/// The release (`FILMCRAFT_SEPFORMER_DIR`): it loads, CPU and GPU agree, and two synthetic
/// voices come apart (several dB better than the mixture).
#[test]
fn the_real_model_separates_when_present() {
    let Some(dir) = std::env::var_os("FILMCRAFT_SEPFORMER_DIR").map(std::path::PathBuf::from) else { return };
    let cpu = SepFormer::load(&dir, false).unwrap();
    let a = voice8(110.0, [(600.0, 90.0), (1100.0, 120.0)], 4.0, 1);
    let b = voice8(230.0, [(400.0, 80.0), (2600.0, 150.0)], 4.0, 3);
    let mix: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
    let out = cpu.separate_windows(&[&mix]).unwrap();
    let [x, y] = &out[0];
    let (sa, sb, _) = si_snr_pair([x, y], [&a, &b]);
    let (ma, mb) = (si_snr(&mix, &a), si_snr(&mix, &b));
    eprintln!("synthetic voices: {ma:.1} → {sa:.1} dB, {mb:.1} → {sb:.1} dB");
    assert!(sa - ma > 3.0 && sb - mb > 3.0, "{ma} → {sa}, {mb} → {sb}");
    let gpu = SepFormer::load(&dir, true).unwrap();
    if gpu.on_gpu() {
        let g = gpu.separate_windows(&[&mix]).unwrap();
        let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
        let worst = g[0][0].iter().zip(x).chain(g[0][1].iter().zip(y)).map(|(p, q)| (p - q).abs()).fold(0f32, f32::max);
        assert!(worst < 1e-3 * peak.max(1e-3), "GPU and CPU differ by {worst} (peak {peak})");
    }
}
