//! SepFormer on candle: two people talking at once pulled apart, at 8 kHz.
//!
//! The network is C. Subakan, M. Ravanelli, S. Cornell, M. Bronzi and J. Zhong, "Attention is
//! All You Need in Speech Separation" (ICASSP 2021), with the weights SpeechBrain trained on
//! Libri2Mix (clean mixtures of LibriSpeech readers, CC BY 4.0) and released under Apache-2.0
//! ([`crate::models::SEPFORMER_MODEL`]). The release's four files are read as they are:
//! `hyperparams.yaml` must describe exactly the network below ([`check_hyperparams`]), and the
//! three PyTorch checkpoints are read with candle's restricted reader (it rebuilds tensors and
//! runs nothing from the file) only after every tensor's name, type and shape has been checked
//! against the list this code expects — any other file is refused. The layout, written from the
//! release's configuration and the description of SpeechBrain's `dual_path` module:
//!
//! 1. **encoder**: a convolution of 256 filters, 16 samples long every 8 (2 ms frames at 8 kHz),
//!    no bias, ReLU;
//! 2. **mask network**: a group norm over all of a window's frames, a 1×1 convolution; the frames
//!    cut into chunks of 250 every 125 (zero padding either side); two dual-path blocks, each an
//!    intra-chunk transformer (sinusoidal positions added; 8 pre-norm layers of 8 heads of 32 and
//!    a ReLU feed-forward of 1024; a final layer norm), a group norm and a skip around it, then
//!    the same across the chunks (inter-chunk) with a group norm, added to the intra-chunk
//!    output; a PReLU, a 1×1 convolution to two speakers × 256 channels, the chunks overlap-added
//!    back, a gated output (tanh × sigmoid), a 1×1 convolution and a ReLU: one mask per speaker;
//! 3. **decoder**: each mask times the encoder's frames, back to sound by a transposed
//!    convolution (16 long, every 8, no bias).
//!
//! Layer norms use ε = 10⁻⁶ and group norms 10⁻⁸. A window is brought to a fixed loudness before
//! the network and back after: the network gives the same voices at any level (its encoder has no
//! bias and its first step normalises), and hostile levels stay finite.
//!
//! Long audio goes through [`crate::separate::separate`] (overlapping windows, the voices' order
//! kept from window to window).

use std::collections::HashMap;
use std::path::Path;

use candle_core::{DType, Device, Module, Tensor};
use candle_nn::LayerNorm;

use crate::SpeechError;

/// The rate the network hears and speaks.
pub const RATE: u32 = crate::separate::NETWORK_RATE;
/// The release's files, in the model's folder.
pub const FILES: [&str; 4] = ["hyperparams.yaml", "encoder.ckpt", "masknet.ckpt", "decoder.ckpt"];

/// Channels (encoder filters and the transformers' width).
const N: usize = 256;
const KERNEL: usize = 16;
const STRIDE: usize = 8;
/// Frames per chunk; chunks start every half chunk.
const CHUNK: usize = 250;
const HEADS: usize = 8;
const HEAD_DIM: usize = N / HEADS;
const FFN: usize = 1024;
/// Transformer layers in each intra- and inter-chunk model.
const LAYERS: usize = 8;
/// Dual-path blocks.
const BLOCKS: usize = 2;
/// Positions the sinusoidal table holds.
const MAX_POS: usize = 2500;
const SPEAKERS: usize = 2;
const LN_EPS: f64 = 1e-6;
const GN_EPS: f64 = 1e-8;
/// Shortest window run (shorter ones are padded with silence), samples.
const MIN_SAMPLES: usize = 400;
/// Longest window run, samples (60 s).
pub const MAX_WINDOW: usize = 60 * RATE as usize;
/// Chunk frames run at once at most (windows batched up to this; about 70 k frames is two 16 s
/// windows).
const MAX_TOKENS: usize = 70_000;
/// The level (RMS) a window is brought to before the network.
const LEVEL: f64 = 0.05;
/// Largest files read, bytes.
const MAX_YAML: u64 = 64 << 10;
const MAX_SMALL: u64 = 1 << 20;
const MAX_MASKNET: u64 = 256 << 20;

fn merr(e: impl std::fmt::Display) -> SpeechError {
    SpeechError::Model(format!("sepformer: {e}"))
}

/// The GPU when `gpu` and there is one (Metal on macOS; `FILMCRAFT_SPEECH_CPU` keeps the CPU),
/// else the CPU.
pub(crate) fn device(gpu: bool) -> Device {
    #[cfg(target_os = "macos")]
    {
        if gpu
            && std::env::var_os("FILMCRAFT_SPEECH_CPU").is_none()
            && let Ok(d) = Device::new_metal(0)
        {
            return d;
        }
    }
    let _ = gpu;
    Device::Cpu
}

// ------------------------------------------------------------------------- what the files hold

/// Checks that `hyperparams.yaml` describes the network this code runs: two speakers at 8 kHz,
/// the encoder, the two transformer blocks, the dual-path mask network and the decoder with the
/// settings above, and no setting this code does not follow.
pub fn check_hyperparams(text: &str) -> Result<(), SpeechError> {
    let mut block = String::new();
    let mut seen: HashMap<(String, String), String> = HashMap::new();
    for line in text.lines().take(10_000) {
        let body = line.trim_start();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let Some((k, v)) = body.split_once(':') else { continue };
        let (k, v) = (k.trim().to_string(), v.split(" #").next().unwrap_or("").trim().to_string());
        if line.len() == body.len() {
            block = k.clone();
            seen.insert((String::new(), k), v);
        } else {
            seen.insert((block.clone(), k), v);
        }
    }
    let bad = |what: String| Err(merr(format!("hyperparams.yaml: {what}")));
    for (k, want) in [("num_spks", "2"), ("sample_rate", "8000")] {
        if seen.get(&(String::new(), k.to_string())).map(String::as_str) != Some(want) {
            return bad(format!("`{k}` is not {want}"));
        }
    }
    if let Some(s) = seen.get(&(String::new(), "kernel_stride".to_string()))
        && s != "8"
    {
        return bad("`kernel_stride` is not 8".into());
    }
    const TF: &[(&str, &str)] =
        &[("num_layers", "8"), ("d_model", "256"), ("nhead", "8"), ("d_ffn", "1024"), ("use_positional_encoding", "true"), ("norm_before", "true")];
    let blocks: [(&str, &str, &[(&str, &str)]); 5] = [
        ("Encoder", "Encoder", &[("kernel_size", "16"), ("out_channels", "256")]),
        ("SBtfintra", "SBTransformerBlock", TF),
        ("SBtfinter", "SBTransformerBlock", TF),
        (
            "MaskNet",
            "Dual_Path_Model",
            &[
                ("num_spks", "2"),
                ("in_channels", "256"),
                ("out_channels", "256"),
                ("num_layers", "2"),
                ("K", "250"),
                ("intra_model", "!ref <SBtfintra>"),
                ("inter_model", "!ref <SBtfinter>"),
                ("norm", "ln"),
                ("linear_layer_after_inter_intra", "false"),
                ("skip_around_intra", "true"),
            ],
        ),
        ("Decoder", "Decoder", &[("in_channels", "256"), ("out_channels", "1"), ("kernel_size", "16"), ("stride", "8"), ("bias", "false")]),
    ];
    for (name, class, keys) in blocks {
        let want = format!("!new:speechbrain.lobes.models.dual_path.{class}");
        if seen.get(&(String::new(), name.to_string())) != Some(&want) {
            return bad(format!("`{name}` is not {want}"));
        }
        for (k, v) in keys {
            if seen.get(&(name.to_string(), k.to_string())).map(String::as_str) != Some(*v) {
                return bad(format!("`{name}.{k}` is not {v}"));
            }
        }
        // nothing else changes the network (dropout does nothing at inference)
        for ((b, k), v) in &seen {
            if b == name && !keys.iter().any(|(x, _)| x == k) && !(k == "dropout" && v.parse::<f64>().is_ok()) {
                return bad(format!("`{name}.{k}: {v}` is a setting this code does not follow"));
            }
        }
    }
    Ok(())
}

/// The tensors of `masknet.ckpt`: name and shape.
pub fn masknet_tensors() -> Vec<(String, Vec<usize>)> {
    let mut v: Vec<(String, Vec<usize>)> = vec![("norm.weight".into(), vec![N]), ("norm.bias".into(), vec![N]), ("conv1d.weight".into(), vec![N, N, 1])];
    for b in 0..BLOCKS {
        for part in ["intra", "inter"] {
            let p = format!("dual_mdl.{b}.{part}_mdl");
            for l in 0..LAYERS {
                let q = format!("{p}.mdl.layers.{l}");
                for (name, shape) in [
                    ("self_att.att.in_proj_weight", vec![3 * N, N]),
                    ("self_att.att.in_proj_bias", vec![3 * N]),
                    ("self_att.att.out_proj.weight", vec![N, N]),
                    ("self_att.att.out_proj.bias", vec![N]),
                    ("pos_ffn.ffn.0.weight", vec![FFN, N]),
                    ("pos_ffn.ffn.0.bias", vec![FFN]),
                    ("pos_ffn.ffn.3.weight", vec![N, FFN]),
                    ("pos_ffn.ffn.3.bias", vec![N]),
                    ("norm1.norm.weight", vec![N]),
                    ("norm1.norm.bias", vec![N]),
                    ("norm2.norm.weight", vec![N]),
                    ("norm2.norm.bias", vec![N]),
                ] {
                    v.push((format!("{q}.{name}"), shape));
                }
            }
            v.push((format!("{p}.mdl.norm.norm.weight"), vec![N]));
            v.push((format!("{p}.mdl.norm.norm.bias"), vec![N]));
            v.push((format!("{p}.pos_enc.pe"), vec![1, MAX_POS, N]));
            v.push((format!("dual_mdl.{b}.{part}_norm.weight"), vec![N]));
            v.push((format!("dual_mdl.{b}.{part}_norm.bias"), vec![N]));
        }
    }
    for (name, shape) in [
        ("conv2d.weight", vec![SPEAKERS * N, N, 1, 1]),
        ("conv2d.bias", vec![SPEAKERS * N]),
        ("end_conv1x1.weight", vec![N, N, 1]),
        ("prelu.weight", vec![1]),
        ("output.0.weight", vec![N, N, 1]),
        ("output.0.bias", vec![N]),
        ("output_gate.0.weight", vec![N, N, 1]),
        ("output_gate.0.bias", vec![N]),
    ] {
        v.push((name.into(), shape));
    }
    v
}

/// The encoder's and decoder's tensors (`encoder.ckpt`, `decoder.ckpt`).
fn encoder_tensors() -> Vec<(String, Vec<usize>)> {
    vec![("conv1d.weight".into(), vec![N, 1, KERNEL])]
}

fn decoder_tensors() -> Vec<(String, Vec<usize>)> {
    vec![("weight".into(), vec![N, 1, KERNEL])]
}

/// The sinusoidal positions of the transformers: `[pos, 2i]` = sin(pos · 10000^(−2i/256)),
/// `[pos, 2i+1]` the cosine.
pub fn positions(len: usize) -> Vec<f32> {
    let mut v = vec![0f32; len * N];
    for (pos, row) in v.chunks_mut(N).enumerate() {
        for i in 0..N / 2 {
            let a = pos as f64 * (-(2.0 * i as f64) * (10000f64).ln() / N as f64).exp();
            if let Some(s) = row.get_mut(2 * i) {
                *s = a.sin() as f32;
            }
            if let Some(c) = row.get_mut(2 * i + 1) {
                *c = a.cos() as f32;
            }
        }
    }
    v
}

/// The tensors of checkpoint `path`, exactly `want` (name and shape; 32-bit floats, finite), on
/// the CPU. Anything else in the file, or missing from it, refuses it; so does a file larger than
/// `max` bytes. Read under `catch_unwind`: a malformed pickle is an error, never a crash.
fn read_checked(path: &Path, max: u64, want: &[(String, Vec<usize>)]) -> Result<HashMap<String, Tensor>, SpeechError> {
    let shown = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let meta = std::fs::metadata(path).map_err(|e| merr(format!("{shown}: {e}")))?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max {
        return Err(merr(format!("{shown}: not a checkpoint of this model ({} bytes)", meta.len())));
    }
    let read = || -> candle_core::Result<HashMap<String, Tensor>> {
        let pth = candle_core::pickle::PthTensors::new(path, None)?;
        let infos = pth.tensor_infos();
        if infos.len() != want.len() {
            candle_core::bail!("{} tensors, this model has {}", infos.len(), want.len());
        }
        for (name, shape) in want {
            let Some(i) = infos.get(name) else { candle_core::bail!("`{name}` is missing") };
            let elems: usize = shape.iter().product();
            let start = i.layout.start_offset() / 4;
            if i.dtype != DType::F32 || i.layout.dims() != shape.as_slice() || !i.layout.is_contiguous() || start.saturating_add(elems) > i.storage_size {
                candle_core::bail!("`{name}` is {:?} {:?}, this model's is f32 {shape:?}", i.dtype, i.layout.dims());
            }
        }
        let mut out = HashMap::new();
        for (name, _) in want {
            let Some(t) = pth.get(name)? else { candle_core::bail!("`{name}` is missing") };
            if t.flatten_all()?.to_vec1::<f32>()?.iter().any(|v| !v.is_finite()) {
                candle_core::bail!("`{name}` is not finite");
            }
            out.insert(name.clone(), t);
        }
        Ok(out)
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)) {
        Ok(Ok(m)) => Ok(m),
        Ok(Err(e)) => Err(merr(format!("{shown}: {e}"))),
        Err(_) => Err(merr(format!("{shown}: not a checkpoint this code reads"))),
    }
}

// ------------------------------------------------------------------------------------ the network

/// `x (…, in) · w (in, out) + b`.
fn linear(x: &Tensor, w: &Tensor, b: Option<&Tensor>) -> candle_core::Result<Tensor> {
    let dims = x.dims().to_vec();
    let Some((&last, lead)) = dims.split_last() else { candle_core::bail!("a scalar into a linear layer") };
    let rows: usize = lead.iter().product();
    let y = x.reshape((rows, last))?.matmul(w)?;
    let y = match b {
        Some(b) => y.broadcast_add(b)?,
        None => y,
    };
    let mut shape = lead.to_vec();
    shape.push(w.dim(1)?);
    y.reshape(shape)
}

/// Group norm of one group: each batch item normalised over all its values, then a scale and
/// shift per channel (the last dimension).
fn group_norm(x: &Tensor, w: &Tensor, b: &Tensor) -> candle_core::Result<Tensor> {
    let dims = x.dims().to_vec();
    let batch = dims.first().copied().unwrap_or(1);
    let flat = x.reshape((batch, ()))?;
    let mean = flat.mean_keepdim(1)?;
    let c = flat.broadcast_sub(&mean)?;
    let var = c.sqr()?.mean_keepdim(1)?;
    let y = c.broadcast_div(&(var + GN_EPS)?.sqrt()?)?;
    y.reshape(dims)?.broadcast_mul(w)?.broadcast_add(b)
}

/// One pre-norm transformer layer.
struct Layer {
    ln1: LayerNorm,
    ln2: LayerNorm,
    qkv_w: Tensor,
    qkv_b: Tensor,
    out_w: Tensor,
    out_b: Tensor,
    ff1_w: Tensor,
    ff1_b: Tensor,
    ff2_w: Tensor,
    ff2_b: Tensor,
}

impl Layer {
    fn forward(&self, x: &Tensor) -> candle_core::Result<Tensor> {
        let (bt, t, n) = x.dims3()?;
        let y = self.ln1.forward(x)?;
        let qkv = linear(&y, &self.qkv_w, Some(&self.qkv_b))?.reshape((bt, t, 3, HEADS, HEAD_DIM))?.permute((2, 0, 3, 1, 4))?;
        let q = qkv.get(0)?.contiguous()?;
        let k = qkv.get(1)?.contiguous()?;
        let v = qkv.get(2)?.contiguous()?;
        let scale = 1.0 / (HEAD_DIM as f64).sqrt();
        let o = if q.device().is_metal() {
            // the fused kernel: no attention matrix in memory
            candle_nn::ops::sdpa(&q, &k, &v, None, false, scale as f32, 1.0)?
        } else {
            candle_nn::ops::softmax_last_dim(&(q * scale)?.matmul(&k.t()?.contiguous()?)?)?.matmul(&v)?
        };
        let o = o.transpose(1, 2)?.contiguous()?.reshape((bt, t, n))?;
        let x = (x + linear(&o, &self.out_w, Some(&self.out_b))?)?;
        let y = self.ln2.forward(&x)?;
        let f = linear(&linear(&y, &self.ff1_w, Some(&self.ff1_b))?.relu()?, &self.ff2_w, Some(&self.ff2_b))?;
        x + f
    }
}

/// A transformer model of the dual path: positions added, the layers, a final layer norm.
struct Transformer {
    pe: Tensor,
    layers: Vec<Layer>,
    norm: LayerNorm,
}

impl Transformer {
    fn forward(&self, x: &Tensor) -> candle_core::Result<Tensor> {
        let t = x.dim(1)?;
        if t > MAX_POS {
            candle_core::bail!("{t} positions, the model has {MAX_POS}");
        }
        let mut h = x.broadcast_add(&self.pe.narrow(0, 0, t)?)?;
        for l in &self.layers {
            h = l.forward(&h)?;
        }
        self.norm.forward(&h)
    }
}

/// One dual-path block.
struct Dual {
    intra: Transformer,
    inter: Transformer,
    intra_norm: (Tensor, Tensor),
    inter_norm: (Tensor, Tensor),
}

impl Dual {
    /// `x`: `(batch, chunks, frames, channels)`.
    fn forward(&self, x: &Tensor) -> candle_core::Result<Tensor> {
        let (b, s, k, n) = x.dims4()?;
        let intra = self.intra.forward(&x.reshape((b * s, k, n))?)?.reshape((b, s, k, n))?;
        let intra = (group_norm(&intra, &self.intra_norm.0, &self.intra_norm.1)? + x)?;
        let across = intra.transpose(1, 2)?.contiguous()?.reshape((b * k, s, n))?;
        let inter = self.inter.forward(&across)?.reshape((b, k, s, n))?.transpose(1, 2)?.contiguous()?;
        group_norm(&inter, &self.inter_norm.0, &self.inter_norm.1)? + intra
    }
}

/// The SepFormer network.
pub struct SepFormer {
    enc_w: Tensor,
    norm: (Tensor, Tensor),
    conv1d_w: Tensor,
    blocks: Vec<Dual>,
    prelu: f64,
    conv2d_w: Tensor,
    conv2d_b: Tensor,
    out_w: Tensor,
    out_b: Tensor,
    gate_w: Tensor,
    gate_b: Tensor,
    end_w: Tensor,
    dec_w: Tensor,
    device: Device,
    batch: usize,
}

impl SepFormer {
    /// Load the release in `dir` ([`FILES`]) on the GPU when `gpu` and there is one (Metal on
    /// macOS; `FILMCRAFT_SPEECH_CPU` keeps the CPU), else the CPU. Refuses files that are not
    /// this model's (see the module docs).
    pub fn load(dir: &Path, gpu: bool) -> Result<Self, SpeechError> {
        let yaml = dir.join("hyperparams.yaml");
        let meta = std::fs::metadata(&yaml).map_err(|e| merr(format!("hyperparams.yaml: {e}")))?;
        if !meta.is_file() || meta.len() > MAX_YAML {
            return Err(merr("hyperparams.yaml: not this model's"));
        }
        let text = std::fs::read_to_string(&yaml).map_err(|e| merr(format!("hyperparams.yaml: {e}")))?;
        check_hyperparams(&text)?;
        let mut all = HashMap::new();
        for (file, max, want, prefix) in [
            ("encoder.ckpt", MAX_SMALL, encoder_tensors(), "encoder."),
            ("decoder.ckpt", MAX_SMALL, decoder_tensors(), "decoder."),
            ("masknet.ckpt", MAX_MASKNET, masknet_tensors(), ""),
        ] {
            for (k, t) in read_checked(&dir.join(file), max, &want)? {
                all.insert(format!("{prefix}{k}"), t);
            }
        }
        // the positions are the sinusoids (a sanity check of the file's content)
        let table = positions(MAX_POS);
        for b in 0..BLOCKS {
            for part in ["intra", "inter"] {
                let name = format!("dual_mdl.{b}.{part}_mdl.pos_enc.pe");
                let t = all.get(&name).ok_or_else(|| merr(format!("`{name}` is missing")))?;
                let v = t.flatten_all().and_then(|t| t.to_vec1::<f32>()).map_err(merr)?;
                let worst = v.iter().zip(&table).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
                if v.len() != table.len() || worst > 1e-3 {
                    return Err(merr(format!("`{name}` is not the sinusoidal position table (differs by {worst})")));
                }
            }
        }
        Self::from_tensors(&all, device(gpu))
    }

    /// The network from its tensors (names of `masknet.ckpt`, and `encoder.conv1d.weight`,
    /// `decoder.weight`), moved to `device`.
    fn from_tensors(all: &HashMap<String, Tensor>, device: Device) -> Result<Self, SpeechError> {
        let get = |name: &str| -> Result<Tensor, SpeechError> {
            let t = all.get(name).ok_or_else(|| merr(format!("`{name}` is missing")))?;
            t.to_dtype(DType::F32).and_then(|t| t.to_device(&device)).map_err(merr)
        };
        // a linear layer's weight `(out, in, 1…)` as `(in, out)`
        let lin = |name: &str| -> Result<Tensor, SpeechError> {
            let t = get(name)?;
            let out = t.dim(0).map_err(merr)?;
            t.reshape((out, ())).and_then(|t| t.t()?.contiguous()).map_err(merr)
        };
        let ln = |name: &str| -> Result<LayerNorm, SpeechError> { Ok(LayerNorm::new(get(&format!("{name}.weight"))?, get(&format!("{name}.bias"))?, LN_EPS)) };
        let mut blocks = Vec::new();
        for b in 0..BLOCKS {
            let tf = |part: &str| -> Result<Transformer, SpeechError> {
                let p = format!("dual_mdl.{b}.{part}_mdl");
                let mut layers = Vec::new();
                for l in 0..LAYERS {
                    let q = format!("{p}.mdl.layers.{l}");
                    layers.push(Layer {
                        ln1: ln(&format!("{q}.norm1.norm"))?,
                        ln2: ln(&format!("{q}.norm2.norm"))?,
                        qkv_w: lin(&format!("{q}.self_att.att.in_proj_weight"))?,
                        qkv_b: get(&format!("{q}.self_att.att.in_proj_bias"))?,
                        out_w: lin(&format!("{q}.self_att.att.out_proj.weight"))?,
                        out_b: get(&format!("{q}.self_att.att.out_proj.bias"))?,
                        ff1_w: lin(&format!("{q}.pos_ffn.ffn.0.weight"))?,
                        ff1_b: get(&format!("{q}.pos_ffn.ffn.0.bias"))?,
                        ff2_w: lin(&format!("{q}.pos_ffn.ffn.3.weight"))?,
                        ff2_b: get(&format!("{q}.pos_ffn.ffn.3.bias"))?,
                    });
                }
                let pe = get(&format!("{p}.pos_enc.pe"))?.reshape((MAX_POS, N)).map_err(merr)?;
                Ok(Transformer { pe, layers, norm: ln(&format!("{p}.mdl.norm.norm"))? })
            };
            let norm = |part: &str| -> Result<(Tensor, Tensor), SpeechError> {
                Ok((get(&format!("dual_mdl.{b}.{part}_norm.weight"))?, get(&format!("dual_mdl.{b}.{part}_norm.bias"))?))
            };
            blocks.push(Dual { intra: tf("intra")?, inter: tf("inter")?, intra_norm: norm("intra")?, inter_norm: norm("inter")? });
        }
        let prelu = all
            .get("prelu.weight")
            .and_then(|t| t.flatten_all().and_then(|t| t.to_vec1::<f32>()).ok())
            .and_then(|v| v.first().copied())
            .filter(|v| v.is_finite())
            .ok_or_else(|| merr("`prelu.weight` is missing"))?;
        let dec = get("decoder.weight")?.reshape((N, KERNEL)).map_err(merr)?;
        Ok(Self {
            enc_w: lin("encoder.conv1d.weight")?,
            norm: (get("norm.weight")?, get("norm.bias")?),
            conv1d_w: lin("conv1d.weight")?,
            blocks,
            prelu: f64::from(prelu),
            conv2d_w: lin("conv2d.weight")?,
            conv2d_b: get("conv2d.bias")?,
            out_w: lin("output.0.weight")?,
            out_b: get("output.0.bias")?,
            gate_w: lin("output_gate.0.weight")?,
            gate_b: get("output_gate.0.bias")?,
            end_w: lin("end_conv1x1.weight")?,
            dec_w: dec,
            batch: if device.is_cpu() { 1 } else { 4 },
            device,
        })
    }

    /// Whether the network runs on the GPU.
    pub fn on_gpu(&self) -> bool {
        !self.device.is_cpu()
    }

    /// Windows run together.
    pub fn set_batch(&mut self, n: usize) {
        self.batch = n.clamp(1, 16);
    }

    /// The masks of encoder frames `(b, frames, channels)`: `(b, speakers, frames, channels)`.
    fn masks(&self, enc: &Tensor) -> candle_core::Result<Tensor> {
        let (b, l, n) = enc.dims3()?;
        let dev = &self.device;
        let x = group_norm(enc, &self.norm.0, &self.norm.1)?;
        let x = linear(&x, &self.conv1d_w, None)?;
        // chunks of CHUNK frames every half chunk, zeros either side
        let p = CHUNK / 2;
        let gap = CHUNK - (p + l % CHUNK) % CHUNK;
        let m = (p + l + gap) / CHUNK;
        let s = 2 * m;
        if s > MAX_POS {
            candle_core::bail!("{s} chunks, the model takes {MAX_POS}");
        }
        let padded = Tensor::cat(&[&Tensor::zeros((b, p, n), DType::F32, dev)?, &x, &Tensor::zeros((b, gap + p, n), DType::F32, dev)?], 1)?;
        let first = padded.narrow(1, 0, m * CHUNK)?.reshape((b, m, CHUNK, n))?;
        let second = padded.narrow(1, p, m * CHUNK)?.reshape((b, m, CHUNK, n))?;
        let mut x = Tensor::stack(&[&first, &second], 2)?.reshape((b, s, CHUNK, n))?;
        for d in &self.blocks {
            x = d.forward(&x)?;
        }
        let neg = (&x - x.relu()?)?;
        let x = (x.relu()? + (neg * self.prelu)?)?;
        let x = linear(&x, &self.conv2d_w, Some(&self.conv2d_b))?;
        // per speaker, the chunks overlap-added back into frames
        let x = x.reshape((b, s, CHUNK, SPEAKERS, n))?.permute((0, 3, 1, 2, 4))?.contiguous()?.reshape((b * SPEAKERS, m, 2, CHUNK, n))?;
        let even = x.narrow(2, 0, 1)?.reshape((b * SPEAKERS, m * CHUNK, n))?.narrow(1, p, m * CHUNK - p)?;
        let odd = x.narrow(2, 1, 1)?.reshape((b * SPEAKERS, m * CHUNK, n))?.narrow(1, 0, m * CHUNK - p)?;
        let x = (even + odd)?.narrow(1, 0, l)?;
        let o = linear(&x, &self.out_w, Some(&self.out_b))?.tanh()?;
        let g = candle_nn::ops::sigmoid(&linear(&x, &self.gate_w, Some(&self.gate_b))?)?;
        let x = linear(&(o * g)?, &self.end_w, None)?.relu()?;
        x.reshape((b, SPEAKERS, l, n))
    }

    /// The voices of `mix (b, t)` (t ≥ 16): `(b, speakers, 8·(frames + 1))`.
    fn run(&self, mix: &Tensor) -> candle_core::Result<Tensor> {
        let (b, t) = mix.dims2()?;
        if t < KERNEL {
            candle_core::bail!("{t} samples is too short");
        }
        let l = (t - KERNEL) / STRIDE + 1;
        let h = mix.narrow(1, 0, (l + 1) * STRIDE)?.reshape((b, l + 1, STRIDE))?;
        let frames = Tensor::cat(&[h.narrow(1, 0, l)?, h.narrow(1, 1, l)?], 2)?;
        let enc = linear(&frames, &self.enc_w, None)?.relu()?;
        let sep = self.masks(&enc)?.broadcast_mul(&enc.unsqueeze(1)?)?;
        // the transposed convolution: each frame's 16 samples overlap-added every 8
        let y = linear(&sep, &self.dec_w, None)?;
        let z = Tensor::zeros((b, SPEAKERS, 1, STRIDE), DType::F32, &self.device)?;
        let first = Tensor::cat(&[&y.narrow(3, 0, STRIDE)?, &z], 2)?;
        let second = Tensor::cat(&[&z, &y.narrow(3, STRIDE, STRIDE)?], 2)?;
        (first + second)?.reshape((b, SPEAKERS, (l + 1) * STRIDE))
    }

    /// The two voices of each window of 8 kHz mono audio (any lengths up to [`MAX_WINDOW`];
    /// windows of one length run [`Self::set_batch`] at a time), brought to the window's level and
    /// sign ([`crate::separate::fit_to_mixture`]). Non-finite samples are silence.
    pub fn separate_windows(&self, windows: &[&[f32]]) -> Result<Vec<[Vec<f32>; 2]>, SpeechError> {
        if let Some(w) = windows.iter().find(|w| w.len() > MAX_WINDOW) {
            return Err(merr(format!("a window of {} samples is longer than {MAX_WINDOW}", w.len())));
        }
        let mut out: Vec<Option<[Vec<f32>; 2]>> = vec![None; windows.len()];
        let mut order: Vec<usize> = (0..windows.len()).collect();
        order.sort_by_key(|&i| windows.get(i).map_or(0, |w| w.len()));
        for group in order.chunk_by(|a, b| windows.get(*a).map(|w| w.len()) == windows.get(*b).map(|w| w.len())) {
            let len = group.first().and_then(|&i| windows.get(i)).map_or(0, |w| w.len());
            // at most about MAX_TOKENS chunk frames at once (memory)
            let tokens = 2 * (len.max(MIN_SAMPLES) / STRIDE + CHUNK);
            let per = self.batch.clamp(1, (MAX_TOKENS / tokens.max(1)).max(1));
            for batch in group.chunks(per) {
                let t = len.max(MIN_SAMPLES);
                let mut flat = Vec::with_capacity(batch.len() * t);
                let mut gains = Vec::with_capacity(batch.len());
                for &i in batch {
                    let w = windows.get(i).copied().unwrap_or(&[]);
                    let clean: Vec<f32> = w.iter().map(|v| if v.is_finite() { v.clamp(-1e3, 1e3) } else { 0.0 }).collect();
                    let rms = (clean.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / clean.len().max(1) as f64).sqrt();
                    let g = if rms > 1e-9 { LEVEL / rms } else { 1.0 };
                    gains.push(g);
                    flat.extend(clean.iter().map(|v| (f64::from(*v) * g) as f32));
                    flat.extend(std::iter::repeat_n(0.0, t - clean.len()));
                }
                let x = Tensor::from_vec(flat, (batch.len(), t), &self.device).map_err(merr)?;
                let y = self.run(&x).and_then(|y| y.to_device(&Device::Cpu)?.to_vec3::<f32>()).map_err(merr)?;
                for ((&i, voices), g) in batch.iter().zip(y).zip(&gains) {
                    let voice = |k: usize| -> Vec<f32> {
                        let mut v: Vec<f32> = voices
                            .get(k)
                            .map(|v| v.iter().take(len).map(|s| if s.is_finite() { (f64::from(*s) / g) as f32 } else { 0.0 }).collect())
                            .unwrap_or_default();
                        v.resize(len, 0.0);
                        v
                    };
                    let mut pair = [voice(0), voice(1)];
                    let w = windows.get(i).copied().unwrap_or(&[]);
                    let clean: Vec<f32> = w.iter().map(|v| if v.is_finite() { v.clamp(-1e3, 1e3) } else { 0.0 }).collect();
                    crate::separate::fit_to_mixture(&clean, &mut pair);
                    if let Some(slot) = out.get_mut(i) {
                        *slot = Some(pair);
                    }
                }
            }
        }
        out.into_iter().map(|o| o.ok_or_else(|| merr("a window was not separated"))).collect()
    }
}

impl crate::separate::Separator for SepFormer {
    fn rate(&self) -> u32 {
        RATE
    }

    fn separate_batch(&self, windows: &[&[f32]]) -> Result<Vec<[Vec<f32>; 2]>, SpeechError> {
        self.separate_windows(windows)
    }

    fn batch(&self) -> usize {
        self.batch
    }
}

/// Whether the release's files are in `dir` (present; the catalogue's checksums are
/// [`crate::models::installed`]'s business).
pub fn files_present(dir: &Path) -> bool {
    FILES.iter().all(|f| std::fs::metadata(dir.join(f)).is_ok_and(|m| m.is_file()))
}

/// SepFormer from `models_dir` when it is downloaded and checks out, loaded once per process on
/// the GPU where there is one (else the CPU). `None`: not downloaded, or not loadable.
pub fn load_cached(models_dir: &Path) -> Option<std::sync::Arc<SepFormer>> {
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};
    static CACHE: OnceLock<Mutex<Option<(std::path::PathBuf, Arc<SepFormer>)>>> = OnceLock::new();
    let m = crate::models::find_any(crate::models::SEPFORMER_MODEL)?;
    if !crate::models::installed(models_dir, m) {
        return None;
    }
    let dir = crate::models::model_dir(models_dir, m);
    let mut g = CACHE.get_or_init(Default::default).lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((p, s)) = g.as_ref()
        && *p == dir
    {
        return Some(s.clone());
    }
    let s = Arc::new(SepFormer::load(&dir, true).or_else(|_| SepFormer::load(&dir, false)).ok()?);
    *g = Some((dir, s.clone()));
    Some(s)
}

#[cfg(test)]
#[path = "sepformer_tests.rs"]
mod tests;
