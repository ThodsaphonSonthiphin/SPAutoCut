# SPAutoCut no longer syncs AutoCut; upstream is watched, and features we want are brought in one at a time

```mermaid
flowchart TD
    Q{"How does SPAutoCut take AutoCut's<br/>new work, now that we change its code freely?"} -->|chosen| A["No Sync fork merges into spautocut.<br/>Upstream is read for new features;<br/>one we want is cherry-picked or ported by hand"]
    Q -->|rejected| B["Keep syncing and fix conflicts as they come:<br/>every sync re-fights the files we changed;<br/>commands.rs alone had 47 upstream commits in 30 days"]
    Q -->|rejected| C["Fork and never look at upstream again:<br/>features and fixes we would want go unseen"]
```

**Status:** accepted 2026-12-06 by the owner, while working decision ticket `plan-handoff` (map ai-vlog-pipeline, issue #29). The owner's words: "we can modify as we want don't care sync fork anymore", and then "not sync but we will check any new feature that we interest".

**It supersedes** the update path of ADR `spautocut-0002` (Sync fork on `main`, then a pull request from `main` into `spautocut`). It also supersedes the Sync-fork consequences of ADR `spautocut-0010`. SPAutoCut is now its own line of development, and AutoCut's code may be changed anywhere (ADR `spautocut-0010`).

**How upstream is checked.** The remote `upstream` points at AutoCut.
1. `git fetch upstream`.
2. Read what is new: `git log --oneline <last checked>..upstream/main`, and upstream's `ROADMAP.md` and release notes.
3. For a feature we want, cherry-pick its commits onto a branch from `spautocut` (`git cherry-pick -x`, which records the upstream commit), or port it by hand when the code has moved apart.
4. Run the quality gates and merge it into `spautocut` like our own work.

Nothing from upstream lands without being chosen.

## Consequences

- **`spautocut` stays the default branch, and all work goes there.** `main` is no longer merged into it. Ticket `upstream-sync` (#14) decides two things: whether `main` keeps receiving Sync fork as a reading copy, and how often upstream is checked.
- **Upstream's fixes do not arrive by themselves.** A security or crash fix in a crate we use has to be noticed and brought in. That is why upstream is read on a schedule, not ignored.
- **Lint and toolchain drift is ours to fix.** One example: Rust 1.100's `needless_bool` lint in crates we never touched. Gate failures across the workspace are fixed in our code.
- **Offering our changes upstream is still possible**, case by case. It is no longer a way to shrink our differences from upstream. *(Amended 2026-12-07, ticket `upstream-sync`: no pull requests go upstream; `main` stays at the fork point; upstream is checked once a month and before a new milestone, logged in `spautocut/docs/upstream-checked.md`. See the decision log.)*
