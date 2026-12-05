# Upstream FilmCraft triage, 2026-12-04

`origin/main` is at `98d72eb35` (FilmCraft v0.21.0 plus a few commits). There are 142 non-merge commits in
`ba6fe105..origin/main`; none of them were cherry-picked before. Many carry October dates: they sat on
side branches that were merged after 24 November.

## Recommended: high value for AutoCut (Mac, iPhone footage, GPU)

| # | Commits | What it brings | Size / risk |
|---|---|---|---|
| 1 | `55d4e74c2`, `19cbaafc9`, `3334918f5`, `54e846c96` | iPhone HLG to SDR conversion: by default the OOTF uses the SDR system gamma. Upstream says it is within 2 eight-bit code values of AVFoundation/QuickTime. A new sequence setting, "HLG to SDR", offers OOTF or BT.2446-1 Method A, with CPU and WGSL in step. | Large (color, gpu, export, engine, ui). Changes how existing projects with HLG clips look. |
| 2 | `ccf9a3896`, `f0954a175`, `ba9e207e9`, `e3c71865d`, `de2b859a4` | macOS window colour on wide-gamut (P3) displays. The Metal layer had no colour space, so previews looked oversaturated next to QuickTime and Final Cut. | Small (platform, objc2). |
| 3 | `69648b7ba` | GPU: 10- and 12-bit video uploads as its codes (R16Unorm), with no per-sample half-float conversion. That conversion was half the CPU time of 4K HDR playback. | Medium (gpu, ui, export renderer). |
| 4 | `7b22f610b` | Playback on a slow source: a short queue and the newest picture, so the monitor no longer freezes on 4K HEVC and clicks are not stuck behind queued jobs. | Medium (ui). |
| 5 | `50e4d1dc8`, `8d30727e7`, `4dfdea363` | Loudness-normalised exports mix the range once and refine over the stored mix, instead of up to six full mixes. The output is bit-identical. | Medium (export). |
| 6 | `9807365f1`, `c3b04aca6` | Lumetri Scopes computed off the UI thread (a scope worker), so playback no longer lags with scopes open. | Medium (ui, engine). |
| 7 | `04c29e033`, `5cdf82ebd`, `8b00f4ef0`, `6b5fe80be`, `e0c44f82a`, `cc8c41967`, `479258c19`, `196106efd` | Background jobs (export, Render Previews, proxies) run on one shared pool at the default QoS class, relative priority −15. Editing stays responsive and the export costs about 1 %. | Medium-high: has to be merged with the fork's own export render pool. |

## Recommended: smaller fixes and UI

| # | Commits | What |
|---|---|---|
| 8 | `a6250aeca`, `c09acea1a`, `6ecf6146f`, `2e86d5721`, `7543d32f2`, `f30740963`, `ac810d61d`, `60115d057`, `5bd19d580`, `8deffcb7b`, `7bfe74d98` | Effect Controls: a double-click on the value graph inserts or updates a keyframe; Shift-scrub snaps to keyframes, reversed clips included. |
| 9 | `37b60623a`, `5925c56f3`, `bf96677cc` | Reusable caption track style presets. |
| 10 | `e1b54cc83`, `4bf7b3e89`, `e3fd858f5`, `eda953e75`, `f495bde0e`, `301cd8b8a` | Export preview: playback and scrubbing within the range. |
| 11 | `936921761`, `099b7147a`, `98d72eb35`, `e9e46baae` | Stepping or an edit-point jump stops playback. Add Marker on a marker opens Edit Marker. `markers.add durationFrames` is validated (hostile input). |
| 12 | `e19d4961c` | Multicam: macOS Control-click for video-only angle switches. Per-cut audio choices, linked edits and fades survive recording. |
| 13 | `f2d7a91cc` | Custom metadata columns keep their exact field identity (case and clashes with built-in names). |
| 14 | `2dacb4026`, `76eeb41d0`, `974f944f1` | Media paths stored relative to the project file. |
| 15 | `6e2c74c09` (without the port change to 9886), `34f041558` | Control channel: a busy port and a wrong peer are reported clearly; the bridge checks that each reply echoes its request id. |
| 16 | `0030c57f2`, `9eb13c3fb` | The pin-chain test is bounded by visits instead of time (the AV63 test). |
| 17 | `fbb0b0864` | i18n: Set Playhead in five catalogs. |

## Bigger features to decide on later

- Camera-raw Source Settings for DNG and CinemaDNG, plus CinemaDNG in MXF (#1065, about 13 commits, 1k+ lines): per-clip white balance, exposure and decode quality. The fork's DNG crate has diverged (AV122–AV124).
- Lined Script panel (about 25 commits, roughly 6k lines): scripted-drama editing. Its `script.*` command ids do not clash with AutoCut's.
- Project-folder converter (#1049: `23989089a`, `5a4505e17`). It depends on `craft-fcproj-format` moving to craft-libs.

## Skip

- AMD AMF hardware encoding (19 commits, Windows/Linux AMD only; it can't be tested on this Mac).
- VA-API DMABUF (`f214ce8bd`, Linux).
- Moves to craft-libs (`740adb32c`, `8173ba3e0`).
- Packaging, nightly, CI and release commits (about 15).
- Contributors (3), upstream ROADMAP (`edc94dbad`), the Graphics menu rename (`5423fa818`, cosmetic, 25 files).
- dng fmt/clippy (`09ecf350b`, `a34820590`, `e383043b2`).

# craft-libs triage (`249a41bd9..446a96ade`)

310 commits touch the crates the fork keeps in-tree. By group: interchange 173, media 53, audio 45,
video 39. By class: refactor 123, feature 106, correctness 54, crash 20, perf 7. Only 20 apply
to the fork's code and 6 are already in it. The full table is
[upstream-sync-2026-12-04-craft-libs.tsv](upstream-sync-2026-12-04-craft-libs.tsv).

## Port

| craft-libs | Crate | Fix | Fork file |
|---|---|---|---|
| `cec42d1a2a` | mxf | A clip-wrapped element with a 1-byte EditUnitByteCount allocates a sample per byte (gigabytes) and runs out of memory. Fix: a 4 Mi edit-unit cap per file, with a warning, and Unsupported when nothing playable is left. Checked: the fork's `build_pictures` loop is the same. | `crates/mxf/src/file.rs` |
| `f2c6c09fcb` | aaf | `0x9D2EA893…` is MonoAudioPan, not MonoAudioGain, so exported clip gain is read as pan by other apps, and imported pan is applied as gain. Checked: the fork uses the same id. | `crates/interchange/src/aaf/{ids,read,write}.rs` |
| `bd23083f16` | aaf | An outer gain group overwrites the clip's own gain instead of combining with it (`compose_gain`). | `aaf/read.rs` |
| `6fa28ebba7` | time | `Tick::from_seconds_f64` is not clamped to MIN..MAX, and NaN gives a non-zero result. | `crates/time/src/lib.rs` |
| `21d0cd6a4a` | wav | RF64 with a second ds64 chunk: the first chunk's size should be used, not the last's. | `crates/media/src/wav.rs` |
| `5cd5f78e1e` | control | A request line of exactly 4 MiB is refused with `\r\n` but accepted with `\n`. | `apps/filmcraft/src/control_server.rs` |
| `1f52a13a8e` | control | Replies go out unbuffered, one TCP send per JSON token. Fix: a BufWriter and one flush per line. | `control_server.rs` |
| `70e3c64cb6` | time | The Audio Samples timecode is one character narrower at 176.4 and 192 kHz. | `crates/time/src/lib.rs` |
| `598d489936` | captions | Wall-clock TTML tests are flaky; switch them to read counts (tests only). | TTML tests |

## Later (features)

- E-AC-3 7.1 (`a247ccee0a` and its follow-ups): the fork plays only the 5.1 core.
- Dolby Vision sample entries (`b6a0761943`): `dvh1`, `dvhe` and `dav1` files open without video. iPhone files already work.
- FCPXML ref-clips cut off at the depth limit lose their audio (`018ea0a6f6` series). This only affects deep nests.
- Control channel: one deadline for the first authenticated request (`a168d6c376`).
- avcC/hvcC built from the encoder's SPS/PPS (`b1c4c232a6`).
- MPEG-TS Opus, AV1 and MPEG-4 Part 2 streams (`1ab3eb3c99`).
- Ogg probe that streams packets (`dca152c77e`).

## Found in the fork

`crates/codecs/src/video.rs` `av1_frame` has no GBR (identity matrix) case, so a 4:4:4 AV1 stream with
matrix 0 decodes with wrong colours.

## Results

Ported on 4 December 2026 onto `main` from `39245bc2f`, in parallel lanes (each in its own worktree
and target folder, gated with `cargo xtask ci --changed`) and cherry-picked or fast-forwarded here.
Nothing was merged from `origin`, and nothing was sent upstream.

| Commit | Port | Source |
|---|---|---|
| `3efc92e43` AV177 | macOS window colour-matched on P3 displays | `ccf9a3896`, `f0954a175`, `ba9e207e9`, `e3c71865d`, `de2b859a4` (lock lines) |
| `651c4ee0f` AV178 | 10- and 12-bit GPU uploads as R16Unorm | `69648b7ba` |
| `750b5ad32` AV179 | HLG to SDR (OOTF default, BT.2446-1 Method A option) | `55d4e74c2`, `19cbaafc9`, `3334918f5`, `54e846c96` |
| `a97e88072` AV182 | MXF clip-wrapped picture cap | craft-libs `cec42d1a2a` |
| `83456e9f9` AV183 | AAF MonoAudioGain id, nested gains combine | craft-libs `f2c6c09fcb`, `bd23083f16` |
| `597f320f9` AV184 | Seconds clamp to the tick range; Audio Samples width | craft-libs `6fa28ebba7`, `70e3c64cb6` |
| `62eb0ce4f` AV185 | RF64 first ds64 | craft-libs `21d0cd6a4a` (reader) |
| `0984649af` AV186 | Control channel limits, buffering, first-request deadline, errors | craft-libs `5cd5f78e1e`, `1f52a13a8e`, `a168d6c376`, `ed13755385`, `513526a4dc`; `6e2c74c09` (errors and bridge only), `34f041558` |
| `254ba076b` AV187 | Marker durations checked; pin-chain test counts visits | `e9e46baae`, `0030c57f2`, `9eb13c3fb` |
| `88492d102` AV188 | TTML tests count reads | craft-libs `598d489936` |
| `d72d4e6db` AV189 | AV1 4:4:4 identity matrix decodes as RGB | the fork's own bug |
| `ce9bc58cb` AV190 | Loudness-normalised exports mix once (bit-identical) | `50e4d1dc8`, `8d30727e7`, `4dfdea363` |
| `745383298` AV191 | Background job pool at lower thread priority | `04c29e033`, `5cdf82ebd`, `8b00f4ef0`, `6b5fe80be`, `e0c44f82a`, `cc8c41967`, `479258c19`, `196106efd` |
| `400e0c820` AV192 | Media paths stored relative to the project file | `2dacb4026`, `76eeb41d0`, `974f944f1` |
| `482df0ae1` AV194 | Slow-source playback: short queue, newest picture | `7b22f610b` |
| `7c7f1bc82` AV195 | Scope worker | `9807365f1`, `c3b04aca6` |
| `cc515cd4c` AV196 | Export preview transport | `e1b54cc83`, `4bf7b3e89`, `e3fd858f5`, `eda953e75`, `f495bde0e`, `301cd8b8a`; Bosnian line of `fbb0b0864` |
| `42cd0d86c` AV198 | Effect Controls value-graph keyframes, Shift-scrub snapping | `a6250aeca`, `c09acea1a`, `6ecf6146f`, `2e86d5721`, `7543d32f2`, `f30740963`, `ac810d61d`, `60115d057`, `5bd19d580`, `8deffcb7b`, `7bfe74d98` |
| `c42a76ba8` AV200 | Caption track style presets | `37b60623a`, `5925c56f3`, `bf96677cc` |
| `2a13c8eee` AV201 | Stepping or an edit-point jump stops playback | `936921761`, `099b7147a` |
| `ac4545590` AV202 | Multicam Control-click, recorded audio choices | `e19d4961c` |
| `a0d03c24d` AV203 | Custom metadata field identity | `f2d7a91cc` |
| `963a02337` AV205 | E-AC-3 7.1 | craft-libs `a247ccee0a`, `287e244bb9`, `a53b106329` |
| `d0c44832e` AV206 | Dolby Vision sample entries | craft-libs `b6a0761943` |
| `e6cfdbf6e` AV207 | MPEG-TS names MPEG-4 Part 2, Opus, AV1 streams (unsupported) | craft-libs `1ab3eb3c99` (part) |
| `976ab4acc` AV209 | avcC carries chroma format and bit depths | craft-libs `b1c4c232a6` |
| `681f22fbe` AV210 | FCPXML deferred nested audio | craft-libs `018ea0a6f6`, `9f11a55fe1`, `421b9be738` |
| `935aa91cc` AV211 | FCPXML deferred audio planned and budgeted | craft-libs `b2b23ac017`, `a73767ac65` |
| `1f1314d75` AV212 | CinemaDNG in MXF opens and plays | `c6d60381a`; MXF parts of `001213773`, `4587db9e5` |
| `17af3a17d` AV213 | Camera raw Source Settings (white balance, exposure, highlights, demosaic, output space); schema v19 | `00c79faeb`, `7d3263851`, `1ac503fca`, `e4fd30850`, `f9c11f1f4`, `0447ee502`, `e9b12176b`; engine/media parts of `001213773`, `4587db9e5`; RAW half of `3a8b45b93` |
| `a6b455542` AV214 | Clip ▸ Source Settings… dialog in all 12 languages | `ae6299be6`, `5470c6e3a`; dialog parts of the review commits |
| `78d17d321` AV215 | Lined Script documents in projects, `script.*` commands; optional schema steps (raw v19, Script v20) | `2c0106c52`, `df3105516`, `44309cf34`; load-time unlinking from `ac850de31` |
| `60f6a0afa` AV216 | Script panel and the Lined Script workspace | `4b27eb44b`, `da0042c07`, `cb6eea431` |
| `f8e33b0d0` AV217 | Takes, marks, relinks and the review fixes | `6db98c56d`, `9fe7e122d`, `ac850de31`, `9e46dd9f0`, `ee6d4aff6`, `c1573a50e`, `1b0752d26`, `d227fe1ad`, `422a72508`, `482515ab3`, `cd07d61c3`, `a95247e4a`, `3482e7134`, `657ada393`, `9ee71f0e5`; Script parts of the merges `af71194e4`, `6349913de`, `94be68cec`, `c2bcf70be`, `1343ffa12` |
| `cff4c38bf` AV218 | Script tabs, take annotations, interactive Help script, pre-roll setting | `f2c4a49a3` |
| `50929f7db` AV219 | Lined Script in every catalog; hostile-input and save coverage | `3f52c2aa1`; Script half of `3a8b45b93` |

Unused ids: AV180, AV181, AV197, AV199, AV204, AV208 (AV193 is this record's commit).

### Schema

Camera raw Source Settings (v19) and Lined Script items (v20) are both optional steps
(`filmcraft_format::OPTIONAL_STEPS`, `schema_for`): a project with neither is still written as
v18, so AutoCut 0.15.0 keeps opening it. Upstream FilmCraft numbers these differently (its raw
settings are v18), so project files are not exchanged by schema number.

### Left out

- AMD AMF, VA-API DMABUF, packaging, nightly, CI and release commits, contributors, upstream ROADMAP,
  the Graphics menu rename and the craft-libs moves, as triaged.
- Project-folder converter (#1049: `23989089a`, `5a4505e17`): it depends on `craft-fcproj-format`
  moving to craft-libs.
- Add Marker on a marker opens Edit Marker (`98d72eb35`): it needs upstream's Marker dialog
  (#1435, `5ed4952d4`: shared custom colours and full marker editing, 107 files), a feature of
  its own.
- Ogg probe that streams packets (craft-libs `dca152c77e`, AV208 unused): the fork's sample-exact
  Ogg source reads every page at open; this needs a redesign, not a port.
- E-AC-3 seek history (craft-libs `8ea2c6d4ad`): not reproduced; most E-AC-3 is six-block.
- MPEG-TS Opus and AV1 decoding: streams are named and reported unsupported (AV207), not decoded.
- Raw lane: `472448ec6` (the fork's `CommandSpec` has no `named` field) and upstream's owned-source
  export provider (the fork's export reads the shared media pool).
- Script lane: upstream's separate schema steps v16/v17, the script-window screenshot and settings
  page, and #3669 (focus Source whenever a clip opens).

### Behaviour changes

- HLG to SDR uses the OOTF at SDR gamma by default, so iPhone HLG looks darker in SDR, like
  QuickTime; old render previews keep the old look until Delete Render Files.
- Media paths are stored relative to the project file: a project moved without its media shows it
  missing.
- Stepping, an edit-point jump and switching to Export mode stop playback.
- Control channel: the first authenticated request has a 30 s deadline; busy ports and wrong peers
  are reported clearly.
- E-AC-3 7.1 plays all eight channels (on a 5.1 sequence the back pair is taken).
- Dolby Vision profile 5 is reported unsupported; other DV sample entries open.
- Custom metadata column keys are case-sensitive.
- Overlapping audio transitions replace each other instead of adding.
- Background jobs (export, Render Previews, proxies) run at lower thread priority; the CLI and MCP
  keep normal priority.
- Camera raw footage gets no proxies (a proxy would bake in old settings); `clip.sourceSettings`
  is now an undoable edit and returns `raw: false, settings: null` for other footage.
- Window ▸ Lined Script panel and workspace, a Lined Script Pre-Roll Playback setting (0.5 s),
  `source.open focus:false`, `media.relink confirmScriptSameFootage`.

### To check by hand

- About 1,500 Lined Script strings and four Source Settings catalogs (de, ru, uk, bs) were
  translated by agents and want a native read.
- Source Settings was tested on synthetic DNG and MXF files only.
- With Reduce Noise on, the Source Settings dialog can't show a file's as-shot temperature and tint.

## Follow-up, 5 December

### Upstream triage, `98d72eb35..d69e50cb1`

39 non-merge commits. The next upstream review starts at `d69e50cb1`.

| Commit | What | Port / skip |
|---|---|---|
| `5eced3b36` | Playback: the wait for the first frames after Play is a setting (#3705) | Ported, AV260 |
| `dfc0035ae` | Decoded-frame (GOP) budget scales with the host's RAM (#1181) | Ported, AV261 (macOS added) |
| `eb951529f`, `56c746284`, `489264140`, `d7a701c48`, `dd57fd6f2` | Import FilmCraft projects into the current project (#4281) | Ported, AV262 |
| `0a3ce70d4` | Restore the Lined Script workspace (#2726) | Reconciled, AV263 |
| `291b9c920` | Settings OK writes the preferences again after a failed save (#5460) | Ported (the plain bug fix), AV264 |
| `e956fde67` | Duplicate and Simplify Sequence give the copy its own ids | Already in the fork (AV222, `5842848bd`) |
| `01973914c` | Pin the craft suite's surfaces to the app's palette (#5395) | Skipped: it themes upstream's craft-ui framework (`RootEnv`, `craft_theme`), which draws upstream's dock. The fork draws its own dock and uses craft-ui only for docking layout logic, and its in-process EffectCraft is render-only (no craft-ui or craft-theme) |
| `7fb92b9ae` | candle 0.11.1 | Ported later the same day, AV275, for every candle user of the fork (below) |
| `ac8cafcb0`, `cf6dfaedc`, `2387c3e8a`, `a2e65e692`, `aaa5d3d3f`, `09163570d`, `f4c8b34f9` | ArtCraft Launcher agent switch and Settings ▸ AI Integrations (#5460) | Skipped: upstream-product specific; the fork has no AI Integrations page |
| `74296bbaf`, `f8bd5465d`, `08a7a89be`, `d8a36d49e`, `c8b85ce84`, `96923925c`, `515019b54`, `150837461`, `a5a59cc71`, `7795b5820`, `4edefde18`, `0f46e87cf`, `44803bcf1`, `0204f5bbb` | NVENC AV1 export, CQP/VBR multipass rate control, lookahead, their docs and tests | Skipped: Windows/Linux NVIDIA only |
| `dd36226c1`, `9063575b5` | i18n for those rate-control and AV1 strings (bs, cs, pl, sv, tr) | Skipped with them |
| `daffa2385`, `3020020e0`, `7ef9173bb`, `a8d8cbd41` | FreeBSD packaging docs, nightly signing fixture, Windows UI test stack docs, contributors | Skipped: packaging, CI, docs, contributors |

### Results

Ported on 5 December 2026 in the upkeep lane, from `5842848bd`.

| Commit | Port | Source |
|---|---|---|
| `166107146` AV260 | Settings ▸ Playback ▸ Wait for playback frames (0.1–2 s, 0.5 s default) | `5eced3b36` |
| `1baeaa66c` AV261 | Decoded-frame budget 1 / 1.5 / 2.5 GiB by RAM; macOS asks `sysctl hw.memsize` (no FFI) | `dfc0035ae` |
| `aadaf991c` AV262 | File ▸ Import of a `.fcproj` merges it; its relative media paths resolve against its own file | `eb951529f`, `56c746284`, `489264140`, `d7a701c48`, `dd57fd6f2` |
| `696a51fc9` AV263 | The built-in workspace is named Lined Script (`window.workspace.linedscript`); AutoCut's `Script` files migrate | `0a3ce70d4` |
| `3c8118e34` AV264 | Settings OK retries a failed save | `291b9c920` (without AI Integrations) |
| `ad9756aa3` AV265 | 7.1 sources fold to 5.1 (side and back pairs at −3 dB into Ls/Rs) | the fork's own (after AV205) |
| `580c50e43` AV266 | FCP7 XML: a nested sequence cut off at the depth limit and imported higher up is used by its clips | the fork's own (FCP7 counterpart of AV210) |
| `238edae33` AV267 | Caption track style preset strings in the 12 catalogs | the fork's own (after AV200) |
| `58be4dc15` AV268 | A refreshed CinemaDNG folder (image sequence) stays a sequence | the fork's own (after AV213) |
| `bb31d1102` AV269 | Reduce Noise passes the camera raw info on (Source Settings shows as-shot white) | the fork's own (after AV213) |

Unused ids: AV271–AV274 (AV270 is this record's commit).

The lane gate (`cargo xtask ci --changed --base 5842848bd`, then `layers` and `assets`) passed on
the final tree; the full `cargo xtask ci` was not run.

### Behaviour changes

- Settings ▸ Playback has *Wait for playback frames* (0.5 s as before; 0.1 s starts Play sooner,
  dropping frames that are not ready).
- On a Mac with 16 GB the decoded-frame cache may hold 1.5 GiB, from 32 GB 2.5 GiB (was 1 GiB);
  `perf.stats cacheBudgetMB` reports the budget in use.
- File ▸ Import, the Media Browser and `file.import` take `.fcproj` files and merge them (one undo
  step); Paste and Media Browser drags leave project files out. Undo and redo of any change that
  adds or removes media items rescan missing media.
- The built-in workspace's name is Lined Script and its menu command `window.workspace.linedscript`
  (`window.workspace.script` still switches to it). A workspaces file from before keeps its
  saved Script changes under the new name; a custom workspace saved as Lined Script becomes
  *Lined Script (custom)*.
- 7.1 sources on 5.1 tracks, on stereo tracks and in the Source Monitor fold down instead of
  dropping the side pair (5.1 tracks) or everything but L/R (stereo tracks, Source Monitor).
  Correlated full-scale side and back content folds to +3 dB in the floating-point mix (not clamped).
- FCP7 XML imports can hold nested chains deeper than 64 where the document itself imports the
  deeper sequence higher up.

### Uncertain

- The 12 catalogs' new strings (playback wait, project import, caption presets) were translated
  by an agent and want a native read.

### candle 0.11.1 (`7fb92b9ae`), ported after the voice lane

`7fb92b9ae` is now ported, as AV275 in the candle lane (AV276: the smoke harness that compared
the models before and after). Upstream raised candle in `speech` and `tts` only; the fork also
has candle in `scenes`, `vision` and `acestep`, so all five crates declare candle-core,
candle-nn and (scenes, vision) candle-transformers 0.11.1, plain and with Metal, and `tts` and
`acestep` read zips with zip 9. `Cargo.lock` holds one zip, 9.9.0 (GHSA-m665-v7pm-7grj is fixed
from 9.0.5); `cargo tree -i zip` for the app and the CLI with their default features shows it
reached through candle-core, `filmcraft-tts` and `filmcraft-acestep` only. The lock lost 30
packages and gained 11. Every model gave the same outcome on Metal before and after
(transcripts, cuts, masks, answers, the strict check's CER); the numbers are in the AV275
commit message and the lane's report.
