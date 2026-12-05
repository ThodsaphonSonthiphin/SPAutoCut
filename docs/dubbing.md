# Dub packs: voice-over in the languages of your subtitles

> **Last updated:** 2026-12-04 · AV240–AV243

YouTube's multi-language audio lets a creator add one audio-only track per language to a video
(YouTube Studio ▸ Languages ▸ the video ▸ Add language ▸ next to Dub, Add ▸ Select file ▸
Publish). A **dub pack** is everything
those tracks need, made from a finished sequence: per language a soundtrack in which the
creator's own cloned voice reads the translated voice-over, timed to the picture and mixed over
the video's music and effects, its subtitles, and a manifest of what was checked.

Nothing is uploaded, nothing is downloaded, and the project is not changed: the job renders
copies of the sequence.

## What YouTube takes, and how it gets there

| what | how it reaches YouTube |
|---|---|
| audio tracks (dubs) | **YouTube Studio only.** The YouTube Data API v3 has no resource for audio tracks (checked 2026-12-04 against the API reference: activities, captions, channelBanners, channelSections, channels, commentThreads, comments, i18nLanguages, i18nRegions, members, membershipsLevels, playlistItems, playlists, search, subscriptions, thumbnails, videoAbuseReportReasons, videoCategories, videos, watermarks). YouTube's help (answer 13338784) offers multi-language audio to creators with access to its advanced features, on a computer; each file must be audio only and about as long as the video; an automatic dub YouTube already made in that language must be deleted first. |
| subtitles | `captions.insert` (400 quota units each): `youtube.captions` / `filmcraft-cli youtube captions <video> --dir <pack>` |
| titles and descriptions per language | `videos.update` with `localizations` (50 units): `youtube.localize` / `filmcraft-cli youtube localize <video> --file <pack>/localizations.json` |

Both API calls need the `youtube.force-ssl` permission, which a normal `youtube auth` does not ask
for: run `filmcraft-cli youtube auth --captions` once (the same permission `--playlists` asks
for). A pack of 26 languages' subtitles is 26 × 400 = 10,400 units — more than a day's default
quota (10,000), so the last track or two go up the next day: run it again, and tracks already
there (same language and name) are skipped unless `replace` is given. Every call is counted in
`youtube quota`.

## Using it

- **App:** File ▸ Export ▸ Dub Pack… (languages, folder, voice, format, range, whether every line
  is heard back; Plan Only for the dry run).
- **CLI:** `filmcraft-cli --project p.fcproj dub plan --out pack --languages hi,ta,es` then
  `dub make --out pack --plan pack/plan.json`, `dub check pack`, `dub languages`, `dub settings`.
- **MCP:** `dub_pack {action: languages | plan | make | check, out, languages, voice, from, to,
  plan, options}`.
- **Commands:** `dub.languages`, `dub.settings`, `dub.plan`, `dub.make`, `dub.check`,
  `dub.inspect` (`command_list` gives their parameters).

The pack folder holds `<code>.m4a` (AAC-LC 192 kbps; `.wav` with `format: "wav"`) and
`<code>.srt` per language, `localizations.json` (the title, and the description when given, in
each language), `manifest.json` and `README.txt` with the Studio steps. The video's own language
gets its subtitles only (`original: true` voices it too). `plan.json` comes from `dub.plan`: edit
the translations there and give it back to `dub.make` as `plan`.

## Languages

The default list is the 26 languages the user publishes subtitles in and the widest-reaching
ones (confirmed by the user 2026-12-04; Nepali added 2026-12-05): en, ml, hi, ta, te, kn, bn,
mr, ne, ar, es, pt, fr, de, it, ru, ja, ko, zh, id, tr, vi, th, pl, nl, fil. It is data
(`DEFAULT_LANGUAGES`, and the table `crates/engine/src/dub_languages.tsv` of 41 languages); `dub settings --languages …` keeps the
user's own list in `<data dir>/dub.json`, and every run can name its own.

| engine | speaks | in the default list |
|---|---|---|
| VoxCPM2 (Apache-2.0) | its model card's 30: ar, da, de, el, en, es, fi, fr, he, hi, id, it, ja, km, ko, lo, ms, my, nl, no, pl, pt, ru, sv, sw, th, tl, tr, vi, zh | en, hi, ar, es, pt, fr, de, it, ru, ja, ko, zh, id, tr, vi, th, pl, nl, fil |
| IndicF5 (MIT) | as, bn, gu, hi, kn, ml, mr, or, pa, ta, te on its card, and ne (Nepali: not on the card, but read recognisably, 2026-12-05) | ml, hi, ta, te, kn, bn, mr, ne |

Hindi is spoken by both: `engines: {"hi": "auto"}` (the default) reads the first three lines with
each and keeps the one heard more clearly and more like the voice; `dub.make`'s manifest records
both scores (`engineChoice`).

Every reading is checked. A recogniser hears it back (`whisper-large-v3-turbo`; Malayalam
`whisper-medium-ml`) and its character error rate is held to the language's `maxCer` (the
table); where Whisper is too weak to retake on (Telugu, Kannada, and the extra Indian languages)
the rate is reported only, and Odia has no recogniser. The speaker model (ECAPA) compares each
reading longer than 1.5 s with the recording its engine reads after — VoxCPM's with the voice's
sample, IndicF5's with the voice's Malayalam reference — and holds it to the narration gate's 0.3.
(Compared with the sample, IndicF5's readings scored 0.35–0.43 against VoxCPM's 0.69–0.78 on the
demo: a different recording, not necessarily a less like voice.) A reading that
fails either is read again with the next seed (`takes`, 3 by default) and the best kept; lines
that never pass are listed in the manifest (`checks.unclear`).

## How a pack is made

1. **Lines.** The sequence's narration clips (their scripts, tags and pause marks taken out; from
   where each starts to where its speech ends), else a caption track (cues joined into
   sentences), else the stored transcripts of the clips on the audio tracks, else the speech is
   transcribed now (the voice tracks alone). A line's slot runs to the next line's start.
2. **Translation** by the host's translator: AutoCut's, local Ollama models only, never pulled
   (`AUTOCUT_DUB_MODEL`, then the script model, then the first installed of gemma3, qwen3,
   qwen2.5, llama3.1). Each line goes with its budget — the spoken characters its slot holds at
   the language's narrator rate (the table) — and the glossary: `glossary` /
   `glossaryPath`, plus the names found in the lines (Latin-script words in a line of another
   script, capitalised words inside an English sentence), kept as written. English into
   Malayalam goes through the spoken-Malayalam writer of the showcase scripts (`ml_translate`:
   the style guide, the user's approved pairs, the lint). The title (and `description`) is
   translated too, into `localizations.json`. The model is unloaded before the voices load.
3. **Voices.** Languages read by IndicF5 first, then VoxCPM's, each under the GPU lock (waiting
   up to 30 minutes for another session's turn). VoxCPM reads after `voxPrompt`: the voice's
   profile by default; `reference` (the sample alone), `continuation` (the sample and its words,
   heard by Whisper when the profile has none), `malayalamReference` /
   `malayalamContinuation` (the voice's IndicF5 clip). IndicF5 reads after the Malayalam
   reference, as Malayalam narration does.
4. **Fitting.** A reading longer than its slot is asked for again, shorter (the old translation
   and a budget scaled to what fits, twice at most), then sped up at its pitch (WSOLA, at most
   `maxStretch`, 1.15×). A line that still does not fit starts after the one before ends — never
   over it — and the manifest says how late (`late`).
5. **The bed.** The sequence's mix with the voice taken out: narration clips and tracks named
   for narration or voice-over silenced; tracks of Dialogue clips (speech baked in with the
   room) run through voice isolation (DeepFilterNet 3, offline) and the voice subtracted
   (`dialogue: remove`, the default when the model is installed), or muted (`mute`, and when it
   is not), or kept (`keep`). Narration clips are only ever silenced, never run through voice
   isolation: on a track with a plain name, the track counts as dialogue only for its other
   clips.
6. **Mix and files.** The voice track is set as loud as the original speech was, laid over the
   bed, and the whole matched to the original mix's integrated loudness with a −1 dBTP
   limiter, exactly the range's length in samples. The subtitles follow where each line was
   placed.
   - When the voice's own files are missing (an old project restored without its narration),
     the original mix measures as the bed alone. The pack says how many voice clips have no
     file (`bed.voiceFilesMissing`) and mixes to `loudness` (CLI `--loudness`), which should be
     the published video's; without it, to −14 LUFS. `bed.targetLufs` records the level used.

## Limits

At most 40 languages, 2,000 lines and an hour of sequence per pack (the bed is held in memory).
One pack job at a time. Translations from a small local model are a draft: review `plan.json`
before a public release, as with the Malayalam scripts.

## Measured on the demo (2026-12-04)

The opening 79.3 s of a published Malayalam explainer, made with the user's cloned voice on an
M3 Max shared with two other build lanes; translations by `gemma3:12b` (the installed model the
translator chose; the script model `qwen3:8b` is not installed). Its lines came from both kinds
of voice clip: three narration clips with their scripts, and five recordings without one, which
`whisper-medium-ml` transcribed into six lines. The source text of those six is the recogniser's,
so a word can go wrong before it is translated (a line about an AI agent became one about an
agency in Spanish): review `plan.json` before a public release. A glossary of the product names
(`glossaryPath`) put them right in every language.

**Which VoxCPM prompt clones across languages** (`voxPrompt`; the first four lines, Spanish and
Japanese, one reading each, no retakes; CER: Whisper large-v3-turbo hearing the reading against
its text; similarity: ECAPA against the voice's English sample):

| prompt | es CER | es similarity | ja CER | ja similarity | passed (of 8) |
|---|---|---|---|---|---|
| `profile` (the English sample alone, isolated reference) | 0.03 | 0.55 | 0.20 | 0.55 | 7 |
| `continuation` (the English sample and Whisper's words) | 0.14 | 0.60 | 0.21 | 0.57 | 6 |
| `malayalamReference` (the 8.8 s Malayalam clip alone) | 0.00 | 0.24 | 0.26 | 0.22 | 1 |

Continuation sounds a little more like the sample (+0.04) but is heard less clearly (Spanish
4× the errors); the Malayalam clip is a different recording (another microphone and room), so
its similarity to the English sample says little about how much it sounds like the speaker, and
it is short. `profile` is the default.

**The pack** (hi, ta, es, ar, ja; nine lines each; up to three readings a line; `dub.check`
passes: every file 79.317 s, the subtitles in order):

| language | engine | mean CER | similarity (to) | passed | shortened / sped up | loudness, true peak |
|---|---|---|---|---|---|---|
| hi | IndicF5 (chosen over VoxCPM2 on the first three lines: CER 0.10 vs 0.16, similarity 0.69 vs 0.71) | 0.40 | 0.67 (Malayalam reference) | 5 of 9 | 5 / 0 | −14.8 LUFS, −1.5 dBTP |
| ta | IndicF5 | 0.42 | 0.71 (Malayalam reference) | 6 of 9 | 5 / 3 | −14.9 LUFS, −1.5 dBTP |
| es | VoxCPM2 | 0.05 | 0.54 (sample) | 9 of 9 | 0 / 0 | −14.3 LUFS, −1.5 dBTP |
| ar | VoxCPM2 | 0.06 | 0.58 (sample) | 9 of 9 | 1 / 0 | −14.2 LUFS, −1.5 dBTP |
| ja | VoxCPM2 | 0.07 | 0.60 (sample) | 9 of 9 | 0 / 0 | −14.3 LUFS, −1.5 dBTP |

The original mix measured −14.3 LUFS. No line started late. The Indian languages are the weak
part: Whisper's own errors in Hindi and Tamil are part of their CER, and IndicF5 read slowly
enough that five lines each were asked for again, shorter. In an earlier run of the same pack,
where both Hindi engines were compared with the English sample, VoxCPM2 was chosen and scored CER
0.25 with 6 of 9 lines passing — so on this voice the two engines are close in Hindi, and three
trial lines are a small sample to choose on (`engines: {"hi": "voxcpm"}` fixes the choice). That
earlier run also let a true peak through at +2.4 dBTP (Tamil): the limiter now runs on every
dub and the true peak is held at −1 dBTP.

`dub.make` took about 45 minutes for the five languages on the shared machine (other lanes
building, the GPU taken in turns), with the translations of the `dub.plan` before it (about 10
minutes, transcription included) reused.
