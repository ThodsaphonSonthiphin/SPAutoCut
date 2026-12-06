# DJI `.OSV` clips enter the pipeline as full-sphere equirect MP4s made by an external open-source stitcher

```mermaid
flowchart TD
    Q{"How do the DJI Osmo 360's .OSV clips<br/>get into the pipeline?"} -->|chosen| B["Our Python script runs an open-source stitcher on every .OSV:<br/>rOsmo360 'render' first, osv360 'convert' as the fallback.<br/>Output: the whole sphere as an equirect MP4 with 360 metadata.<br/>AutoCut's director reframes it"]
    Q -->|rejected| A["Export each clip by hand from DJI Studio:<br/>10-30 min of manual work a day, the owner wants to drop files and leave;<br/>kept only as an emergency fallback"]
    Q -->|rejected| C["A native Rust .OSV reader in SPAutoCut:<br/>a djmd reader, a lens model past MAX_POLY = 8 and a clean-room rewrite<br/>for upstream; far more work than the destination needs"]
    Q -->|rejected| D["ffmpeg v360 on the two fisheye tracks:<br/>ignores the lens calibration, so the seams do not line up"]
    Q -->|rejected| E["A stitcher that also picks the view<br/>(rosmo360 export --view, a DJI Studio reframed export):<br/>the angle would be fixed before AutoCut sees the shot"]
```

**Status:** accepted 2026-12-06 by the owner, on decision ticket `dji-360-approach` (map ai-vlog-pipeline, issue #3). The stitcher is still unproven on this Mac. A trial ticket (`osv-converter-trial`) tests it on real clips before the pipeline relies on it. **Amended by ADR `spautocut-0005`:** the trial chose rOsmo360 as the default and osv360 on request. It also replaced the rule below against `--reframe`: `rosmo360 export --reframe` with one full-sphere equirect keyframe is how the default stitches.

**The owner's requirement.** The owner drops one day's files into a folder and goes off to do other things. There is no reframing by hand and no export step in DJI Studio.

**Why this works.** AutoCut already reframes 360° footage on its own when it gets an equirect file with 360° metadata (autocut-code-study, issue #4). The director (`crates/autocut/src/director.rs:1-18`) works in three steps:
1. It finds where things happen around the sphere (`media.salience360`).
2. It picks a camera move for each 360° shot: a tiny-planet opener, an orbit, a whip pan, a reveal, a follow (`clip.follow360`) or a hyperlapse.
3. It applies the move as keyframes of a virtual camera (`clip.reframe360`, effect `vr_reframe`: yaw, pitch, roll, fov, distance; `crates/engine/src/vr360.rs:5`).

The keyframes stay editable, so the owner can still retouch a single shot in the FilmCraft app. That is optional. The only missing piece is turning `.OSV` into that equirect MP4.

**The stitchers** (checked on GitHub on 2026-12-06):

| Stitcher | Licence | Release | Mac status | Command we use |
|---|---|---|---|---|
| rOsmo360 (`ravelund/rOsmo360`) | Apache-2.0 | v0.8.5, 2026-11-29 | Tested on an Apple Silicon Mac (M4 Pro, macOS 27). Built from source with `sh packaging/macos/build.sh`. | `rosmo360 render clip.OSV -o out.mp4` |
| osv360 (`toccifrancesco/osv-slayer`) | MIT | v0.1.1 | An arm64 `.dmg` exists, marked "experimental: not yet tested on real hardware". Needs ffmpeg. | `osv360 convert *.OSV --output-dir out` |

What each stitcher does:
- **rOsmo360** reads DJI's per-clip calibration and the 1 kHz gyro, and writes 360° metadata on equirect output. `rosmo360 info` prints the recording time.
- **osv360** stitches at 8K, uses about 6 GB of disk per 2-minute clip, and writes Spherical Video V1 and V2 metadata.

**Rules for the script:**
- **Ask for the whole sphere.** Use `rosmo360 render` or `osv360 convert`, never `rosmo360 export --view` or `--reframe`. The view is chosen in AutoCut, in one place.
- **Take the facts from the original `.OSV`.** The capture date and GPS come from the original `.OSV` with `exiftool -ee` (ADR `spautocut-0003`).
  - The date goes into a sidecar `<mp4>.json` with `created`, which `media.captureDate` reads first.
  - The place goes into `metadata["Location"]`.
  - Nothing depends on the stitcher keeping metadata.

## Consequences

- **New Mac dependencies.** rOsmo360, which needs a Rust toolchain to build. Its Mac build brings its own ffmpeg. osv360 needs ffmpeg from Homebrew.
  - Both run as separate programs that our scripts call. Nothing of theirs is linked into or shipped with SPAutoCut, so their ffmpeg's GPL does not reach this repo. AGENTS.md's clean-room rule binds upstream code, not external tools we run.
- **No AutoCut code changes** for `.OSV`. ADR `spautocut-0001`'s "edit upstream only when unavoidable" is not triggered.
- **Disk.** Every stitched clip is a large intermediate file: about 6 GB per 2 minutes at 8K with osv360. Where it lives and when it is deleted belongs to tickets `raw-footage-storage` and `footage-backup`.
- **Colour.** D-Log M clips need DJI's Osmo 360 LUT. rOsmo360 applies it only in its own edits, so whether the stitched file is graded is checked in the trial.
- **If the trial fails.** If both stitchers fail on this Mac, DJI Studio's manual export is the stopgap. The native reader (rejected option C) comes back as a question, not as a default.
