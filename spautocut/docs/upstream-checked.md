# Upstream checks

SPAutoCut does not sync AutoCut (ADR `spautocut-0011`). Once a month, and before a new milestone starts, upstream is read and the owner picks what to bring in (decision log 2026-12-07, upstream-sync). One row per check; the next check reads from the last row's commit: `git fetch upstream && git log --oneline <commit>..upstream/main`.

| Date | Read up to (`upstream/main`) | Taken | Skipped, and why |
|---|---|---|---|
| 2026-12-07 | `6c87ef6e` | nothing: no upstream commit since the fork point (2026-12-05) | nothing to skip |
