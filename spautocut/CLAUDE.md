# SPAutoCut — rules for this fork

SPAutoCut is a public fork of AutoCut. Everything in this `spautocut/` folder is ours; the code outside it came from upstream and is now ours to change too. We no longer Sync fork: upstream is watched, and a feature we want is cherry-picked or ported by hand (ADR `spautocut-0011`). Upstream's root `CLAUDE.md` and `AGENTS.md` still apply on top of these rules.

## Where our code goes

- **New things live in `spautocut/`**: scripts, the pipeline that drives AutoCut, and our docs. See ADR `spautocut-0001`.
- **Upstream code may be changed anywhere, `crates/engine/src/commands.rs` included**, when the change makes the pipeline faster, fixes a bug or makes it simpler (ADR `spautocut-0010`, which supersedes that part of `spautocut-0001`). Upstream's `AGENTS.md` rules and quality gates apply to every such change. Lint and toolchain failures anywhere in the workspace are ours to fix.

## Secrets and the public repo

- **Secrets go in the macOS Keychain** (items named `SPAutoCut <service>`), never in a file in the repo (ADR `spautocut-0006`).
- **A pre-commit hook guards every commit** (ADR `spautocut-0007`). It blocks secrets (gitleaks), the home folder, the git email, and camera media and photos. Set it up once per checkout with `git config core.hooksPath spautocut/githooks` and `brew install gitleaks`. Never bypass it with `--no-verify` unless the owner has reviewed the false alarm.

## Our documents

- **ADRs** go in `spautocut/docs/adr/`, named `spautocut-NNNN-<slug>.md`. This sequence is separate from upstream's `docs/adr/`. Cite ADRs as `spautocut-NNNN`.
- **Smaller decisions** are rows in `spautocut/docs/decisions.md`.
- **The decision map** for this work is on GitHub Issues: ThodsaphonSonthiphin/SPAutoCut#1, with a pointer file at `docs/decision-map/ai-vlog-pipeline/map.md`.
