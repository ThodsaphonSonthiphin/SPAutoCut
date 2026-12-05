//! **IndicXlit** (AI4Bharat, MIT; feature `kokoro`): English words written in Roman letters put
//! into an Indian script — "printer" → "പ്രിന്റർ", "subscribe" → "सब्सक्राइब". IndicF5 cannot
//! read Latin letters, so a narration's English words the pronunciation lexicon does not know
//! are transliterated before the voice reads them; dubbing into other Indian languages can use
//! the same call ([`respell`]).
//!
//! The model is the released multilingual English → Indic checkpoint: a fairseq transformer
//! over characters (6 + 6 pre-norm layers, 256 wide, 4 heads, a 1024-wide GELU MLP, sinusoidal
//! positions, layer-normed embeddings), 11 M parameters, run on the CPU with candle. Ported
//! from the MIT reference (fairseq's `TransformerModel` and `SequenceGenerator`, IndicXlit's
//! `base_engine.py`):
//!
//! - **Source**: the word in lower case, a token a letter, with the target language's tag
//!   (`__ml__`) in front and the end token behind. The tags are the rows fairseq's
//!   multilingual task adds after each dictionary, in the order of the release's language list
//!   ([`TAGS`]); the dictionaries are `dict.en.txt` (26 letters) and the shared Indic one.
//! - **Decoding**: beam search (5 beams), scores normalised by length, each step run on the
//!   beams' new letter only (the decoder's own keys and values are kept per beam).
//! - **Target**: the letters joined; Marathi's "अॅ" written "ॲ" as the reference does.
//!
//! The checkpoint is a PyTorch pickle read with candle's restricted reader (tensors only, no
//! code from the file runs) after its size and SHA-256 are checked ([`FILES`]). The release is
//! one zip archive; [`unpack`] takes the three files this code reads out of it (inflated with
//! `miniz_oxide`, each checked). Words are capped at [`MAX_LETTERS`]; every tensor's shape is
//! checked against the dictionaries.

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable, clippy::indexing_slicing)
)]

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use candle_core::{D, DType, Device, Tensor};

use crate::TtsError;
use crate::kokoro::weights::{Weights, err};

type R<T> = Result<T, TtsError>;

/// The languages of the release in the order of its `lang_list.txt`: the order of the tag rows
/// fairseq adds to both dictionaries (`__en__`, `__as__`, …).
pub const TAGS: [&str; 22] =
    ["en", "as", "bn", "brx", "gom", "gu", "hi", "kn", "ks", "mai", "ml", "mni", "mr", "ne", "or", "pa", "sa", "sd", "si", "ta", "te", "ur"];
/// Longest word transliterated, letters.
pub const MAX_LETTERS: usize = crate::lexicon::MAX_LATIN_WORD;
/// Beams, as the release decodes.
const BEAM: usize = 5;
const DIM: usize = 256;
const HEADS: usize = 4;
const FF: usize = 1024;
const LAYERS: usize = 6;
const LN_EPS: f64 = 1e-5;
/// fairseq's special rows: `<s>`, `<pad>`, `</s>`, `<unk>`.
const SPECIALS: usize = 4;
const PAD: u32 = 1;
const EOS: u32 = 2;
/// Words kept transliterated per language (a script repeats its words).
const MEMO: usize = 4096;

/// A file of the unpacked release: its name here, its path inside the archive, size, SHA-256.
pub struct Packed {
    pub name: &'static str,
    pub inside: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// What [`unpack`] takes out of the release's archive (every `dict.<language>.txt` of the
/// Indic side is the same file).
pub const FILES: [Packed; 3] = [
    Packed {
        name: "indicxlit.pt",
        inside: "transformer/indicxlit.pt",
        size: 138_135_425,
        sha256: "2f03fe0dfb2edc40f3c11f9293c4feda4fa8ed5366fec2981391606f224a09f7",
    },
    Packed { name: "dict.en.txt", inside: "corpus-bin/dict.en.txt", size: 302, sha256: "5ed7b43557095f70f20bad9fb0484ea9f2099001467bc8c732c8a9e6b3d7c34a" },
    Packed { name: "dict.indic.txt", inside: "corpus-bin/dict.ml.txt", size: 7594, sha256: "0fe786202f4418cec9d8fcd8413c715a2be7fabb5b58fdc47671e6227dde384f" },
];

/// The language IndicXlit knows a tag by (`ml-IN` → `ml`), if it writes it.
pub fn language_of(tag: &str) -> Option<&'static str> {
    let base = tag.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    TAGS.iter().skip(1).find(|t| **t == base).copied()
}

fn sha256_of(path: &Path) -> R<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path).map_err(|e| err(format!("{}: {e}", path.display())))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| err(format!("{}: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        h.update(buf.get(..n).unwrap_or(&[]));
    }
    Ok(format!("{:x}", h.finalize()))
}

/// Where a file of the release is under `dir`: unpacked by [`unpack`] (`indicxlit.pt`), or as
/// the archive lays it out (`transformer/indicxlit.pt`).
fn locate(dir: &Path, f: &Packed) -> Option<PathBuf> {
    [dir.join(f.name), dir.join(f.inside)].into_iter().find(|p| std::fs::metadata(p).is_ok_and(|m| m.len() == f.size))
}

/// `dir` holds the three files (in either layout) with their pinned sizes.
pub fn unpacked(dir: &Path) -> bool {
    FILES.iter().all(|f| locate(dir, f).is_some())
}

/// Take the files this code reads out of the release's archive `zip` into `dir` (those already
/// there are kept). Each is inflated with its pinned size as the limit and checked against its
/// SHA-256 before it is moved into place.
pub fn unpack(zip: &Path, dir: &Path) -> R<()> {
    if unpacked(dir) {
        return Ok(());
    }
    let file = std::fs::File::open(zip).map_err(|e| err(format!("{}: {e}", zip.display())))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| err(format!("{}: {e}", zip.display())))?;
    std::fs::create_dir_all(dir).map_err(|e| err(format!("{}: {e}", dir.display())))?;
    for f in &FILES {
        if locate(dir, f).is_some() {
            continue;
        }
        let index = archive.index_for_name(f.inside).ok_or_else(|| err(format!("{}: no `{}`", zip.display(), f.inside)))?;
        let (raw, deflated) = {
            let mut e = archive.by_index_raw(index).map_err(err)?;
            if e.size() != f.size || e.compressed_size() > f.size + (1 << 20) {
                return Err(err(format!("{}: `{}` is not the released file", zip.display(), f.inside)));
            }
            // stored, else deflate (the release's method): anything else fails to inflate or
            // fails the SHA-256 below
            let deflated = e.compression() != zip::CompressionMethod::Stored;
            let mut raw = Vec::with_capacity(e.compressed_size() as usize);
            e.by_ref().take(f.size + (1 << 20)).read_to_end(&mut raw).map_err(err)?;
            (raw, deflated)
        };
        let data = if deflated {
            miniz_oxide::inflate::decompress_to_vec_with_limit(&raw, f.size as usize)
                .map_err(|e| err(format!("{}: inflating `{}`: {e:?}", zip.display(), f.inside)))?
        } else {
            raw
        };
        if data.len() as u64 != f.size {
            return Err(err(format!("{}: `{}` is not the released file", zip.display(), f.inside)));
        }
        let tmp = dir.join(format!("{}.tmp{}", f.name, std::process::id()));
        std::fs::write(&tmp, &data).map_err(|e| err(format!("{}: {e}", tmp.display())))?;
        drop(data);
        let ok = sha256_of(&tmp).is_ok_and(|h| h == f.sha256);
        if !ok {
            let _ = std::fs::remove_file(&tmp);
            return Err(err(format!("{}: `{}` does not have the released file's SHA-256", zip.display(), f.inside)));
        }
        std::fs::rename(&tmp, dir.join(f.name)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            err(format!("{}: {e}", dir.display()))
        })?;
    }
    Ok(())
}

/// A fairseq dictionary file: a symbol and its count a line; the symbols in order.
fn read_dict(path: &Path, cap: usize) -> R<Vec<String>> {
    let meta = std::fs::metadata(path).map_err(|e| err(format!("{}: {e}", path.display())))?;
    if meta.len() > 1 << 20 {
        return Err(err(format!("{}: too large for a dictionary", path.display())));
    }
    let text = std::fs::read_to_string(path).map_err(|e| err(format!("{}: {e}", path.display())))?;
    let syms: Vec<String> = text.lines().filter_map(|l| l.split(' ').next()).filter(|s| !s.is_empty()).map(str::to_string).collect();
    if syms.is_empty() || syms.len() > cap {
        return Err(err(format!("{}: {} symbols", path.display(), syms.len())));
    }
    Ok(syms)
}

struct Linear {
    /// `[in, out]` (transposed once on load).
    w: Tensor,
    b: Tensor,
}

impl Linear {
    fn load(w: &Weights, name: &str, inp: usize, out: usize) -> R<Linear> {
        Ok(Linear {
            w: w.shaped(&format!("{name}.weight"), &[out, inp])?.t().map_err(err)?.contiguous().map_err(err)?,
            b: w.shaped(&format!("{name}.bias"), &[out])?,
        })
    }

    /// Over the last dimension of `x` `[b, n, in]`.
    fn fwd(&self, x: &Tensor) -> R<Tensor> {
        x.broadcast_matmul(&self.w).map_err(err)?.broadcast_add(&self.b).map_err(err)
    }
}

struct Norm {
    w: Tensor,
    b: Tensor,
}

impl Norm {
    fn load(w: &Weights, name: &str) -> R<Norm> {
        Ok(Norm { w: w.shaped(&format!("{name}.weight"), &[DIM])?, b: w.shaped(&format!("{name}.bias"), &[DIM])? })
    }

    fn fwd(&self, x: &Tensor) -> R<Tensor> {
        candle_nn::ops::layer_norm(&x.contiguous().map_err(err)?, &self.w, &self.b, LN_EPS as f32).map_err(err)
    }
}

/// fairseq's multi-head attention: `q`, `k`, `v` and `out` projections with biases, the query
/// scaled by `1 / √(head width)`.
struct Attention {
    q: Linear,
    k: Linear,
    v: Linear,
    out: Linear,
}

/// `[b, n, DIM]` → `[b, HEADS, n, DIM / HEADS]`.
fn heads(x: &Tensor) -> R<Tensor> {
    let (b, n, _) = x.dims3().map_err(err)?;
    x.reshape((b, n, HEADS, DIM / HEADS)).map_err(err)?.transpose(1, 2).map_err(err)?.contiguous().map_err(err)
}

impl Attention {
    fn load(w: &Weights, name: &str) -> R<Attention> {
        let l = |n: &str| Linear::load(w, &format!("{name}.{n}"), DIM, DIM);
        Ok(Attention { q: l("q_proj")?, k: l("k_proj")?, v: l("v_proj")?, out: l("out_proj")? })
    }

    /// Keys and values of `x` `[b, n, DIM]`, by head.
    fn keys(&self, x: &Tensor) -> R<(Tensor, Tensor)> {
        Ok((heads(&self.k.fwd(x)?)?, heads(&self.v.fwd(x)?)?))
    }

    /// `x` `[b, n, DIM]` attending to `k`, `v` `[b or 1, HEADS, m, …]` (everything it is given).
    fn attend(&self, x: &Tensor, k: &Tensor, v: &Tensor) -> R<Tensor> {
        let (b, n, _) = x.dims3().map_err(err)?;
        let q = (heads(&self.q.fwd(x)?)? * (1.0 / ((DIM / HEADS) as f64).sqrt())).map_err(err)?;
        let scores = q.broadcast_matmul(&k.transpose(2, 3).map_err(err)?.contiguous().map_err(err)?).map_err(err)?;
        let p = candle_nn::ops::softmax(&scores, D::Minus1).map_err(err)?;
        let y = p.broadcast_matmul(v).map_err(err)?.transpose(1, 2).map_err(err)?.contiguous().map_err(err)?.reshape((b, n, DIM)).map_err(err)?;
        self.out.fwd(&y)
    }
}

struct Mlp {
    fc1: Linear,
    fc2: Linear,
}

impl Mlp {
    fn load(w: &Weights, name: &str) -> R<Mlp> {
        Ok(Mlp { fc1: Linear::load(w, &format!("{name}.fc1"), DIM, FF)?, fc2: Linear::load(w, &format!("{name}.fc2"), FF, DIM)? })
    }

    fn fwd(&self, x: &Tensor) -> R<Tensor> {
        self.fc2.fwd(&self.fc1.fwd(x)?.gelu_erf().map_err(err)?)
    }
}

struct EncoderLayer {
    attn: Attention,
    attn_norm: Norm,
    mlp: Mlp,
    final_norm: Norm,
}

struct DecoderLayer {
    attn: Attention,
    attn_norm: Norm,
    cross: Attention,
    cross_norm: Norm,
    mlp: Mlp,
    final_norm: Norm,
}

/// A hypothesis of the beam search.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub text: String,
    /// The sum of the letters' log probabilities over their number (the end token counted).
    pub score: f32,
}

/// The loaded model.
pub struct Xlit {
    /// A source letter's row.
    letters: HashMap<char, u32>,
    /// The first tag's row in the source and the target embedding.
    src_tags: usize,
    /// The target symbols by row (specials and tags empty).
    symbols: Vec<String>,
    enc_embed: Tensor,
    enc_embed_norm: Norm,
    enc: Vec<EncoderLayer>,
    enc_norm: Norm,
    dec_embed: Tensor,
    dec_embed_norm: Norm,
    dec: Vec<DecoderLayer>,
    dec_norm: Norm,
    /// `[DIM, rows]`.
    project: Tensor,
    memo: Mutex<HashMap<(String, &'static str), String>>,
}

/// fairseq's sinusoidal position `pos` (the first token of a sentence is 2): the sines of the
/// 128 frequencies, then their cosines.
fn position(pos: usize) -> Vec<f32> {
    let half = DIM / 2;
    let step = (10000f64).ln() / (half - 1) as f64;
    let angle = |i: usize| pos as f64 * (-(i as f64) * step).exp();
    (0..half).map(|i| angle(i).sin() as f32).chain((0..half).map(|i| angle(i).cos() as f32)).collect()
}

impl Xlit {
    /// Load the release in `dir`: unpacked ([`unpack`]: `indicxlit.pt`, `dict.en.txt`,
    /// `dict.indic.txt`) or as the archive lays it out (`transformer/`, `corpus-bin/`). The
    /// files are checked against their pinned sizes and SHA-256 first.
    pub fn load(dir: &Path) -> R<Xlit> {
        let mut paths = Vec::with_capacity(FILES.len());
        for f in &FILES {
            let p = locate(dir, f).ok_or(TtsError::NotInstalled)?;
            if sha256_of(&p)? != f.sha256 {
                return Err(err(format!("{}: not the released file (SHA-256)", p.display())));
            }
            paths.push(p);
        }
        let [pt, en, indic] = paths.as_slice() else { return Err(TtsError::NotInstalled) };
        let w = Weights::load_key(pt, "model")?;
        Self::from_weights(&w, &read_dict(en, 64)?, &read_dict(indic, 4096)?)
    }

    /// The model from weights already read, the source letters and the target symbols (the two
    /// dictionaries' symbols in order).
    pub(crate) fn from_weights(w: &Weights, source: &[String], target: &[String]) -> R<Xlit> {
        let src_rows = SPECIALS + source.len() + TAGS.len();
        let tgt_rows = SPECIALS + target.len() + TAGS.len();
        let mut letters = HashMap::new();
        for (i, s) in source.iter().enumerate() {
            let mut cs = s.chars();
            if let (Some(c), None) = (cs.next(), cs.next()) {
                letters.insert(c, (SPECIALS + i) as u32);
            }
        }
        let mut symbols = vec![String::new(); SPECIALS];
        symbols.extend(target.iter().map(|s| if s.starts_with("madeupword") { String::new() } else { s.clone() }));
        symbols.resize(tgt_rows, String::new());
        let mut enc = Vec::with_capacity(LAYERS);
        let mut dec = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            let e = format!("encoder.layers.{i}");
            enc.push(EncoderLayer {
                attn: Attention::load(w, &format!("{e}.self_attn"))?,
                attn_norm: Norm::load(w, &format!("{e}.self_attn_layer_norm"))?,
                mlp: Mlp::load(w, &e)?,
                final_norm: Norm::load(w, &format!("{e}.final_layer_norm"))?,
            });
            let d = format!("decoder.layers.{i}");
            dec.push(DecoderLayer {
                attn: Attention::load(w, &format!("{d}.self_attn"))?,
                attn_norm: Norm::load(w, &format!("{d}.self_attn_layer_norm"))?,
                cross: Attention::load(w, &format!("{d}.encoder_attn"))?,
                cross_norm: Norm::load(w, &format!("{d}.encoder_attn_layer_norm"))?,
                mlp: Mlp::load(w, &d)?,
                final_norm: Norm::load(w, &format!("{d}.final_layer_norm"))?,
            });
        }
        let finite = |t: &Tensor| -> R<()> {
            let bad = t.flatten_all().map_err(err)?.to_vec1::<f32>().map_err(err)?.iter().any(|v| !v.is_finite());
            if bad { Err(err("the transliteration model has non-finite weights")) } else { Ok(()) }
        };
        let enc_embed = w.shaped("encoder.embed_tokens.weight", &[src_rows, DIM])?;
        let dec_embed = w.shaped("decoder.embed_tokens.weight", &[tgt_rows, DIM])?;
        let project = w.shaped("decoder.output_projection.weight", &[tgt_rows, DIM])?;
        finite(&enc_embed)?;
        finite(&dec_embed)?;
        finite(&project)?;
        Ok(Xlit {
            letters,
            src_tags: SPECIALS + source.len(),
            symbols,
            enc_embed,
            enc_embed_norm: Norm::load(w, "encoder.layernorm_embedding")?,
            enc,
            enc_norm: Norm::load(w, "encoder.layer_norm")?,
            dec_embed,
            dec_embed_norm: Norm::load(w, "decoder.layernorm_embedding")?,
            dec,
            dec_norm: Norm::load(w, "decoder.layer_norm")?,
            project: project.t().map_err(err)?.contiguous().map_err(err)?,
            memo: Mutex::new(HashMap::new()),
        })
    }

    /// Rows `ids` of `table` scaled by `√DIM` plus their positions from `first`, layer-normed:
    /// `[1, n, DIM]`.
    fn embed(&self, table: &Tensor, norm: &Norm, ids: &[u32], first: usize) -> R<Tensor> {
        let idx = Tensor::from_slice(ids, ids.len(), &Device::Cpu).map_err(err)?;
        let tok = (table.index_select(&idx, 0).map_err(err)? * (DIM as f64).sqrt()).map_err(err)?;
        let pos: Vec<f32> = (0..ids.len()).flat_map(|i| position(first + i)).collect();
        let pos = Tensor::from_vec(pos, (ids.len(), DIM), &Device::Cpu).map_err(err)?;
        norm.fwd(&(tok + pos).map_err(err)?.unsqueeze(0).map_err(err)?)
    }

    /// The encoder's output for the source rows `ids`: `[1, n, DIM]`.
    fn encode(&self, ids: &[u32]) -> R<Tensor> {
        let mut x = self.embed(&self.enc_embed, &self.enc_embed_norm, ids, 2)?;
        for l in &self.enc {
            let h = l.attn_norm.fwd(&x)?;
            let (k, v) = l.attn.keys(&h)?;
            x = (x + l.attn.attend(&h, &k, &v)?).map_err(err)?;
            let h = l.final_norm.fwd(&x)?;
            x = (x + l.mlp.fwd(&h)?).map_err(err)?;
        }
        self.enc_norm.fwd(&x)
    }

    /// The source rows of `word` (ASCII letters, any case) for `language`: its tag, its letters,
    /// the end token.
    fn source(&self, word: &str, language: &str) -> R<Vec<u32>> {
        let tag =
            TAGS.iter().position(|t| *t == language).filter(|i| *i > 0).ok_or_else(|| TtsError::Invalid(format!("IndicXlit does not write `{language}`")))?;
        let n = word.chars().count();
        if n == 0 || n > MAX_LETTERS {
            return Err(TtsError::Invalid(format!("a word to transliterate has 1–{MAX_LETTERS} letters")));
        }
        let mut ids = vec![(self.src_tags + tag) as u32];
        for c in word.chars() {
            let id = self.letters.get(&c.to_ascii_lowercase()).ok_or_else(|| TtsError::Invalid(format!("`{word}` is not written in the letters a–z")))?;
            ids.push(*id);
        }
        ids.push(EOS);
        Ok(ids)
    }

    /// The `n` best ways to write `word` (the letters a–z, any case, at most [`MAX_LETTERS`]) in
    /// `language`'s script ([`TAGS`], not `en`), best first.
    pub fn candidates(&self, word: &str, language: &str, n: usize) -> R<Vec<Candidate>> {
        let src = self.source(word, language)?;
        let memory = self.encode(&src)?;
        // the encoder's keys and values for each decoder layer, shared by the beams
        let mut cross = Vec::with_capacity(self.dec.len());
        for l in &self.dec {
            cross.push(l.cross.keys(&memory)?);
        }
        let max_len = (3 * src.len() + 10).min(200);
        // the beams: their letters, their summed log probability, and per layer their own keys
        // and values so far ([beams, HEADS, t, width])
        let mut beams: Vec<(Vec<u32>, f32)> = vec![(Vec::new(), 0.0)];
        let mut cache: Vec<Option<(Tensor, Tensor)>> = vec![None; self.dec.len()];
        let mut done: Vec<(Vec<u32>, f32)> = Vec::new();
        for step in 0..max_len {
            let last: Vec<u32> = beams.iter().map(|(ids, _)| ids.last().copied().unwrap_or(EOS)).collect();
            let b = last.len();
            let idx = Tensor::from_slice(&last, b, &Device::Cpu).map_err(err)?;
            let tok = (self.dec_embed.index_select(&idx, 0).map_err(err)? * (DIM as f64).sqrt()).map_err(err)?;
            let pos = Tensor::from_vec(position(2 + step), (1, DIM), &Device::Cpu).map_err(err)?;
            let mut x = self.dec_embed_norm.fwd(&tok.broadcast_add(&pos).map_err(err)?.unsqueeze(1).map_err(err)?)?;
            for ((l, slot), (ck, cv)) in self.dec.iter().zip(cache.iter_mut()).zip(&cross) {
                let h = l.attn_norm.fwd(&x)?;
                let (k, v) = l.attn.keys(&h)?;
                let (k, v) = match slot.take() {
                    Some((pk, pv)) => (Tensor::cat(&[&pk, &k], 2).map_err(err)?, Tensor::cat(&[&pv, &v], 2).map_err(err)?),
                    None => (k, v),
                };
                x = (x + l.attn.attend(&h, &k, &v)?).map_err(err)?;
                *slot = Some((k, v));
                let h = l.cross_norm.fwd(&x)?;
                x = (x + l.cross.attend(&h, ck, cv)?).map_err(err)?;
                let h = l.final_norm.fwd(&x)?;
                x = (x + l.mlp.fwd(&h)?).map_err(err)?;
            }
            let logits = self.dec_norm.fwd(&x)?.squeeze(1).map_err(err)?.matmul(&self.project).map_err(err)?;
            let lp = candle_nn::ops::log_softmax(&logits, D::Minus1).map_err(err)?.to_dtype(DType::F32).map_err(err)?.to_vec2::<f32>().map_err(err)?;
            // every continuation of every beam, best first
            let mut next: Vec<(f32, usize, u32)> = Vec::new();
            for (bi, (row, (_, sum))) in lp.iter().zip(&beams).enumerate() {
                for (id, p) in row.iter().enumerate() {
                    let id = id as u32;
                    // no padding, no end before a letter, the end when the length runs out
                    if id == PAD || !p.is_finite() || (id == EOS && step == 0) || (id != EOS && step + 1 == max_len) {
                        continue;
                    }
                    next.push((sum + p, bi, id));
                }
            }
            next.sort_by(|a, b| b.0.total_cmp(&a.0));
            next.truncate(2 * BEAM);
            let mut keep: Vec<(Vec<u32>, f32, usize)> = Vec::new();
            for (rank, (sum, bi, id)) in next.into_iter().enumerate() {
                let Some((ids, _)) = beams.get(bi) else { continue };
                if id == EOS {
                    // an ended hypothesis counts when it is among the best `BEAM` of its step
                    if rank < BEAM {
                        done.push((ids.clone(), sum / (step + 1) as f32));
                    }
                } else if keep.len() < BEAM {
                    let mut ids = ids.clone();
                    ids.push(id);
                    keep.push((ids, sum, bi));
                }
            }
            if done.len() >= BEAM || keep.is_empty() {
                break;
            }
            let order: Vec<u32> = keep.iter().map(|(_, _, bi)| *bi as u32).collect();
            let order = Tensor::from_slice(&order, order.len(), &Device::Cpu).map_err(err)?;
            for slot in &mut cache {
                if let Some((k, v)) = slot.take() {
                    *slot = Some((k.index_select(&order, 0).map_err(err)?, v.index_select(&order, 0).map_err(err)?));
                }
            }
            beams = keep.into_iter().map(|(ids, sum, _)| (ids, sum)).collect();
        }
        done.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut out: Vec<Candidate> = Vec::new();
        for (ids, score) in done {
            let mut text: String = ids.iter().filter_map(|id| self.symbols.get(*id as usize)).map(String::as_str).collect();
            if language == "mr" {
                text = text.replace("अॅ", "ॲ");
            }
            if !text.is_empty() && !out.iter().any(|c| c.text == text) {
                out.push(Candidate { text, score });
            }
            if out.len() >= n.max(1) {
                break;
            }
        }
        if out.is_empty() {
            return Err(err(format!("no transliteration of `{word}`")));
        }
        Ok(out)
    }

    /// `word` (the letters a–z, any case) in `language`'s script ([`language_of`] of a tag:
    /// `ml`, `hi`, `ta`, `te`, `kn`, `bn`, `mr`, …). Repeated words are remembered.
    pub fn word(&self, word: &str, language: &str) -> R<String> {
        let Some(language) = language_of(language) else { return Err(TtsError::Invalid(format!("IndicXlit does not write `{language}`"))) };
        let key = (word.to_ascii_lowercase(), language);
        if let Some(hit) = self.memo.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Ok(hit.clone());
        }
        let best = self.candidates(word, language, 1)?.into_iter().next().map(|c| c.text).ok_or_else(|| err("no transliteration"))?;
        let mut memo = self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        if memo.len() >= MEMO {
            memo.clear();
        }
        memo.insert(key, best.clone());
        Ok(best)
    }

    /// `text` with every word written in the letters a–z (two letters or more, no digit beside
    /// it; a word in capitals of at most eight letters is an acronym and left alone) put into
    /// `language`'s script. Bracketed markers (`[pause 1s]`, style tags) are kept. A word the
    /// model cannot write is left as it is. Returns the text and the words changed.
    pub fn respell(&self, text: &str, language: &str) -> (String, Vec<(String, String)>) {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut used: Vec<(String, String)> = Vec::new();
        let mut i = 0;
        while let Some(&c) = chars.get(i) {
            if c == '['
                && let Some(n) = chars.iter().skip(i).take(65).position(|x| *x == ']')
            {
                out.extend(chars.iter().skip(i).take(n + 1));
                i += n + 1;
                continue;
            }
            if !c.is_ascii_alphanumeric() {
                out.push(c);
                i += 1;
                continue;
            }
            let run: String = chars.iter().skip(i).take_while(|x| x.is_ascii_alphanumeric()).collect();
            let n = run.chars().count();
            i += n;
            match Some(run.as_str()).filter(|w| transliterable(w)).and_then(|w| self.word(w, language).ok()) {
                Some(said) => {
                    if !used.iter().any(|(w, _)| *w == run) {
                        used.push((run, said.clone()));
                    }
                    out.push_str(&said);
                }
                None => out.push_str(&run),
            }
        }
        (out, used)
    }
}

/// A run of ASCII letters and digits is a word to transliterate ([`crate::lexicon::latin_word`]).
pub fn transliterable(run: &str) -> bool {
    crate::lexicon::latin_word(run)
}

/// The model for the models directory `models_dir`, loaded once and shared: the release in
/// `FILMCRAFT_INDICXLIT_DIR` when that names one (tests and measurements), else the downloaded
/// package ([`crate::catalog::INDICXLIT`]), unpacked on first use. `None` when it is not
/// installed: callers go on without transliteration.
pub fn installed(models_dir: &Path) -> Option<Arc<Xlit>> {
    if let Some(dir) = std::env::var_os("FILMCRAFT_INDICXLIT_DIR").map(PathBuf::from).filter(|d| unpacked(d)) {
        return shared(&dir, None);
    }
    let pkg = &crate::catalog::INDICXLIT;
    let dir = crate::catalog::voxcpm_dir(models_dir, pkg);
    let zip = pkg.files.first().map(|f| dir.join(f.name));
    shared(&dir, zip.as_deref())
}

/// Whether [`installed`] would find a release, without loading it.
pub fn present(models_dir: &Path) -> bool {
    std::env::var_os("FILMCRAFT_INDICXLIT_DIR").map(PathBuf::from).is_some_and(|d| unpacked(&d)) || {
        let pkg = &crate::catalog::INDICXLIT;
        unpacked(&crate::catalog::voxcpm_dir(models_dir, pkg)) || crate::catalog::voxcpm_installed(models_dir, pkg)
    }
}

/// The model of the package directory `dir`, loaded once and shared. `None` when it is not
/// there (not downloaded) or cannot be loaded; a release still packed in its archive
/// (`archive`) is unpacked first.
pub fn shared(dir: &Path, archive: Option<&Path>) -> Option<Arc<Xlit>> {
    static M: OnceLock<Mutex<Option<(PathBuf, Arc<Xlit>)>>> = OnceLock::new();
    let mut g = M.get_or_init(Default::default).lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((d, m)) = g.as_ref()
        && d == dir
    {
        return Some(m.clone());
    }
    if !unpacked(dir) {
        let zip = archive.filter(|z| z.is_file())?;
        unpack(zip, dir).ok()?;
    }
    let m = Arc::new(Xlit::load(dir).ok()?);
    *g = Some((dir.to_path_buf(), m.clone()));
    Some(m)
}

#[cfg(all(test, feature = "voxcpm"))]
pub(crate) mod tests {
    use super::*;
    use crate::voxcpm::Noise;

    /// A model of the real layout with random weights over `source` letters and `target`
    /// symbols.
    pub(crate) fn fake(source: usize, target: usize) -> Weights {
        let mut rng = Noise::new(21);
        let mut map: HashMap<String, Tensor> = HashMap::new();
        let mut put = |name: String, shape: &[usize], scale: f32| {
            let n: usize = shape.iter().product();
            let v: Vec<f32> = rng.take(n).into_iter().map(|x| x * scale).collect();
            map.insert(name, Tensor::from_vec(v, shape, &Device::Cpu).unwrap());
        };
        let norm = |put: &mut dyn FnMut(String, &[usize], f32), name: String| {
            put(format!("{name}.weight"), &[DIM], 0.2);
            put(format!("{name}.bias"), &[DIM], 0.1);
        };
        let attn = |put: &mut dyn FnMut(String, &[usize], f32), name: String| {
            for n in ["q_proj", "k_proj", "v_proj", "out_proj"] {
                put(format!("{name}.{n}.weight"), &[DIM, DIM], 0.05);
                put(format!("{name}.{n}.bias"), &[DIM], 0.05);
            }
        };
        put("encoder.embed_tokens.weight".into(), &[SPECIALS + source + TAGS.len(), DIM], 0.1);
        put("decoder.embed_tokens.weight".into(), &[SPECIALS + target + TAGS.len(), DIM], 0.1);
        put("decoder.output_projection.weight".into(), &[SPECIALS + target + TAGS.len(), DIM], 0.1);
        for side in ["encoder", "decoder"] {
            norm(&mut put, format!("{side}.layernorm_embedding"));
            norm(&mut put, format!("{side}.layer_norm"));
            for i in 0..LAYERS {
                let l = format!("{side}.layers.{i}");
                attn(&mut put, format!("{l}.self_attn"));
                norm(&mut put, format!("{l}.self_attn_layer_norm"));
                if side == "decoder" {
                    attn(&mut put, format!("{l}.encoder_attn"));
                    norm(&mut put, format!("{l}.encoder_attn_layer_norm"));
                }
                put(format!("{l}.fc1.weight"), &[FF, DIM], 0.05);
                put(format!("{l}.fc1.bias"), &[FF], 0.05);
                put(format!("{l}.fc2.weight"), &[DIM, FF], 0.05);
                put(format!("{l}.fc2.bias"), &[DIM], 0.05);
                norm(&mut put, format!("{l}.final_layer_norm"));
            }
        }
        Weights::from_map(map)
    }

    fn dicts() -> (Vec<String>, Vec<String>) {
        (('a'..='z').map(String::from).collect(), ('\u{0D05}'..='\u{0D39}').map(String::from).collect())
    }

    #[test]
    fn positions_are_fairseqs() {
        let p = position(2);
        assert_eq!(p.len(), DIM);
        // the first frequency is 1: sin(2), cos(2); the last is 1/10000
        assert!((p[0] - 2f32.sin()).abs() < 1e-6 && (p[128] - 2f32.cos()).abs() < 1e-6);
        assert!((p[127] - (2.0f32 / 10000.0).sin()).abs() < 1e-6 && (p[255] - (2.0f32 / 10000.0).cos()).abs() < 1e-6);
    }

    #[test]
    fn languages_and_words() {
        assert_eq!(language_of("ml-IN"), Some("ml"));
        assert_eq!(language_of("HI"), Some("hi"));
        assert_eq!(language_of("en-US"), None);
        assert_eq!(language_of("fr"), None);
        for (w, yes) in
            [("printer", true), ("iPhone", true), ("AI", false), ("USB", false), ("K1", false), ("a", false), ("Subscribe", true), ("ABCDEFGHI", true)]
        {
            assert_eq!(transliterable(w), yes, "{w}");
        }
        assert!(!transliterable(&"a".repeat(MAX_LETTERS + 1)));
    }

    #[test]
    fn a_random_model_decodes_deterministically_within_its_caps() {
        let (s, t) = dicts();
        let m = Xlit::from_weights(&fake(s.len(), t.len()), &s, &t).unwrap();
        let a = m.candidates("printer", "ml", 3).unwrap();
        assert!(!a.is_empty() && a.len() <= 3);
        assert_eq!(a, m.candidates("PRINTER", "ml", 3).unwrap(), "case does not matter");
        assert!(a.windows(2).all(|w| w[0].score >= w[1].score));
        for c in &a {
            assert!(c.text.chars().count() <= 3 * 9 + 10 && c.text.chars().all(|ch| ('\u{0D05}'..='\u{0D39}').contains(&ch)), "{c:?}");
        }
        // another language's tag is another source: the model is asked something else
        assert!(m.candidates("printer", "hi", 1).is_ok());
        assert_eq!(m.word("printer", "ml-IN").unwrap(), a[0].text);
        // refused, never a panic
        assert!(m.candidates("", "ml", 1).is_err());
        assert!(m.candidates("naïve", "ml", 1).is_err());
        assert!(m.candidates("k1", "ml", 1).is_err());
        assert!(m.candidates(&"a".repeat(MAX_LETTERS + 1), "ml", 1).is_err());
        assert!(m.candidates("printer", "en", 1).is_err());
        assert!(m.candidates("printer", "xx", 1).is_err());
        assert!(m.word("printer", "fr-FR").is_err());
    }

    #[test]
    fn respelling_keeps_markers_acronyms_and_codes() {
        let (s, t) = dicts();
        let m = Xlit::from_weights(&fake(s.len(), t.len()), &s, &t).unwrap();
        let printer = m.word("printer", "ml").unwrap();
        let (text, used) = m.respell("ഈ printer [pause 1s] AI K1 Printer-ൽ [excited] ok", "ml");
        assert_eq!(text, format!("ഈ {printer} [pause 1s] AI K1 {printer}-ൽ [excited] {}", m.word("ok", "ml").unwrap()));
        assert_eq!(used.len(), 3);
        assert_eq!(used[0], ("printer".to_string(), printer));
        // nothing to do
        assert_eq!(m.respell("ഇത് നല്ലതാണ്.", "ml").0, "ഇത് നല്ലതാണ്.");
        assert_eq!(m.respell("a printer", "fr").0, "a printer", "a language it does not write");
    }

    #[test]
    fn hostile_checkpoints_and_dictionaries_are_errors() {
        let (s, t) = dicts();
        // the embedding's rows must be the dictionaries' symbols plus the tags
        assert!(Xlit::from_weights(&fake(s.len() + 1, t.len()), &s, &t).is_err());
        assert!(Xlit::from_weights(&fake(s.len(), t.len() - 1), &s, &t).is_err());
        let mut w = fake(s.len(), t.len());
        w.insert("decoder.layers.3.fc1.weight", Tensor::zeros((FF, DIM + 1), DType::F32, &Device::Cpu).unwrap());
        assert!(Xlit::from_weights(&w, &s, &t).is_err());
        let mut w = fake(s.len(), t.len());
        w.insert("encoder.embed_tokens.weight", Tensor::full(f32::NAN, (SPECIALS + s.len() + TAGS.len(), DIM), &Device::Cpu).unwrap());
        assert!(Xlit::from_weights(&w, &s, &t).is_err());
        let d = std::env::temp_dir().join(format!("filmcraft-xlit-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(matches!(Xlit::load(&d), Err(TtsError::NotInstalled)));
        assert!(!unpacked(&d));
        let junk = d.join("x.zip");
        std::fs::write(&junk, b"PK\x03\x04 not a zip").unwrap();
        assert!(unpack(&junk, &d.join("out")).is_err());
        assert!(unpack(&d.join("missing.zip"), &d.join("out")).is_err());
        assert!(shared(&d.join("out"), Some(&junk)).is_none());
        std::fs::write(d.join("dict.txt"), "").unwrap();
        assert!(read_dict(&d.join("dict.txt"), 64).is_err());
        std::fs::write(d.join("dict.txt"), "a 1\nb 2\nc 3\n").unwrap();
        assert_eq!(read_dict(&d.join("dict.txt"), 64).unwrap(), vec!["a", "b", "c"]);
        assert!(read_dict(&d.join("dict.txt"), 2).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Where the release is on this machine, for the live tests: `FILMCRAFT_INDICXLIT_DIR` (the
    /// unpacked files, or the archive's `extracted/` layout).
    pub(crate) fn live_dir() -> Option<PathBuf> {
        std::env::var_os("FILMCRAFT_INDICXLIT_DIR").map(PathBuf::from).filter(|d| unpacked(d))
    }

    /// The released model writes common English words as Malayalam and Hindi write them
    /// (skipped without `FILMCRAFT_INDICXLIT_DIR`).
    #[test]
    fn live_the_release_transliterates() {
        let Some(dir) = live_dir() else { return };
        let m = Xlit::load(&dir).unwrap();
        for (word, language, want) in [
            ("printer", "ml", "പ്രിന്റർ"),
            ("video", "ml", "വീഡിയോ"),
            ("youtube", "ml", "യൂട്യൂബ്"),
            ("subscribe", "ml", "സബ്സ്ക്രൈബ്"),
            ("computer", "hi", "कंप्यूटर"),
            ("video", "hi", "वीडियो"),
            ("video", "ta", "வீடியோ"),
        ] {
            let got = m.candidates(word, language, 5).unwrap();
            eprintln!("{word} [{language}] → {:?}", got.iter().map(|c| format!("{} {:.3}", c.text, c.score)).collect::<Vec<_>>());
            assert!(got.iter().any(|c| c.text == want), "{word} [{language}]: {got:?}");
            if language == "ml" {
                assert_eq!(got[0].text, want, "{word}: the best candidate");
            }
        }
    }
}
