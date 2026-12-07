# The story vlog: a keepsake that keeps whole sentences and the clips' own sound

```mermaid
flowchart TD
    Q{"How does the trip video<br/>pick its shots, how long is it,<br/>and how is it marked?"} -->|chosen| A["A story vlog, a keepsake to watch in years to come:<br/>Claude plans it fresh from all the trip's footage, the days in order,<br/>each day an even share, the trip's best picture first.<br/>Every stretch where people talk is kept to the end of the sentence;<br/>the clips' own sound, no music unless asked;<br/>no set length. The same kind of video can be made for one day"]
    Q -->|rejected| B["A highlight reel of the trip,<br/>cut on the music's beats:<br/>a sentence is cut where the beat falls,<br/>and the voices are what the owner wants to keep"]
    Q -->|rejected| C["A share for each day by how much good footage it has:<br/>one busy day crowds out the quiet ones"]
    Q -->|rejected| D["The daily videos' shots, cut shorter:<br/>shots picked for a day's reel are not the trip's story,<br/>and a plan's clip ids belong to one run"]
    Q -->|rejected| E["A set length (60 s, 90 s, or 2 min a day):<br/>a talk takes 10-20 s, so a short length keeps two or three of them"]
    Q -->|rejected| F["Full-screen cards for the title and each day:<br/>they stop the story; a line over the day's first shot does not"]
```

**Status:** accepted 2026-12-07 by the owner, on decision ticket `trip-vlog` (map ai-vlog-pipeline, issue #34). It sets what the trip video in the day-split decision (decision log, 2026-12-07) is.

## What was found

Checked in the fork's code on 2026-12-07:

- **`direct` cuts on the music's beats.** Every slot is a whole number of beats, so a shot ends where its beats end, not where a sentence ends.
- **It already lets a voice through.** A placed shot where someone talks gets the speech mix: the voice first, the music under it (`crates/autocut/src/director.rs`, `mix`). J and L cuts can carry a voice across a cut (`director_cuts.rs`).
- **It can only hear English.** `said_in` reads only transcripts whose language starts with `en`. With no speech model downloaded, the report says "talking is not weighed". Thai speech-to-text is ticket `thai-speech` (#28).
- **`direct` takes 6 to 300 s** (`DIRECT_PARAMS`, `crates/engine/src/autocut.rs`).
- **A host plan** has one title and up to 40 characters of `text` on each shot (ADR `spautocut-0009`).

## The decision

1. **What the trip video is.** A story vlog, made to be watched years from now, when the children have grown up and the owner is old. It is not a highlight reel.
2. **Its shots.** Claude plans it fresh from all the trip's footage, with `--director host` (ADR `spautocut-0009`). The days come in order, each with about an even share. The first shot is the trip's best picture. It does not reuse the daily videos' plans.
3. **Talk is kept whole.** Every stretch where people talk about something is kept from the start of a sentence to its end, found from the Thai transcript. The shots between the talk are the best pictures.
4. **Sound.** By default the video uses the clips' own sound only, with no music, and the shots without talk are cut to the picture's pace. Music can be asked for. Then the talk is still kept whole, with the music well under the voices.
5. **Length.** No set length. Claude keeps every stretch of talk worth keeping, plus the good pictures. `direct`'s 300 s limit must go up for it.
6. **One day too.** The same story vlog can be made for one day, next to that day's highlight reel. The trip video is the same thing over all the days.
7. **Title and day marks.**
   - The opening title is the trip's name. The owner gives it, or Claude writes one.
   - In the trip video, each day's first shot carries `วันที่ N · 28 พ.ย. 2569`.
   - A one-day story vlog's title is its date (and the trip's name, if there is one).
   - Years are in the Buddhist era (พ.ศ.). Place names are added when milestone `location-in-video` is done.

The owner's words:
- "ก" to the first question: fresh plan, days in order, even shares.
- To the length: "อยากได้แบบ vlog เล่าเรื่องด้วย เอาเสียงคนคุยกันในคลิป จะเอาไว้ดูในอนาคตตอนลูกโต ตอนเราแก่ ไม่ใช่แค่ไฮไลน์" ("I want a storytelling vlog too, with the voices of people talking in the clips, to watch in the future when the kids grow up and when we're old, not just highlights").
- "แบบ ค และเพิ่มตัวเลือกแบบรายวันด้วย ไม่ใช่แค่รวมวัน" ("C, and add an option for each day too, not only the whole trip"): no set length, and a one-day story vlog as well.
- "ก" to the title and the day marks.
- "ค เป็น default. เลือกใส่เพลงได้" ("C as the default, with music as an option"): whole sentences and the clips' own sound by default, music on request.

## Consequences

- **It waits for Thai speech.** Without a Thai transcript, AutoCut cannot find where a sentence ends, or tell talk from noise. The build is blocked by ticket `thai-speech` (#28).
- **`direct` needs a second way to cut.** In the story vlog, a talk slot lasts as long as the talk, and the shots between are cut without a beat grid. The default has no music. Without the music, the cuts lose their beat, and the edit has to carry the pace through the shots alone.
- **The length limit goes up.** A trip of several days can run past 5 minutes, so `seconds` must go above 300. Long exports take longer to render and to check.
- **`day_split.py` gets a choice of video per day:** the highlight reel, the story vlog, or both. The trip video is a story vlog over every day's files.
