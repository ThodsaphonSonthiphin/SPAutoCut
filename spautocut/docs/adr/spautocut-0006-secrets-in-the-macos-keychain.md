# Secrets live in the macOS Keychain, never in a file inside the repo

```mermaid
flowchart TD
    Q{"Where do the pipeline's secrets live?"} -->|chosen| A["macOS Keychain, as AutoCut already does.<br/>Our scripts read a key from it each run<br/>(security find-generic-password); setup stores it once"]
    Q -->|rejected| B["A .env file in spautocut/, git-ignored:<br/>the key sits as plain text beside the code,<br/>one ignore mistake publishes it"]
    Q -->|rejected| C["A password manager CLI (1Password):<br/>another program to install and sign in to"]
```

**Status:** accepted 2026-12-06 by the owner, on decision ticket `secrets-handling` (map ai-vlog-pipeline, issue #6).

**What AutoCut already does.** This was checked in the code at upstream 6c87ef6e:
- Google Photos tokens go in the macOS Keychain, under the item "FilmCraft Google Photos" (`crates/gphotos/src/auth.rs:3`, `crates/oauth`). An owner-only `tokens.json` (mode 0600) is used only when the Keychain is unavailable.
- The downloaded `client_secret.json` lives in FilmCraft's own folder under `~/Library/Application Support/FilmCraft/`, outside the repo.
- YouTube and Instagram are kept the same way.
- FrameAtlas needs no stored secret: the adapter fetches a session token on each connection (`apps/filmcraft-cli/src/catalog.rs:22`).
- Ollama runs locally and needs no key.

**What we add.** Any secret our own scripts in `spautocut/` need later goes in the Keychain too. The script reads it at run time and never writes it to disk. Examples are a narration service's key, or our own Google client if upload is automated. Setup stores it once with `security add-generic-password -s "SPAutoCut <service>" -a "$USER" -w`, or the script asks for it and stores it. The Keychain item name always starts with "SPAutoCut", so Keychain Access lists ours together.

**There are no secrets today.** For now the owner uploads to Google Photos by hand (decision log, 2026-12-06), so the pipeline signs in to nothing.

## Consequences

- `client_secret.json` and `tokens.json` must never be copied into the repo. ADR `spautocut-0007`'s commit guard is the backstop.
- A secret is readable only on this Mac and this user account. Moving to another Mac means storing it again.
