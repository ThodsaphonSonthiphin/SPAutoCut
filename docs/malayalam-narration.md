# Malayalam narration

A cloned voice can narrate in Malayalam: the speaker's own voice, reading a script written in
Malayalam script, through IndicF5 (AI4Bharat's F5-TTS for Indian languages, run in pure Rust on
the GPU). This page is the workflow, step by step, with what each step is for. The details are in
[`crates/tts/README.md`](../crates/tts/README.md) (the voice, the front end, measurements) and
[`crates/autocut/README.md`](../crates/autocut/README.md) (Malayalam showcases).

Every step is an engine command, so it works the same from the app, `filmcraft-cli exec`, the
control channel and MCP. The examples use the CLI; `<data>` is FilmCraft's data directory
(`~/Library/Application Support/FilmCraft` on macOS).

## 1. Clone the voice

A *natural* clone (VoxCPM2) of the speaker, from a recording of them talking (a phone video is
fine; 30 s or more of speech, little music):

```sh
filmcraft-cli exec tts.downloadCloneModel '{"model": "voxcpm-2", "wait": true}'
filmcraft-cli --project p.fcproj exec tts.cloneVoice '{"name": "me", "consent": true, "items": [12], "wait": true}'
```

`consent: true` records that the speaker agreed. The voice is `clone:me`; it speaks English
through VoxCPM2 and Malayalam through IndicF5:

```sh
filmcraft-cli exec tts.downloadCloneModel '{"model": "indicf5", "wait": true}'
```

And the Malayalam speech model, which hears every Malayalam narration back (the strict check,
step 6) and checks the reference's words (step 3): Whisper medium fine-tuned on Malayalam by
Thennal D K (Apache-2.0), 3.06 GB, every file pinned and SHA-256 checked:

```sh
filmcraft-cli exec transcript.downloadModel '{"model": "whisper-medium-ml"}'
```

Without it Malayalam narration is still read, unchecked, and every result says so.

## 2. The reference

IndicF5 speaks by *continuing* a reference clip of the speaker: it hears the clip and its words,
then goes on in the same voice with the new text. The clip decides how much the result sounds like
the speaker, so give it the best recording there is, full band (not the 16 kHz voice sample):

```sh
filmcraft-cli --project p.fcproj exec tts.voiceReference '{"voice": "clone:me", "items": [12]}'
```

It takes the best 10–15 s between pauses and keeps it as `<data>/voices/me.indicf5.wav`, with its
words in `me.indicf5.json`. Without `items` the first Malayalam narration makes one from the
voice's own recording. `tts.voiceReference {"voice": "clone:me"}` shows what it has.

## 3. The transcript

IndicF5 aligns the new text to the reference's words, so they must be the words actually said.
The speech model (Whisper) hears Indian English imperfectly and has added sentences that were
never said; wrong words blur the first syllables of every line. Give the exact words instead.
They can come from anywhere: listen and type them, or give the clip to another tool (for
example, ask Gemini for a verbatim transcription, in Malayalam script as spoken, English words
included). Then:

```sh
filmcraft-cli exec tts.voiceReference '{"voice": "clone:me", "transcript": "ഏഹ്, ഫൈവ് പോയിന്റ് ത്രീ ഫ്ലാഷ്, ..."}'
```

The clip stays; only its words change (and the narration cache's key with them).

**The words are checked against the clip.** With the Malayalam speech model installed,
`tts.voiceReference` hears the clip and scores its words against what it heard
(`transcriptCheck`: `matches` or `mismatch`, the character error rate `cer`, what was heard).
More than 0.3 is a `warning`: the words are not what the clip says (they run past the cut, or
belong to another stretch). The author's 9.3 s clip with its hand-typed words scores 0.14 (the
filler "ഏഹ്" is not heard; loanwords are spelled a little differently). `"checkTranscript":
false` skips it.

The words reach IndicF5 exactly as written. Until 2026-10-20 they went through the English text
front end, which dropped every virama ("ഫൈവ് പോയിന്റ് ത്രീ" became "ഫൈവ പോയിന റ ത രീ"); the words
then no longer matched the clip, and IndicF5 said the clip's last word again at the start of
every utterance — heard as "ഇല്ല ഇവിടെ നിന്നാണ്…" after a clip ending "…ഇല്ല.". That was the
gibberish at the start of sentences.

## 4. Trim the reference to a sentence end

A reference picked by length usually stops mid-sentence. IndicF5 continues the clip, so a
sentence left hanging garbles the first words of every generated line. Cut it where a sentence
ends:

```sh
filmcraft-cli exec tts.voiceReference '{"voice": "clone:me", "trimToSentence": true}'
```

The cut goes at the quietest point near the last sentence end the transcript implies (where its
words put the last `.`, `?` or `!` in the speech), keeping at least 8 s, and the transcript is cut
to that sentence. A clip ending at a sentence carries the voice from 8 s on: the author's 14.6 s
reference ended mid-sentence and garbled the first words of lines; the 9.3 s cut of it that ended
at "…ഇല്ല." was preferred (by ear).

Other ways to cut:

- `{"trimToSentence": true, "transcript": "<the words up to a sentence end>"}`: cut at that
  sentence (the words must begin the transcript).
- `{"start": 1.2, "end": 10.5, "transcript": "<the words between>"}`: cut at given times (seconds
  within the current clip); the words are required because the cut takes some away.

The clip before the first trim is kept as `me.indicf5.untrimmed.wav` (and `.json`), and
`{"redo": true}` makes a new reference from the recording.

## 5. Write the script, with numbers as digits

Write the narration in Malayalam script, English words too ("റോബോട്ട്", "ജൈടെക്സ്"): Latin words
are read as best the model can and reported in the result's `notes`. Acronyms in capitals are
spelled with the letters' names ("AI" → "എഐ"), codes with digits in English ("G1" → "ജി വൺ").

Write numbers as **digits**. They are said the way Malayali tech creators say them: years, prices
and numbers from 100 up in English, in Malayalam script, small counts in Malayalam:

| Written | Said |
|---|---|
| 2021 | ട്വന്റി ട്വന്റി വൺ |
| 2013-ൽ | ട്വന്റി തേർട്ടീനിൽ |
| 2021-ന്റെ | ട്വന്റി ട്വന്റി വണ്ണിന്റെ |
| 2008 | ടു തൗസന്റ് എയ്റ്റ് |
| 1969 | നൈന്റീൻ സിക്സ്റ്റി നൈൻ |
| $1,600 | സിക്സ്റ്റീൻ ഹണ്ട്രഡ് ഡോളർ |
| 2,500 | ടു തൗസന്റ് ഫൈവ് ഹണ്ട്രഡ് |
| 170,000-ലധികം | വൺ ലാഖ് സെവന്റി തൗസന്റിലധികം |
| 2.5 | ടു പോയിന്റ് ഫൈവ് |
| 4K | ഫോർ കെ |
| 2 ദിവസം | രണ്ട് ദിവസം |
| 85% | എൺപത്തിയഞ്ച് ശതമാനം |

A suffix written after the digits (`2013-ൽ`, `2020-ലും`, `$2,700-നാണ്`) joins the spoken word
with the sandhi Malayalam writes. A four-digit number from 1100 to 2099 without a comma is a year;
write a count with its comma (`1,234`). The subtitles show the digits as written.

The long Malayalam number words ("രണ്ടായിരത്തി ഇരുപത്തിയൊന്ന്") garbled the start of lines, and
the English way is how the author speaks; for Malayalam words instead, pass `"numbers":
"malayalam"`:

```sh
filmcraft-cli --project p.fcproj exec tts.create '{"text": "2013-ൽ ഞാൻ ...", "voice": "clone:me", "language": "ml-IN", "numbers": "malayalam"}'
```

`tts.create`, `tts.edit`, `tts.preview` and `tts.render` take `numbers` (`english`, the default,
or `malayalam`); a narration keeps it, so an edit reads the same way.

### Words the voice says wrongly: the pronunciation lexicon

The voice reads letters, not a dictionary. A Latin word left in a Malayalam script comes out as a
guess, and a long name written as one Malayalam word can blur. The lexicon rewrites such words
before the voice reads them (the subtitles keep the script as written):

```sh
# how the voice should read a word, in Malayalam script
filmcraft-cli exec tts.pronunciation '{"set": {"word": "Neolix", "say": "നിയോലിക്സ്"}}'
# a Malayalam-script word respelled (it matches the start of a word, so its suffixes stay)
filmcraft-cli exec tts.pronunciation '{"set": {"word": "എനിക്യൂബിക്", "say": "എനി ക്യൂബിക്"}}'
# English narration: a respelling
filmcraft-cli exec tts.pronunciation '{"language": "en", "set": {"word": "GITEX", "say": "Jai-tex"}}'
# what a script would be read as, and which words were respelled
filmcraft-cli exec tts.pronunciation '{"text": "ഇത് Anycubic-ന്റെ printer ആണ്."}'
filmcraft-cli exec tts.pronunciation '{"remove": "neolix"}'
filmcraft-cli exec tts.pronunciation                      # the whole lexicon
```

- A word in Latin letters matches whole words whatever their case. A Malayalam suffix written
  after it, with or without a hyphen, joins the respelling the way Malayalam writes it:
  `Anycubic-ന്റെ` → "എനി ക്യൂബിക്കിന്റെ", `iPhone-ൽ` → "ഐഫോണിൽ", `Tesla-ൽ` → "ടെസ്ലയിൽ".
- A built-in table reads about fifty common English tech words and names written in Latin
  letters (YouTube, WiFi, camera, printer, Anycubic, Creality…); your own entries win over it.
- The words are yours, in `<data>/pronunciation.json` (plain JSON, read again whenever it
  changes); a file that cannot be read is reported and never written over.
- Only cloned voices use it (Malayalam through IndicF5, English through VoxCPM2). A line whose
  words the lexicon changes is read again; every other line keeps its cached reading.

Measured (section "Steadiness, pronunciation and naturalness"): the same lines with their English
words left in Latin letters and read through the lexicon.

## 6. Listen, then narrate

```sh
filmcraft-cli exec tts.preview '{"text": "ട്വന്റി തേർട്ടീൻ മുതൽ ...", "voice": "clone:me", "language": "ml-IN", "path": "/tmp/check.wav"}'
```

Each line takes about 25 s on an M3 Max GPU (the reference's length sets most of it); readings
are kept in the narration cache, so a rebuild reads nothing twice. A script without digits keeps
its cached readings whichever number style is chosen. `take: 1, 2, …` reads a line afresh.

**The strict check (on by default).** `tts.preview`, `tts.create`, `tts.edit` and `tts.render`
hear every Malayalam utterance back with the Malayalam speech model and score it: the character
error rate over the utterance, and the error rate of the first six syllables of each of its
sentences on their own — where IndicF5's garble was. An utterance over the thresholds (0.25
overall, 0.3 at a sentence start), or whose signal is broken (empty, clipped, a long silence
mid-reading, a burst of level at the start), is read again with its own seed, up to four
readings, and the best is kept.

**The word check (since 2026-12-04).** One mispronounced word costs little of a long
utterance's error rate, so a reading can pass with a word wrong. With both Malayalam speech
models installed, a reading in which **both** hear a word wrongly (more than a third of its
characters, whatever the spacing) is read again, up to three readings for a word's sake, and
of the readings made the one with the fewest such words is kept. What passes is unchanged: a
reading with a word still wrong passes as it did, and its report names the word (`words`, on the
utterance and on each try) — a candidate for the pronunciation lexicon (section 5). One model's
slip alone is never held against a reading.

**A stricter check.** When readings that passed still sound wrong (a mispronounced word costs
little of a long utterance's character error rate), ask for a stricter check with `checkPolicy`:

```sh
filmcraft-cli exec tts.create '{"text": "…", "voice": "clone:me", "language": "ml-IN",
  "checkPolicy": {"readings": 6, "cer": 0.12, "startCer": 0.2}}'
```

`readings` (1–8) is how many times an unclear utterance is read at most, `cer` (0–1) the highest
character error rate over an utterance that passes and `startCer` (0–1) the highest at the start
of a sentence; a field left out keeps the default (Malayalam 4, 0.25, 0.3; English 3, 0.15, 0.5),
anything else is refused with what it should be. A policy other than the default is part of
the cache key, so a stricter check never reuses a reading that only passed a lenient one: a
reading cached under the default whose every utterance was heard clearly enough for the stricter
policy is kept as it is; another is heard once more as a whole and kept only if it passes;
the rest are read again. More readings take longer: each is a full IndicF5 generation and a
hearing. Results carry `check`:

```json
{"status": "clear", "model": "whisper-medium-ml check v1", "policy": {"readings": 4, "cer": 0.25, "startCer": 0.3}, "utterances": [
  {"text": "ഇതാണ് ബോസ്റ്റൺ ഡൈനാമിക്സിന്റെ സ്പോട്ട്.", "heard": "ഇതാണ് ബോസ്റ്റൺ ഡൈനാമിക്സിന്റെ സ്പോട്ട്",
   "cer": 0.0, "startCer": 0.0, "takes": 1, "kept": 0, "seed": 1, "passed": true, "signal": [],
   "tries": [{"attempt": 0, "seed": 1, "heard": "…", "cer": 0.0, "startCer": 0.0, "starts": [0.0], "signal": []}]}]}
```

`status` is `clear`, `unclear` (an utterance never passed: listen to it, or read it with
another `take`), `skipped` (no speech model: `reason`) or `off`. Every utterance has its own
seed, recorded with each try, so one bad sentence is read again alone and can be reproduced.
Checked readings are cached under their own key with their report, so a rebuild still reports.
`"check": "off"` reads without hearing. The Text to Speech panel shows the outcome in the
status bar.

## 7. Voice styles: emotion, temperature, emphasis, speed, expressiveness

IndicF5 continues the reference clip, so the clip sets the emotion and prosody of everything it
reads: one calm reference reads every line calm. A voice keeps **one reference per style** beside
its main (plain) one — a stretch of your own Malayalam spoken that way — as F5-TTS's multi-style
generation does:

```sh
# an excited stretch of one of your clips (seconds in it), with its exact words
filmcraft-cli voice style set --voice clone:me --style excited --file ~/Movies/IMG_4184.MOV \
  --start 41.2 --end 52.8 --transcript "അത് ശരിക്കും ഒരു മാജിക് പോലെ തോന്നി! …"
# or a project item: --project p.fcproj --item 1666
filmcraft-cli voice style list --voice clone:me         # what it has, and what each emotion reads after
filmcraft-cli voice style remove --voice clone:me --style calm
```

(`exec tts.voiceStyles '{"voice": "clone:me", "set": "excited", "path": …, "start": …, "end": …,
"transcript": …}'` is the command.) Styles are `conversational`, `warm`, `excited`, `amazed`,
`curious`, `calm` and `dramatic`; `plain` replaces the main reference (6–15.5 s, the old one kept
as a version). **From the style finder**: a pick of its report is taken as it is — its style,
file (else project item), stretch and words —

```sh
filmcraft-cli voice style set --voice clone:me --report styles.json --candidate excited-1
# the same, with the words corrected, or as another style:
filmcraft-cli voice style set --voice clone:me --report styles.json --candidate calm-1 --transcript "…" --style warm
```

(`{"report": "styles.json", "candidate": "excited-1"}`, or the pick itself as `"entry": {…}`;
the request's own fields win). A pick already ends at a sentence end, so it is kept whole
(`--trim` cuts it at its words' last sentence end anyway). The stretch is cut at the last sentence end its words imply
(end the words with the sentence's full stop; `--no-trim` keeps it whole) and must leave 5–16 s.
Without `--transcript` both Malayalam speech models of the strict check (whisper-medium-ml and
IndicWhisper) hear the words; the result shows both and how far apart they are, and warns when
they disagree — give the exact words then, IndicF5 aligns its reading to them. Setting or removing
a style keeps the voice's references as a version first (`voice versions`, `voice rollback`).

**Which reference a line reads after.** A narration's delivery (the Text to Speech panel's
*Emotion*) reads after its style's reference; a style the voice has no reference for reads after
the nearest one it has, else the main reference:

| Delivery | Then | Then |
|---|---|---|
| excited | amazed | conversational |
| amazed | excited | conversational |
| curious | conversational | |
| conversational | warm | |
| warm | conversational | |
| calm | warm | |
| dramatic | calm | warm |

**Inline tags** switch the style within one narration: `[excited] അത് പ്രിന്റ് ആയി! [calm] പക്ഷേ
പിന്നെ… ` reads the first sentence excited and the rest calm; `[plain]` goes back to the main
reference and `[breath]` is a breath-length pause of the reference's room tone. Tags are never
read aloud or shown in subtitles; the strict check hears each part against its own words; a line
break also starts a new utterance.

**Temperature, emphasis, speed, expressiveness.** Each style has a preset for IndicF5's sampler
and the intonation after it; a narration may set them (`tts.create`, `tts.edit`, `tts.preview`, `tts.render`; the panel's sliders; a showcase
plan's `script.voice`):

| Setting | Range | Plain | What it does |
|---|---|---|---|
| `temperature` | 0.3–1.5 | 1.0 | the flow-matching sampler's starting noise: lower is steadier and flatter, higher livelier and riskier |
| `emphasis` | 1–4 | 2.0 | classifier-free guidance: how closely the voice follows the words and its reference |
| `speed` | 0.7–1.4 | 1.0 | speaking speed on top of `pace` (the natural rate is held at 4.6–6 syllables a second first; 3–6, the speaker's own pace, with `FILMCRAFT_ML_READING=natural`) |
| `expressiveness` | 0.5–2 | 1.0 | after the voice reads a line, its pitch range: each utterance's deviations from its median pitch scaled by it (`filmcraft_audio_dsp::prosody::reshape`, TD-PSOLA, length unchanged), a question's end raised 2 semitones, stressed syllables lifted 3 dB per unit over 1; 1 leaves the reading exactly as synthesized |

IndicF5's readings of the owner span about 3.0 semitones of pitch (10th–90th percentile) against
4.0 in the speaker's own speech, so the livelier styles widen it:

| Style | temperature | emphasis | speed | expressiveness | pauses |
|---|---|---|---|---|---|
| conversational | 1.0 | 2.0 | 1.02 | 1.1 | ×0.9 |
| warm | 0.95 | 2.0 | 0.98 | 1.15 | ×1.0 |
| excited | 1.1 | 2.4 | 1.06 | 1.3 | ×0.8 |
| amazed | 1.1 | 2.3 | 1.0 | 1.35 | ×0.85 |
| curious | 1.05 | 2.1 | 1.0 | 1.2 | ×0.95 |
| calm | 0.85 | 1.8 | 0.95 | 1.0 | ×1.25 |
| dramatic | 0.9 | 2.2 | 0.92 | 1.2 | ×1.35 |

`null` (or leaving it out) goes back to the preset; a value out of range is refused with the
range. English narrations take none of them.

**Pauses.** Between utterances the pause follows how the last one ended — a full stop 320 ms, `?`
400, `!` 340, `…` 560, a comma 180, a line break 480, a blank line 760 — stretched by its style
(excited shorter, calm and dramatic longer) and varied ±12 % per take and utterance (the same take
always pauses the same). A pause marker (`[pause 1s]`) is exact.

**The cache.** A plain line of one utterance keeps the cache key it always had; a styled line keys
on the references it reads after, its delivery and its settings, so changing a style's reference
or a setting reads it again and a styled reading is never served for a plain one. A line of more
than one utterance is read again once (its pauses changed on 2026-10-28).

**Measured (2026-10-28, M3 Max GPU, on a copy of the profile).** The style finder's picks set as
they are (`--report styles.json --candidate excited-1 | calm-1 | amazed-1`): excited `IMG_3338.MOV`
149.9–158.0 s, calm `IMG_3338.MOV` 41.9–50.2 s, amazed `20250729-124548.mov` 44.0–51.2 s; the main
reference is the voice's own (`20250729-124548.mov` 132.4–141.2 s, words as the speech model heard
them). Five lines of `script-ml-part2.json` read in each way (`voice_styles_lab read`, the strict
check on), measured with the prosody tracker (`voice_styles_lab table`: pitch range = 10th–90th
percentile, semitones; syllable peaks a second of speech; the strict check's character error rate
of each utterance's first reading and of the one kept):

| Reading | pitch range (st) | movement (st/s) | syllables/s | energy variation (dB) | first-reading CER | kept CER | readings |
|---|---|---|---|---|---|---|---|
| main reference, plain | 4.58 | 11.3 | 4.44 | 4.5 | 0.108 | 0.114 | 6 |
| excited reference, the model's own sampler | 3.58 | 12.3 | 5.70 | 5.5 | 0.053 | 0.053 | 5 |
| excited (reference + preset) | 4.16 | 14.8 | 5.20 | 5.1 | 0.096 | 0.062 | 8 |
| calm reference, the model's own sampler | 2.79 | 13.5 | 4.83 | 4.5 | 0.073 | 0.073 | 5 |
| calm (reference + preset) | 3.13 | 12.4 | 4.63 | 5.4 | 0.082 | 0.045 | 6 |
| main, temperature 0.7 | 2.66 | 11.9 | 4.51 | 4.2 | 0.085 | 0.074 | 9 |
| main, temperature 1.3 | 5.47 | 12.0 | 4.29 | 4.5 | 0.188 | 0.103 | 7 |
| main, emphasis 1.6 | 3.32 | 11.1 | 4.31 | 4.5 | 0.130 | 0.080 | 7 |
| main, emphasis 2.6 | 5.41 | 16.6 | 4.46 | 4.5 | 0.146 | 0.090 | 8 |
| main, expressiveness 1.3 | 5.46 | 11.9 | 4.31 | 4.7 | 0.101 | 0.096 | 6 |
| main, expressiveness 1.6 | 5.05 | 13.7 | 4.24 | 4.9 | 0.129 | 0.108 | 6 |

The speaker's own speech in the references: main 4.22 st, 4.0 syllables/s; excited 4.56 st, 5.5
syllables/s, 5.8 dB; calm 3.07 st, 4.0 syllables/s, 7.1 st/s of movement; amazed 5.11 st, 3.4
syllables/s.

- **The reference carries the delivery.** The excited reference read 28 % faster than the main one
  (5.70 against 4.44 syllables/s; the speaker's clip 5.5) with more energy variation (5.5 against 4.5 dB;
  the speaker's clip 5.8); the calm reference read with the narrowest pitch (2.79 st; the speaker's clip 3.07). Its
  rate stays at 4.6–6 syllables/s (the natural-rate clamp lifts the calm clip's 4.0 to 4.6).
- **IndicF5 compresses the pitch** of a lively reference (3.58 st against the speaker's 4.56): the excited
  preset (expressiveness 1.3 among it) brings it back to 4.16.
- **Temperature and emphasis widen the pitch** monotonically (temperature 0.7 → 1.3: 2.66 → 5.47
  st; emphasis 1.6 → 2.6: 3.32 → 5.41 st), and both cost first readings above the model's own
  (first-reading CER 0.188 at temperature 1.3, 0.146 at emphasis 2.6, against 0.108): the strict
  check reads those again (kept 0.103, 0.090). Keep them near the presets.
- **Expressiveness 1.3** widened the main reference's readings from 4.58 to 5.46 st at no cost in
  what was heard (0.101 first, against 0.108); at 1.6 the tracker saw no wider (5.05 st) and the
  first readings were heard less well (0.129).
- Five lines a reading: differences of a few hundredths in the error rates are noise. Listen to
  the readings: `target/agent-voice-styles/samples/<reading>/line<k>.wav` of the run.

## 8. A Malayalam showcase

A showcase plan with `"language": "ml"` narrates its Malayalam `intro`, `lines` and `outro` in
Malayalam under the strict check and makes Malayalam subtitles; what was heard, line by line
(text, heard, `cer`, `startCer`, readings, the seeds kept), goes into the build's
`narration_check` and next to the export as `<out>.narration-check.json`, and every line never
heard clearly is noted (`--no-narration-check` turns the check off). `"narrationCheck":
{"readings": 6, "cer": 0.12, "startCer": 0.2}` (or `--narration-check
readings=6,cer=0.12,startCer=0.2`) makes the check stricter for every Malayalam line (`tts.create`'s
`checkPolicy`, above). Each part's `delivery` is its voice style (section 7), and `script.voice`
sets how a part is read — `{"intro": {"emphasis": 2.4}, "3": {"temperature": 1.1, "speed":
1.05}}` — over `script.voiceDefault` (every part). `"numbers": "malayalam"` (or `--numbers
malayalam`) changes how digits are said:

```sh
filmcraft-cli showcase --report analysis.json --script-in plan-ml.json --language ml \
  --voice clone:me --places-from-locations locations.json --export robots-ml.mp4
```

`--places-from-locations` takes the places `filmcraft-cli photos locations --album "<title>"`
read from Google Photos (Google strips them from downloads) for each entry's lower third.

## Natural spoken Malayalam

The voice reads what is written: a script in written, textbook Malayalam sounds robotic however
good the voice. Write it the way a Malayali tech creator talks: short sentences, English tech
words in Malayalam script (വെൽക്കം ചെയ്യുന്നു, വിസിറ്റേഴ്സ്, ലോഞ്ച് ചെയ്തു), spoken endings
(ഉണ്ടാക്കിയതാ, തോന്നൂ, പറയണേ), digits for numbers, acronyms letter by letter. The rules, with
before-and-after examples, are [malayalam-style.md](malayalam-style.md). Three tools keep a script
that way:

```sh
filmcraft-cli ml-lint script-ml.json --plan plan.json          # what sounds written, and facts lost
filmcraft-cli ml-script --plan plan.json --out script-ml.json  # a first draft by the local model
filmcraft-cli ml-script --plan plan.json --remember script-ml.json  # your reviewed lines, as examples
```

(`script.lintMalayalam` and `autocut.malayalamScript` are the commands.) Your approved lines are
kept in `<data>/autocut/malayalam-examples.json`, on your machine only, and shown to the model
first next time. A Malayalam showcase checks its script before the first line is voiced and
prints the findings; `--strict-script` stops the build on them.

## Steadiness, pronunciation and naturalness (measured 2026-12-04)

The owner's report: the voice "sometimes feels shaky", "several words pronounce wrongly,
especially in Malayalam", and it sounds bland and robotic. Measured with
`crates/tts/examples/steady_lab.rs` on a copy of the voice (never the real one), on an Apple M3
Max GPU shared with other jobs.

**The test set.** 34 original Malayalam lines in the spoken register of a tech video
(`crates/tts/tests/data/steady-ml.txt`: sentence starts, loanwords in Malayalam script, brand
names, years, money, codes, acronyms, chillus, conjuncts, a ZWNJ spelling, questions, short and
long lines), 8 English lines (`steady-en.txt`) and 8 Malayalam lines with their English words left
in Latin letters (`steady-ml-latin.txt`).

**The measures.**

- *Shaky* (`filmcraft_audio_dsp::prosody::steadiness`): **jitter** and **shimmer** (the
  three-point perturbation of the glottal cycles' periods and amplitudes, %), harmonics to noise
  (**HNR**, dB), **wobble** (the pitch about its own 110 ms trend, RMS, cents), pitch jumps a
  second, voicing that flickers, and one number for ranking readings (*shaky*: jitter, shimmer
  and wobble over 1 %, 6 % and 35 cents, averaged, plus jumps).
- *Mispronounced*: the character error rate of each reading as each of the two Malayalam
  recognisers hears it (1: `whisper-medium-ml`, 2: `indicwhisper-ml`), the lower of the two
  (*best*), the first six syllables of the first sentence (*first start*), and **words failing
  both**: a word more than a third of whose characters both recognisers get wrong
  (`filmcraft_tts::heard::wrong_words`: an alignment of characters, so joined or split words cost
  nothing).
- *Bland*: the pitch range (10th–90th percentile, semitones), wobble per semitone of range (a flat
  reading that wobbles is what sounds shaky), pauses of 180 ms or more per ten seconds and their
  share of the time, the phrase between them, and the syllables of the text a second.

**The speaker's own speech** (the three Malayalam reference clips and the clone's recording, phone
recordings): jitter 0.88 %, shimmer 4.5–5.0 %, wobble 26.9 cents, HNR 12.1 dB, shaky 0.85; pitch
range 5.1 st (4.2–5.5 in Malayalam), 5.2 cents of wobble per semitone, 6.1 pauses per ten seconds
taking 21 % of the time, phrases of 1.0 s, 3.5 syllables of the speaker's words a second.

**First readings** (the 34 lines, plain delivery, the strict check off; *seed 1* is the seed a
narration's first utterance is read with, *another seed* take 1; the default now reads the
*before* rows' audio, steadied and trimmed):

| Reading | jitter % | shimmer % | wobble ¢ | HNR dB | shaky (median, worst tenth) | wobble ¢ per st | pitch range st | pauses / 10 s (share) | CER 1 | CER 2 | CER best | first start | words failing both |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| before, seed 1 | 0.67 | 2.79 | 30.3 | 15.8 | 0.67, 0.79 | 11.2 | 2.69 | 2.8 (8 %) | 0.098 | 0.098 | 0.068 | 0.082 | 14 of 263 |
| before, another seed (29 lines) | 0.77 | 2.93 | 31.3 | 15.1 | 0.73, 1.00 | 10.4 | 3.05 | 3.0 (17 %) | 0.116 | 0.125 | 0.092 | 0.130 | 18 of 227 |
| the speaker's pace, steadied, seed 1 | 0.81 | 2.95 | 25.3 | 15.2 | 0.66, 0.77 | 7.2 | 3.15 | 5.2 (22 %) | 0.086 | 0.083 | 0.054 | 0.064 | 12 of 263 |
| the speaker's pace, steadied, another seed (17 lines) | 0.68 | 2.95 | 25.6 | 15.1 | 0.62, 0.80 | 9.3 | 2.87 | 5.8 (24 %) | 0.175 | 0.165 | 0.134 | 0.257 | 14 of 126 |
| the speaker's own speech | 0.88 | 4.5–5.0 | 26.9 | 12.1 | 0.85 | 5.2 | 5.1 | 6.1 (21 %) | | | | | |

**The app's path** (the strict check on, as every narration is read; eight of the 34 lines, warm delivery):

| Reading | words failing both | CER 1 | CER 2 | CER best | first start | shaky (median, worst) | wobble ¢ | readings made |
|---|---|---|---|---|---|---|---|---|
| before | 7 of 62 | 0.135 | 0.088 | 0.088 | 0.192 | 0.74, 0.86 | 32.4 | 8 |
| **the default now** | **1 of 62** | 0.078 | 0.089 | 0.053 | 0.104 | 0.67, 0.69 | 27.6 | 14 |
| the default at the speaker's pace (`natural`) | 0 of 62 | 0.099 | 0.077 | 0.066 | 0.108 | 0.67, 0.80 | 25.8 | 11 |

The old check passed all eight on their first reading, seven words wrong among them ("മോന്",
"ഇത് തന്നെ", "കാര്യത്തിൽ ഇവർ", "കണ്ടതിന്", "ഹായ്"); the word check read five of the lines again
and left one ("ഹായ്," before a comma at the very start, wrong in three readings; at the speaker's pace it
is said). The steadying takes the pitch's wobble out of the measured range too: 3.37 → 3.15 st on
the same 34 readings. These eight lines, before and after, are the samples the owner was given.

**What was found.**

1. **The readings are no shakier than the speaker's voice, cycle by cycle, but they wobble on a flat
   tune.** Jitter, shimmer and harmonics to noise are steadier than the speaker's own phone recordings.
   What differs is the pitch: half the speaker's range (2.7 against 5.1 st) carrying more wobble than the speaker's
   (30.3 against 26.9 cents) — 11.2 cents of wobble per semitone of intonation against the speaker's 5.2.
   One reading in ten is over 0.79 (the speaker's median: 0.85).
2. **The vocoder adds the wobble.** The speaker's own recordings through IndicF5's mel and Vocos alone, no
   generation (`steady_lab vocode`): wobble 26.9 → 33.5 cents (each of four clips: +4.5 to +6.9),
   pitch movement 10.3 → 12.7 st/s, jitter 0.88 → 1.04 %. **Fixed:** each utterance's pitch is
   moved towards its own trend by as much as brings its wobble down to the speaker's clip's (25.5 cents),
   in one overlap-add pass (`prosody::Shape::steady`); an utterance that wobbles no more than the speaker
   does is left bit for bit. Taking out half or all of the wobble of the 34 baseline readings
   offline: 30.3 → 21.3 → 16.1 cents with jitter 0.67 → 0.63, shimmer 2.79 → 2.76 → 2.69 and HNR
   15.8 → 15.9 → 16.1: nothing got rougher, and the words heard are the same (CER 0.087 / 0.077
   before and 0.086 / 0.083 after on the same readings). Not all of it is taken out: speech
   without any wobble sounds synthetic.
3. **Words are lost where IndicF5 places the speech in its time, and the seed decides.** IndicF5
   is asked for a duration and fills it as it likes: asked for the speaker's own time it speaks 5.0
   syllables a second and leaves the rest silent (0.55 s before and 1.1 s after the words, 12
   lines); squeezed to the app's 4.6–6 it speaks 5.7. When it starts late it swallows the first
   word or runs out of time for the last ("ഹായ്," gone, a three-word question heard as its first
   word). On seed 1 a sentence start fails in 1 of 41, on another seed in 6 of 33 (every
   line's noise begins the same way for a seed, which may be why a seed is good or bad for many
   lines at once).
   The strict check catches a lost start (it scores the first six syllables on their own); it
   did not catch a single wrong word in a long line. **Fixed: the word check** (section 6): a
   word both recognisers hear wrongly is read again, up to three readings, and the reading with
   the fewest is kept.
4. **The speaker's own pace is offered, not the default.** Held at 4.6–6 syllables a second the voice gets
   about a third less time than the speaker takes (3.5 with their pauses). Given the speaker's time
   (`FILMCRAFT_ML_READING=natural`) the pauses become the speaker's (22–24 % of the time against 8–17 %;
   the speaker's 21 %) and on seed 1 the range widened (2.69 → 3.15 st) and fewer words failed (the first
   twelve lines: five → one, CER 0.119 / 0.131 → 0.063 / 0.076). On another seed it lost more
   sentence starts than the old pace (first start 0.257 against 0.151 on the same 17 lines, 14
   words against 9) and the range was no wider. Over both seeds the same lines score the same
   (CER 0.122 against 0.119, 16 words each). Not better on the test set, so the default pace
   stays; listen to the samples.
5. **Silences.** IndicF5 now and then waits 1–2 s between words (3 of 12 lines at the speaker's pace, 1
   of 34 at the default) and leaves up to 0.7 s of near-silence before the first word (4 of 29
   readings on another seed; 1.9 s at the speaker's pace) and after the last (5 of 34) that the silence
   trim does not see (the vocoder's floor). **Fixed:** a silence inside an utterance is at most 0.5 s (the speaker's own pauses
   are 0.2–0.5 s) and the edges 60 ms.
6. **A style's expressiveness costs a little steadiness.** The reshaping at 1.15 (warm) on the
   baseline readings: shaky 0.67 → 0.74, wobble 30.3 → 31.9 cents, jitter 0.67 → 0.72 %; at 1.3,
   0.74 and 33.6 cents. It is kept (the range it buys is wanted: 2.69 → 3.01 st) and now shares
   its pass with the steadying.
7. **Latin letters.** IndicF5 cannot read them. The eight lines with their English words in
   Latin letters ("YouTube-ൽ ഈ video കണ്ടിട്ട് subscribe ചെയ്യാൻ…"), read as written and scored
   against the words meant: CER 0.416 / 0.431, 23 of 54 words failing both recognisers
   ("YouTube" heard as "വേംഗൂബൾ"). The same lines through the pronunciation lexicon (section 5):
   0.102 / 0.146, 4 of 54. The lexicon's split respelling of a long name also cures it in
   Malayalam script: "എനിക്യൂബിക്കിന്റെ" was heard as other words, "എനി ക്യൂബിക്കിന്റെ" is heard by
   both.
8. **The references' words are one recogniser's.** All three clips' transcripts are exactly what
   `whisper-medium-ml` hears; the second recogniser disagrees with the main clip's on 54 % of the
   characters (0.21 and 0.26 for the two style clips). IndicF5 aligns every line to those words,
   so type the main clip's exact words (`tts.voiceReference {"transcript": …}`, section 3): it
   could not be measured here without them.

**Ruled out.**

- *The mix's compressor* on the narration track (3:1, 1 ms attack, 120 ms release) at a mix's
  level: shaky 0.68 → 0.71, wobble 30.4 → 30.2 cents; a 10 ms attack or an RMS detector 0.71 and
  0.69. Not the cause.
- *Resampling* to 48 kHz: 0.67 → 0.68, every measure within 0.01.
- *The pitch shifter*: a narration's pitch is `default` (0 semitones), so it does not run.
- *Reading to reading*: the 34 readings' median pitches are within 0.25 st of one another and
  their levels within 1.3 dB (the speaker's own phrases: 0.7 st and 1.0 dB within one recording).
- *The vocabulary*: IndicF5's has every Malayalam letter the front end writes, the atomic chillus
  and both joiners.
- *A slower speed on the old pace* (`speed` 0.85, 12 lines, seed 1): CER 0.093 / 0.069, four
  words failing: between the two paces.
- *Not measured this time*: the sampler's steps, sway and guidance for steadiness (for the words
  they made no difference: `crates/tts/README.md`, "Sentence starts"), and the GPU against the
  CPU at one seed (the port's final mels agree to 9e-3 there).

**English** (VoxCPM2, the 8 lines): first readings: jitter 0.91 %, shimmer 3.45 %,
wobble 25.2 cents, HNR 16.0 dB, shaky 0.76 (worst 0.92), pitch range 4.9 st, 6.1 cents of wobble
per semitone; CER 0.017, one word of 95 wrong ("Prusa"). The speaker's own English recordings: jitter 1.09 %,
shimmer 4.45 %, wobble 27–33 cents, shaky 0.87, range 3.0–4.1 st. By these measures the English
voice is as steady as the speaker, as lively, and says the words; nothing in it was changed. Two things
differ from the speaker's speech: no pause inside a line (the speaker pauses every 1.6–2.6 s), and the lines' pitch
levels are 1.15 st apart (the speaker's phrases: 0.7 st; the Malayalam readings: 0.25 st). A name it reads
wrongly goes into the lexicon ("GITEX" as written was not heard; "Jai-tex" was).

**What changed.** For every Malayalam reading of a cloned voice
(`filmcraft_tts::clone::Reading::default`): the pitch steadied to the speaker's own wobble, a
silence inside an utterance at most 0.5 s and the edges trimmed; the strict check's word check;
and the pronunciation lexicon (both languages). Readings cached before are read again (the
narration cache's Malayalam version is 4). `FILMCRAFT_ML_READING=old` reads as before and finds
its cached readings again; `=natural` reads at the speaker's own pace.

**What it does not fix.** IndicF5 still loses or blurs about one word in twenty on a first
reading, mostly letter names said in a row ("എ ഐ", "പി ഇ ടി ജി": a vowel between vowels is
swallowed) and English words; the word check reads those lines again but cannot make the model
say what it never says. Its pitch range is about half of the speaker's. Both are the model's. Models that
could do better, none downloaded or tried (found by a web search on 2026-12-04; check each
licence on its model card before any download):

| Candidate | Licence (as stated) | Size | What it should fix |
|---|---|---|---|
| `SPRINGLab/SPRING_F5` (Hugging Face): F5-TTS Base trained on 23 Indian languages and English, about 3 200 hours (IndicF5: 1 400) | Apache-2.0 | about 1.3 GB (not stated) | pronunciation, English words inside Malayalam; the same architecture, so this port should mostly carry over (its checkpoint layout is not stated) |
| `cckm/bigvgan_melspec` (Hugging Face): BigVGAN v2 retrained on the Vocos-style mel IndicF5 makes | MIT | 112 M parameters | the vocoder's wobble at its source, instead of Vocos (a small community release; unproven) |
| `maya-research/maya2-native` (Hugging Face): an autoregressive voice-cloning model, 12 languages with Malayalam | Apache-2.0 | about 5 GB | rushed short lines and swallowed words (it decides its own duration); a new port |
| AI4Bharat IndicXlit, English → Malayalam transliteration | MIT | about 45 MB | Latin words the lexicon does not know |
| Distill-MOS, a speech quality predictor | MIT | small | ranking readings by how they sound |

Ruled out by licence or by what they are: IndicF5's recommended successor (no voice cloning, a
share-alike model licence), Indic Parler-TTS (no cloning), Malayalam F5-TTS fine-tunes and
OmniVoice (non-commercial), VoxCPM2, Chatterbox and CosyVoice (no Malayalam).

## Files

| File | What |
|---|---|
| `<data>/voices/me.json`, `me.wav` | the clone and its voice sample (English) |
| `<data>/voices/me.indicf5.wav`, `.json` | the Malayalam reference clip, its words, where it came from |
| `<data>/voices/me.indicf5.untrimmed.wav`, `.json` | the reference before its first trim |
| `<data>/voices/me.indicf5.<style>.wav`, `.json` | a voice style's reference (`excited`, `calm`, …), its words, where it came from |
| `<data>/voices/me.versions/` | the voice's earlier references (`voice versions`, `voice rollback`) |
| `<data>/pronunciation.json` | the pronunciation lexicon: your words and how the voice reads them (`tts.pronunciation`) |
| `<data>/narration-cache/` | readings, keyed by voice, reference, words and settings; a checked reading's report beside it (`<key>.json`) |
| `<data>/models/whisper-medium-ml/` | the Malayalam speech model (the strict check) |
| `<out>.narration-check.json` | a Malayalam showcase's narration as the strict check heard it |
