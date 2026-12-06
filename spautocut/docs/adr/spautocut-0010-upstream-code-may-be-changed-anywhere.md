# SPAutoCut may change AutoCut's code anywhere, when it makes the pipeline faster, simpler or fixes a bug

```mermaid
flowchart TD
    Q{"How freely may SPAutoCut change<br/>AutoCut's own code?"} -->|chosen| A["Anywhere, commands.rs included,<br/>when it makes the pipeline faster,<br/>fixes a bug or makes it simpler"]
    Q -->|rejected| B["Anywhere, but small, each edit listed in a register<br/>and offered upstream as a PR:<br/>bookkeeping on every change"]
    Q -->|rejected| C["Keep ADR 0001: upstream only when unavoidable:<br/>workarounds like dryRun→revise,<br/>upstream bugs wait for upstream"]
```

**Status:** accepted 2026-12-06 by the owner, on decision ticket `model-split` (map ai-vlog-pipeline, issue #12). It **supersedes the upstream-edit rule of ADR `spautocut-0001`**: "upstream files are edited only when unavoidable" and "never `crates/engine/src/commands.rs`". The rest of ADR 0001 stands. Our own new pipeline, scripts and docs still go in `spautocut/`.

**Why it came up.** ADR `spautocut-0009` has Claude write the edit plan, and `autocut.direct` has no way to take one. The workaround (`dryRun`, then edit the plan, then `revise` with a non-empty note) is indirect and fragile. A `plan` parameter on `autocut.direct` is direct. The owner's rule: change any of the code when that makes the pipeline perform better, fixes a bug, or is easier.

**What still applies to every change in upstream code.** Upstream's `AGENTS.md` and root `CLAUDE.md` rules:
- never crash;
- clean-room;
- pure Rust;
- layering;
- `Tick` time;
- the quality gates (`cargo xtask ci`).

The fork's commit guard (ADR `spautocut-0007`) runs on every commit.

## Consequences

**Amended 2026-12-06:** ADR `spautocut-0011` ends syncing. The first consequence below no longer applies; upstream features are brought in one at a time.

- **"Sync fork" will conflict more often, and in busy files.** `commands.rs` alone had 47 upstream commits in the 30 days to 2026-12-05, and upstream had 296 commits in that time. Each conflict is resolved by hand when syncing (ADR `spautocut-0002`: `main` mirrors upstream, our work is on `spautocut`). Ticket `upstream-sync` (#14) decides how often to sync and what to do when a sync gets expensive.
- **No register of edits is kept.** `git log` and `git diff main...spautocut` on the files outside `spautocut/` are the record of what we changed.
- **Offering an edit upstream stays possible, case by case.** It is not required.
