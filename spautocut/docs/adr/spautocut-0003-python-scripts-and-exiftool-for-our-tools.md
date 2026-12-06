# Our tools are Python scripts that drive AutoCut and exiftool from outside

```mermaid
flowchart TD
    Q{"What language are the pipeline driver<br/>and the GPS tools written in?"} -->|chosen| A["Python 3 scripts in spautocut/.<br/>They call filmcraft-cli / MCP and exiftool -ee,<br/>then write places into each clip with metadata.set"]
    Q -->|rejected| B["Rust in our own Cargo workspace:<br/>we would re-implement the djmd, Insta360 0x700<br/>and ©xyz GPS parsers that exiftool already has"]
    Q -->|rejected| C["zsh shell scripts:<br/>simple glue, but awkward for JSON<br/>and branching logic"]
```

**Status:** accepted 2026-12-06 by the owner, on decision ticket `code-layout` (map ai-vlog-pipeline, issue #5).

**What the tools do.** The pipeline driver imports a day's footage, runs `direct`, exports 9:16 and 16:9, and uploads the result. The GPS tool reads where each clip was filmed. Both are Python 3 scripts in `spautocut/`.

**Why this works without changing AutoCut.** The scripts drive AutoCut through its existing surfaces: `filmcraft-cli`, MCP and the control channel, as shown in autocut-code-study, issue #4. GPS comes from `exiftool -ee`. ExifTool 13.39 or later already decodes DJI `djmd` GPS, the Insta360 GPS record `0x700`, Samsung's `©xyz` and EXIF GPS (gps-sources, issue #20). The scripts store the result in each item's `metadata["Location"]` through `metadata.set`. The showcase lower third already reads that key. No AutoCut code changes, and no GPS parsers of our own.

**Why not Rust.** We would write by hand parsers that exiftool already ships. **Why not shell.** It handles JSON and branching logic poorly.

## Consequences

- Runtime dependencies on this Mac: Python 3 (3.14 today) and exiftool 13.39 or later (13.55 today). FrameAtlas already needs Python.
- Rust is used only where an upstream file must change, under ADR `spautocut-0001`. An example is a native `.OSV` reader, if ticket `dji-360-approach` chooses one.
- Upstream's never-crash and clean-room rules bind upstream code. They do not bind these scripts. The scripts must still keep secrets and personal details out of the public repo (AGENTS.md:156-158).
