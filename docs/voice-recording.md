# Recording a voice for cloning

A cloned voice copies its recording: the speaker's timbre, accent and rhythm, and also the room,
the microphone and whatever was playing in the background. FilmCraft's natural clones speak
English through VoxCPM2 (from a 10–30 s voice sample) and Malayalam through IndicF5 (from a
6–12 s clip and its exact words), so a better recording makes a better voice in both languages.
And the delivery of the recording is the delivery of the voice: read after a plain clip the
Malayalam voice has half the speaker's pitch range, after a curious or an amazed clip all of it
([measured](malayalam-narration.md#naturalness-what-widens-the-pitch-range)).

The first clone came from one phone clip of a conversation: Malayalam speech about 13 dB over a
steady background, used as 24.5 s for English and 9.3 s for Malayalam. It works, but every
reading carries that room, and VoxCPM2 speaks English from Malayalam speech. The voice lab
([below](#better-references-from-clips-you-already-have)) finds and auditions better stretches in
clips you already have — in the author's library (729 clips) it found the author's voice in only
three, and the best cuts, other stretches of the same session, gained little
([measured](../crates/tts/README.md#better-references-the-authors-library-measured-2026-10-21)).
A recording made for the purpose, a **seed**, is the way to a better clone. You record; the app
checks the recording and prepares everything up to the choice, which is yours:

| Step | Who | What |
|---|---|---|
| 1. Record | you | read the script below into your phone, about three minutes |
| 2. Check | `filmcraft-cli voice check-seed` | go or no-go in a few minutes (the sound alone in seconds: `--no-hear`), with what to change before recording again |
| 3. Seed | `filmcraft-cli voice seed` | the check, the best stretches as references (with the script's exact words), a reference per delivery, and an audition of each against your voice as it is now |
| 4. Listen | you | the files `README.txt` lists |
| 5. Promote | you | the `voice promote` lines of `README.txt`; every earlier reference is kept |

```sh
filmcraft-cli voice script                                    # the reading script (also below)
filmcraft-cli voice check-seed ~/Movies/voice-seed/seed.m4a --script builtin --voice clone:<your-voice>
filmcraft-cli voice seed ~/Movies/voice-seed/seed.m4a --script builtin --voice clone:<your-voice> \
  --out ~/Movies/voice-seed/lab
open ~/Movies/voice-seed/lab/README.txt
```

## The room and the phone

- **A quiet, soft room.** A bedroom with curtains, a bed, a rug and a full wardrobe is ideal;
  avoid bare walls, tiles, glass and empty rooms (they ring). Close the windows. Turn off fans,
  the air conditioner and anything that hums; no TV, no music, nobody talking nearby.
- **The phone about 20 cm from your mouth** (a hand's span), a little below and to the side of
  it, so your breath does not hit the microphone. A stand or a pile of books keeps the distance
  steady; do not hold it at arm's length.
- **The phone's own settings**: record video or a voice memo at its best quality, and turn off any
  voice isolation, studio or noise-reduction mode (they change the voice). Airplane mode, so no
  call or notification interrupts; unplug the charger (it can hum).
- **Level**: speak as loudly as you do on camera. Record ten seconds, play it back on headphones:
  your voice clear and close, no crackle on loud words, the pauses silent.
- **Copy the original file** to the Mac (AirDrop, a cable, the cloud). A messaging app re-encodes
  it and cuts everything above a few kilohertz.

## How to speak

- **Each passage in its delivery.** The script is short passages, each with a heading that says
  how to say it: warm, curious, amazed, excited, explaining, plain, calm. Say each the way you
  would to a friend, a little more than feels natural; a passage read flat makes a flat
  reference. Each passage becomes a reference for that delivery, so the cloned voice can be
  curious where the narration is curious.
- **A pause of half a second to a second after every sentence**, and a breath (about a second)
  after every passage. The tools cut references at pauses where a sentence ends; a clip that
  stops mid-sentence garbles IndicF5's first words.
- **All the English passages, a 3 s pause, then all the Malayalam ones**, in one take: about
  three minutes. Then read both again in the same recording if you like (a second take): the
  finder takes the better reading of each passage.
- **If you stumble, pause, and say the whole passage again.** A passage with a stumble in it is
  not used as a reference; its second reading is.
- **The words as written.** IndicF5 needs the exact words of its clip, and with the script the
  app has them (a speech model's transcript of spontaneous speech is only close).

## The reading script

The same words are in the app: `filmcraft-cli voice script` prints them (`--out script.txt`
writes them to a file), and `--script builtin` tells the check and the seed step that this is
what you read. To read something else, write your own file the same way — a `[ml warm]` or
`[en calm]` line, then the passage — and give it as `--script my-script.txt`: Malayalam
passages of 6–12 s (two or three short sentences, about 30–40 syllables), English ones of
10–13 s, a delivery of `warm`, `curious`, `amazed`, `excited`, `explaining` (the conversational
style), `calm`, `dramatic` or `plain`.

### English (about 80 s)

**Warm: a greeting, smiling, to people you like.**

> Hi everyone, and welcome back. It's really good to see you again. Get comfortable, because I've
> been looking forward to showing you this one for a long time.

**Curious: you really want to know; let the questions rise.**

> So what is actually inside this thing? How does something this small move so fast, and stay so
> quiet? I honestly don't know yet. Shall we open it up and find out?

**Amazed: slower, wide-eyed, as if you just saw it.**

> Wow. Just look at that! I've watched it three times now, and I still can't believe how smooth it
> is. A few years ago, this would have been impossible.

**Excited: faster, full of energy.**

> Okay, this is the part I've been waiting for! We plug it in, press one button, and it just goes.
> Come on, let's try it right now!

**Explaining: clear and steady, one step at a time.**

> Here is how it works. First, the filament is heated until it melts. Then the nozzle lays it
> down, one thin layer at a time, until the whole shape is built.

**Plain: your ordinary voice, every word clear.**

> I mostly print with P L A, and sometimes with P E T G. The firmware update fixed the camera and
> the A I detection, so the quality is much better now.

**Calm: a quiet sign-off, unhurried.**

> And that's everything for today. Thank you for watching, and for staying until the end. Take
> care of yourselves, and I'll see you in the next video.

### Malayalam (about 100 s)

Spoken Malayalam, as the narration is written ([malayalam-style.md](malayalam-style.md)): English
words as Malayali tech creators say them, in Malayalam script, and years said the English way.
The four plain passages hold what the cloned voice loses most
([measured](malayalam-narration.md#steadiness-pronunciation-and-naturalness-measured-2026-12-04)):
letter names said in a row (പി ഇ ടി ജി, എ ഐ), brand names, English words, a year, and the sounds
ഴ, ള, റ, ഞ്ഞ, ങ്ങ and the chillus.

**Warm: a greeting, smiling, to people you like.**

> ഹായ് ഫ്രണ്ട്സ്, എല്ലാവർക്കും സുഖമല്ലേ? ഒരുപാട് നാളായി നമ്മൾ കണ്ടിട്ട്. ഇന്ന് നിങ്ങളെ വീണ്ടും
> കണ്ടതിൽ ശരിക്കും സന്തോഷം.

**Curious: you really want to know; let the questions rise.**

> ഇതിന്റെ ഉള്ളിൽ എന്തായിരിക്കും? ഇത് എങ്ങനെയാണ് ഇത്ര സ്പീഡിൽ വർക്ക് ചെയ്യുന്നത്? നമുക്ക് ഒന്ന്
> തുറന്ന് നോക്കിയാലോ?

**Amazed: slower, wide-eyed, as if you just saw it.**

> അയ്യോ, ഇത് കണ്ടോ! ഞാൻ ശരിക്കും ഞെട്ടിപ്പോയി. ഇത്രയും ചെറിയ മെഷീൻ ഇങ്ങനെയൊക്കെ ചെയ്യുമെന്ന്
> വിശ്വസിക്കാൻ പറ്റുന്നില്ല!

**Excited: faster, full of energy.**

> ഫ്രണ്ട്സ്, ഇത് അടിപൊളിയാണ്! ഒറ്റ ചാർജിൽ രണ്ട് മണിക്കൂർ, അതും ഫുൾ സ്പീഡിൽ! വേഗം വാ, നമുക്ക് ഇത്
> ഇപ്പോൾ തന്നെ ടെസ്റ്റ് ചെയ്യാം!

**Explaining: clear and steady, one step at a time.**

> ഇത് വർക്ക് ചെയ്യുന്നത് വളരെ സിമ്പിളായിട്ടാണ്. ആദ്യം ഫിലമെന്റ് ചൂടാക്കും. പിന്നെ നോസിൽ വഴി ഓരോ
> ലെയറായി പ്രിന്റ് ചെയ്യും.

**Plain: your ordinary voice, every word clear.**

> ഞാൻ പി എൽ എ ആണ് കൂടുതലും ഉപയോഗിക്കുന്നത്, ചിലപ്പോൾ പി ഇ ടി ജിയും. ഈ മോഡലിന് ഫോർ കെ ക്യാമറയും എ ഐ
> ഡിറ്റക്ഷനും ഉണ്ട്.

**Plain: your ordinary voice, every word clear.**

> ക്രിയാലിറ്റിയുടെയും എനിക്യൂബിക്കിന്റെയും പ്രിന്ററുകൾ ഞാൻ യൂസ് ചെയ്തിട്ടുണ്ട്. ഫേംവെയർ അപ്ഡേറ്റ്
> ചെയ്തപ്പോൾ ക്വാളിറ്റി കുറച്ചുകൂടി നന്നായി.

**Plain: your ordinary voice, every word clear.**

> ട്വന്റി ട്വന്റി വൺ ഒക്ടോബറിൽ ജൈടെക്സിൽ വെച്ചാണ് ഞാൻ ഇത് ആദ്യം കണ്ടത്. യൂട്യൂബിൽ ഈ വീഡിയോ
> കണ്ടിട്ട് സബ്സ്ക്രൈബ് ചെയ്യാൻ മറക്കല്ലേ.

**Plain: your ordinary voice, every word clear.**

> മഴ കഴിഞ്ഞപ്പോൾ ഞങ്ങൾ പഴയ വഴിയിലൂടെ വീട്ടിലേക്ക് നടന്നു. അവൾ പറഞ്ഞു, കാൽ മണിക്കൂറിൽ എത്തും എന്ന്.

**Calm: a quiet sign-off, unhurried.**

> അപ്പോൾ ഇന്നത്തേക്ക് ഇത്രയേ ഉള്ളൂ. കണ്ടതിന് താങ്ക്സ്. അടുത്ത വീഡിയോയിൽ വീണ്ടും കാണാം.

## Check the recording: `voice check-seed`

```sh
filmcraft-cli voice check-seed ~/Movies/voice-seed/seed.m4a --script builtin --voice clone:<your-voice>
```

It prints **GO** or **NO-GO** and, for everything it found, what to do about it
(`voice.checkSeed`; the JSON it prints has every number, `--out DIR` keeps it as
`seed-check.json` and `seed-check.txt`; the exit status is 2 on a no-go). A *note* is something
to do better next time; a *FIX* means record again. Without `--script` it checks the sound, the
languages and the pauses; without `--voice` it does not compare the speaker; with `--no-hear` it
measures the sound only, without a speech model, in a few seconds: a first look at a test
recording before you read the whole script.

| It measures | A note when | No-go when | What it tells you to do |
|---|---|---|---|
| **Level**: loudness (LUFS) | under −30 LUFS | under −40 LUFS | move the phone closer (a hand's span), speak as on camera |
| **Clipping**: samples piled up at the peak (as many within 5 % of the peak as in the 10 % below it; speech has about a quarter as many). Found at any level, so a recording clipped in the phone and turned down later still shows | any | 0.02 % of the recording or more | move the phone a little further away, or speak a little softer |
| **Noise**: your voice over the quieter half of the pauses | under 30 dB | under 20 dB | turn off the fan and the air conditioner, close the windows |
| **Hum**: 50 or 60 Hz and its harmonics standing 12 dB out of the pauses' spectrum (two harmonics, or one by 20 dB) | within 55 dB of your voice | within 40 dB | unplug the charger, move away from what hums |
| **Background**: tonal sound in the pauses | 30 % of them | | turn off music and the television |
| **Voice isolation**: pauses that are digitally silent (under −85 dBFS and 70 dB under your voice: no microphone is that quiet) | 30 % of them | | turn off the phone's voice isolation and any noise reduction |
| **Room echo**: a decay-time estimate (below) | over 0.5 s | over 0.8 s | record in the bedroom, curtains drawn, the phone close |
| **Bandwidth**: the highest frequency within 45 dB of the voice's 300–3000 Hz level | under 11 kHz | under 7 kHz | record with the Camera or Voice Memos app and copy the original file, never through a messaging app |
| **English and Malayalam**: seconds of speech in each (every utterance's language named by Whisper, short ones by their neighbours) | under 45 s | under 20 s | read all the passages of that language |
| **Pauses**: sentences that run into the next without 0.4 s of silence (without a script: 13 s of speech without a pause) | a quarter of them | | pause after every sentence |
| **The script**: every sentence found in what the speech models heard (Whisper for English, both Malayalam models for Malayalam, the better hearing counts): *read* (at most 30 % of its characters missed or misheard), *stumbled over* (more, or other words inside it), or *missing* (over 60 %) | any stumbled or missing | a fifth of the sentences missing | read the passage again |
| **Deliveries**: the pitch range of the curious, amazed and excited passages against the plain, explaining and calm ones | not 0.5 semitones wider | | read each passage the way its heading says |
| **The speaker**: ECAPA similarity of the recording to the voice's sample (the same speaker in another room: 0.37 and more; other people: 0.06–0.13) | under 0.35 | under 0.25 | check `--voice`; a voice is re-made only from its own speaker |

Every threshold is a named field of
[`filmcraft_tts::voice_lab::seed::Limits`](../crates/tts/src/voice_lab/seed.rs), and the report
carries the ones it was judged by (`limits`).

**The room echo estimate** is blind: there is no test signal, only your speech. Wherever the
level (20 ms windows every 5 ms) falls at least 15 dB from a peak of speech without rising
again, a line is fitted to the fall between 5 and 25 dB under the peak and extended to 60 dB:
the time the sound would take to die away. Speech can stop slower than the room decays but not
faster, so the estimate is the lower quartile of those times. It needs pauses, 20 dB of voice
over the noise and six falls; it reads no lower than about 0.1 s; and a phone close to the mouth
hides part of the room (which is the point of holding it close). It is a decay estimate, not a
measured RT60: on test signals rooms of 0.25, 0.7 and 1.3 s read as soft, borderline and
echoing.

## From the seed to an audition: `voice seed`

```sh
filmcraft-cli voice seed ~/Movies/voice-seed/seed.m4a --script builtin --voice clone:<your-voice> \
  --out ~/Movies/voice-seed/lab
```

One step (`voice.seed`), which changes no voice:

1. **The check**, as above. A no-go stops here (`--force` goes on anyway).
2. **References** (`voice refs` on the seed: `refs.json`, `candidates/*.wav`): the best
   stretches for VoxCPM2 (English speech only, 10–30 s) and IndicF5 (Malayalam speech only,
   6–12 s), as many of each as are auditioned (`--top`, 3), so the rest of the seed is the
   genuine speech the readings are compared with. An IndicF5 candidate that is whole script
   sentences gets **the script's exact words** (`wordsFrom: "script"`; what the speech model
   heard stays beside them as `heardTranscript`). A new room, a new microphone and the other
   language move the tone colour the lab's speaker check goes by (0.85), so when the speaker
   model (ECAPA) says every stretch of the seed is the voice's speaker, the check is set from
   the seed itself: 0.07 under the lowest tone-colour similarity of its stretches, never under
   0.5 (`--min-similarity` sets it yourself). `README.txt` says so, and the `voice promote`
   lines carry the same number.
3. **A reference per delivery** (`styles.json`, `styles/<style>-<n>.wav`): each Malayalam
   passage read cleanly, cut where it was read, with its exact words, as the style its heading
   names (`explaining` is the `conversational` style). A passage over 12 s is cut at a sentence
   pause; one with a stumble is left out (the second take's reading is used when there is one).
   Without a script the [style finder](#delivery-styles-a-reference-for-each-way-you-speak)
   sorts the seed's stretches by their prosody instead.
4. **The audition** (`voice audition`: `audition.json`, `audition/`): the voice's current
   reference and the best candidates read the same test lines; every reading is scored against
   held-out speech of the seed. `--takes N` and `--top K` are the audition's; `--no-audition`
   stops before it.
5. **`README.txt`**: the check's verdict, the files to listen to (best first, with the voice as
   it is now beside them), each IndicF5 candidate's words, and the exact lines to run.

## Listen, then promote

Open `README.txt` and listen to what it lists. For each language: is it your voice (not thinner,
not darker)? Is the first word of every sentence whole? Does it sound alive? Then run the lines
of the ones you prefer — they look like this:

```sh
# the English voice sample, and the Malayalam reference with the script's words
filmcraft-cli voice promote --voice clone:<your-voice> --report ~/Movies/voice-seed/lab/audition.json voxcpm-1
filmcraft-cli voice promote --voice clone:<your-voice> --report ~/Movies/voice-seed/lab/audition.json indicf5-1

# a reference per delivery (listen to styles/curious-1.wav first)
filmcraft-cli voice style set --voice clone:<your-voice> --report ~/Movies/voice-seed/lab/styles.json --candidate curious-1

# changed your mind: every earlier reference is kept
filmcraft-cli voice versions --voice clone:<your-voice>
filmcraft-cli voice rollback --voice clone:<your-voice> r0
```

Promotion is your step: nothing before it changes the voice. A promoted reference is read again
from the original recording at full band (44.1 kHz), the voice keeps its name and its consent,
and the reference it had is kept as a version
([`filmcraft_engine::voice_lab`](../crates/engine/src/voice_lab.rs)). The narration cache keys
every reading on the reference's bytes, so nothing read with the old reference is reused, and a
rollback finds its own readings again. Then check a Malayalam line the usual way
(`exec tts.preview`, the strict check; [malayalam-narration.md](malayalam-narration.md)).

The steps one at a time, for a recording that is not a seed (`voice refs`, then `voice audition
--report refs.json`, then `voice promote`, with `--transcript "exact words"` for an IndicF5
reference whose words the speech model got wrong), are in the next section. A new voice from
scratch (another speaker, with their consent) is made as before: `tts.cloneVoice` with the
English stretch as `segments`, then the voice lab for its Malayalam reference.

Tried on a simulated seed — the script read by a copy of the cloned voice, and the same file
made bad eight ways (noise, hum, a 1.2 s room, clipping, a 4 kHz low-pass, gated pauses, a far
phone, a sentence cut out): each got its finding and its fix, the clean one passed, and the
step ran through to the audition and its `README.txt`
([measured](../crates/tts/README.md#the-seed-check-and-the-step-to-an-audition-measured-2026-12-05)).
It has not met a real recording yet: the thresholds are set from those signals and from the
numbers of the author's earlier clips, and the first real seed is the test of them.

## Better references from clips you already have

The steps `voice seed` runs can be run one at a time, on any recordings of the speaker:

```sh
# 1. find: stretches by the voice's speaker, ranked per engine (refs.json, candidates/*.wav)
filmcraft-cli voice refs --voice clone:<your-voice> ~/Movies/my-clips --out ~/Movies/voice-lab

# 2. audition: the current reference and the best candidates read a fixed test set; listen to the
#    files README.txt lists (WAV and M4A), compare the numbers
filmcraft-cli voice audition --voice clone:<your-voice> --report ~/Movies/voice-lab/refs.json --takes 3

# 3. keep the ones you prefer: the English voice sample, and the Malayalam clip with its exact
#    words (audition.json shows what the speech model heard: correct them)
filmcraft-cli voice promote --voice clone:<your-voice> --report ~/Movies/voice-lab/audition.json voxcpm-1
filmcraft-cli voice promote --voice clone:<your-voice> --report ~/Movies/voice-lab/audition.json indicf5-1 \
  --transcript "ഇവിടെ ഒരുപാട് റോബോട്ടുകൾ ഉണ്ട്. ചിലത് ചെറുതാണ്, ചിലത് ഭയങ്കര വലുതും."
```

`voice refs` takes files, folders and `.fcproj`
projects (their source media), skips clips longer than `--max-clip-seconds` (600) and stops after
`--max-minutes` (240) of audio, and never looks at FilmCraft's own sound (narrations, generated
audio, the voices) or AutoCut's renders. Clips where the speaker does not match (tone-colour
similarity under `--min-similarity`, 0.85) are left out; everyone else's voice is never a
candidate. Heavy models run under the `gpu` lock (`filmcraft-cli locks`).

## Delivery styles: a reference for each way you speak

IndicF5 continues its reference clip, so the clip's delivery carries into every line read from
it: a flat clip reads flat. The style finder looks through your clips for Malayalam references
(whole phrases of 6–12 s by you, ending at a sentence end) and sorts them by how you speak in
them — **calm, plain, conversational, warm, excited, amazed, curious** — so each style of
narration can have its own reference
([`filmcraft_tts::voice_lab::styles`](../crates/tts/src/voice_lab/styles.rs)):

```sh
# the clips of a project (its media items: --items with --project) and any other files or folders
filmcraft-cli voice styles --voice clone:<your-voice> --project "$HOME/Movies/AutoCut/My Video/My Video.fcproj" \
  --items 1662,1666,1668 ~/Movies/voice-seed --top 3 --out ~/Movies/voice-seed/styles
```

The speaker check is the voice lab's (tone-colour similarity to the voice's reference, 0.85),
and similarity follows the room and the microphone as well as the voice: the author's 3D
printing voice-overs and the current Malayalam reference's own source clip score 0.72–0.84
against a reference made from another session. Give stretches of such recordings as
`--speaker-ref file@start-end` (their tone colour is averaged with the voice's reference) and,
for clips you know are yours, a lower `--min-similarity`. On the author's library five stretches
of the author's voice-overs as references lifted their Malayalam clips to 0.84–0.94, and the other clips
over 0.80 were English (the measured run and the best picks per style: [crate README](../crates/tts/README.md#delivery-styles-the-authors-clips-and-narrations-measured-2026-10-28)).

Each candidate's prosody is measured (`filmcraft_audio_dsp::prosody`: pitch level, pitch range
from the 10th to the 90th percentile, pitch movement, energy variation over syllable peaks,
syllable rate, the final contour) and placed against **your own spread** over all your candidates
(robust z-scores, leaning on your measured speech while there are few), so the styles are yours:
excited is lively *for you*. The rules (the module docs have the weights): excited = wide range,
much movement, punchy syllables, faster, higher; amazed = wide and high but slower; curious = a
rising end; calm = narrow, slow and even; plain = flat at an ordinary pace; warm = lower,
unhurried, still melodic; conversational = your middle. `dramatic` is not told apart by prosody
alone. Each candidate gets a share per style (they add up to 1) and its confidence is its own
style's share; a style your clips do not hold stays empty rather than offering a poor match.

The best `--top` per style are heard by both Malayalam speech models the strict check uses
(the Malayalam Whisper and IndicWhisper; `--no-hear` skips them) and written to
`styles/<style>-<rank>.wav`. `styles.json` lists each pick with what a style reference needs —
`path` (and `item` when it came from one), `start`, `end`, `transcript`, `style` — and why:
`confidence`, `features`, `z`, every style's `shares`, what each model heard and their
`agreement` (1 − the character error rate between them: low agreement means check the words
by ear before using them), the speaker `similarity` and signal `quality` (and `check` when the two models agree on under
half of the words). Listen, correct the
words if needed, and make it the voice's reference for that style (`tts.voiceReference` with
`style`).

`voice prosody` measures any recording the same way and can reshape its intonation (TD-PSOLA:
the same length and words, unvoiced sounds untouched):

```sh
# how lively is a narration, and the same with its pitch range scaled 1.3× and 1.6×, heard again
filmcraft-cli voice prosody "Narration 1.wav" --segment "IMG_4184.MOV@12.0-21.5" \
  --range 1.3,1.6 --out ~/Movies/voice-seed/shaped --hear
```

`--shift` (semitones), `--question` (semitones of rise over the last half second, ending at
`--question-end`) and `--emphasis` (dB on stressed syllables) shape it further. With `--hear` both
Malayalam models hear the original and each reshaped version, and the character error rate
between the two readings shows whether the words survived.

## Measures

- **Speaker similarity**: the cosine of OpenVoice V2 tone colours (1 = the same timbre). Over
  the author's library (729 clips, 569 minutes): stretches of the author's own speech scored 0.85–0.95
  against the voice's reference, other people at most 0.80 — and the cloned voice itself, in a
  render's narration, 0.82–0.86, which is why renders and their copies are never looked at.
- **Signal**: speech over the floor of the pauses around it (dB), clipping, a decay-time
  estimate after word ends (reverberation; measured only on a clean recording, about 25 dB of
  signal to noise or more), clarity (the contrast between syllables and their dips), tonal
  background in the pauses (music or a hum), bandwidth.
- **Whole sentences**: the edges where the words heard end a sentence, else at a long pause.
- **Audition**: each reading's similarity to held-out genuine speech (never the reference
  itself), what a speech model hears (character error rate; the first syllables of each
  sentence on their own, where IndicF5's garble is) and the signal scan (clipping, dropouts,
  bursts).
