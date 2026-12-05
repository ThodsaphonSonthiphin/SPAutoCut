//! An F5-TTS training checkpoint made into a release this port loads: the transformer's
//! weights and the Vocos vocoder in one `model.safetensors`, `vocab.txt` and a `flavor.json`
//! beside it ([`super::config::Flavor`]).
//!
//! **SPRING_F5** (SPRING Lab, IIT Madras; Apache-2.0) is published as its training checkpoint:
//! a 5.4 GB PyTorch pickle holding the model, its EMA copy, the optimizer and the scheduler.
//! [`release`] reads it with candle's restricted reader (it rebuilds tensors and runs no code
//! from the file) after the file's size and SHA-256 are checked against the catalogue's pin,
//! and takes only the transformer's tensors:
//!
//! - the **trained** weights (`model_state_dict`), which is what SPRING_F5's own code speaks
//!   with (`use_ema=False`). Its EMA copy reads rougher and loses more words (measured on four
//!   lines: jitter 1.2–2.1 % against 0.8–0.9, a wobble of 56 cents on one);
//! - run as F5-TTS's later code runs them (the rotary embedding on every head, the text
//!   padding masked): with IndicF5's earlier behaviour the same tensors speak noise.
//!
//! F5-TTS checkpoints carry no vocoder (the reference downloads `charactr/vocos-mel-24khz`);
//! IndicF5's release holds exactly those weights, so they are copied from it. Every tensor is
//! capped in size and checked finite; the result must load as a release before it is kept.

use std::collections::HashMap;
use std::path::Path;

use candle_core::{DType, Device, Tensor};

use super::config::Flavor;
use crate::catalog::ModelFile;
use crate::voxcpm::{R, err};

/// Largest tensor taken, elements (the text table of a 4 000-token vocabulary is 2 M).
const MAX_ELEMENTS: usize = 64 << 20;
/// Most tensors taken (F5-TTS Base has 364).
const MAX_TENSORS: usize = 4096;

/// Which of a checkpoint's two weight sets to take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weights {
    /// `model_state_dict` (`transformer.…`): the trained weights.
    Trained,
    /// `ema_model_state_dict` (`ema_model.transformer.…`): their moving average.
    Ema,
}

/// Write the release of `checkpoint` into `out`: its `weights` and the vocoder of the IndicF5
/// release in `indicf5`, `vocab` as its `vocab.txt`, and `flavor`. `pins`: the catalogued
/// checkpoint and vocabulary, checked (size, SHA-256) before anything is read; `None` reads
/// files as they are (measurements on a checkpoint the catalogue does not know).
pub fn release(checkpoint: &Path, vocab: &Path, pins: Option<(&ModelFile, &ModelFile)>, indicf5: &Path, out: &Path, weights: Weights, flavor: Flavor) -> R<()> {
    if let Some((c, v)) = pins {
        crate::catalog::verify(checkpoint, c)?;
        crate::catalog::verify(vocab, v)?;
    }
    let (key, prefix) = match weights {
        Weights::Trained => ("model_state_dict", "transformer."),
        Weights::Ema => ("ema_model_state_dict", "ema_model.transformer."),
    };
    let state = candle_core::pickle::read_all_with_key(checkpoint, Some(key)).map_err(|e| err(format!("{}: {e}", checkpoint.display())))?;
    let mut tensors: HashMap<String, Tensor> = HashMap::new();
    for (name, t) in state {
        // counters and the mel front end's buffers are not weights
        if !name.starts_with(prefix) {
            continue;
        }
        if t.elem_count() == 0 || t.elem_count() > MAX_ELEMENTS || tensors.len() >= MAX_TENSORS {
            return Err(err(format!("{}: `{name}` is not an F5-TTS weight ({} elements)", checkpoint.display(), t.elem_count())));
        }
        let t = t.to_dtype(DType::F32).map_err(err)?;
        if t.flatten_all().map_err(err)?.to_vec1::<f32>().map_err(err)?.iter().any(|v| !v.is_finite()) {
            return Err(err(format!("{}: `{name}` is not finite", checkpoint.display())));
        }
        tensors.insert(name, t);
    }
    if tensors.is_empty() {
        return Err(err(format!("{}: no `{prefix}` weights under `{key}`", checkpoint.display())));
    }
    let vocos = candle_core::safetensors::load(indicf5.join("model.safetensors"), &Device::Cpu).map_err(|e| err(format!("the IndicF5 release: {e}")))?;
    let before = tensors.len();
    for (name, t) in vocos {
        if name.starts_with("vocoder.") {
            tensors.insert(name, t.to_dtype(DType::F32).map_err(err)?);
        }
    }
    if tensors.len() == before {
        return Err(err("the IndicF5 release has no vocoder weights"));
    }
    std::fs::create_dir_all(out).map_err(|e| err(format!("{}: {e}", out.display())))?;
    let tmp = out.join(format!("model.safetensors.tmp{}", std::process::id()));
    let done = (|| -> R<()> {
        candle_core::safetensors::save(&tensors, &tmp).map_err(err)?;
        drop(tensors);
        // (a package converted in place already has its vocabulary there)
        if vocab != out.join("vocab.txt") {
            std::fs::copy(vocab, out.join("vocab.txt")).map_err(|e| err(format!("{}: {e}", vocab.display())))?;
        }
        let json = format!("{{\"rotaryHeads\": \"{}\", \"textMask\": {}}}\n", if flavor.rotary_all_heads { "all" } else { "first" }, flavor.text_mask);
        std::fs::write(out.join("flavor.json"), json).map_err(|e| err(format!("{}: {e}", out.display())))?;
        std::fs::rename(&tmp, out.join("model.safetensors")).map_err(|e| err(format!("{}: {e}", out.display())))?;
        // it must load as the port loads a release (the shapes, the vocabulary's size)
        super::F5::load_on(out, &Device::Cpu).map(|_| ())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(out.join("model.safetensors"));
    }
    done
}

/// The SPRING_F5 release of the package folder `package` (the downloaded
/// [`crate::catalog::SPRING_F5`] files), made on first use: its trained weights, run as the
/// later F5-TTS code runs them, with the vocoder of the IndicF5 release in `indicf5`.
pub fn spring(package: &Path, indicf5: &Path) -> R<()> {
    if super::complete(package) && package.join("flavor.json").is_file() {
        return Ok(());
    }
    let files = crate::catalog::SPRING_F5.files;
    let (Some(checkpoint), Some(vocab)) = (files.first(), files.get(1)) else { return Err(err("SPRING_F5 is missing from the catalogue")) };
    // the vocabulary is kept under its catalogued name too: the package stays "installed"
    release(
        &package.join(checkpoint.name),
        &package.join(vocab.name),
        Some((checkpoint, vocab)),
        indicf5,
        package,
        Weights::Trained,
        Flavor { rotary_all_heads: true, text_mask: true },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_a_checkpoint_is_refused_and_leaves_nothing() {
        let d = std::env::temp_dir().join(format!("filmcraft-f5-convert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (ck, vocab, out) = (d.join("model.pt"), d.join("vocab.txt"), d.join("out"));
        std::fs::write(&ck, b"PK\x03\x04 not a checkpoint").unwrap();
        std::fs::write(&vocab, "a\nb\n").unwrap();
        let flavor = Flavor::default();
        assert!(release(&ck, &vocab, None, &d, &out, Weights::Trained, flavor).is_err());
        assert!(release(&d.join("missing.pt"), &vocab, None, &d, &out, Weights::Ema, flavor).is_err());
        // pinned: another file under the name is refused before the pickle is opened
        let files = crate::catalog::SPRING_F5.files;
        let e = release(&ck, &vocab, Some((&files[0], &files[1])), &d, &out, Weights::Trained, flavor).unwrap_err();
        assert!(e.to_string().contains("size"), "{e}");
        assert!(!out.join("model.safetensors").exists());
        // a package without its files converts nothing
        assert!(spring(&d.join("empty"), &d).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The real checkpoint (skipped without `FILMCRAFT_SPRING_F5_DIR`, the folder holding
    /// `model_170000.pt` and `vocab.txt`, and `FILMCRAFT_INDICF5_DIR`, an IndicF5 release):
    /// its pinned bytes convert into a release of IndicF5's architecture with SPRING's
    /// vocabulary and the later flavor.
    #[test]
    fn live_spring_f5_converts() {
        let (Some(spring_dir), Some(indicf5)) = (
            std::env::var_os("FILMCRAFT_SPRING_F5_DIR").map(std::path::PathBuf::from),
            std::env::var_os("FILMCRAFT_INDICF5_DIR").map(std::path::PathBuf::from),
        ) else {
            return;
        };
        let files = crate::catalog::SPRING_F5.files;
        let out = std::env::temp_dir().join(format!("filmcraft-spring-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        release(
            &spring_dir.join(files[0].name),
            &spring_dir.join(files[1].name),
            Some((&files[0], &files[1])),
            &indicf5,
            &out,
            Weights::Trained,
            Flavor { rotary_all_heads: true, text_mask: true },
        )
        .unwrap();
        let m = super::super::F5::load_on(&out, &Device::Cpu).unwrap();
        let c = m.config();
        assert_eq!((c.dim, c.depth, c.heads, c.ff, c.text_dim, c.text_blocks), (1024, 22, 16, 2048, 512, 4));
        assert_eq!((m.vocab().len(), c.text_rows), (3413, 3414));
        assert_eq!(c.flavor, Flavor { rotary_all_heads: true, text_mask: true });
        // the 24 languages' scripts are in the vocabulary: Malayalam, Devanagari (Hindi, Nepali), Tamil, Latin
        for text in ["മലയാളം", "नेपाली", "தமிழ்", "English"] {
            assert!(m.vocab().encode(text).unknown.is_empty(), "{text}");
        }
        let _ = std::fs::remove_dir_all(&out);
    }
}
