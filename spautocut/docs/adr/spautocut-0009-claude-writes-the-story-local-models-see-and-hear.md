# Claude writes the story and the edit plan; local models see, hear and render

```mermaid
flowchart TD
    Q{"Which work runs on local models,<br/>and which goes to Claude?"} -->|chosen| A["Claude plans: story, shot order, title,<br/>Thai text, from the shot index as text.<br/>Local: scene index, speech, faces, render.<br/>Only text leaves the Mac, never pictures"]
    Q -->|rejected| B["All local, qwen3:8b directs:<br/>nothing leaves the Mac, but stilted Thai,<br/>2 min at 9.5 tokens/s and 6.9 GB held"]
    Q -->|rejected| C["qwen3:8b first, Claude on request:<br/>two paths to keep working,<br/>and the first pass keeps B's faults"]
```

**Status:** accepted 2026-12-06 by the owner, on decision ticket `model-split` (map ai-vlog-pipeline, issue #12).

**What AutoCut does today.** Checked in the fork's code on 2026-12-06:
- `filmcraft-cli direct` calls an Ollama model at one place only: the director. It uses `script_model` (qwen3:8b), else `llm_model` (phi4-mini), and falls back to rules when there is no model (`crates/autocut/src/host.rs:640-654`, `crates/autocut/src/director.rs:2708-2720`). The director writes the shot list, the title and the mood.
- Every other step runs in-process, with no Ollama:
  - the scene index: TransNetV2, Qwen3-VL 2B, SigLIP 2, CLIP aesthetic;
  - speech: silero, Whisper;
  - moments and cutout;
  - procedural music;
  - QA.
- AutoCut has no Anthropic client. The supervision loop is the MCP caller (Claude) planning with the command tools when a report says `needsSupervisor` (`crates/autocut/README.md`).
- `direct` takes no plan from outside: there is no `plan` key in `DIRECT_PARAMS` (`crates/engine/src/autocut.rs:695`). Its `dryRun` returns the candidates and the plan. `revise` with `previous` rebuilds from an edited plan, but it needs a non-empty notes string.

**The split.**
- **Local, on the Mac:**
  - looking: the scene index, captions, aesthetic scores, faces;
  - listening: VAD and speech-to-text (model chosen on ticket `thai-speech`, #28);
  - measuring, rendering, QA.
- **Claude, through Claude Code, which already drives the pipeline:**
  - reads the shot index as text: clip, time, caption, scores, transcript;
  - writes the story, the shot order and lengths, the title and the Thai on-screen text;
  - AutoCut builds the edit from that plan.

**What leaves the Mac.** Text only: shot captions, times, scores and transcripts. Pictures and video never leave. The captions can describe the children (for example "a girl in a number 6 shirt plays in the stream"). The owner accepted that this text reaches Anthropic.

**Why.**
- The vlogs are spoken in Thai, and the product is the story. A local 8B model writes stilted Thai.
- In the memory bench (ADR `spautocut-0008`), qwen3:8b took 2 minutes to plan, at 9.5 tokens/s, and held 6.9 GB while the render ran.

## Consequences

- **AutoCut needs a way to take Claude's plan.** Options are a `plan` parameter on `autocut.direct`, or the `dryRun` → edit plan → rebuild path. Upstream edits are allowed by ADR `spautocut-0010`. Proving the hand-off on a real day is the first build task.
- **`direct` no longer needs qwen3:8b.** ADR `spautocut-0008`'s Ollama settings still apply to any local model that does run. Whether to remove qwen3:8b is left until the hand-off works.
- **A run needs Claude Code, signed in and online.** If Claude is unavailable, AutoCut's own director (qwen3:8b, or the rules) can still cut a fallback.
- **AutoCut's narration (`tts.*`) speaks `en-US` and `ml-IN` only.** A Thai voice is ticket `story-voice` (#10).
