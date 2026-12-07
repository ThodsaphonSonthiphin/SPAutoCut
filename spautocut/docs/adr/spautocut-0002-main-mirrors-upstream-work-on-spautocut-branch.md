# `main` mirrors upstream; our work lives on the `spautocut` branch

```mermaid
flowchart TD
    Q{"Which branch carries our work,<br/>and how do upstream changes come in?"} -->|chosen| B["main = pure copy of upstream, synced with the Sync fork button.<br/>Our work on branch spautocut (the default branch),<br/>updated by a PR main → spautocut"]
    Q -->|rejected| A["Everything on main:<br/>one conflict blocks every upstream update<br/>until it is resolved"]
    Q -->|rejected| C["Rebase our commits onto upstream:<br/>rewrites history and needs a force-push on every sync;<br/>upstream's AGENTS.md wants a yes before each force-push"]
```

**Status:** accepted 2026-12-06. The owner decided it on decision ticket `code-layout` (map ai-vlog-pipeline, issue #5). **Amended 2026-12-06:** ADR `spautocut-0011` supersedes the update path (Sync fork, then a pull request from `main` into `spautocut`). We no longer sync; upstream features we want are cherry-picked or ported one at a time. `spautocut` stays the default branch.

`main` holds only upstream's commits, so GitHub's **Sync fork** button on `main` always fast-forwards. All of SPAutoCut's own work (ADR `spautocut-0001`) lives on the branch `spautocut`, which is the repository's default branch. Taking upstream changes is two steps:

1. Sync fork on `main`.
2. Open a pull request from `main` into `spautocut` and merge it.

A conflict can only appear in step 2. While it waits there, `main` keeps receiving upstream fixes. This was chosen over keeping everything on `main` because one conflict there would block every later upstream update until it was resolved. Rebasing was rejected because it rewrites history and needs a force-push every time.

## Consequences

- Never commit to `main`. *(Amended 2026-12-07: `main` stays at the fork point and no pull requests go upstream; decision log, upstream-sync.)* Each pull request we offer upstream branches from `main`. Comparing `main...spautocut` shows everything that is ours.
- One-time setup:
  1. Create `spautocut` from the current `main`.
  2. Make it the default branch on GitHub.
  3. Move the decision-map pointer, now on branch `decision-map/ai-vlog-pipeline`, onto it.
