# SPAutoCut decision log

Decisions that are not architecturally significant. Significant ones are ADRs in `adr/`. Each row gives the question, the decision with who made it and when, and every rejected option with its reason.

| Date | Question | Decision (who) | Rejected |
|---|---|---|---|
| 2026-12-06 | Where do the fork's own documents and rules live? | The ADRs are in `spautocut/docs/adr/` and use the prefix `spautocut`. This is a sequence of its own, separate from upstream's `docs/adr/`. The decision log is this file. The fork's rules are in `spautocut/CLAUDE.md`. The root `CLAUDE.md` is not edited. (owner, ticket code-layout) | **Our ADRs in `docs/adr/`:** upstream may later add files with the same numbers. **A line in the root `CLAUDE.md` pointing to the fork's rules:** this would edit an upstream file (3 upstream commits in 30 days). The cost is that the fork's rules load only for work under `spautocut/`. |
| 2026-12-06 | Where do the Claude Code skills that drive the pipeline live? | They live in the owner's `media-workflows` plugin, in the `workflow-daily-work` repo, next to the `cut-vlog` skill. The scripts the skills call live in this fork's `spautocut/`. (owner, ticket code-layout) | **The fork's `.claude/skills/`:** the skills would be usable only inside this repo, and `.claude/` is upstream's folder (ADR spautocut-0001). **`spautocut/` as its own plugin:** one more plugin to maintain. The cost is that a change can span two repos: the skill in one, the script in the other. |
