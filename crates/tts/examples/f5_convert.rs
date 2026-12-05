//! An F5-TTS training checkpoint made into a release the F5 port loads: its EMA inference
//! weights and the Vocos vocoder in one `model.safetensors`, with its `vocab.txt` beside it.
//!
//! ```sh
//! f5_convert <checkpoint.pt> <vocab.txt> <an IndicF5 release dir (for Vocos)> <out dir> [ema|model] [v1]
//! ```
//!
//! `ema` (the default) takes the EMA weights (`ema_model_state_dict`), `model` the trained ones
//! (`model_state_dict`: what a release whose own code loads with `use_ema=False` speaks with).
//! `v1` writes a `flavor.json` saying the release runs as F5-TTS's later code does (the rotary
//! embedding on every head, text padding masked: `filmcraft_tts::f5::config::Flavor`).
//!
//! The checkpoint is a PyTorch pickle (model, optimizer, scheduler and EMA state: 5.4 GB for
//! SPRING_F5). It is read with candle's restricted reader, which rebuilds tensors and runs no
//! code from the file, and only the transformer's tensors of one weight set are read (1.35 GB):
//! `filmcraft_tts::f5::convert::release`, which the app uses for SPRING_F5. F5-TTS checkpoints
//! carry no vocoder (the reference downloads `charactr/vocos-mel-24khz`); IndicF5's release
//! holds exactly those weights, so they are copied from it. Nothing is written beside the
//! inputs.

use std::path::Path;

use filmcraft_tts::f5::config::Flavor;
use filmcraft_tts::f5::convert::{Weights, release};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [checkpoint, vocab, indicf5, out, rest @ ..] = args.as_slice() else {
        return Err("usage: f5_convert <checkpoint.pt> <vocab.txt> <IndicF5 release dir> <out dir> [ema|model] [v1]".into());
    };
    let weights = if rest.iter().any(|a| a == "model") { Weights::Trained } else { Weights::Ema };
    let v1 = rest.iter().any(|a| a == "v1");
    let out = Path::new(out);
    release(Path::new(checkpoint), Path::new(vocab), None, Path::new(indicf5), out, weights, Flavor { rotary_all_heads: v1, text_mask: v1 })?;
    let m = filmcraft_tts::f5::F5::load_on(out, &candle_core::Device::Cpu)?;
    println!("{} vocabulary tokens; loads: {:?}", m.vocab().len(), m.config());
    Ok(())
}
