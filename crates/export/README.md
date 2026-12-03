# filmcraft-export

Native Rust sequence rendering, encoding and muxing. Formats, parameters and
presets are described in [architecture](../../docs/architecture.md) and
[agents](../../docs/agents.md). AutoCut's render overlap, decode-ahead pipeline,
GPU compositing and explicit `maxThreads` cap remain available.

## Upstream ports, AV17

- MP4 video exports use the existing muxer's fast-start finalization: metadata
  precedes media data, with sample offsets updated using a bounded copy buffer.
  MOV and audio-only exports retain their existing layout. Disk MP4 output needs
  read/write access, including a caller-supplied `output_file`; I/O failures are
  returned as export errors. Memory sinks remain supported.
- A failed encoder factory lets later factories try the request. If none can
  encode it, the first useful error is returned.
- A nested explicit `settings.bitrateKbps` overrides an adaptive preset unless
  `adaptiveBitrate` is also supplied. Unknown settings still fail clearly.
- TikTok, Instagram Reels and YouTube Shorts presets use 1080×1920, scale to
  fill, AAC at 48 kHz, −14 LUFS and a −1 dBTP ceiling. AutoCut retains automatic
  hardware encoding for these web delivery presets and keeps the existing
  Social Vertical preset.

Regression coverage includes MP4 box order, decoded video/audio for disk,
reserved-file and memory outputs, I/O errors, encoder fallback and preset
settings. See [the integration record](../../plan/upstream-sync-2026-11-08.md)
for validation results and deliberately deferred changes.

## Chapters, AV160

The exported sequence's chapter markers become the chapters of an MP4, MOV or M4A file
(`chapters_out`): a QuickTime chapter track and a Nero `chpl` list, which QuickTime Player, Apple
devices, VLC and ffprobe list. Marker names are the titles; an In/Out range counts the chapters
from its start, and the chapter still running there begins the list. A sequence without chapter
markers is exported as before. MXF and ADTS `.aac` files carry no chapters.

## AV1 brand, AV163

An AV1 MP4 export lists `av01` among the `ftyp` compatible brands, as AV1-ISOBMFF §2.1 asks of a
conformant file (`job::compatible_brands`). Other codecs, and MOV files, keep the muxer's list.

## Loudness Normalization mixes the range once, AV190

With Export ▸ Effects ▸ Loudness Normalization on, the measuring pass, up to four limiter
refinement passes and the export each mixed the whole range. The first pass now streams the folded
mix to a temporary file (`mix_store`: interleaved little-endian `f32`, created owner-only on Unix,
removed after delivery or a cancel) and every later pass reads it back. If the file cannot be
created, written or read, that mix is done live (after a failed read every later mix is, so the
export's `MixStream` continues its own state). The exported files are bit-identical
(`settings_tests::loudness_mix_store_leaves_exported_files_bit_identical` hashes WAV, FLAC, AAC,
MP3 and H.264 + AAC exports with and without the store). `examples/bench_loudness.rs` times WAV,
AAC and H.264 exports with loudness on and off and prints a hash of each file.
