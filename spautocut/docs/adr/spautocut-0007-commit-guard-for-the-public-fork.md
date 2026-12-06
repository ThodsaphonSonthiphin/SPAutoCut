# A local commit guard stops secrets, personal details and footage reaching the public fork

```mermaid
flowchart TD
    Q{"What stops secrets, personal details and family footage<br/>being published in the public fork?"} -->|chosen| A["Two gates: GitHub push protection (on)<br/>+ a pre-commit hook in spautocut/githooks:<br/>gitleaks, home folder and git email in added lines,<br/>camera media and photos by extension"]
    Q -->|rejected| B["GitHub push protection alone:<br/>knows provider tokens only;<br/>photos, home paths and the email go through"]
    Q -->|rejected| C["Push protection + gitleaks only:<br/>secrets caught, but footage, home paths<br/>and the email still go through"]
```

**Status:** accepted 2026-12-06 by the owner, on decision ticket `secrets-handling` (map ai-vlog-pipeline, issue #6).

**Why.** SPAutoCut is public. What must not leak goes beyond tokens:
- photos and videos of the family;
- this Mac's home folder, which names the user;
- the owner's email.

**What was already in place.** Checked on 2026-12-06:
- GitHub secret scanning and push protection are on for the fork. They block known provider tokens at push time.
- Generic (non-provider) patterns are off.
- `.gitignore` ignores `*.mp4`, `*.mov`, `*.m4v`, `*.mkv` and `*.webm`. It does not cover `.OSV`, `.LRF`, `.insv`, `.jpg`, `.heic` or `.dng`.

**The guard.** `spautocut/githooks/pre-commit` is a Python script (ADR `spautocut-0003`). It checks only what is staged:
1. **Secrets:** `gitleaks git --pre-commit --staged --redact` (gitleaks 8.30.1, MIT, from Homebrew).
2. **Personal details:** no added line holds the home folder (`~`) or the committer's `git config user.email`. Both are read when the hook runs and are never written into the repo.
3. **Footage:** no staged file has a camera or photo extension: `.osv .lrf .insv .insp .jpg .jpeg .heic .heif .dng .mp4 .mov .m4v .mkv .webm .lrv .thm`. Upstream tracks 64 `.png` files and no camera media, so PNG is allowed.

It prints each problem as `file:line` and stops the commit. `git commit --no-verify` is the only bypass, and it is for a reviewed false alarm.

**Tested on 2026-12-06.** Four kinds of bad content were staged:
- a fake Google client secret;
- this Mac's home path;
- the git email;
- a `.jpg`.

The hook stopped all four and passed a clean file.

**Set-up per checkout.** None of it edits an upstream file:
- `git config core.hooksPath spautocut/githooks`.
- The camera and photo extensions are also added to `.git/info/exclude`, so `git status` does not offer them. That file is local and not pushed. The root `.gitignore` belongs to upstream (ADR `spautocut-0001`).

## Consequences

- **A new checkout needs the two set-up steps above and `brew install gitleaks`.** Without gitleaks the hook still runs checks 2 and 3, and it stops the commit, saying gitleaks is missing.
- **Commits made through Claude Code go through the same hook.**
- **Merges of upstream happen on GitHub** (ADR `spautocut-0002`) and do not run the local hook. Upstream content is not ours to filter.
