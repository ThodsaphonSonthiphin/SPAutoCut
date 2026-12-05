//! The BigVGAN v2 vocoder (NVIDIA, MIT), inference only: log mel → waveform at 24 kHz.
//!
//! The checkpoint is `cckm/bigvgan_melspec` (MIT): NVIDIA's `bigvgan_v2_24khz_100band_256x`
//! generator trained on with the mel Vocos and F5-TTS use (24 kHz, 1024-point FFT, hop 256, 100
//! HTK bands, magnitudes, natural log), so it reads the mel this port's DiT writes. Ported from
//! the MIT reference (`bigvgan.py`, `activations.py`, `alias_free_activation/torch/*.py`).
//!
//! - A 7-tap convolution (100 → 1536 channels), then six stages. Each halves the channels and
//!   raises the rate (×4, ×4, ×2, ×2, ×2, ×2 = 256) with a transposed convolution, and averages
//!   three **AMP blocks** (kernels 3, 7, 11): three rounds of activation, dilated convolution
//!   (dilations 1, 3, 5), activation, convolution, residual.
//! - The activation is **SnakeBeta** — `x + sin²(αx) / β`, α and β per channel, stored as
//!   logarithms — applied **anti-aliased**: the signal is upsampled ×2 through a 12-tap
//!   Kaiser-windowed sinc, activated, and low-passed back down ×2 with the same filter, so the
//!   harmonics the nonlinearity makes above the band are removed instead of folding back as
//!   pitch-dependent noise.
//! - A last activation, a 7-tap convolution to one channel without bias, clamped to ±1.
//!
//! The resampling filter is the same for every channel, so both directions are written as sums
//! of shifted copies of the tensor (two 6-tap polyphase branches up, twelve taps down): plain
//! element-wise kernels on any device instead of grouped convolutions with one group a channel.
//! The filter is computed here ([`kaiser_sinc`]) and checked against the one the checkpoint
//! stores.
//!
//! The checkpoint is a PyTorch pickle read with candle's restricted reader (it rebuilds tensors
//! and runs no code from the file), weight norm folded on load; before that its size and
//! SHA-256 are checked against the catalogue's pin. Every tensor's shape is checked.

use std::path::Path;

use candle_core::{Device, Tensor};

use super::MELS;
use crate::kokoro::weights::Weights;
use crate::voxcpm::{R, err};

/// The generator's file in a release, and its configuration.
pub const WEIGHTS: &str = "g_00400000";
pub const CONFIG: &str = "config.json";
/// Channels after the first convolution.
const CHANNELS: usize = 1536;
/// Rate factor and kernel of each stage's transposed convolution.
const UPS: [(usize, usize); 6] = [(4, 8), (4, 8), (2, 4), (2, 4), (2, 4), (2, 4)];
/// Kernels of a stage's three AMP blocks, and each block's dilations.
const KERNELS: [usize; 3] = [3, 7, 11];
const DILATIONS: [usize; 3] = [1, 3, 5];
/// Taps of the resampling filter around an activation (rate ×2 and back).
const TAPS: usize = 12;
/// Mel frames decoded at once: memory is bounded and a long utterance costs what its pieces do.
const WINDOW: usize = 480;
/// Frames of context decoded on each side of a window and cut away (the generator sees about
/// 35 frames each way).
const CONTEXT: usize = 48;
/// Samples the release's output is late by ([`BigVgan::decode`]): half a hop.
pub(crate) const LATE: usize = super::HOP / 2;
/// Longest mel accepted: the DiT's 4096 positions.
const MAX_FRAMES: usize = 4096;

/// Values of `config.json` this port is written for.
const EXPECT: &[(&str, &str)] = &[
    ("resblock", "\"1\""),
    ("upsample_rates", "[4,4,2,2,2,2]"),
    ("upsample_kernel_sizes", "[8,8,4,4,4,4]"),
    ("upsample_initial_channel", "1536"),
    ("resblock_kernel_sizes", "[3,7,11]"),
    ("resblock_dilation_sizes", "[[1,3,5],[1,3,5],[1,3,5]]"),
    ("use_tanh_at_final", "false"),
    ("use_bias_at_final", "false"),
    ("activation", "\"snakebeta\""),
    ("snake_logscale", "true"),
    ("num_mels", "100"),
    ("n_fft", "1024"),
    ("hop_size", "256"),
    ("win_size", "1024"),
    ("sampling_rate", "24000"),
    ("fmin", "0"),
    ("fmax", "null"),
];

/// `config.json` names the architecture this port implements.
pub(crate) fn check_config(path: &Path) -> R<()> {
    let meta = std::fs::metadata(path).map_err(|e| err(format!("{}: {e}", path.display())))?;
    if meta.len() > 1 << 20 {
        return Err(err("the vocoder's config.json is too large"));
    }
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).map_err(|e| err(format!("{}: {e}", path.display())))?).map_err(err)?;
    for (key, want) in EXPECT {
        let got = serde_json::to_string(v.get(key).ok_or_else(|| err(format!("the vocoder's config.json: missing `{key}`")))?).map_err(err)?;
        if got != *want {
            return Err(err(format!("the vocoder's config.json: `{key}` is {got}, this build supports {want}")));
        }
    }
    Ok(())
}

/// The modified Bessel function of the first kind, order zero (its power series).
fn bessel_i0(x: f64) -> f64 {
    let q = x * x / 4.0;
    let (mut sum, mut term) = (1.0f64, 1.0f64);
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// The reference's `kaiser_sinc_filter1d(cutoff, half_width, taps)`: a Kaiser-windowed sinc
/// low-pass of an even number of taps, normalised to sum to one. `cutoff` and `half_width` are
/// in cycles a sample (0.25 and 0.3 around an activation).
pub(crate) fn kaiser_sinc(cutoff: f64, half_width: f64, taps: usize) -> Vec<f64> {
    let half = (taps / 2) as f64;
    let a = 2.285 * (half - 1.0) * std::f64::consts::PI * 4.0 * half_width + 7.95;
    let beta = if a > 50.0 {
        0.1102 * (a - 8.7)
    } else if a >= 21.0 {
        0.5842 * (a - 21.0).powf(0.4) + 0.07886 * (a - 21.0)
    } else {
        0.0
    };
    let n1 = (taps.max(2) - 1) as f64;
    let mut f: Vec<f64> = (0..taps)
        .map(|i| {
            // torch.kaiser_window(periodic=False)
            let r = 2.0 * i as f64 / n1 - 1.0;
            let w = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta);
            let t = i as f64 - half + 0.5;
            let x = 2.0 * cutoff * t * std::f64::consts::PI;
            let sinc = if x.abs() < 1e-12 { 1.0 } else { x.sin() / x };
            2.0 * cutoff * w * sinc
        })
        .collect();
    let sum: f64 = f.iter().sum();
    if sum.abs() > 1e-12 {
        f.iter_mut().for_each(|v| *v /= sum);
    }
    f
}

/// `x` `[1, c, t]` with its first and last sample repeated `left` and `right` times.
fn replicate_pad(x: &Tensor, left: usize, right: usize) -> R<Tensor> {
    let (b, c, t) = x.dims3().map_err(err)?;
    if t == 0 {
        return Err(err("nothing to pad"));
    }
    let first = x.narrow(2, 0, 1).map_err(err)?.broadcast_as((b, c, left)).map_err(err)?;
    let last = x.narrow(2, t - 1, 1).map_err(err)?.broadcast_as((b, c, right)).map_err(err)?;
    Tensor::cat(&[&first, x, &last], 2).map_err(err)
}

/// The reference's `UpSample1d(ratio=2, kernel_size=12)`: `[1, c, t]` → `[1, c, 2t]`.
///
/// It pads five samples each side by repetition, runs a stride-2 transposed convolution with
/// the filter, doubles the result and cuts 15 samples from each end. Written out, the even and
/// odd outputs are two 6-tap filters over the padded input:
/// `y[2j] = 2 Σ f[i]·p[j + (15 − i)/2]` over odd `i`, `y[2j+1] = 2 Σ f[i]·p[j + (16 − i)/2]`
/// over even `i`.
fn upsample(x: &Tensor, f: &[f64]) -> R<Tensor> {
    let (b, c, t) = x.dims3().map_err(err)?;
    let p = replicate_pad(x, 5, 5)?;
    let mut phases: [Option<Tensor>; 2] = [None, None];
    for (i, tap) in f.iter().enumerate().take(TAPS) {
        // an odd tap feeds the even outputs
        let (phase, at) = if i % 2 == 1 { (0, (15 - i) / 2) } else { (1, (16 - i) / 2) };
        let part = (p.narrow(2, at, t).map_err(err)? * (2.0 * tap)).map_err(err)?;
        let Some(slot) = phases.get_mut(phase) else { continue };
        *slot = Some(match slot.take() {
            Some(sum) => (sum + part).map_err(err)?,
            None => part,
        });
    }
    let [Some(even), Some(odd)] = phases else { return Err(err("the resampling filter is empty")) };
    Tensor::stack(&[&even, &odd], 3).map_err(err)?.reshape((b, c, 2 * t)).map_err(err)
}

/// The reference's `DownSample1d(ratio=2, kernel_size=12)`: `[1, c, 2t]` → `[1, c, t]`.
///
/// It pads five samples left and six right by repetition and runs a stride-2 convolution with
/// the filter: `z[j] = Σ f[i]·p[2j + i]`. The padded signal is split once into its even and odd
/// samples, so each tap is a shifted copy.
fn downsample(x: &Tensor, f: &[f64]) -> R<Tensor> {
    let (b, c, t2) = x.dims3().map_err(err)?;
    if t2 % 2 != 0 {
        return Err(err("the low-pass takes an even number of samples"));
    }
    let t = t2 / 2;
    // one more repeated sample than the reference pads, to an even length (never read)
    let p = replicate_pad(x, 5, 7)?.reshape((b, c, t + 6, 2)).map_err(err)?;
    let halves = [p.narrow(3, 0, 1).map_err(err)?.squeeze(3).map_err(err)?, p.narrow(3, 1, 1).map_err(err)?.squeeze(3).map_err(err)?];
    let mut out: Option<Tensor> = None;
    for (i, tap) in f.iter().enumerate().take(TAPS) {
        let Some(half) = halves.get(i % 2) else { continue };
        let part = (half.narrow(2, i / 2, t).map_err(err)? * *tap).map_err(err)?;
        out = Some(match out {
            Some(sum) => (sum + part).map_err(err)?,
            None => part,
        });
    }
    out.ok_or_else(|| err("the resampling filter is empty"))
}

/// SnakeBeta with its parameters ready: `x + sin²(αx)·(1 / (β + 1e-9))`.
struct SnakeBeta {
    alpha: Tensor,
    inv_beta: Tensor,
}

impl SnakeBeta {
    fn load(w: &Weights, name: &str, channels: usize) -> R<SnakeBeta> {
        let alpha = w.shaped(&format!("{name}.alpha"), &[channels])?.exp().map_err(err)?.reshape((1, channels, 1)).map_err(err)?;
        let beta = w.shaped(&format!("{name}.beta"), &[channels])?.exp().map_err(err)?;
        let inv_beta = (beta + 1e-9).map_err(err)?.recip().map_err(err)?.reshape((1, channels, 1)).map_err(err)?;
        Ok(SnakeBeta { alpha, inv_beta })
    }

    /// The anti-aliased activation: up ×2, SnakeBeta, down ×2.
    fn fwd(&self, x: &Tensor, f: &[f64]) -> R<Tensor> {
        let up = upsample(x, f)?;
        let s = up.broadcast_mul(&self.alpha).map_err(err)?.sin().map_err(err)?.sqr().map_err(err)?;
        let y = (up + s.broadcast_mul(&self.inv_beta).map_err(err)?).map_err(err)?;
        downsample(&y, f)
    }
}

/// A convolution `[out, in, k]` with its bias, "same" padding for its dilation.
struct Conv {
    w: Tensor,
    b: Option<Tensor>,
    pad: usize,
    dilation: usize,
}

impl Conv {
    fn load(w: &Weights, name: &str, out: usize, inp: usize, k: usize, dilation: usize, bias: bool) -> R<Conv> {
        Ok(Conv {
            w: w.shaped(&format!("{name}.weight"), &[out, inp, k])?,
            b: if bias { Some(w.shaped(&format!("{name}.bias"), &[out])?.reshape((1, out, 1)).map_err(err)?) } else { None },
            pad: dilation * (k - 1) / 2,
            dilation,
        })
    }

    fn fwd(&self, x: &Tensor) -> R<Tensor> {
        let y = x.conv1d(&self.w, self.pad, 1, self.dilation, 1).map_err(err)?;
        match &self.b {
            Some(b) => y.broadcast_add(b).map_err(err),
            None => Ok(y),
        }
    }
}

/// An AMP block: three rounds of activation, dilated convolution, activation, convolution,
/// residual.
struct AmpBlock {
    convs1: Vec<Conv>,
    convs2: Vec<Conv>,
    acts: Vec<SnakeBeta>,
}

impl AmpBlock {
    fn load(w: &Weights, name: &str, ch: usize, k: usize) -> R<AmpBlock> {
        let mut b = AmpBlock { convs1: Vec::new(), convs2: Vec::new(), acts: Vec::new() };
        for (i, d) in DILATIONS.iter().enumerate() {
            b.convs1.push(Conv::load(w, &format!("{name}.convs1.{i}"), ch, ch, k, *d, true)?);
            b.convs2.push(Conv::load(w, &format!("{name}.convs2.{i}"), ch, ch, k, 1, true)?);
        }
        for i in 0..2 * DILATIONS.len() {
            b.acts.push(SnakeBeta::load(w, &format!("{name}.activations.{i}.act"), ch)?);
        }
        Ok(b)
    }

    fn fwd(&self, x: &Tensor, f: &[f64]) -> R<Tensor> {
        let mut x = x.clone();
        for (i, (c1, c2)) in self.convs1.iter().zip(&self.convs2).enumerate() {
            let (Some(a1), Some(a2)) = (self.acts.get(2 * i), self.acts.get(2 * i + 1)) else { return Err(err("an AMP block lost an activation")) };
            let y = c2.fwd(&a2.fwd(&c1.fwd(&a1.fwd(&x, f)?)?, f)?)?;
            x = (x + y).map_err(err)?;
        }
        Ok(x)
    }
}

/// A stage: the transposed convolution `[in, in / 2, k]` and its three AMP blocks.
struct Stage {
    up_w: Tensor,
    up_b: Tensor,
    rate: usize,
    pad: usize,
    blocks: Vec<AmpBlock>,
}

pub(crate) struct BigVgan {
    pre: Conv,
    stages: Vec<Stage>,
    post_act: SnakeBeta,
    post: Conv,
    filter: Vec<f64>,
    dev: Device,
}

impl BigVgan {
    /// Load the release in `dir` ([`WEIGHTS`], [`CONFIG`]) on `dev`. The checkpoint's bytes are
    /// checked against `pin` (the catalogue's size and SHA-256) before the pickle is read.
    pub(crate) fn load(dir: &Path, pin: &crate::catalog::ModelFile, dev: &Device) -> R<BigVgan> {
        check_config(&dir.join(CONFIG))?;
        let path = dir.join(WEIGHTS);
        crate::catalog::verify(&path, pin)?;
        let w = Weights::load_key(&path, "generator")?;
        if w.get("conv_pre.weight")?.dims().first() != Some(&CHANNELS) {
            return Err(err("the vocoder is not the 1536-channel release"));
        }
        Self::from_weights(&w, dev)
    }

    /// The generator from weights already read (on the CPU), moved to `dev`. Its width is the
    /// first convolution's (the release: [`CHANNELS`]; a multiple of 64, so six halvings leave
    /// whole channels).
    pub(crate) fn from_weights(w: &Weights, dev: &Device) -> R<BigVgan> {
        let width = w.get("conv_pre.weight")?.dims().first().copied().unwrap_or(0);
        if width == 0 || width % 64 != 0 || width > CHANNELS {
            return Err(err(format!("the vocoder's first convolution has {width} channels")));
        }
        let filter = kaiser_sinc(0.25, 0.3, TAPS);
        // the checkpoint stores the filter with every activation: it must be the one computed
        for name in ["activation_post.upsample.filter", "activation_post.downsample.lowpass.filter"] {
            let stored = w.shaped(name, &[1, 1, TAPS])?.flatten_all().map_err(err)?.to_vec1::<f32>().map_err(err)?;
            if stored.iter().zip(&filter).any(|(a, b)| !a.is_finite() || (f64::from(*a) - b).abs() > 1e-5) {
                return Err(err(format!("`{name}` is not the Kaiser filter this vocoder is written for")));
            }
        }
        let on = w.to_device(dev)?;
        let w = &on;
        let pre = Conv::load(w, "conv_pre", width, MELS, 7, 1, true)?;
        let mut stages = Vec::with_capacity(UPS.len());
        let mut ch = width;
        for (i, (rate, k)) in UPS.iter().enumerate() {
            let out = ch / 2;
            let mut blocks = Vec::with_capacity(KERNELS.len());
            for (j, kernel) in KERNELS.iter().enumerate() {
                blocks.push(AmpBlock::load(w, &format!("resblocks.{}", i * KERNELS.len() + j), out, *kernel)?);
            }
            stages.push(Stage {
                up_w: w.shaped(&format!("ups.{i}.0.weight"), &[ch, out, *k])?,
                up_b: w.shaped(&format!("ups.{i}.0.bias"), &[out])?.reshape((1, out, 1)).map_err(err)?,
                rate: *rate,
                pad: (k - rate) / 2,
                blocks,
            });
            ch = out;
        }
        Ok(BigVgan {
            pre,
            stages,
            post_act: SnakeBeta::load(w, "activation_post.act", ch)?,
            post: Conv::load(w, "conv_post", 1, ch, 7, 1, false)?,
            filter,
            dev: dev.clone(),
        })
    }

    /// `256 · frames` samples of `frames` log-mel frames (`[frames][MELS]` row-major).
    fn window(&self, mel: &[f32], frames: usize) -> R<Vec<f32>> {
        let x = Tensor::from_slice(mel, (1, frames, MELS), &self.dev).map_err(err)?.transpose(1, 2).map_err(err)?.contiguous().map_err(err)?;
        let mut x = self.pre.fwd(&x)?;
        for s in &self.stages {
            x = x.conv_transpose1d(&s.up_w, s.pad, 0, s.rate, 1, 1).map_err(err)?.broadcast_add(&s.up_b).map_err(err)?;
            let mut sum: Option<Tensor> = None;
            for b in &s.blocks {
                let y = b.fwd(&x, &self.filter)?;
                sum = Some(match sum {
                    Some(t) => (t + y).map_err(err)?,
                    None => y,
                });
            }
            x = (sum.ok_or_else(|| err("a stage without blocks"))? / s.blocks.len().max(1) as f64).map_err(err)?;
        }
        let y = self.post.fwd(&self.post_act.fwd(&x, &self.filter)?)?.clamp(-1f32, 1f32).map_err(err)?;
        let out = y.to_device(&Device::Cpu).map_err(err)?.flatten_all().map_err(err)?.to_vec1::<f32>().map_err(err)?;
        if out.len() != frames * super::HOP {
            return Err(err("the vocoder returned another length than it was asked for"));
        }
        Ok(out)
    }

    /// The waveform of `frames` log-mel frames (`[frames][MELS]` row-major), starting where the
    /// mel's first frame is centred: `256 · frames − 128` samples. Long mels are decoded in
    /// windows of [`WINDOW`] frames, each with [`CONTEXT`] frames of the mel around it that are
    /// cut away again.
    ///
    /// The generator writes 256 samples a frame, and this release writes each frame's half a
    /// hop late: recordings put through the mel and back are nearest their own mel with the
    /// output moved 128 samples earlier (a mean log-mel difference of 0.10 against 0.24
    /// unmoved; Vocos, which has no such offset, 0.125). So the first [`LATE`] samples are
    /// dropped.
    pub(crate) fn decode(&self, mel: &[f32], frames: usize) -> R<Vec<f32>> {
        if !(2..=MAX_FRAMES).contains(&frames) || mel.len() != frames * MELS {
            return Err(err("the vocoder needs two to 4096 whole mel frames"));
        }
        if mel.iter().any(|v| !v.is_finite()) {
            return Err(err("the mel has non-finite values"));
        }
        let mut out = Vec::with_capacity(frames * super::HOP);
        let mut at = 0;
        while at < frames {
            let end = (at + WINDOW).min(frames);
            let (lo, hi) = (at.saturating_sub(CONTEXT), (end + CONTEXT).min(frames));
            let piece = mel.get(lo * MELS..hi * MELS).ok_or_else(|| err("the mel is short"))?;
            let y = self.window(piece, hi - lo)?;
            let cut = y.get((at - lo) * super::HOP..(end - lo) * super::HOP).ok_or_else(|| err("the vocoder's window is short"))?;
            out.extend_from_slice(cut);
            at = end;
        }
        if out.iter().any(|v| !v.is_finite()) {
            return Err(err("the vocoder produced non-finite values"));
        }
        out.drain(..LATE.min(out.len()));
        Ok(out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::voxcpm::Noise;

    /// A generator of the real layout with `channels` after the first convolution, random
    /// weights (weight norm already folded).
    pub(crate) fn fake(channels: usize) -> Weights {
        let mut rng = Noise::new(11);
        let mut map: HashMap<String, Tensor> = HashMap::new();
        let mut put = |name: String, shape: &[usize], scale: f32| {
            let n: usize = shape.iter().product();
            let v: Vec<f32> = rng.take(n).into_iter().map(|x| x * scale).collect();
            map.insert(name, Tensor::from_vec(v, shape, &Device::Cpu).unwrap());
        };
        put("conv_pre.weight".into(), &[channels, MELS, 7], 0.05);
        put("conv_pre.bias".into(), &[channels], 0.05);
        let mut ch = channels;
        for (i, (_, k)) in UPS.iter().enumerate() {
            let out = ch / 2;
            put(format!("ups.{i}.0.weight"), &[ch, out, *k], 0.2);
            put(format!("ups.{i}.0.bias"), &[out], 0.05);
            for (j, kernel) in KERNELS.iter().enumerate() {
                let b = format!("resblocks.{}", i * 3 + j);
                for c in 0..3 {
                    for n in ["convs1", "convs2"] {
                        put(format!("{b}.{n}.{c}.weight"), &[out, out, *kernel], 0.15);
                        put(format!("{b}.{n}.{c}.bias"), &[out], 0.05);
                    }
                }
                for a in 0..6 {
                    put(format!("{b}.activations.{a}.act.alpha"), &[out], 0.3);
                    put(format!("{b}.activations.{a}.act.beta"), &[out], 0.3);
                }
            }
            ch = out;
        }
        put("activation_post.act.alpha".into(), &[ch], 0.3);
        put("activation_post.act.beta".into(), &[ch], 0.3);
        put("conv_post.weight".into(), &[1, ch, 7], 0.2);
        let f: Vec<f32> = kaiser_sinc(0.25, 0.3, TAPS).into_iter().map(|v| v as f32).collect();
        for n in ["activation_post.upsample.filter", "activation_post.downsample.lowpass.filter"] {
            map.insert(n.into(), Tensor::from_vec(f.clone(), (1, 1, TAPS), &Device::Cpu).unwrap());
        }
        Weights::from_map(map)
    }

    fn mel(frames: usize, seed: u64) -> Vec<f32> {
        Noise::new(seed).take(frames * MELS).into_iter().map(|v| v * 2.0 - 5.0).collect()
    }

    /// The filter of `kaiser_sinc_filter1d(0.25, 0.3, 12)` as PyTorch computes it (the values
    /// every activation of the released checkpoint stores).
    #[test]
    fn the_kaiser_filter_is_the_references() {
        let f = kaiser_sinc(0.25, 0.3, TAPS);
        assert_eq!(f.len(), 12);
        assert!((f.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        for i in 0..6 {
            assert!((f[i] - f[11 - i]).abs() < 1e-12, "symmetric");
        }
        // the centre taps carry most of it; the outer ones are small
        assert!(f[5] > 0.4 && f[5] < 0.5, "{}", f[5]);
        assert!(f[0].abs() < 0.01 && f[4].abs() > 0.05);
    }

    /// Up and down sampling against the reference's definition: a stride-2 transposed
    /// convolution over the repeated-edge signal, doubled and cut; a stride-2 convolution.
    #[test]
    fn resampling_matches_the_definition() {
        let f = kaiser_sinc(0.25, 0.3, TAPS);
        let (c, t) = (3usize, 17usize);
        let x: Vec<f32> = Noise::new(5).take(c * t);
        let xt = Tensor::from_vec(x.clone(), (1, c, t), &Device::Cpu).unwrap();
        let up = upsample(&xt, &f).unwrap();
        assert_eq!(up.dims(), &[1, c, 2 * t]);
        let got = up.flatten_all().unwrap().to_vec1::<f32>().unwrap();
        let mut want_up = vec![0f64; c * 2 * t];
        for ch in 0..c {
            let p: Vec<f64> = (0..t + 10).map(|k| f64::from(x[ch * t + (k as isize - 5).clamp(0, t as isize - 1) as usize])).collect();
            let mut full = vec![0f64; 2 * (t + 10 - 1) + TAPS];
            for (k, v) in p.iter().enumerate() {
                for (i, tap) in f.iter().enumerate() {
                    full[2 * k + i] += v * tap;
                }
            }
            for n in 0..2 * t {
                want_up[ch * 2 * t + n] = 2.0 * full[n + 15];
            }
        }
        for (a, b) in got.iter().zip(&want_up) {
            assert!((f64::from(*a) - b).abs() < 1e-5, "{a} {b}");
        }
        let down = downsample(&up, &f).unwrap();
        assert_eq!(down.dims(), &[1, c, t]);
        let got_down = down.flatten_all().unwrap().to_vec1::<f32>().unwrap();
        for ch in 0..c {
            let u = |n: isize| f64::from(got[ch * 2 * t + n.clamp(0, 2 * t as isize - 1) as usize]);
            for j in 0..t {
                let want: f64 = f.iter().enumerate().map(|(i, tap)| tap * u(2 * j as isize + i as isize - 5)).sum();
                assert!((f64::from(got_down[ch * t + j]) - want).abs() < 1e-5);
            }
        }
        // a constant passes both unchanged (the filter sums to one, the edges repeat)
        let ones = Tensor::ones((1, 2, 9), candle_core::DType::F32, &Device::Cpu).unwrap();
        let back = downsample(&upsample(&ones, &f).unwrap(), &f).unwrap().flatten_all().unwrap().to_vec1::<f32>().unwrap();
        assert!(back.iter().all(|v| (v - 1.0).abs() < 1e-5));
    }

    #[test]
    fn a_small_generator_decodes_256_samples_a_frame() {
        let g = BigVgan::from_weights(&fake(64), &Device::Cpu).unwrap();
        let y = g.decode(&mel(5, 1), 5).unwrap();
        assert_eq!(y.len(), 5 * 256 - LATE);
        assert!(y.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        assert!(y.iter().any(|v| v.abs() > 1e-6));
        // deterministic
        assert_eq!(y, g.decode(&mel(5, 1), 5).unwrap());
    }

    #[test]
    fn hostile_mels_and_checkpoints_are_errors() {
        let g = BigVgan::from_weights(&fake(64), &Device::Cpu).unwrap();
        assert!(g.decode(&[], 0).is_err());
        assert!(g.decode(&mel(1, 1), 1).is_err());
        assert!(g.decode(&mel(4, 1), 5).is_err(), "length mismatch");
        let mut bad = mel(4, 1);
        bad[7] = f32::NAN;
        assert!(g.decode(&bad, 4).is_err());
        assert!(g.decode(&vec![0.0; (MAX_FRAMES + 1) * MELS], MAX_FRAMES + 1).is_err());
        // a tensor of another shape, a missing one, a filter that is not the Kaiser filter
        let mut w = fake(64);
        w.insert("conv_post.weight", Tensor::zeros((1, 2, 7), candle_core::DType::F32, &Device::Cpu).unwrap());
        assert!(BigVgan::from_weights(&w, &Device::Cpu).is_err());
        let mut w = fake(64);
        w.insert("resblocks.3.activations.2.act.alpha", Tensor::zeros(5, candle_core::DType::F32, &Device::Cpu).unwrap());
        assert!(BigVgan::from_weights(&w, &Device::Cpu).is_err());
        let mut w = fake(64);
        w.insert("activation_post.upsample.filter", Tensor::ones((1, 1, TAPS), candle_core::DType::F32, &Device::Cpu).unwrap());
        assert!(BigVgan::from_weights(&w, &Device::Cpu).is_err());
        assert!(BigVgan::from_weights(&fake(96), &Device::Cpu).is_err(), "a width six halvings do not divide");
    }

    #[test]
    fn config_must_name_this_architecture() {
        let d = std::env::temp_dir().join(format!("filmcraft-bigvgan-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("config.json");
        let good = r#"{"resblock":"1","upsample_rates":[4,4,2,2,2,2],"upsample_kernel_sizes":[8,8,4,4,4,4],"upsample_initial_channel":1536,
            "resblock_kernel_sizes":[3,7,11],"resblock_dilation_sizes":[[1,3,5],[1,3,5],[1,3,5]],"use_tanh_at_final":false,"use_bias_at_final":false,
            "activation":"snakebeta","snake_logscale":true,"num_mels":100,"n_fft":1024,"hop_size":256,"win_size":1024,"sampling_rate":24000,"fmin":0,"fmax":null}"#;
        std::fs::write(&p, good).unwrap();
        assert!(check_config(&p).is_ok());
        std::fs::write(&p, good.replace("\"hop_size\":256", "\"hop_size\":300")).unwrap();
        assert!(check_config(&p).unwrap_err().to_string().contains("hop_size"));
        std::fs::write(&p, good.replace("\"snakebeta\"", "\"snake\"")).unwrap();
        assert!(check_config(&p).is_err());
        for junk in ["", "{", "[]", "null"] {
            std::fs::write(&p, junk).unwrap();
            assert!(check_config(&p).is_err(), "{junk}");
        }
        assert!(check_config(&d.join("missing.json")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A long mel decoded in windows equals one pass away from nothing: the windows' context
    /// covers what the generator sees.
    #[test]
    fn windows_join_without_a_seam() {
        let g = BigVgan::from_weights(&fake(64), &Device::Cpu).unwrap();
        let frames = WINDOW + 40;
        let m = mel(frames, 9);
        let whole = g.window(&m, frames).unwrap();
        let pieces = g.decode(&m, frames).unwrap();
        assert_eq!(whole.len(), pieces.len() + LATE);
        let worst = whole.iter().skip(LATE).zip(&pieces).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(worst < 1e-3, "{worst}");
    }

    /// The released checkpoint (skipped without `FILMCRAFT_BIGVGAN_DIR`, the folder holding
    /// its two files): it loads — so its stored filter is the one computed here and every
    /// tensor has the shape this port expects — and a synthetic vowel put through the mel and
    /// back keeps its mel, on the CPU and, where there is one, the same on the GPU.
    #[test]
    fn live_the_release_resynthesises_a_tone() {
        let Some(dir) = std::env::var_os("FILMCRAFT_BIGVGAN_DIR").map(std::path::PathBuf::from).filter(|d| d.join(WEIGHTS).is_file()) else { return };
        let pin = crate::catalog::BIGVGAN.files.iter().find(|f| f.name == WEIGHTS).unwrap();
        let g = BigVgan::load(&dir, pin, &Device::Cpu).unwrap();
        // 0.3 s of a 120 Hz voice-like tone: harmonics falling 6 dB an octave under a slow swell
        let n = 7200usize;
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / super::super::RATE as f32;
                let swell = 0.5 + 0.5 * (std::f32::consts::TAU * 3.0 * t).sin().abs();
                (1..=30).map(|h| (std::f32::consts::TAU * 120.0 * h as f32 * t).sin() / h as f32).sum::<f32>() * 0.15 * swell
            })
            .collect();
        let fb = super::super::mel::filterbank();
        let (m, frames) = super::super::mel::mel(&x, &fb);
        let y = g.decode(&m, frames).unwrap();
        assert_eq!(y.len(), frames * 256 - LATE);
        let (back, back_frames) = super::super::mel::mel(&y, &fb);
        // away from the clip's edges, over the bands the tone fills
        let (mut sum, mut count) = (0f64, 0usize);
        for f in 4..frames.min(back_frames) - 4 {
            for b in 0..MELS {
                let (p, q) = (m[f * MELS + b], back[f * MELS + b]);
                if p > -6.0 {
                    sum += f64::from((p - q).abs());
                    count += 1;
                }
            }
        }
        let distance = sum / count.max(1) as f64;
        assert!(count > 200 && distance < 0.35, "mel distance {distance} over {count} bands");
        // the pinned bytes are checked: another file under the name is refused before any read
        let other = std::env::temp_dir().join(format!("filmcraft-bigvgan-live-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        std::fs::copy(dir.join(CONFIG), other.join(CONFIG)).unwrap();
        std::fs::write(other.join(WEIGHTS), b"not the release").unwrap();
        assert!(BigVgan::load(&other, pin, &Device::Cpu).is_err());
        let _ = std::fs::remove_dir_all(&other);
        #[cfg(target_os = "macos")]
        if let Ok(metal) = Device::new_metal(0) {
            let _gpu = filmcraft_locks::acquire_machine(filmcraft_locks::Resource::Gpu, "BigVGAN test", std::time::Duration::from_secs(600), &mut |_| {});
            let gpu = BigVgan::load(&dir, pin, &metal).unwrap().decode(&m, frames).unwrap();
            let worst = y.iter().zip(&gpu).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
            assert!(worst < 2e-2, "the GPU is {worst} from the CPU");
        }
    }
}
