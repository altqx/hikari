---
status: accepted
amends: 0028, 0030, 0035
---

# Accounts, settings sync, cloud styles and GitHub cloning

On 2026-12-04 altqx settled HikariSub's account system in grilling rounds Q1003–Q1017 and Q1028–Q1038 on [#1668](https://github.com/altqx/hikari/issues/1668). HikariSub adds optional GitHub-backed accounts for cross-machine settings and plugin sync, up to 100 Cloud styles, and starting a Project by cloning a GitHub repository. The primary-source prior art is in [accounts-and-sync.md](../research/accounts-and-sync.md), and the wire protocol, schemas, crate seams and UI surfaces are specified in [accounts.md](../accounts.md). Where this record and the specification differ, the specification wins on detail and this record on intent.

Because Zed has no settings or extension sync, HikariSub follows Zed's design for sign-in and the title-bar account menu (without any AI features), and follows VS Code Settings Sync for optimistic concurrency, per-setting merge, conflict handling and revision history.

## Optional sign-in and identity

Q1003, Q1004, Q1014, Q1028, Q1029:

- **GitHub sign-in only (Q1003).** There are no password accounts or other identity providers in v1.
- **Strictly optional (Q1004).** Every editing, rendering, plugin, AI and source-control feature works completely offline and signed out.
- **Zed-style browser flow, RFC 8252 loopback + PKCE (Q1014, Q1028).** Clicking **Sign in** binds an ephemeral `127.0.0.1:0` HTTP listener and opens the system browser to `accounts.hikarisub.org`, which performs the GitHub OAuth exchange server-side (keeping the GitHub client secret off user machines) with **profile read only** (`read:user`), then returns a single-use authorization code to the loopback callback. The desktop app redeems the code over HTTPS with its PKCE S256 verifier for a HikariSub session token. The GitHub identity token is discarded immediately after reading `/user`.
- **Non-roaming OS keychain storage (Q1029).** Account tokens live exclusively in the local machine's credential store and never roam: `CredWriteW` with `CRED_PERSIST_LOCAL_MACHINE` on Windows (not DPAPI `FileKeyStore` under `%APPDATA%` and not `CRED_PERSIST_ENTERPRISE`), `oo7` Secret Service on Linux, and `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` without `kSecAttrSynchronizable` on macOS. There is never a plaintext file fallback.
- **Title-bar account button and menu (Q1014).** Placed at the right of the title bar: **"Sign in"** when signed out, **"Signing in…"** with Cancel during login, or the user's circular **avatar** when signed in. The menu contains **Sync**, **Cloud styles**, **Manage account**, and **Sign out** — zero AI features.

## Opt-in sync, scope and plugin trust

Q1005–Q1008, Q1030:

- **Opt-in once after sign-in (Q1005).** Signing in presents a single prompt with one checkbox per syncable data kind, all ticked by default. Sync never runs until the user confirms.
- **What syncs (Q1007, Q1008):**
  - settings (`settings.toml`, excluding machine-local and trust keys);
  - shortcuts (`hotkeys.toml`);
  - saved layouts (`layouts.json`, Yours tier);
  - personal snippets and node-effects library (`node-effects/`, without Lua trust grants);
  - karaoke, template, shift-times, postprocessor and dialog presets;
  - personal style catalogues (`catalogs/`, Yours tier);
  - plugins: installed plugin list, on/off state and non-secret plugin settings.
- **What never syncs (Q1006):** secrets (AI keys, plugin secrets, Host tokens, account tokens), settings marked "this machine only" (including `GIVEN_HERE_ONLY` trust lists `trust.folders` and `trust.hssLua`, device selections, local paths and `privacy.usageDataId`), recent files (`recent.*`), and session/window state (`state.json`, open tabs, autosaves, dialog memory).
- **Plugin trust is never bypassed (Q1008, Q1030, amends [ADR 0028](0028-the-plugin-marketplace.md)).** Missing marketplace plugins download from the signed marketplace index (`marketplace.hikarisub.org`). Author key pinning, minisign verification, revocation checks and permission prompts always run on every machine. Restricted plugins requesting no extra permissions install automatically after signature and key-pin verification; plugins requesting permissions, full trust, or a changed author key pause for user approval in the normal install review before enabling. File-installed (Unverified) plugins are listed in the synced inventory as read-only entries and are never uploaded or auto-installed.

## Cloud styles

Q1009 (amends [ADR 0030](0030-open-a-folder-as-a-project.md)):

- **100-style cap.** Each account may store up to **100 Cloud styles**, enforced server-side.
- **Content.** Each Cloud style stores a full ASS v4+ style (all 23 positional fields) plus the list of its referenced font family names. Font files are never uploaded.
- **Style manager tier.** Cloud styles appear as a **Cloud** tier in the Style manager alongside **This file**, **Project** and **Yours**, using the existing missing-font fallback warning when a referenced font is not installed on the current machine.

## Concurrency, merge, conflicts and history

Q1010, Q1031, Q1034:

- **Optimistic concurrency (Q1031).** Every sync write sends `If-Match: <etag>`. The server rejects mismatched ETags with HTTP `412 Precondition Failed`.
- **Client-side per-setting merge (Q1010).** Clients keep a local last-sync base snapshot and run a per-key / per-item 3-way merge using per-entry timestamps; the newest change wins for clean merges.
- **Visible conflict resolution (Q1034).** When edits conflict incompatibly, HikariSub shows a visible **"Sync conflict"** notice offering **Keep this machine's**, **Keep the other's**, and **Compare**.
- **20-version history (Q1010).** The server retains the 20 most recent encrypted snapshots per data kind per account, inspectable and restorable from Manage account.
- **Reset sync (Q1034).** Replaces remote state with this machine's local state under a new sync epoch, letting other machines re-base cleanly.

## Cloudflare service and envelope encryption

Q1011, Q1012, Q1033, Q1038 (replacing Q1032 and Q1035):

- **Hosting (Q1011).** A dedicated service at `https://accounts.hikarisub.org` built on **Cloudflare Workers, D1 and R2**, in the same Cloudflare account as `hikarisub.org` and `marketplace.hikarisub.org`, developed in a separate public MIT repository (`altqx/hikari-accounts`). Free for users.
- **Envelope encryption at rest (Q1012, Q1038).** Each account gets a unique CSPRNG 256-bit AES-GCM Data Encryption Key (DEK), wrapped by a versioned master Key Encryption Key (KEK) kept in **Cloudflare Secrets Store**. All user payloads, Cloud styles, encrypted profile fields and 20-version history snapshots are stored encrypted in R2 and D1 using AES-256-GCM with per-write random 96-bit IVs and AAD binding account, kind, object and version.
- **No passphrase or recovery key (Q1038).** Because our service holds the wrapped account keys and decrypts data in Worker isolate memory while serving authenticated requests, **this is not end-to-end encryption**, and the privacy page states so plainly.
- **Server visibility (Q1033).** Plaintext D1 metadata holds only counts, byte sizes, ETags, timestamps and quotas (including the 100-style cap and 20-version history limit). Plaintext user data is never logged or persisted unencrypted.

## Data rights and telemetry isolation

Q1015, Q1016:

- **Download my data and Delete my account (Q1015).** Available from **Manage account**. Export decrypts and streams a complete archive of account metadata, latest synced resources, history snapshots and Cloud styles. Deletion destroys the wrapped DEK (immediate cryptographic erasure) and removes all D1 rows, sessions and R2 objects.
- **Strict isolation from analytics and crash reporting (Q1016).** Account IDs, GitHub IDs, handles and tokens are never linked to `privacy.usageDataId` (`hikari-telemetry`) or crash reports (`hikari-crash-report`). Sign-in requests never transmit a system, install or telemetry ID, and crash log scrubbing redacts account bearer tokens.

## GitHub repository cloning

Q1013, Q1028 (amends [ADR 0030](0030-open-a-folder-as-a-project.md), [ADR 0035](0035-source-control-is-built-in-and-runs-the-git-cli.md)):

- **Clone repository…** on Home and in **File** lists the signed-in user's GitHub repositories with live search or accepts any pasted Git URL, clones into a chosen folder, and opens that folder as an untrusted Project (per ADR 0030).
- **Private repos via read-only GitHub App (Q1013, Q1028).** Private repositories are accessed through a separate GitHub App granted **`Contents: read`** and **`Metadata: read`** only, installed on first use. Sign-in itself never asks for repository permissions.
- **Askpass delivery, read-only boundary.** The GitHub App's expiring `ghu_` token reaches `git clone` through HikariSub's existing `AskpassBridge` (`GIT_ASKPASS`, ADR 0035), scoped strictly to `github.com` HTTPS, without passing through user credential helpers. Commit, push, pull and pull requests stay with Source Control's Host accounts (ADR 0035).

## Implementation order

Q1017. Plugin API, plugin and protocol versions stay 1.

1. Design gate: research note, ADR 0041 and `docs/accounts.md` specification (this record).
2. Cloudflare service (`altqx/hikari-accounts`) + Sign-in, non-roaming keychain, title-bar button and account menu.
3. Settings and user-data sync + 20-version history + Sync conflict UI + Reset sync.
4. Cloud styles tier in the Style manager (100-style cap).
5. Plugin sync (with key pinning and permission prompts enforced).
6. GitHub Clone repository… + `Contents: read` GitHub App + askpass integration.

## What changes

- `CONTEXT.md` adds **HikariSub account** and **Cloud style**, and clarifies **Host account** for ADR 0035's per-Host source-control sign-ins.
- `docs/README.md` indexes Accounts, ADR 0041 and the accounts research note.
- `hikari-os-hooks` exposes a dedicated non-roaming `local_only_key_store()` seam so account tokens never land in roaming DPAPI `%APPDATA%` files on Windows.
- A new pure-Rust crate `hikari-accounts` (`#![forbid(unsafe_code)]`) and GPUI crate `hikari-accounts-ui` own account state, sync, cloud styles and clone-app auth without coupling core document or telemetry crates to accounts.
