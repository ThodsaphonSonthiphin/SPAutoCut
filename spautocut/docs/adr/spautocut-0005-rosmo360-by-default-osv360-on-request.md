# rOsmo360 stitches `.OSV` by default; osv360 on request, for speed

```mermaid
flowchart TD
    Q{"Which stitcher turns .OSV into<br/>a full-sphere MP4 on this Mac?"} -->|chosen| C["Both, chosen per run.<br/>Default: rOsmo360 (level horizon on every clip, slow, overnight).<br/>On request: osv360 (fast), with a re-run in rOsmo360<br/>when the owner does not like the result"]
    Q -->|rejected| A["rOsmo360 only:<br/>no fast path on a day the owner wants the video soon"]
    Q -->|rejected| B["osv360 only:<br/>the horizon came out tilted by almost 90°<br/>on a clip filmed with the camera tilted (the slide)"]
    Q -->|rejected| D["Pick per clip automatically:<br/>rosmo360 scan's tilt did not separate<br/>the tilted clip from the others"]
```

**Status:** accepted 2026-12-06 by the owner, on ticket `osv-converter-trial` (map ai-vlog-pipeline, issue #26). This ADR names the stitcher that ADR `spautocut-0004` left to the trial. It also replaces 0004's rule against `rosmo360 export --reframe`. The rule still holds in spirit: the output is the whole sphere, and AutoCut picks the view.

## What the trial measured

**Setup.** Apple M5, 16 GB, macOS 27. ffmpeg 9.0.2 from Homebrew. Builds:
- rOsmo360 v0.8.5, built from source with `cargo build --release`.
- osv360 v0.1.1, installed from source into its own Python venv.

**Clips.** Three of the owner's real Osmo 360 clips, all 3840×3840 per lens at 25 fps, D-Log M:

| Clip | Length | What it shows |
|---|---|---|
| 0039 | 64 s | daylight, walking |
| 0036 | 41 s | night, carousel |
| 0051 | 20 s | a rainbow slide, camera tilted and shaking |

**Results:**

| | osv360 `convert` | rOsmo360 `export` (equirect, 5760×2880) | rOsmo360 `render` |
|---|---|---|---|
| Speed | 18–19 fps (0.8× real time); about 1 min extra per clip, once, to calibrate | 1.87 fps (13× real time) | 1.35 fps at 4096 wide, CPU only (18× real time) |
| Output | HEVC Main10, 7680×3840, about 3 GB per minute | H.264 8-bit, about 1.2 GB per minute | H.264 |
| Seams | clean | clean | clean |
| Horizon | level on 0039; **tilted by up to about 90° for most of 0051** | **level on all three** | not checked |
| 360 metadata | V1 and V2 | none | not checked |
| Timestamps | **broken**: all frames inside 0.04 s | correct | not checked |
| Capture date in the file | lost | lost | lost |

**AutoCut's view.** AutoCut was run headless with `filmcraft-cli run`:
- An osv360 file, once remuxed, imports as equirectangular, and `media.salience360` finds directions in it.
- A rOsmo360 file imports with `vr: null`. After `media.vrProperties {projection: "equirectangular"}` it works the same way.
- osv360's file as written, before the remux, gives AutoCut frames only within the first 0.04 s.

## The decision

The owner wants to drop the files and leave, and prefers a level horizon to speed: "defualt slow method".

- **Default: rOsmo360.** The command is `rosmo360 export clip.OSV --reframe <one keyframe: yaw 0, pitch 0, projection equirect, aspect 2:1> --size 5760x2880`, with the horizon mode it applies by default. `render` was not chosen: on the CPU it is slower and no better. The script then marks each file as 360 with `media.vrProperties` `projection: equirectangular`. Expect about 13× real time, so a day with 18 minutes of 360 footage takes about 4 hours, overnight.
- **On request: osv360.** The command is `osv360 convert`. Every output is remuxed straight away to fix the timestamps, keeping the 360 metadata:
  `ffmpeg -i in.mp4 -map 0 -c copy -bsf:v "setts=ts=N*<ticks per frame>" -tag:v hvc1 -movflags +write_colr -strict unofficial out.mp4`.
  Its tilted-horizon bug stays. That is why it is never the default.
- **Re-run.** After a fast run the owner can ask for the slow one. The day's 360 clips are stitched again with rOsmo360 and the edit is made again.

## Consequences

- **Both tools stay installed.** Where they live on the Mac is decided with the pipeline script. The trial builds sit in a scratch folder.
  - rOsmo360 needs Rust to build.
  - osv360 needs Python 3.12 or later and Homebrew ffmpeg.
- **The stitcher choice is a pipeline input:** default slow, fast on request, and a "re-run slow" command.
- **All 20 of the owner's clips are D-Log M.** Normal colour comes from DJI's Osmo 360 LUT, which is not applied by `export` here. Who applies it is open. **Amended 2026-12-07:** ADR `spautocut-0012` decides it. rOsmo360 applies the LUT while it stitches, through an edit file with `"lut"` (the `--reframe` export has no LUT field), so the stitch command changes.
- **Time zones differ.** rOsmo360's `info` gives the recording time in UTC; the file names use local time, UTC+7. No clip has GPS: the GPS remote was not used.
- **Bugs to report.** osv360's broken timestamps on macOS with ffmpeg 9 and its tilted horizon on tilted clips are worth reporting to its author. Posting on their repository needs the owner's OK.
