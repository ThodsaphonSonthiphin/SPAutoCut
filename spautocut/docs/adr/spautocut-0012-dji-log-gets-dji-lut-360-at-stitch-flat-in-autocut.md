# DJI D-Log M gets DJI's LUT: 360 clips while they are stitched, flat clips in AutoCut

```mermaid
flowchart TD
    Q{"Who turns D-Log M footage<br/>into normal colour, and when?"} -->|chosen| A["By camera kind.<br/>360 (.OSV): rOsmo360 applies DJI's LUT while it stitches, at 10 bits,<br/>before the MP4 is cut down to 8 bits.<br/>Flat DJI cameras: AutoCut sets the LUT as each clip's input LUT,<br/>on the 10-bit file as shot"]
    Q -->|rejected| B["AutoCut applies the LUT to every camera,<br/>the stitched 360 file kept in log:<br/>log stretched from an 8-bit file bands in skies and shadows.<br/>Its one gain, changing the LUT without a re-stitch, is not worth it"]
    Q -->|rejected| C["The LUTs in two places, rOsmo360's library<br/>and another for AutoCut: two copies to keep the same"]
    Q -->|rejected| D["Every camera's log now (I-Log, Samsung Log):<br/>the owner films log only on the DJI cameras,<br/>and no real I-Log or Samsung Log clip exists to test on"]
    Q -->|rejected| E["Stop filming log (Normal colour):<br/>less room in bright skies and dark shadows,<br/>and all the footage so far is D-Log M"]
```

**Status:** accepted 2026-12-07 by the owner, on decision ticket `log-colour` (map ai-vlog-pipeline, issue #27). It closes the question ADR `spautocut-0005` left open ("Who applies it is open").

## What was found

- **The files do not say they are log.** A D-Log M clip from the Osmo Action 5 Pro is HEVC Main 10, but its colour tags say BT.709 (ffprobe and exiftool). The tags cannot tell log from normal.
- **DJI's own metadata does.** The camera's per-frame metadata (`dvtm_ac204.proto`, read with `exiftool -ee -U`) has a colour-mode number. The Action 5 Pro clip has `19`. In rOsmo360's source (`src/dji.rs`, DJI's `ColorModeType`) 0 is normal, 19 is D-Log M, 2 is D-Log and 9 is HLG. For `.OSV` files, `rosmo360 info` prints the colour as `normal` or `D-Log M`.
- **rOsmo360 can apply a LUT while it exports.** In an edit file, a cut takes `"lut"`: a `.cube` path or a name from its LUT library. Its MP4s are always dithered down to 8 bits, so a LUT applied there works on the 10-bit picture. A LUT applied later, in AutoCut, would work on 8-bit log. The `--reframe` export that ADR `spautocut-0005` uses has no LUT field; the edit file has one.
- **AutoCut can apply one per clip.** `lut.import` reads a `.cube`, and `lumetri.setInputLut` sets it as the clip's input LUT. That comes before the director's colour pass (`clip.autoColor`). Today `autocut.direct` never sends these commands, and the `lumetri.setInputLut` family is outside AutoCut's planner allow-list (`crates/autocut/src/digest.rs`).
- **DJI's LUTs.** These are free downloads from dji.com:
  - `DJI Osmo 360 D-Log M to Rec.709 V1.cube`
  - `DJI OSMO Action 5 Pro D-Log M to Rec.709 V1.cube`

  Both are 33³ (35,937 rows), and the two files are byte for byte the same (sha256 `b18162854ab47702…`). They are DJI's files, not openly licensed, so they never go in this repository.

## The decision

1. **Where each clip gets its LUT:**
   - **360 clips (`.OSV`)** get it from rOsmo360 at stitch time. The stitch uses an edit file with one cut covering the whole clip, `"lut"` set to the Osmo 360 `.cube`, equirect at 5760×2880. It still uses the horizon mode and the size that ADR `spautocut-0005` chose. Only clips whose `rosmo360 info` colour is `D-Log M` get the LUT. The stitched file is then in normal colour.
   - **Flat DJI clips** get it from AutoCut, before the colour pass: `lut.import` once, then `lumetri.setInputLut` on each clip whose DJI colour mode is 19.
2. **One LUT folder, outside the repository:** `~/SPAutoCut-luts/`. The camera model the file names (for example `DJI OsmoAction5 Pro`) picks the `.cube`. The owner's Mac has both files, downloaded on 2026-12-07.
3. **When a clip is left as shot:**
   - a DJI camera with no `.cube` in the folder: the clip is left as shot, and the run's report says so;
   - a clip that is not D-Log M: no LUT, nothing said.
4. **DJI cameras only, for now.** The Insta360 cameras (I-Log) and the S24 Ultra (Samsung Log) are left as shot. Adding them waits for a real log clip from each.
5. **The owner keeps filming D-Log M.**

The owner's words: "ก" to each of the four questions: LUT at stitch for 360 and in AutoCut for flat cameras; one folder outside the repo, downloaded for them ("ให้โหลดให้เลย"); DJI only for now; keep filming log.

## Consequences

- **Changing the 360 LUT means stitching again**, overnight at about 13× real time (ADR `spautocut-0005`). A different look on top is still free, as AutoCut's grade comes after the stitched colour.
- **The stitch command changes**: from `export clip.OSV --reframe …` to `export edit.json` with the LUT. Whether the edit file keeps the same projection, horizon and size must be checked on a real clip before the pipeline uses it.
- **AutoCut needs a code change**: read the DJI colour mode of each flat clip, and send `lut.import` and `lumetri.setInputLut` before `clip.autoColor`.
- **A clip filmed in D-Log M that the pipeline cannot read the mode of** (not a DJI file, or metadata gone after a copy through an app) is left as shot. The report should make that visible, because it looks washed out.
