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

- A Latin word neither table knows is written in Malayalam script by IndicXlit when that model
  is downloaded (`tts.downloadCloneModel '{"model": "indicxlit-en-indic"}'`, 127 MB, MIT):
  "nozzle" → "നോസിൽ", "firmware" → "ഫർമ്വെയർ". Your own entry for a word still wins.

Measured (section "Steadiness, pronunciation and naturalness"): the same lines with their English
words left in Latin letters and read through the lexicon; and ("BigVGAN, IndicXlit and
SPRING_F5") lines whose words the lexicon does not know: 17 of 50 words wrong without IndicXlit,
none with it.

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
could do better (three of them — SPRING_F5, BigVGAN and IndicXlit — were downloaded and measured
on 2026-12-05: the next section), none downloaded or tried when this was written (found by a web search on 2026-12-04; check each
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

## BigVGAN, IndicXlit and SPRING_F5 (measured 2026-12-05)

Three models the section above listed as untried, measured with the same lab
(`crates/tts/examples/steady_lab.rs`), the same test lines and the same copy of the voice, on an
Apple M3 Max GPU shared with other jobs. What each is, where it comes from and its licence:
`filmcraft_tts::catalog::{BIGVGAN, INDICXLIT, SPRING_F5}`. None is bundled; each is a download of
its own, made only when asked (`tts.downloadCloneModel`, below), and `tts.clonedVoices` lists
them under `helpers` with size, source and licence.

| Model | Download | Licence | What was decided |
|---|---|---|---|
| IndicXlit (`indicxlit-en-indic`) | 127 MB | MIT | **used whenever it is installed**: English words the lexicon does not know are written in Malayalam script before the voice reads them |
| BigVGAN v2 (`bigvgan-v2-24khz`) | 450 MB | MIT | a choice (`FILMCRAFT_ML_VOCODER=bigvgan`), not the default |
| SPRING_F5 (`spring-f5`) | 5.4 GB (needs IndicF5 too) | Apache-2.0 | a choice (`FILMCRAFT_ML_MODEL=spring-f5`), not the default |

```sh
filmcraft-cli exec tts.clonedVoices                      # "helpers": what each is, its size, source and licence
filmcraft-cli exec tts.downloadCloneModel '{"model": "indicxlit-en-indic", "wait": true}'
filmcraft-cli exec tts.downloadCloneModel '{"model": "bigvgan-v2-24khz", "wait": true}'
filmcraft-cli exec tts.downloadCloneModel '{"model": "spring-f5", "wait": true}'
FILMCRAFT_ML_VOCODER=bigvgan FILMCRAFT_ML_MODEL=spring-f5 filmcraft …   # read with them
```

### IndicXlit: English words the lexicon does not know

IndicF5 cannot read Latin letters, and the lexicon knows about fifty words. IndicXlit (AI4Bharat's
English → Indic transliteration model, an 11 M-parameter character transformer ported to candle,
`filmcraft_tts::xlit`) writes any other English word in Malayalam script: "nozzle" → "നോസിൽ",
"firmware" → "ഫർമ്വെയർ", "tripod" → "ട്രൈപോഡ്", "review" → "റിവ്യൂ", 40–100 ms a word on the CPU,
each word once. The lexicon still comes first (your words, then the built-in table), a Malayalam
suffix joins the written word as it joins a lexicon word ("sensor-ൽ" → "സെൻസറിൽ"), and acronyms
and codes ("AI", "K1") stay the front end's. `tts.pronunciation '{"text": …}'` shows what a script
would be read as, the transliterated words among the respelled ones, and says whether the model
is installed.

Eight lines whose English words are in the lexicon (`steady-ml-latin.txt`) and eight whose words
are not (`steady-ml-latin2.txt`: nozzle, heat, tripod, order, sensor, sharp, project, finish,
firmware, install, problem, gimbal, balance, simple, bracket, review, monitor), first readings,
scored against the words meant:

| Lines | Read | CER 1 | CER 2 | first start | words failing both |
|---|---|---|---|---|---|
| words in the lexicon | as written | 0.432 | 0.421 | 0.521 | 23 of 54 |
| | through the lexicon | 0.138 | 0.107 | 0.111 | 4 of 54 |
| | lexicon + IndicXlit | 0.138 | 0.107 | 0.111 | 4 of 54 (the same words: nothing is left for it) |
| words not in the lexicon | as written | 0.405 | 0.404 | 0.490 | 18 of 50 |
| | through the lexicon | 0.454 | 0.443 | 0.648 | 17 of 50 |
| | **lexicon + IndicXlit** | **0.065** | **0.082** | **0.095** | **0 of 50** |

It is used for Malayalam narration whenever it is installed; a line it changes is read again
(the narration cache keys on the words read), every other line keeps its reading. For dubbing
into other languages the same model writes Hindi, Tamil, Telugu, Kannada, Bengali, Marathi and
fifteen more (`filmcraft_tts::xlit::installed(models_dir)`, then `Xlit::respell(text, "hi")` or
`Xlit::word`): "subscribe" → "सब्सक्राइब", "video" → "வீடியோ".

### BigVGAN: truer to the voice, not clearly better on IndicF5's readings

The BigVGAN v2 generator (anti-aliased Snake activations; a community release trained on with the
mel Vocos and F5-TTS use) ported to candle (`filmcraft_tts::f5`, Metal with the CPU as the
fallback; 0.65–0.9 s a second of audio on the shared GPU, where Vocos takes a hundredth of a
second).

**The mel it expects is the mel IndicF5 writes**: 24 kHz, a 1024-point FFT, hop 256, 100 HTK
bands, magnitudes, natural log. Two differences were found and measured. The floor: both vocoders
were trained with magnitudes clamped at 1e-7, F5-TTS clamps at 1e-5; on the speaker's recordings
the two floors give the same audio from either vocoder (no band of speech is under 1e-5). The
timing: this release writes each frame's 256 samples half a hop late (the recordings' mel is
nearest with the output moved 128 samples earlier: a mean log-mel difference of 0.24 unmoved,
0.10 moved), so the port drops the first 128 samples. And where a mel stops, the generator's
convolutions see zeros (a full-scale frame to it) and click, which kept the silence trim from
seeing a quiet ending; the port decodes sixteen silent frames behind the last one and cuts them
away.

**The speaker's own recordings through the mel and back** (no generation: the vocoder's share;
four clips, medians):

| | wobble ¢ (each clip) | pitch movement st/s | jitter % | shimmer % | HNR dB | mel distance |
|---|---|---|---|---|---|---|
| the recordings | 26.9 (25.5, 26.6, 28.9, 26.9) | 10.3 | 0.88 | 5.04 | 12.1 | |
| through Vocos | 33.5 (30.0, 33.5, 34.7, 33.2) | 12.7 | 1.04 | 4.31 | 12.9 | 0.125–0.142 |
| through BigVGAN | 26.6 (26.6, 26.2, 25.4, 31.2) | 10.7 | 1.00 | 5.12 | 12.0 | 0.101–0.145 |

BigVGAN gives the recordings back as they were; Vocos adds a quarter to the wobble and smooths
the voice (less shimmer, more harmonics to noise than the speaker has).

**Readings** (the 34 lines, seed 1, the same generated mels through each vocoder):

| Reading | wobble ¢ | jitter % | shimmer % | HNR dB | shaky (median, worst tenth) | pitch range st | CER 1 | CER 2 | first start | words failing both |
|---|---|---|---|---|---|---|---|---|---|---|
| Vocos, not steadied | 30.3 | 0.67 | 2.79 | 15.8 | 0.67, 0.79 | 2.69 | 0.098 | 0.098 | 0.082 | 14 of 263 |
| BigVGAN, not steadied | 28.3 | 0.88 | 3.67 | 11.5 | 0.79, 0.93 | 2.74 | 0.083 | 0.083 | 0.069 | 12 of 263 |
| **Vocos, steadied (the default)** | 25.4 | 0.66 | 2.78 | 15.8 | 0.63, 0.76 | 2.65 | 0.101 | 0.104 | 0.086 | 15 of 263 |
| BigVGAN, steadied | 25.1 | 0.85 | 3.66 | 11.6 | 0.72, 0.81 | 2.74 | 0.084 | 0.085 | 0.073 | 13 of 263 |
| the speaker's own speech | 26.9 | 0.88 | 4.5–5.0 | 12.1 | 0.85 | 5.1 | | | | |

On IndicF5's mels BigVGAN takes two cents off the wobble, not the six it saves on real speech
(most of a reading's wobble is in the mel IndicF5 writes), and the recognisers hear its readings a
little better (a sixth fewer wrong characters). But it renders the voice with the roughness the
speaker's own recordings have (jitter 0.88 %, harmonics to noise 11.5 dB) where Vocos renders it
smoother than the speaker is (0.67 %, 15.8 dB), and by the lab's one number for "shaky" that is
worse (0.79 against 0.67; the speaker: 0.85). Speaker similarity is the same (the cosine of ECAPA
embeddings with one of the speaker's clips: 0.667 and 0.674). Whether the smoother or the truer
voice sounds better is for the ear: **not clearly better, so Vocos stays the default** and BigVGAN
is a choice (`FILMCRAFT_ML_VOCODER=bigvgan`; its readings have their own narration-cache keys).

**The steadying is still needed** with either vocoder: it is what brings the wobble to the
speaker's own (30.3 → 25.4 through Vocos, 28.3 → 25.1 through BigVGAN) and it costs nothing
measured (the same jitter, shimmer, range and words). It stays on.

### SPRING_F5: says more of the words, reads Latin letters, a rougher voice

SPRING_F5 is F5-TTS Base trained on about 3 220 hours of 23 Indian languages and English. Its
release is a 5.4 GB training checkpoint; `filmcraft_tts::f5::convert` reads it with the restricted
pickle reader (after its SHA-256 is checked) and writes a release the F5 port loads.

- **Architecture, vocabulary, mel**: the tensors are IndicF5's architecture exactly (22 blocks,
  1024 wide, 16 heads, a 512-wide text embedding with four ConvNeXt blocks, 100 mel bands) with a
  larger text table (3 413 tokens: F5-TTS's own vocabulary plus the Indian scripts; every
  Malayalam letter the front end writes, Latin letters, Devanagari, Tamil; no zero-width joiners,
  which the front end drops or keeps apart anyway). The mel is F5-TTS's, as IndicF5's. It ships
  no vocoder: Vocos (IndicF5's copy) or BigVGAN.
- **Two things differ, and neither shows in the shapes.** SPRING_F5 was trained with F5-TTS's
  later code: the rotary position embedding turns every attention head (IndicF5's: the first
  only) and the text embedding's padding is masked. Run IndicF5's way the same tensors speak
  noise (CER 0.90). A converted release says which it is in a `flavor.json`
  (`f5::config::Flavor`). And its own code speaks with the **trained** weights, not their moving
  average (`use_ema=False`): the EMA copy reads rougher and loses more words (four lines: jitter
  1.2–2.1 % against 0.8–0.9 %, CER up to 0.34–0.46 on one line against 0.05–0.07). The trained
  weights are what is converted.

**Malayalam** (the 34 lines, seed 1, after the same reference clip, both through Vocos, steadied):

| | CER 1 | CER 2 | first start | words failing both | pitch range st | wobble ¢ | jitter % | shimmer % | HNR dB | shaky (median, worst) | similarity |
|---|---|---|---|---|---|---|---|---|---|---|---|
| IndicF5 (the default) | 0.104 | 0.101 | 0.061 | 15 of 263 | 2.65 | 25.4 | 0.66 | 2.77 | 15.7 | 0.62, 0.88 | 0.667 |
| SPRING_F5 | **0.067** | **0.057** | **0.024** | **10 of 263** | **3.14** | 25.1 | 0.93 | 4.30 | 12.6 | 0.80, 1.23 | 0.670 |

**English words inside Malayalam** (the two sets of eight lines):

| Lines | Model, read | CER 1 | CER 2 | words failing both |
|---|---|---|---|---|
| words in the lexicon | IndicF5, as written | 0.432 | 0.421 | 23 of 54 |
| | IndicF5, lexicon + IndicXlit | 0.138 | 0.107 | 4 of 54 |
| | SPRING_F5, as written | 0.124 | 0.115 | 4 of 54 |
| | SPRING_F5, lexicon + IndicXlit | 0.064 | 0.062 | 4 of 54 |
| words not in the lexicon | IndicF5, as written | 0.405 | 0.404 | 18 of 50 |
| | IndicF5, lexicon + IndicXlit | 0.065 | 0.082 | 0 of 50 |
| | SPRING_F5, as written | 0.126 | 0.139 | 4 of 50 |
| | SPRING_F5, lexicon + IndicXlit | 0.089 | 0.102 | 0 of 50 |

SPRING_F5 reads Latin letters itself (it was trained on code-mixed speech): as written it loses
4 words where IndicF5 loses 18–23. Written in Malayalam script first it loses fewer still, so
the lexicon and IndicXlit stay in front of both.

**English** (the 8 English lines; the cloned voice's Malayalam reference clip in front):

| | CER | words wrong | pitch range st | jitter % | HNR dB | similarity to the speaker's Malayalam clip |
|---|---|---|---|---|---|---|
| the English voice (VoxCPM2, unchanged) | 0.017 | 1 of 95 | 4.91 | 0.88 | 15.5 | 0.315 |
| IndicF5 | 0.765 | 85 of 95 | 2.81 | 0.68 | 12.6 | |
| SPRING_F5 | 0.023 | 4 of 95 | 2.56 | 0.99 | 12.3 | 0.609 |

IndicF5 cannot read English; SPRING_F5 reads it nearly as well as VoxCPM2, flatter, and in the
voice of the Malayalam clip (the similarity is to that clip, which favours whatever continues
it: a comparison across languages, not a verdict on the English voice). The English voice is not
changed.

**Other languages, in the cloned voice** (three or four original lines each, read as written
after the Malayalam reference, heard by `whisper-large-v3-turbo`):

| | Hindi | Tamil | Nepali |
|---|---|---|---|
| IndicF5 | 0.120 | 0.102 | 0.262 |
| SPRING_F5 | **0.013** | 0.145 | 0.361 |

Nepali is on SPRING_F5's model card (`ne`) and its vocabulary has every Devanagari letter of the
test lines (IndicF5 was not trained on Nepali, and reads it as Devanagari). Both come out as
recognisable Nepali; most of the error counted is the recogniser's, which writes Nepali in Hindi
spellings and splits its words ("भिडियो" heard as "बिडियो", "साथीहरूलाई" as "साथ यह ले"), so
four lines and this recogniser cannot rank the two. Nepali narration needs a Nepali front end
(numbers and symbols spelled; the Malayalam one is not written for Devanagari) and a recogniser
that can check it before it is a feature; the model is not what is missing. The languages SPRING_F5's card lists, for dubbing in the cloned voice
(`catalog::SPRING_F5_LANGUAGES`): Assamese, Bengali, Bodo, Gujarati, Hindi, Kannada, Kashmiri,
Konkani, Maithili, Malayalam, Manipuri, Marathi, Nepali, Odia, Punjabi, Sanskrit, Santali, Sindhi,
Tamil, Telugu, Urdu, Dogri, Rajasthani and English. Only Malayalam, Hindi, Tamil, Nepali and
English were read here.

**Why it is a choice, not the default.** It says more of the words (a third fewer wrong, a
character error rate two fifths lower), starts its sentences better, moves its pitch more and
reads English words; the voice is as like the speaker. But the owner's first complaint was a
shaky voice, and SPRING_F5's readings are rougher cycle by cycle than IndicF5's (jitter 0.93 %
against 0.66 %, one reading in ten over 1.0 on the lab's "shaky"; about the speaker's own
recordings' level), and it is a 5.4 GB download that needs IndicF5 as well. That is a trade for
the ear: listen to the samples. `FILMCRAFT_ML_MODEL=spring-f5` reads with it once it is
downloaded (it is converted on first use, about a quarter of a minute; its readings have their
own narration-cache keys). Through BigVGAN it is the roughest of the four combinations (six lines
read as the app reads: "shaky" 1.05 against 0.77 through Vocos, 0.69 for IndicF5 through BigVGAN
and 0.65 for the default), so the two choices are not for combining.

### Naturalness: what widens the pitch range

The speaker's range is about 5.1 semitones (4.2–5.5 in the three Malayalam clips); plain readings
have 2.6. Twelve lines (the first twelve), IndicF5 through Vocos, one thing changed at a time:

| Reading (seed 1) | pitch range st | wobble ¢ | shaky (median, worst) | jitter % | HNR dB | CER 1 | CER 2 | first start | words failing both |
|---|---|---|---|---|---|---|---|---|---|
| the default (plain, after the main clip) | 2.62 | 25.4 | 0.63, 0.81 | 0.67 | 15.9 | 0.137 | 0.125 | 0.072 | 6 of 88 |
| guidance 1.5 (the default: 2) | 2.72 | 25.5 | 0.70, 0.77 | 0.80 | 15.8 | 0.110 | 0.109 | 0.062 | 4 |
| guidance 2.5 | 2.47 | 25.3 | 0.66, 0.76 | 0.77 | 15.5 | 0.099 | 0.138 | 0.057 | 7 |
| guidance 3 | 3.04 | 25.6 | 0.63, 0.70 | 0.72 | 14.9 | 0.105 | 0.110 | 0.060 | 5 |
| no sway (the default: −1) | 2.32 | 25.4 | 0.61, 0.92 | 0.73 | 15.5 | 0.270 | 0.245 | 0.289 | 20 |
| temperature 1.2 | 2.68 | 24.8 | 0.64, 0.80 | 0.68 | 15.6 | 0.115 | 0.109 | 0.045 | 6 |
| expressiveness 1.4 | 3.26 | 31.0 | 0.70, 0.79 | 0.72 | 16.9 | 0.139 | 0.104 | 0.075 | 6 |
| the speaker's own pace (`natural`) | 3.26 | 24.9 | 0.67, 0.92 | 0.80 | 15.5 | 0.075 | 0.063 | 0.018 | 1 |
| not steadied | 2.63 | 30.8 | 0.69, 0.88 | 0.68 | 15.8 | 0.128 | 0.120 | 0.077 | 6 |
| **after the *curious* clip** | **4.46** | 28.7 | 0.79, 0.94 | 0.90 | 14.1 | 0.112 | 0.113 | 0.047 | 6 |
| **after the *amazed* clip** | **6.34** | 33.2 | 0.73, 0.90 | 0.84 | 14.7 | 0.090 | 0.092 | 0.086 | 5 |
| after the *amazed* clip, expressiveness 1.4 | 5.92 | 34.8 | 0.74, 0.90 | 0.74 | 14.7 | 0.091 | 0.096 | 0.086 | 5 |
| the speaker's own speech | 5.1 | 26.9 | 0.85 | 0.88 | 12.1 | | | | |

- **The reference clip decides the tune.** After the voice's *curious* clip (its own range 5.5 st)
  the same lines have 4.5 semitones, after the *amazed* one (5.1 st) 6.3, with the words heard
  as well as after the main clip; the main clip (4.2 st) gives 2.6. A livelier clip costs
  steadiness: the wobble goes with the range (28.7 and 33.2 cents; per semitone of range it is
  the lowest of all, 5–6.5 cents; the speaker's own: 5.2).
- **Guidance** 3 instead of 2 adds 0.4 semitones and loses no words; 1.5 and 2.5 add nothing.
- **The speaker's own pace** adds 0.6 semitones and read these twelve lines best of all, on this
  seed (the earlier finding stands: on another seed it loses sentence starts).
- **Expressiveness** 1.4 (the reshaping after synthesis) adds 0.6 semitones and a fifth to the
  wobble.
- **No use:** the sampler's temperature (1.2: the same range), no sway (flatter, and three times
  the wrong characters), and the steadying, which takes nothing from the range (2.63 without it,
  2.62 with).

**Another seed** (the same twelve lines, take 1):

| Reading (another seed) | pitch range st | wobble ¢ | shaky (median, worst) | CER 1 | CER 2 | first start | words failing both |
|---|---|---|---|---|---|---|---|
| the default | 3.01 | 25.6 | 0.65, 0.84 | 0.153 | 0.149 | 0.128 | 6 of 88 |
| guidance 2.5 | 3.25 | 25.6 | 0.63, 0.85 | 0.117 | 0.488 (one line misheard whole) | 0.042 | 5 |
| guidance 3 | 3.45 | 25.8 | 0.66, 0.94 | 0.109 | 0.123 | 0.074 | 5 |
| after the *curious* clip | 5.32 | 27.6 | 0.68, 1.00 | 0.096 | 0.071 | 0.022 | 3 |
| after the *amazed* clip | 6.76 | 33.2 | 0.76, 1.35 | 0.087 | 0.110 | 0.061 | 2 |

The clips hold on both seeds (the *curious* one: 4.5 and 5.3 semitones, the speaker's own range,
and no more words lost than after the main clip); guidance 3 adds 0.4 on both and 2.5 does not
hold. Guidance stays 2 for now: 24 readings are few for a change that reads every cached
narration again, and it is a small step beside the clip's.

**What to do with it.** The range is the clip's: a narration that should sound alive is read in
a delivery whose reference is alive (`"delivery": "curious"` or `"amazed"` here; section 7 makes
the others from the speaker's clips with `voice styles`), or the voice's main reference is made
again from a livelier stretch (`tts.voiceReference`). The defaults are unchanged: which clip is
"the voice" is the owner's to choose, and the samples have the same lines after the main and the
curious clip. A recording made for the purpose gives a reference for every delivery at once: the
reading script of [voice-recording.md](voice-recording.md) has a short passage in each (warm,
curious, amazed, excited, explaining, calm) and the words the voice loses most, `voice
check-seed` says whether the recording is good enough, and `voice seed` cuts each passage as its
delivery's reference with the script's exact words, ready to audition.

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
| `<data>/models/indicxlit-en-indic/` | IndicXlit, when downloaded: English words written in Malayalam script |
| `<data>/models/bigvgan-v2-24khz/`, `spring-f5/` | the other vocoder and the other model, when downloaded (`FILMCRAFT_ML_VOCODER`, `FILMCRAFT_ML_MODEL`) |
| `<out>.narration-check.json` | a Malayalam showcase's narration as the strict check heard it |
