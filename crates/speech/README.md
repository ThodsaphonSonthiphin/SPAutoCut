# filmcraft-speech

Speech-to-text for FilmCraft's Text panel ▸ Transcript (L2). User-facing behaviour, commands and
model handling: [docs/transcripts.md](../../docs/transcripts.md).

- `Transcriber` trait (mono 16 kHz in, word-timed `filmcraft_project::Transcript` out) and
  `FixedTranscriber` for tests and agents.
- `models`: Whisper model catalogue (pinned revisions, SHA-256, sizes, licences) and, with feature
  `download`, the verified downloader (ureq + rustls + RustCrypto). Weights are never bundled.
- `whisper` (feature `whisper`): Whisper inference on candle (CPU, pure Rust).
- `mel`, `vad`, `diarize`: log-mel front end, voice activity (Silero, `silero`, else energy) and
  word-bound tightening, speaker labels (`speakers`: ECAPA embeddings, `ecapa` and `fbank`, feature
  `whisper`; MFCC clustering as the fallback).
- `understand`: segments, pauses, fillers (English and Malayalam), hesitations and retakes of a
  talking clip (`media.understandSpeech`).
- `keep`: keep or silence chosen speakers from who speaks when, with where two talk at once
  (`audio.keepSpeakers`, `audio.removeSpeakers`; "Keeping speakers" below), and the kept voice
  separated through those stretches ("Keeping speakers through overlaps").
- `separate`, `sepformer` (feature `separation`): two voices talking at once pulled apart —
  SepFormer on candle, windows for long audio, the full-band voices from its 8 kHz ones
  (`audio.separateVoices`; "Separating overlapping speech" below). Limits: the model hears 8 kHz
  and was trained on clean read speech (Libri2Mix), so it does best on two distinct voices in a
  quiet room; take a room's echo out first (WPE, `dereverb: true`); near-identical voices barely
  come apart, and which file holds whom is the model's choice, not a speaker label.

The features are off by default and are never enabled for wasm (`cargo xtask wasm` checks the
crate without them).

- `Transcriber::hear`: the words of a clip as plain text in one language, no word times — what
  the strict check of narration asks. Whisper decodes each 30 s window greedily without
  timestamps (`<|notimestamps|>`, the model's suppress tokens, the repetition guard), as models
  fine-tuned without timestamps read best; `Whisper::hear_tokens` gives the tokens.
- `Whisper::load_on(dir, id, gpu)`: on the GPU (Metal on macOS; `FILMCRAFT_SPEECH_CPU` keeps the
  CPU). `load_gpu_first` is what transcription uses: the GPU with the CPU as the fallback (a model
  the GPU cannot load is loaded on the CPU; a transcription that fails or panics there runs again
  on the CPU, which keeps the model). Whisper-base on an M3 Max: 58 s of narration in 4.4 s on the
  GPU against 40.5 s on the CPU (load average about 20), the same words and word times
  ([docs/gpu.md](../../docs/gpu.md)). A PyTorch checkpoint (`pytorch_model.bin`) is read with candle's restricted pickle
  reader when there is no `model.safetensors` (measurement only: the catalogue pins safetensors).
- Large-v3's 128 mel bands go through the same front end (the filterbank is computed for any
  band count); checked against Hugging Face transformers: the same text on two clips.

## Malayalam: the recogniser that judges narration (measured 2026-10-20)

The strict check of Malayalam narration (`crates/tts/README.md`) needs a recogniser that writes
Malayalam in Malayalam script, English loanwords and spoken numbers included ("ഫൈവ് പോയിന്റ്
ത്രീ", "ട്വന്റി ട്വന്റി വൺ"), and hears a garbled syllable as garble. Whisper-base, the app's
default, writes Malayalam in Tamil script or translates it. Candidates that run as Whisper in this
crate, openly licensed (no NC/ND), measured with `crates/tts/examples/ml_lab.rs` on an M3 Max GPU
(character error rate after the check's normalisation, `filmcraft_tts::heard`):

- **the reference clip**: the author's 9.3 s Malayalam reference, the author's own words typed by hand
  (code-mixed: "ഫൈവ് പോയിന്റ് ത്രീ ഫ്ലാഷ്, … ഫ്ലാഷ് ബേസിക്കലി ഒരു ലോവർ മോഡൽ ആണ്");
- **FLEURS**: the first 30 utterances of FLEURS' Malayalam test split (Google, CC BY 4.0;
  read Wikipedia sentences, never committed);
- **IndicF5 readings**: 40 readings of ten narration lines by the author's cloned voice (20 with
  the old reference words, garbled starts and all; 20 after the fix), scored against the
  script.

| Candidate (licence, size) | FLEURS CER | Reference clip CER | Readings, intact words: CER, passing | Readings, old words: first starts flagged (12 leaked a word) |
|---|---|---|---|---|
| **`whisper-medium-ml`**: Thennal D K's Whisper medium fine-tune (Apache-2.0, 3.06 GB) | 0.046 | **0.136** | **0.086, 19 of 20** | 10 |
| Whisper large-v3-turbo fine-tuned on IndicVoices (BettySara, Apache-2.0, 3.2 GB) | 0.059 | 0.192 | 0.108, 19 of 20 | 13¹ |
| IndicWhisper Malayalam (AI4Bharat Vistaar, MIT, 1.5 GB) | **0.025** | 0.512 (spoken numbers as digits) | 0.145, 13 of 20 | 15¹ |
| Whisper small fine-tune (VRCLC, Apache-2.0, 0.97 GB) | 0.083 | 0.520 | 0.160, 13 of 20 | 18¹ |
| Whisper large-v3 LoRA on FLEURS (rontroy, Apache-2.0, 3.1 GB) | 0.096 | 0.480 (numbers as digits, repeats) | | |
| Whisper large-v3-turbo (OpenAI, MIT, 1.6 GB) | 0.918 (Devanagari and Tamil script) | 0.968 | | |
| Whisper large-v3 (OpenAI, MIT, 3.1 GB) | 1.075 (translates into English) | 1.000 | | |
| Whisper base, the app's default (OpenAI, MIT) | (Tamil script) | 1.000 ("5.3, 5.3, basically a lower model") | | |

¹ More flagged than leaked: the recogniser's own errors on clean starts count too (a false
retake each). *Passing*: the strict check's default policy.
The FLEURS numbers are characters weighted; the fine-tunes trained on FLEURS' train split (not
its test). Lines with a dash were not run on the readings (the clip numbers rule them out). The
oracle runs below found the large-v3 port right: transformers writes the same mixed scripts.

**Chosen: `whisper-medium-ml`** — Thennal D K's fine-tune of Whisper medium (Apache-2.0; trained
on Common Voice, FLEURS, IMaSC, MSC, ULCA and Indic TTS). It is the only candidate that hears
the code-mixed reference clip (IndicWhisper, best on FLEURS, writes spoken English numbers as
digits and loses the loanwords; large-v3 and large-v3-turbo answer in Devanagari or Tamil
script). The catalogue pins the safetensors conversion Hugging Face's bot made of the release
(pull request 2, commit `c65085c5`, SHA-256 `72042c80…`, 3 055 544 304 bytes) and Whisper
medium's own `tokenizer.json` (the fine-tune ships the same vocabulary without it, checked equal
id for id). On the GPU it hears about 30 tokens a second (Malayalam takes about two tokens a
character: a 9 s clip is 273 tokens, about 9 s).

**Checked against the reference.** `tools/whisper_oracle.py` (Hugging Face transformers 4.46 on
the CPU, a venv under the lane's target directory, never shipped) decodes the same way;
`malayalam_hearing_matches_the_reference_oracle` (ignored; `WHISPER_ORACLE`) compares: the
reference clip and five FLEURS clips, 1 577 tokens, identical token for token on the CPU.

## Voice activity: Silero VAD (2026-10-22)

`silero::Silero` runs Silero VAD v5's 16 kHz network in plain Rust (no model framework: it is
1.2 MB and 0.7 M multiply-adds per 32 ms) from the authors' own `silero_vad_16k.safetensors`
(MIT, `models::SILERO_VAD`, pinned to commit `fb7d7c7f`). Checked against the authors' recipe
for those weights (`tinygrad_model.py`) written with PyTorch's layers
(`tools/speech_oracle.py silero`, `tests/speech_models.rs`): Silero's own 60 s test clip, 1 875
chunks, largest difference 1.6e-6, the same speech decision on every chunk; 0.24 s for the minute
on one M3 Max core. (Their ONNX export is a slightly different graph: it agrees on 99.3 % of the
decisions.) `vad::speech_segments` uses it when downloaded, else the energy detector.

## Speaker labels: ECAPA-TDNN (2026-10-22)

`ecapa::Ecapa` is SpeechBrain's ECAPA-TDNN (VoxCeleb, Apache-2.0, `models::ECAPA_MODEL`) on
candle, its Fbank front end in `fbank`. Against SpeechBrain's own classes on two clips (Silero's
test clip, SpeechBrain's example): the same frame counts, Fbank within 1e-2 dB, embeddings at
cosine 1.000000 on the CPU and on Metal; a batch embeds each clip as alone.

`speakers` labels turns: 3 s windows every 1.5 s over the voice activity segments,
average-linkage clustering on cosine similarity with an automatic count (merge while the closest
clusters are more alike than 0.33; under 4 % of the speech folds into its nearest; one pass to the
nearest centre), majority-vote smoothing over 0.75 s, turns under 0.6 s join a neighbour.
Measured with `examples/diarize_lab.rs` on mixes dealt from known speakers (Kokoro voices made by
`tts.preview`, and the owner's own 27 s voice sample), 0.25–0.9 s between turns, diarization error
rate with no collar (0.25 s collar in brackets):

| Mix | Length | ECAPA (default) | MFCC fallback |
|---|---|---|---|
| A: owner + Kokoro michael | 78 s, 19 turns | 2 speakers, **2.4 %** (1.6 %) | 2 speakers, 2.9 % |
| B: michael + fenrir + bella | 135 s, 37 turns | 3 speakers, **2.2 %** (1.6 %) | 2 speakers, 34.9 % |
| C: owner + puck + sarah | 112 s, 27 turns | 3 speakers, **3.0 %** (2.4 %) | 3 speakers, 3.2 % |
| D: michael + fenrir + puck (three male Kokoro voices) | 130 s, 34 turns | 2 speakers, 32.2 % | 1 speaker, 65.2 % |
| E: michael alone | 49 s | 1 speaker, 2.2 % | 1, 2.7 % |
| F: the owner alone | 30 s | 1 speaker, 6.5 % | 1, 6.2 % |

What remains on A–C, E and F is where speech starts and stops (Silero against the turns' edges),
not confusion. The threshold was swept from 0.25 to 0.6 with 1.5, 3 and 4.5 s windows: the owner's
real recording is the least alike to itself (1.5 s windows: median cosine 0.41) and splits into
several speakers above 0.35, while two of Kokoro's male voices are as alike as 0.73 and merge
below 0.5; 0.33 on 3 s windows splits no real speaker and separates every voice but those two.
Different voices (the owner against Kokoro's, and Kokoro voices of the other sex) measure
0.06–0.13 median, 0.38 at most.

## Keeping speakers (2026-12-05)

`keep` keeps or silences chosen speakers of a recording from who speaks when, with no separation
model — what `audio.keepSpeakers` / `audio.removeSpeakers` write into clips as a Keep Speakers
effect's level:

- **Who speaks when**: the transcript's labelled words (`turns_from_words`, words of one speaker
  under 0.6 s apart joined) when the media has them, else `speakers::turns` over the speech
  (Silero when downloaded) with ECAPA-TDNN, or without it `MfccEmbedder`: the mean and spread of
  MFCC 1–19 over a window's voiced frames, mean-centred over the recording
  (`speakers::Params::center`) so the clustering compares speakers, not the microphone.
- **Where two talk at once** (`overlaps`): 1 s windows every 0.25 s inside the turns, embedded;
  each speaker's centre is the mean of the windows wholly inside its turns; a window close to two
  centres (the second at least 0.35 similar, within 0.2 of the first) marks its middle half;
  marks closer than a step join, stretches under 0.3 s are dropped.
- **What to silence** (`plan`): the other speakers' turns, less the kept speakers' turns, less the
  overlaps unless they are to go too; gaps under 0.15 s closed, stretches under 0.2 s left.
- **Gain** (`gain_keyframes`): 0 dB, down to the depth over the first `fade` of each stretch, up
  over its last, so the kept speech either side is never lowered.

**Measured** (`examples/speakers_lab.rs`, ECAPA on the GPU): two Kokoro voices reading
different texts, cut into utterances at their pauses and dealt into alternating turns 0.2–0.6 s
apart, 16 kHz; then the same with 30 % of the turn changes overlapping the previous turn by
0.5–1.5 s. Keeping one voice (depth −60 dB, 40 ms fades): SI-SDR of the result against the kept
voice alone, and how much of each voice is left (energy):

| Mix | Labels | Labelling error | Keep | SI-SDR | Kept voice | Other voice |
|---|---|---|---|---|---|---|
| heart + michael, no overlap (78 s) | ECAPA or cepstral | 0.0 % | A | 2.0 → **61.4 dB** | **±0.00 dB** | **−59.4 dB** |
| | | | B | −2.0 → 57.8 dB | ±0.00 dB | −59.8 dB |
| heart + michael, 30 % of changes overlap (65 s, 7.2 s of both) | the true turns: the best silencing by turns can do | — | A | 2.0 → 7.1 dB | ±0.00 dB | −5.1 dB |
| | ECAPA | 7.5 % | A (the main one) | 2.0 → 5.4 dB | −0.22 dB | −4.7 dB |
| | | | B | −2.0 → 1.8 dB | −1.39 dB | −10.2 dB |
| | cepstral | 11.7 % | A | 2.0 → 2.8 dB | −1.25 dB | −7.6 dB |
| heart + sarah (two female voices), 30 % overlap (62 s, 7.6 s of both) | the true turns | — | A | −1.2 → 4.0 dB | ±0.00 dB | −5.2 dB |
| | ECAPA | 47.6 % (one speaker found) | — | nothing silenced | | |
| | cepstral | 8.2 % | A | −1.2 → 1.8 dB | −0.85 dB | −6.4 dB |

With turns that do not overlap, the kept voice is untouched and the other one goes by the full
depth. Where they overlap, silencing by turns leaves the other voice in every overlapped stretch
(about 5 dB is all that can come out at this much overlap, with perfect labels), and the labels
themselves slip around the overlaps; ECAPA came within 1.7 dB of the true turns. Two voices
talking over each other are as far as this method goes: a separation model is the next step
(below). The overlap finder (1 s windows; second speaker ≥ 0.25, within 0.25 of the first) found
4 stretches, 2.0 s, on the heart + michael mix: 60 % of what it marked was overlapped, but that
was 17 % of the overlapped speech (stricter settings found nothing, the cepstral features
nothing at all): an embedding of two voices stays close to the louder one, so the report lists
some overlaps, not all. ECAPA merged the two female voices once they overlapped (its 0.33
threshold), where the cepstral stand-in kept them apart.

### Separating overlapping speech: the models (research, 2026-12-05; nothing downloaded)

Overlapped stretches can only be pulled apart by a separation network. The survey looked for
code *and* weights under permissive licences, and at the training data, because the data's terms
bind whoever trained the weights whatever the card's tag says: WHAM! noise is CC BY-NC 4.0 and
WSJ0 (wsj0-2mix) an LDC corpus for research only, so weights trained on either are not safe to
ship in a monetised user's app (Asteroid's own cards mark them "research only"); LibriSpeech and
AMI are CC BY 4.0.

| Model | Code / weights | Trained on (licence) | Size | Rate | Reported | Port to candle | Verdict |
|---|---|---|---|---|---|---|---|
| SepFormer, `speechbrain/sepformer-libri2mix` | Apache-2.0 / Apache-2.0 | Libri2Mix clean, no WHAM! noise (CC BY 4.0) | ~26 M parameters, 113 MB | 8 kHz | 20.6 dB SI-SNRi, Libri2Mix | low–medium: conv encoder, 2 × (8 + 8) transformer layers, transposed-conv decoder | **ok** |
| SepFormer `wsj02mix` / `whamr` / `whamr16k` | Apache-2.0 / Apache-2.0 | WSJ0 (LDC) + WHAM! (NC) | same | 8 / 16 kHz | 22.4 WSJ0-2mix; 13.7 WHAMR! | same | no (data) |
| MossFormer2_SS_16K (ClearerVoice) | Apache-2.0 / Apache-2.0 | "open-sourced and private data", unnamed | 55.7 M, 670 MB | 16 kHz | 22.0 WSJ0-2mix, 16.7 Libri2Mix, 17.4 WHAM! | medium–high: gated attention, FSMN | risky: data unknown |
| Conv-TasNet, `JorisCos/ConvTasNet_Libri2Mix_sepclean_16k` (Asteroid) | MIT / CC BY-SA | Libri2Mix clean (CC BY 4.0) | ~5 M, 20 MB | 16 kHz | 15.2 dB SI-SDRi, Libri2Mix | low: convolutions | ok (share-alike) |
| Asteroid `sepnoisy` / DPRNN on WHAM! | MIT / CC BY-SA | WHAM! (NC) / WSJ0 | ~20 MB | 16 / 8 kHz | 12.6 / 19.3 | low | no ("research only") |
| TIGER, `JusperLee/TIGER-speech` | MIT or Apache / Apache-2.0 | EchoSet: LibriSpeech + WHAM! + Matterport3D rooms | 0.8 M | 16 kHz | 13.7 EchoSet, 18.0 noisy Libri2Mix | medium | no (data) |
| pyannote `separation-ami-1.0` (PixIT) | MIT / MIT (gated) | AMI meetings (CC BY 4.0) on WavLM-large (GigaSpeech in pretraining: non-commercial terms) | 1.28 GB | 16 kHz | AMI WER 38.3 → 31.7 % | high: WavLM-large + BiLSTM | grey (WavLM's data) |
| SPMamba, TF-Locoformer, SepReformer, TF-GridNet | Apache / MIT | WSJ0-2mix, WHAM!, WHAMR! | — | 8 kHz | 22–24 WSJ0-2mix | medium–high (Mamba, BLSTM) | no (weights) |

**Recommendation: SepFormer on Libri2Mix** (<https://huggingface.co/speechbrain/sepformer-libri2mix>;
`masknet.ckpt` 113 MB, `encoder.ckpt` and `decoder.ckpt` 17 kB each, `hyperparams.yaml`;
Apache-2.0). It is the only
strong model whose code, weights and data are all clean, and a plain transformer stack candle
already has. Its limits: 8 kHz (use its separated low band as masks for the 48 kHz sound rather
than its output), and clean, echo-free training mixtures — WPE first, and expect less in loud rooms.
Later, the same architecture retrained at 16 kHz on open noise and rooms would give the WHAMR!
models' robustness without their data. Runner-up: Conv-TasNet 16 kHz (20 MB, CC BY-SA, ~5 dB
lower). The download waits for the user's OK. (Done: ported below; the pickles are read in place
with candle's restricted reader after every tensor is checked, as ECAPA's are, not converted.)

### Separating overlapping speech: the port, measured (2026-12-05)

`sepformer::SepFormer` (feature `separation`) is the network on candle, Metal first;
`separate` holds what is built around it (windows, the voices' order, full band, SI-SNR). The
release is pinned at commit `eb43c5bf` (`models::SEPFORMER_MODEL`, 113 MB). `hyperparams.yaml`
must describe exactly the network the code runs (encoder of 256 filters, 16 long every 8; chunks
of 250 at half overlap; 2 × (8 intra + 8 inter) pre-norm layers of 8 heads, feed-forward 1024,
positions added; group norm `ln`; no linear layer after the transformers; a skip around intra;
transposed-convolution decoder without bias) and the three checkpoints' 417 tensors must match
the expected names and shapes before a byte of them is read; the sinusoidal position tables are
checked against their formula.

**No reference run** (Python and torch were not part of the approval), so the port was proved by
separation itself: two-voice mixtures at 8 kHz built from six Kokoro voices reading different
texts (`examples/separation_lab.rs`; the voices made by the TTS crate's `narrate` example,
24 kHz, brought to 8 kHz), scored by SI-SNR improvement over the mixture in the best pairing of
outputs and voices. The paper reports 20.6 dB on Libri2Mix; a broken port gives about 0 dB.

| Pairs, 6 s each, one window | Second voice level | Mean SI-SNRi | Median | Worst |
|---|---|---|---|---|
| a quarter of them overlapping | equal | 16.8 dB | 22.7 dB | −5.2 dB |
| | −5 dB | 20.6 dB | 24.4 dB | −7.0 dB |
| half overlapping | equal | 15.0 dB | 20.7 dB | −3.2 dB |
| | −5 dB | 16.7 dB | 21.0 dB | −6.3 dB |
| wholly overlapping | equal | 11.6 dB | 17.3 dB | −3.9 dB |
| | −5 dB | 16.2 dB | 18.5 dB | −4.8 dB |

By pair (all 18 mixtures of each): heart + michael (a woman and a man) **23.9 dB**, sarah + puck
**24.6 dB**, michael + fenrir (two men) **20.6 dB**, puck + fenrir 15.6 dB, sarah + bella (two
women) 10.9 dB, bella + heart **1.4 dB**. The distinct pairs land on the paper's figure; what fails
is two of Kokoro's American female voices, which are close to the same voice (the same model with
nearby style vectors; ECAPA merged heart and sarah too, "Keeping speakers"). Two synthetic
pulse-train voices (the crate's test voices) come apart by 19–24 dB
(`the_real_model_separates_when_present`), and the CPU and Metal outputs agree within 10⁻³ of
the peak.

**Long audio** (60 s conversations: turns of 2–5 s, every other change overlapping the turn
before by 1–2 s; SI-SNRi over the whole minute, so a window whose voices come out in the other
order costs it):

| Window / overlap | heart + michael | sarah + puck | michael + fenrir | puck + fenrir | sarah + bella | bella + heart |
|---|---|---|---|---|---|---|
| 4 s / 1 s | 4.7 | 8.7 | 2.5 | −1.6 | 1.9 | −1.6 |
| 8 s / 2 s | 22.9 | 24.7 | 21.7 | 21.9 | −0.5 | −2.1 |
| **16 s / 4 s** (default) | 22.5 | 24.8 | 21.8 | 20.0 | 4.8 | −1.1 |
| 16 s / 8 s | 22.5 | 24.7 | 21.8 | 22.1 | 4.8 | −1.7 |
| 30 s / 6 s | 23.0 | 24.7 | 20.7 | 16.6 | 3.8 | −1.0 |

Two things made this work. The network was trained on a scale-invariant loss, so each window's
voices come out at any level and either sign (about 30 dB louder than the input here, and a
window's voice could be the previous window's upside down): each window's pair is
fitted to the mixture by least squares first (`separate::fit_to_mixture`), then ordered by
correlation over the overlap. And short windows fail even though each separates well on its
own (20–50 dB): a 4 s window often holds one voice alone, which the network may split between
its outputs or put in either, and one wrong pairing flips everything after it. 16 s windows every
12 s are the default.

**Speed and memory** (120 s of heart + michael taking turns, silence once their recordings run
out, which costs the network the same; default windows; M3 Max, the machine's load average about
12 from other work): Metal **21.6 s, real-time factor 0.18** (peak memory footprint
2.9 GB), CPU 127 s, real-time factor 1.06 (2.0 GB resident). About 1.7 TFLOP per 16 s window
(32 transformer layers over 32 500 chunk frames): the Metal path reaches under 1 TFLOP/s, so
there is room (half precision, fewer copies around the attention).

**Full band** (`separate::full_band`): mixtures at Kokoro's own 24 kHz, separated at 8 kHz,
then given the band above 4 kHz three ways; SI-SNR against the 24 kHz voices, means over all six
pairs at half and whole overlap (in brackets: the four pairs without bella):

| Method | SI-SNR | above 4 kHz alone |
|---|---|---|
| upsampled: the 8 kHz voices brought to 24 kHz | 7.6 dB (11.3) | −19.4 dB (−17.1: nothing there) |
| masks: every bin of the mixture shared by the voices' power below 3.8 kHz, each frame's 2–3.8 kHz share above | 8.4 dB (12.5) | 4.2 dB (6.5) |
| **hybrid**: the network's own voices below 3.8 kHz, the masked mixture above | **10.8 dB (15.8)** | 4.0 dB (6.3) |

The network's own low band beats masking the mixture there (it is not limited to sharing each
bin), and the masked high band gives back what upsampling cannot (Kokoro's voices carry a lot
above 4 kHz, which caps the upsampled voices at 10–15 dB). Hybrid is the default of
`audio.separateVoices`; masks is the choice when the two files must add up to the sound.

### Keeping speakers through overlaps (2026-12-05)

With SepFormer installed, keeping speakers no longer has to keep or lose both voices where two
talk at once:

- **Where** (`keep::overlaps_by_separation`): the network separates the whole recording (default
  windows) and the 20 ms frames where the quieter of its two voices comes within 15 dB of the
  louder, above the speech floor, are taken as both talking (gaps under 0.2 s closed, stretches
  under 0.3 s dropped). It finds nearly all of the overlapped speech where the embedding finder
  (`keep::overlaps`) finds a quarter or less; what it marks besides is mostly one voice leaking into
  the other output, which costs little (below).
- **Who** (`keep::separate_overlaps`): each overlap, with 2 s either side (6 s at least), is
  separated again on its own; each of the two voices is embedded (ECAPA, else the cepstral
  stand-in) over the overlap and compared with the kept speakers' and the others' centres (up to
  12 windows of 1.5 s from their longest turns, outside the overlaps), all band-limited to the
  network's 4 kHz so the comparison is fair; the voice more like the kept speakers than the other
  voice is (by at least `keep::MIN_MARGIN`, 0.1) is kept.
- **The sound** (`keep::kept_signal`): the gain keyframes as before, and over each overlap the
  kept voice in place of the mixture (made full band by the hybrid method, under the same gain),
  crossfaded over the fade inside the overlap's edges.

`audio.keepSpeakers` / `audio.removeSpeakers` with `path` and `out` do this by default
(`overlaps: "separate"`; the overlaps of both finders together; `overlapMethod` and `separated`
in the result say what happened); without the model, or with `overlaps: "keep"`, both voices
stay as before. **Clips are unchanged**: a clip plays its own sound through the Keep Speakers
effect's gain, and playing a separated voice in its overlaps needs a copy of the sound mixed in at
the source, as Remove Room Echo does; that is the next step.

**Measured** with `examples/speakers_lab.rs` (features `whisper,separation`) on the mixes of
"Keeping speakers": two Kokoro voices reading different texts, cut at their pauses into
alternating turns, 30 % of the changes overlapping by 0.5–1.5 s. SI-SDR of the result against the
kept voice alone; "found" overlaps are what each finder reports, "true" the frames where both
voices are active:

| Mix (both at once) | Labels | Keep | Turns only | + embedding finder's overlaps separated | + the network's overlaps | + true overlaps |
|---|---|---|---|---|---|---|
| heart + michael, 69 s (6.3 s) | ECAPA (7.6 % error) | main | 1.9 → 6.2 dB | 6.7 dB (11 % found) | **8.4 dB** (95 % found, 65 % precise) | 10.5 dB |
| | | B | −1.9 → 3.9 dB | 4.2 dB | 5.0 dB | 8.2 dB |
| | cepstral (5.6 %) | main (B) | −1.9 → 3.3 dB | 3.3 dB (none found) | **6.2 dB** | 7.0 dB |
| | the true turns | A | 1.9 → 8.2 dB | | | **16.9 dB** |
| | | B | −1.9 → 5.1 dB | | | **12.7 dB** |
| sarah + puck, 62 s (3.1 s) | ECAPA (4.1 %) | main | 1.9 → 7.7 dB | 8.3 dB (24 % found) | **12.0 dB** (98 % found, 46 % precise) | 17.9 dB |
| | cepstral (4.1 %) | main | 1.9 → 7.0 dB | 7.0 dB (none found) | **12.6 dB** | 17.9 dB |
| | the true turns | A | −1.9 → 5.3 dB | | | **16.1 dB** |
| | | B | 1.9 → 11.9 dB | | | **25.3 dB** |

With the true turns, separating the overlaps adds 8–13 dB: the other voice is gone from them, not
just left at its level. With the labels as found, the network's overlap finder adds 1–6 dB over
turns alone, a quarter to three quarters (about half) of what the true overlaps give; the rest is
lost to the labels slipping around the overlaps and to its false marks, where a voice alone is
split and put back. The choice of voice was clear in every true overlap (margins 0.43–2.6); in
the network's extra marks it was sometimes close to a guess (0.0–0.15), and below 0.1 the
stretch is left as it is. The separation pass costs a real-time factor of about 0.18 on Metal on
top of the analysis. Two near-identical voices (the female pairs of the port's measurements)
separate poorly, and ECAPA merged heart and sarah into one speaker ("Keeping speakers"), so then
nothing is kept or separated.

## Whisper large-v3-turbo (2026-10-22)

`whisper-large-v3-turbo` loads in the same code: 32 encoder layers, 4 decoder layers, 128 mel
bands, 51 866 tokens (its own `tokenizer.json`), and the alignment heads of its
`generation_config.json` give the word times. It is the English option of
`media.understandSpeech` and the recogniser of the English narration check.

## Malayalam narration: a second opinion and a voice gate (2026-10-22)

The strict check now asks IndicWhisper (`indicwhisper-ml`, MIT) when Whisper medium ml rejects a
reading, and with `agreement: both` (the default) a line is read again only when both disagree with
the script. IndicWhisper writes spoken numbers as digits, so they are spelled the way the script
spells them before comparing. The voice gate embeds each reading with ECAPA and compares it with
the cloned voice's own sample. Re-checked on the 82 checked readings (83 lines) of the owner's
narration cache (`engine/examples/narration_recheck.rs`, on a copy of the cache):

| | Lines flagged |
|---|---|
| Whisper medium ml (the cache's verdict) | 1 |
| IndicWhisper, digits as written | 27 (spoken numbers written as digits) |
| IndicWhisper, digits spelled as the script | 13 |
| both (what `agreement: both` reads again) | **1** |
| either | 13 |
| voice gate at 0.30 (similarity min 0.37, median 0.58, max 0.65) | **0** |

The second opinion costs nothing on a line the first passes (it is asked only after a rejection).
Different voices measure 0.06–0.13 median against each other (above), so a reading that came
out in someone else's voice falls under the gate's 0.30 while every reading of the owner's clone
stays above it.

## English narration: the strict check (2026-10-22)

English cloned narration (VoxCPM) is heard back by Whisper large-v3-turbo (small when turbo is
not downloaded) and read again with the next seed until clear, as Malayalam is. What was heard
goes through the same text normaliser as the script (a recogniser writes "2023" and "80 %"; the
voice read "twenty twenty-three" and "eighty percent"). Ten lines of the owner's clone: all clear
on the first reading, CER 0–0.09 (the recogniser's own slips such as "busk" for "box"); voice
similarity 0.64–0.77. Before the heard text went through the script's normaliser, "2023" against
"twenty twenty-three" alone cost 0.13 and one line was read again. `heard::Policy::english()`:
CER at most 0.15, sentence starts at most 0.5, three readings: it catches garbled, truncated and
wrong-voice readings; a slip of one or two words ("an robot … working", CER 0.04) passes, as the
recogniser's own slips do.

## Understanding raw talking clips (2026-10-22)

`media.understandSpeech` transcribes **speech only, chunk by chunk** (`Transcriber::
transcribe_chunks`, `vad::chunks`): voice activity segments joined into chunks of at most 12 s
for Malayalam (the decoder holds about 12 s of it: two tokens a character) and 28 s for English,
each decoded without timestamps as `hear` does and its words timed by cross-attention alignment.
The first live run used 30 s timestamp windows instead: the Malayalam fine-tune, trained without
timestamps, wrote a few words a window (one "word" lasted 22 s); chunked, the same clips gave
456 and 633 words at a mean confidence of 0.95.

Live, the owner's two Malayalam talks (IMG_3337, 242 s; IMG_3338, 319 s; a phone filming a laptop
screen while they talk), `filmcraft-cli rough-cut … --language ml` on the M3 Max with the GPU shared
with other jobs: 13.7 min for both; one speaker each (ECAPA); shot hint `voice` (speech, no face:
right); fillers 13 and 17 (ആ, എന്ന് പറഞ്ഞാൽ and hesitations); no retakes (none was said); the rough
cut keeps 541.4 of 561.4 s (23 pauses and 3 fillers cut, 28 pieces, every cut between words).

An English clip with known retakes (Kokoro, 34.5 s: a false start, a line said twice, a 2.5 s
pause), large-v3-turbo: both retakes found and the complete takes kept; the cut is 16.7 s and
heard back word for word ("…goes up to five times. The screen is really bright, even outside in
the sun. …"), the last words the recogniser had missed in the clip ("thanks for watching") kept
because voice activity runs on from the last word.

## References

Implemented from the published description of the model: A. Radford et al., "Robust Speech
Recognition via Large-Scale Weak Supervision" (OpenAI, 2022), the model cards and configuration
files published with the weights (`config.json`, `generation_config.json`, `tokenizer.json`), and
the candle tensor library's public API. Weights: OpenAI Whisper, MIT licence.
