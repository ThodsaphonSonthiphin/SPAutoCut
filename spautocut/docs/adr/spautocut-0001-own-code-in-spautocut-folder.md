# Our code lives in spautocut/; upstream files are edited only when unavoidable

```mermaid
flowchart TD
    Q{"Where does SPAutoCut's own code go?"} -->|chosen| A["All new code and docs in spautocut/.<br/>Upstream files edited only when the feature<br/>cannot work otherwise, kept small.<br/>Never crates/engine/src/commands.rs"]
    Q -->|rejected| B["Edit AutoCut's code wherever convenient:<br/>conflicts on almost every Sync fork,<br/>commands.rs alone had 47 upstream commits in 30 days"]
    Q -->|rejected| C["Never edit upstream files:<br/>no conflicts ever, but no native .OSV reader;<br/>it would decide dji-360-approach in advance"]
```

**Status:** accepted 2026-12-06, decided by the owner on decision ticket `code-layout` (map ai-vlog-pipeline, issue #5). **Amended 2026-12-06:** the rule on editing upstream files, including "never `commands.rs`", is superseded by ADR `spautocut-0010`. Upstream code may now be changed anywhere when that makes the pipeline faster, fixes a bug or makes it simpler. Our own new code and docs still go in `spautocut/`.

A Sync fork conflicts only when we and upstream edit the same file. New files never conflict, wherever they live. Upstream is busy: 296 commits in the 30 days to 6c87ef6e. The autocut-code-study ticket (issue #4) showed that the whole flow can be driven from outside through the CLI, MCP or the control channel: import a day, cut 9:16 and 16:9, upload to Google Photos. Only reading new camera data needs upstream code changes: the `.OSV` format and GPS in video files. The files involved change rarely: `codecs/mp4.rs` 4 commits, `isobmff` 2–5, `media/lib.rs` 5, `media_date.rs` 0. So our pipeline, scripts and docs go in `spautocut/`. An edit to an upstream file is allowed only for a feature that cannot work otherwise, and is kept as small as possible. We never add commands to `crates/engine/src/commands.rs`.

## Consequences

- A new Rust crate under `crates/` is avoided where possible. It would need rows in `xtask` LAYERS, `Cargo.toml` and `Cargo.lock`, which are all shared files that upstream edits often.
- Upstream-file edits that are general and meet upstream's rules (clean-room, no vendor product names, permissive licences; AGENTS.md:109-117, 160-161) are candidates to offer upstream. That is decided on ticket `upstream-sync`.
