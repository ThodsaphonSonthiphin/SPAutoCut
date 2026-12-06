# On the 16 GB Mac, Ollama holds one model at a time and lets it go 30 s after use

```mermaid
flowchart TD
    Q{"How does one day of footage run on a 16 GB Mac<br/>without the machine grinding to a halt?"} -->|chosen| A["OLLAMA_MAX_LOADED_MODELS=1 and OLLAMA_KEEP_ALIVE=30s,<br/>set at every login by a LaunchAgent;<br/>the pipeline runs its steps one after another"]
    Q -->|rejected| B["Only OLLAMA_MAX_LOADED_MODELS=1:<br/>the director's model stays 5 min after planning<br/>and overlaps the render (pressure went critical)"]
    Q -->|rejected| C["A smaller director model (phi4-mini):<br/>less memory, but likely a worse edit plan,<br/>and the overlap with the render is what hurt"]
```

**Status:** accepted 2026-12-06 by the owner, on decision ticket `memory-bench` (map ai-vlog-pipeline, issue #11).

**The bench.** Run on 2026-12-06 on an Apple M5 with 16 GB, using one sample day: 31 files, 10.2 GB, 12.1 minutes of footage from the S24 Ultra, the Action 5 Pro and three Osmo 360 clips converted to equirect. A sampler recorded memory every 2 s, plus the models Ollama reported loaded (`/api/ps`).

| | Round 1: FrameAtlas analyses the 31 files | Round 2: AutoCut `direct`, 9:16, 60 s |
|---|---|---|
| Time | 841 s | 1,136 s |
| Memory in use, peak | 14.85 GB | 15.11 GB |
| Swap | 2.9 → 8.2 GB | 4.9 → 15.5 GB |
| Memory pressure, worst | 2 (warn) | 4 (critical), 6 samples |
| Process peaks | filmcraft-cli 4.43 GB | filmcraft-cli 6.6 GB, Ollama 6.88 GB |
| Ollama models loaded | none | `qwen3:8b` only |

Round 2 had three phases:
1. **0–471 s:** AutoCut indexed the footage itself. The first critical sample came here, before any model was loaded.
2. **471–590 s:** `qwen3:8b` planned the edit in one request: 5,297 prompt tokens and 920 output tokens in 2 min, at 9.5 tokens/s.
3. **The render:** 225 s, with every frame encoded on the GPU.

**Two models were never requested at once.** The trouble was the overlap. Ollama kept `qwen3:8b` loaded for its default 5 minutes after the last request (it unloaded at 890 s). The render ran in that window, and the critical samples at 665, 725 and 737 s are the two together. AutoCut's director does not unload its model; only the dubbing path does (`crates/autocut/src/ollama.rs`, `Ollama::unload`).

**The settings.**
- `OLLAMA_MAX_LOADED_MODELS=1`: a request for a second model unloads the first instead of holding both.
- `OLLAMA_KEEP_ALIVE=30s`: a model is let go 30 s after its last request. That is long enough for the director's follow-up requests to reuse it, and short enough to free about 7 GB before the render.

They are server settings, so no upstream file changes. A LaunchAgent sets them at every login: `~/Library/LaunchAgents/local.spautocut.ollama-env.plist` runs `launchctl setenv`, and Ollama reads them when it starts. Ollama's server log confirmed both after a restart on 2026-12-06 (`OLLAMA_KEEP_ALIVE:30s`, `OLLAMA_MAX_LOADED_MODELS:1`).

**One step at a time.** The pipeline will not start AutoCut while FrameAtlas is still analysing, and will not run two AutoCut jobs at once. Each step alone peaks at about 15 GB.

## Consequences

- **If Ollama starts before the LaunchAgent at login, it misses the settings.** The pipeline, when it is built, must check the two values in Ollama's server log before a run and restart Ollama when they are missing.
- **A model is loaded again after 30 s of idling.** Loading `qwen3:8b` again takes seconds, which is small next to a 19-minute run.
- **The machine is still tight.** Swap reaches about 15 GB during a run, so other heavy apps make it slower. Running models on Google Colab was raised and set aside: family footage would leave the Mac, the owner would drive a notebook by hand, and the Mac already completes the run.
- **Moving this to another Mac** means installing the LaunchAgent again.
