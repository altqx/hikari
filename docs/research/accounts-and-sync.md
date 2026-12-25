# Accounts, settings sync, keychains and GitHub cloning

Researched 2026-12-25 for [#1668](https://github.com/altqx/hikari/issues/1668) (HikariSub accounts, settings and plugin sync, cloud styles, and cloning from GitHub). Every claim below is traced to primary sources: upstream source code at pinned commits, official vendor documentation, and IETF/NIST specifications.

## Pinned sources

Each prefix below stands for the URL after it.

- `Z/` Zed `main` at `51241d456` (2026-12-24): `https://github.com/zed-industries/zed/blob/51241d4560e98778bbf56a645655652b45993e96/`
- `V/` VS Code `main` at `f5b2b95fc` (2026-12-25): `https://github.com/microsoft/vscode/blob/f5b2b95fc58245ca7c5f0b3f99eca15ae33e18fe/`
- `O/` `oo7` `main` at `be38822ac` (2026-12-10): `https://github.com/bilelmoussaoui/oo7/blob/be38822ac08b6fd64c60de1f61dc7921490f2fff/`
- Vendor and standards documentation fetched 2026-12-25: GitHub Docs (`docs.github.com`), Microsoft Learn (`learn.microsoft.com`), Apple Developer (`developer.apple.com`), freedesktop.org Secret Service Specification (`specifications.freedesktop.org/secret-service-spec/`), Cloudflare Developer Docs (`developers.cloudflare.com`), RFC 8252 (OAuth 2.0 for Native Apps), RFC 7636 (PKCE), RFC 9110 (HTTP Semantics), and NIST SP 800-38D (AES-GCM).

No third-party binaries were executed.

---

## 0. Summary

- **Zed has sign-in and a title-bar account menu, but no settings or extension sync.** Zed authenticates through GitHub via a browser flow that redirects to an ephemeral `127.0.0.1:<port>` listener, using a per-login 2048-bit RSA keypair to encrypt the returned access token in query parameters (`Z/crates/client/src/client.rs#L1438-L1536`, `Z/crates/rpc/src/auth.rs#L14-L44`). Notably, Zed passes `system_id: this.telemetry.system_id()` on `/native_app_signin` (`Z/crates/client/src/client.rs#L1481`), linking the signed-in account to telemetry — which HikariSub explicitly forbids (Q1016).
- **VS Code Settings Sync provides the proven HTTP sync protocol.** It uses a single `/manifest` endpoint with `If-None-Match` (`304 Not Modified`), per-resource endpoints with `If-Match` returning `412 Precondition Failed` on stale writes, per-setting 3-way merge on the client, explicit ignored-setting lists for machine-local values, an extension sync manifest tracking installed/disabled state, and versioned backup history (`V/src/vs/platform/userDataSync/common/`).
- **RFC 8252 + PKCE S256 improves on passing encrypted tokens in query strings.** Returning a short-lived single-use authorization code to `http://127.0.0.1:<port>/callback` and exchanging it back-channel over HTTPS with a `code_verifier` keeps credentials out of browser history and avoids adding an RSA dependency to HikariSub's Rust workspace.
- **GitHub Apps beat classic OAuth Apps for private-repo cloning.** Classic GitHub OAuth requires the broad `repo` scope (read *and* write to all private repositories) to clone private repos. A GitHub App can request `Contents: read` and `Metadata: read` alone, scoped to repositories the user selects on installation, issuing 8-hour `ghu_` user-to-server tokens with rotating `ghr_` refresh tokens. Both web flows require a `client_secret` held server-side.
- **Non-roaming OS keychain storage requires care on Windows.** HikariSub's existing `OsCredentialStore` (`src/os-hooks/src/credentials.rs`) already sets `CRED_PERSIST_LOCAL_MACHINE` (`0x2`) on `CredWriteW`, which prevents domain roaming (`CRED_PERSIST_ENTERPRISE`, `0x3`, roams). However, `app_key_store()` on Windows wraps `FileKeyStore` using `CryptProtectData` in `CurrentUser` scope inside `%APPDATA%`, and Microsoft Learn documents that `CurrentUser` DPAPI master keys roam with Active Directory roaming profiles. Account tokens must therefore use `OsCredentialStore` (`CRED_PERSIST_LOCAL_MACHINE`) directly on Windows, `oo7` Secret Service on Linux (local keyring files only), and `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` without `kSecAttrSynchronizable` on macOS.
- **Cloudflare Workers + D1 + R2 + Secrets Store comfortably host the service.** R2 gives 10 GB-month storage, 1M Class A ops, 10M Class B ops, and zero egress fees free per month. D1 gives 500 MB per DB (5 GB total) free or 10 GB per DB / 25B reads / 50M writes on Workers Paid ($5/mo), with a 2 MB max row/BLOB limit and 100 KB max SQL statement length (so encrypted payloads belong in R2 and small metadata/wrapped DEKs in D1). Workers' native `crypto.subtle` implements AES-256-GCM and AES-KW in C/Rust; Secrets Store holds the master KEK via `env.<BINDING>.get()`.

---

## 1. Zed: sign-in, localhost callback, and title-bar account menu

### 1.1 Sign-in flow (`crates/client` and `crates/rpc`)

Zed's desktop sign-in is implemented in `Client::authenticate_and_connect` / `fetch_credentials` (`Z/crates/client/src/client.rs#L1420-L1540`):

1. **Keypair generation.** Before opening the browser, Zed generates a fresh 2048-bit RSA keypair via `rpc::auth::keypair()` (`Z/crates/rpc/src/auth.rs#L14-L19`), serializing the public key as base64url-encoded PKCS#1 DER (`#L46-L56`).
2. **Loopback listener.** Zed starts a temporary `tiny_http::Server::http("127.0.0.1:0")` bound to the IPv4 loopback address on an OS-assigned ephemeral port (`Z/crates/client/src/client.rs#L1459-L1465`).
3. **Browser handoff.** Zed opens `<server>/native_app_signin?native_app_port=<port>&native_app_public_key=<pubkey>&system_id=<id>` in the system browser (`#L1467-L1485`).
4. **Server-side GitHub OAuth.** Zed's web backend performs the GitHub OAuth exchange (holding the GitHub client secret), creates a Zed user token, encrypts the access token with the client's RSA public key using RSA-OAEP-SHA256, and redirects the browser to `http://127.0.0.1:<port>/?user_id=<id>&access_token=<ciphertext>` (`#L1487-L1509`).
5. **Loopback receipt and redirect.** The local HTTP server polls for up to 100 seconds (`for _ in 0..100` with 1 s `recv_timeout`, `#L1500-L1501`), parses `user_id` and `access_token`, responds with `302 Found` redirecting the browser tab to `/native_app_signin_succeeded` (`#L1511-L1522`), and decrypts `access_token` with the in-memory RSA private key (`Z/crates/rpc/src/auth.rs#L31-L44`).
6. **Credential storage.** Zed stores `(user_id, access_token)` through `ClientCredentialsProvider` (`Z/crates/client/src/client.rs#L350-L414`), delegating to GPUI's platform `CredentialsProvider` (`Z/crates/zed_credentials_provider/src/zed_credentials_provider.rs#L77-L100`). Requests authenticate with `Authorization: <user_id> <access_token>` (`Z/crates/client/src/client.rs#L345-L347`).

**Important security and privacy observations for HikariSub:**

- **Telemetry coupling in Zed.** Line 1481 of `Z/crates/client/src/client.rs` attaches `system_id: this.telemetry.system_id()` to the sign-in URL. HikariSub must **not** replicate this field (Q1016).
- **Query-string token vs. RFC 8252 authorization code + PKCE.** Passing even an RSA-encrypted token in `http://127.0.0.1:<port>/?access_token=...` leaves ciphertext in browser history and requires pulling an `rsa` crate into the Rust workspace (not currently in HikariSub's `Cargo.toml`). Using RFC 8252 + RFC 7636 PKCE (`S256`) with a 60-second single-use authorization code returned to `http://127.0.0.1:<port>/callback?code=...&state=...` and redeemed over HTTPS `POST /v1/auth/exchange` achieves stronger interception protection (a stolen code is useless without the in-memory `code_verifier`, and the real session token never enters the browser at all) using HikariSub's existing `sha2` and `getrandom` crates.
- **State parameter (CSRF protection).** Zed relies on the RSA keypair to bind the callback; with authorization-code + PKCE, a 128-bit random `state` parameter checked in constant time on the loopback callback prevents login CSRF (RFC 8252 §8.9).

### 1.2 Title-bar account button and menu (`crates/title_bar`)

In `Z/crates/title_bar/src/title_bar.rs`:

- When signed out (`user.is_none()`), the trailing side of the title bar renders a compact **"Sign In"** button (`#L405-L410`, `#L1215-L1233`).
- While waiting for the browser callback (`is_signing_in`), it shows **"Signing in…"** with a cancel/status indicator (`#L411-L424`).
- When signed in, it renders the user's circular **avatar** as a `PopoverMenu` trigger (`#L425-L428`, `#L1235-L1298`), with an optional status dot indicator (`#L1264-L1276`).
- Zed's popover menu mixes account items with organization plan pickers and AI/Agent layout controls (`#L1247-L1315`). HikariSub keeps the title-bar trigger pattern ("Sign in" / "Signing in…" / avatar) and strips all AI, billing, and organization items (Q1014).

### 1.3 Absence of settings sync in Zed

At commit `51241d456`, Zed has no settings sync, keymap sync, or extension sync service; its account system covers authentication, collaboration, and Zed's hosted AI plans. Consequently, HikariSub follows Zed for the sign-in flow and title-bar account UX, and follows VS Code Settings Sync for the synchronization protocol and conflict model.

---

## 2. VS Code Settings Sync: protocol, concurrency, merge, and history

VS Code's Settings Sync implementation lives in `V/src/vs/platform/userDataSync/common/`.

### 2.1 HTTP API and optimistic concurrency (`userDataSyncStoreService.ts`)

VS Code models synced data as independent named resources (`SyncResource`: `settings`, `keybindings`, `snippets`, `extensions`, `globalState`, etc.; `V/src/vs/platform/userDataSync/common/userDataSync.ts#L169-L180`). Its store client (`V/src/vs/platform/userDataSync/common/userDataSyncStoreService.ts`) defines a minimal REST contract:

| Operation | Method & path | Conditional header | Purpose |
| --- | --- | --- | --- |
| Poll manifest | `GET /v1/manifest` | `If-None-Match: <manifest_ref>` | Returns `304 Not Modified` when nothing changed, or JSON mapping each resource to its latest `ref` plus a `session` ID (`#L408-L458`). |
| Read latest | `GET /v1/resource/<kind>/latest` | `If-None-Match: <ref>` | Returns `304` or body + `ETag: <new_ref>` (`#L348-L383`). |
| Write resource | `POST /v1/resource/<kind>` | `If-Match: <ref>` | Rejects stale writes with `412 Precondition Failed`; returns new `ETag` (`#L385-L405`). |
| List history | `GET /v1/resource/<kind>` | — | Returns array of `{ url, created }` version refs (`#L298-L310`). |
| Read historical | `GET /v1/resource/<kind>/<ref>` | — | Fetches one historical snapshot (`#L312-L324`). |
| Clear/Reset | `DELETE /v1/resource` (or single resource) | — | Resets remote sync data and rotates the server `session` ID (`#L326-L346`, `#L445-L454`). |

Error codes (`V/src/vs/platform/userDataSync/common/userDataSync.ts#L307-L320`) map HTTP statuses directly: `401 Unauthorized`, `403 Forbidden`, `404 NotFound`, `409 Conflict`, `412 PreconditionFailed`, `413 TooLarge`, `428 PreconditionRequired`, `429 TooManyRequests`.

When `writeResource` fails with `412 Precondition Failed`, `AbstractSynchronizer` (`V/src/vs/platform/userDataSync/common/abstractSynchronizer.ts#L328-L345`) catches `PreconditionFailed`, re-fetches the latest remote resource, re-runs the 3-way merge against the local last-sync base, and retries the write (bounded retries). If the server `session` ID changes (because another device reset sync), the client clears its cached `lastSyncUserData` base (`userDataSyncStoreService.ts#L445-L454`).

### 2.2 Three-way merge and ignored machine-local settings

- **Per-setting merge (`settingsMerge.ts`).** VS Code keeps a local copy of `lastSyncUserData` (the common ancestor from the previous successful sync). On each sync, it performs a key-by-key 3-way merge of `(base, local, remote)`. Keys changed on only one side propagate automatically; keys changed to different values on both sides produce conflicts (`V/src/vs/platform/userDataSync/common/settingsMerge.ts#L16-L21`).
- **Ignored settings.** Machine-local settings (paths, credentials, OS-specific flags, and user-configured `settingsSync.ignoredSettings`) are stripped before upload and preserved untouched from the local file on download (`settingsMerge.ts#L23-L75`).
- **HikariSub adaptation (Q1010, Q1031, Q1034).** HikariSub uses the same per-key 3-way merge with a local base snapshot, adds per-key/per-item `updated_at` timestamps so newest-change-wins can auto-resolve when appropriate, and surfaces a visible **"Sync conflict"** notice with **Keep this machine's**, **Keep the other's**, and **Compare** whenever a conflict needs user choice (or when two machines concurrently modify the same setting/item within a conflict window or produce incompatible structural edits).

### 2.3 Extension / plugin sync (`extensionsSync.ts`, `extensionsMerge.ts`)

VS Code syncs a JSON list of `ISyncExtension` records containing identifier, `disabled` flag, `installed` marker, version/pre-release flag, and per-extension state (`V/src/vs/platform/userDataSync/common/extensionsSync.ts#L42-L195`). `extensionsMerge.ts` (`#L14-L80`) computes a 3-way diff `(base -> local)` vs `(base -> remote)` producing `{ added, removed, updated }` for both local and remote, while respecting `ignoredExtensions` and `skippedExtensions` (e.g. platform-incompatible or locally skipped extensions).

For HikariSub (Q1008, Q1030), plugin sync adapts this manifest model with two stricter security invariants:
1. Sideloaded (`Source::File`) plugins are recorded as read-only inventory entries (`source: "file"`) and never uploaded as binaries or auto-installed.
2. Marketplace plugins never bypass local minisign verification, author key pinning, or permission confirmation prompts on the receiving machine.

### 2.4 Backup / version history

VS Code retains both server-side resource revisions (listed via `GET /v1/resource/<kind>`) and local pre-sync backups (`V/src/vs/platform/userDataSync/common/userDataSyncLocalStoreService.ts#L113-L130`, defaulting to 30 days / minimum 10 snapshots). HikariSub specifies **20 server-side encrypted versions of history per data kind** (Q1010), prunable deterministically inside D1 + R2 on every accepted write.

---

## 3. GitHub authentication and cloning for desktop apps

### 3.1 OAuth Apps vs. GitHub Apps (primary GitHub Docs)

Official GitHub documentation (*"Differences between GitHub Apps and OAuth apps"*, *"Generating a user access token for a GitHub App"*, *"Refreshing user access tokens"*, *"Authorizing OAuth apps"*) establishes the key architectural constraints:

| Property | GitHub OAuth App | GitHub App (user-to-server) |
| --- | --- | --- |
| Identity-only login | Supported with empty scope (public profile) or `read:user`. | Supported with zero repository permissions. |
| Client secret for web flow | Required on `POST https://github.com/login/oauth/access_token`. Must stay on our backend server. | Required on `POST https://github.com/login/oauth/access_token` (web flow) and on `refresh_token` grant. Must stay on our backend server. |
| Private repo read-only clone | **Impossible.** OAuth Apps have only `repo` (full read **and write** access to all private and public repositories, including org repos). | **Supported.** App declares `Contents: Read-only` and `Metadata: Read-only`. User installs the app on "All repositories" or "Only select repositories". |
| Token lifetime | Non-expiring until revoked. | Expiring by default: `ghu_` access token expires in **8 hours**; `ghr_` refresh token expires in **6 months** and rotates on use. |
| Listing accessible private repos | `GET /user/repos` (requires `repo` scope for private repos). | `GET /user/installations` + `GET /user/installations/{installation_id}/repositories` (returns only repositories where the app is installed and the user has access). |
| Git HTTPS clone auth | Username `x-access-token` (or login) + OAuth token as password. | Username `x-access-token` + `ghu_` user access token as password (read-only if app only holds `Contents: read`). |

**Why HikariSub uses a split identity + clone-app model (Q1003, Q1013, Q1028):**

1. **Sign-in (identity only):** Uses a GitHub OAuth App (or GitHub App with zero repo permissions) requesting **profile read only** (`read:user` — no `repo`, no `user:email` needed unless wanted; `GET /user` returns numeric `id`, `login`, `name`, `avatar_url`). Our Cloudflare Worker performs the OAuth token exchange with `client_secret`, fetches `/user` once to identify/create the HikariSub account, and discards the GitHub identity token immediately after login (our service never needs ongoing GitHub access for settings sync or Cloud styles).
2. **Private repository cloning (on-demand GitHub App):** A dedicated GitHub App configured with **`Contents: Read-only`** and **`Metadata: Read-only`** (and nothing else). On first use of private-repo listing or cloning a private repo, HikariSub opens `https://github.com/apps/<slug>/installations/new` (or the app's authorize/install URL with `state` + PKCE via `accounts.hikarisub.org`). Once installed, the user-to-server `ghu_` token can list installation repos (`GET /user/installations` → `GET /user/installations/{id}/repositories`) and authenticate `git clone` over HTTPS via `AskpassBridge` (`GIT_ASKPASS`). Because the app holds only `Contents: read`, even a compromised clone token cannot push commits, open PRs, or alter repository settings.

### 3.2 Native-app loopback OAuth (RFC 8252 & RFC 7636)

RFC 8252 (*OAuth 2.0 for Native Apps*, §7.3 & §8.1–§8.3):
- Loopback redirects **must** bind to the IP literal `127.0.0.1` (or `[::1]`), never `localhost` (which can resolve ambiguously or be shadowed in `/etc/hosts`).
- Clients **must** use an OS-assigned ephemeral port (`127.0.0.1:0`) and **must** use PKCE with `code_challenge_method=S256` (RFC 7636 §4.2).
- Custom URI schemes (`hikarisub://`) are vulnerable to URI-scheme hijacking on desktop OSes when multiple apps register the same scheme; loopback HTTP with PKCE avoids scheme registration conflicts and works identically on portable builds and Linux AppImages where `.desktop` protocol handlers may not be registered.

### 3.3 Cloning UX in VS Code and HikariSub's existing primitives

- VS Code's built-in GitHub extension (`V/extensions/github/src/remoteSourceProvider.ts#L43-L105`) lists the authenticated user's repositories (`listForAuthenticatedUser`, sorted by `updated`, `per_page: 100`) and falls back to `search.repositories(query)` when the user types a search query, letting the user pick either a repository or paste a raw URL.
- HikariSub already implements `source_control.clone` (Global 5378) in `src/vcs-panel/src/source_control/clone.rs` and `AskpassBridge` in `src/vcs/src/askpass.rs`. Today `CloneFields` lists repositories only for Source Control Host Accounts (`HostSignIns`). Extending `CloneFields` with a HikariSub-account GitHub source (public repos via login + private repos via the read-only GitHub App) reuses the exact same clone progress dialog, `AskpassBridge` loopback socket, and untrusted Project open flow (`docs/ux/source-control.md`, ADR 0030, ADR 0035).

---

## 4. OS keychain non-roaming guarantees (Q1029)

Owner decision Q1029 locks: *"Tokens live in the OS keychain on that machine only, with no roaming."*

### 4.1 Windows: `CredWriteW` vs. DPAPI `FileKeyStore`

Primary source: Microsoft Learn — `CREDENTIALW` structure (`wincred.h`), `CredWriteW` function, and *Windows Data Protection (DPAPI)*.

- **Credential Manager (`CredWriteW`):**
  - `CRED_PERSIST_SESSION` (`1`): current logon session only; lost on logoff.
  - `CRED_PERSIST_LOCAL_MACHINE` (`2`): persists across logons **only on the local computer**; explicitly **never roams** to other domain computers.
  - `CRED_PERSIST_ENTERPRISE` (`3`): persists across logons and **roams** with enterprise/domain roaming profiles.
  - Limit: `CRED_MAX_CREDENTIAL_BLOB_SIZE` is **2,560 bytes** (`5 * 512` bytes) for `CRED_TYPE_GENERIC` on Windows. Our HikariSub account session bundle (access token + refresh token + expiry + optional GitHub App token) is well under 1.5 KB (JSON ~400–900 bytes), safely within the 2,560-byte limit.
- **DPAPI (`CryptProtectData` in `FileKeyStore`):**
  - HikariSub's `src/os-hooks/src/credentials.rs` currently exposes two stores on Windows: `OsCredentialStore` (which calls `CredWriteW` with `CRED_PERSIST_LOCAL_MACHINE`) and `app_key_store()`, which returns `FileKeyStore` storing DPAPI-sealed files under `%APPDATA%\HikariSub\ai\secrets`.
  - Microsoft Learn documents that `CryptProtectData` in default `CurrentUser` scope (without `CRYPTPROTECT_LOCAL_MACHINE`) allows Active Directory roaming profiles to synchronize the user's DPAPI master keys and `%APPDATA%\Roaming` files to other domain machines — which would **violate Q1029**! (Conversely, `CRYPTPROTECT_LOCAL_MACHINE` allows *any local user* on the machine to decrypt the blob, which is weaker than per-user Credential Manager.)
- **Consequence for HikariSub:** Account tokens on Windows **must** be stored via `OsCredentialStore` (`CredWriteW` with `CRED_PERSIST_LOCAL_MACHINE`, `CRED_TYPE_GENERIC`), **never** via `FileKeyStore` under `%APPDATA%` and **never** with `CRED_PERSIST_ENTERPRISE`.

### 4.2 Linux: Secret Service (`oo7`)

Primary sources: freedesktop.org *Secret Service API Specification* v0.2, `O/client/src/dbus/collection.rs`, and HikariSub's `src/os-hooks/src/credentials.rs`.

- `oo7` (`=0.7.3` in `Cargo.toml`) speaks D-Bus to `org.freedesktop.secrets` (GNOME Keyring / KeePassXC) and `org.kde.kwalletd6` / `org.kde.kwalletd5`.
- Neither GNOME Keyring (`~/.local/share/keyrings/login.keyring`) nor KWallet (`~/.local/share/kwalletd/`) provides built-in cloud roaming. Items created via `Collection::create_item` (`O/client/src/dbus/collection.rs#L143`) with attributes `{ service: "hikarisub.account", account: "<slot>" }` stay strictly local to that machine's user keyring.
- If no Secret Service daemon is reachable (`CredentialError::Unavailable` or `Denied`), HikariSub must **never** fall back to plaintext files; it informs the user that an OS keyring is required (or offers session-only in-memory sign-in until the app closes, matching `Keep::UntilClosed` in `src/vcs/src/hosts/sign_in.rs`).

### 4.3 macOS (for cross-platform completeness)

Primary source: Apple Developer Documentation — *Keychain Services* (`kSecAttrSynchronizable`, `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`).

- `kSecAttrSynchronizable = kCFBooleanTrue` enables iCloud Keychain roaming.
- Apple documents that `kSecAttrSynchronizable` (`true`) and any `*ThisDeviceOnly` accessibility constant are mutually exclusive (`errSecParam` / `-50` if combined).
- To guarantee non-roaming local-only storage on macOS, `SecItemAdd` / `SecItemUpdate` must omit `kSecAttrSynchronizable` (or explicitly set `kCFBooleanFalse`) and set `kSecAttrAccessible` to `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`.

---

## 5. Cloudflare Workers, D1, R2, Secrets Store, and WebCrypto envelope encryption

Primary sources: Cloudflare Developer Docs (`workers/platform/limits/`, `workers/platform/pricing/`, `d1/platform/limits/`, `d1/platform/pricing/`, `r2/pricing/`, `secrets-store/`, `workers/runtime-apis/web-crypto/`), NIST SP 800-38D.

### 5.1 Service limits and pricing (verified 2026-12-25)

| Component | Free plan | Workers Paid ($5/mo base) | Key technical limits |
| --- | --- | --- | --- |
| **Workers** | 100,000 req/day; 10 ms CPU/req; hard stop | 10M req/mo + 30M CPU ms/mo ($0.30/M req, $0.02/M CPU ms overage) | 128 MB isolate memory; 100 MB max HTTP request body (Free/Pro); 30 s default wall/CPU cap on Paid (configurable up to 5 min). |
| **D1** | 5M rows read/day; 100k rows written/day; 5 GB total storage; max 500 MB/DB; 10 DBs | 25B rows read/mo; 50M rows written/mo; 5 GB included ($0.75/GB-mo over); max **10 GB/DB** | **100 KB** max SQL statement; **2 MB** max string/BLOB/row; 100 bound params/query; 30 s query timeout; single-primary SQLite semantics (strong consistency inside a Worker request / batch transaction). |
| **R2** | **10 GB-month** storage; **1M Class A** (writes/lists); **10M Class B** (reads); **$0 egress** | $0.015/GB-mo ($0.0185/GB-mo starting 2027-01-01 new / 2027-03-15 existing); $4.50/M Class A; $0.36/M Class B; **$0 egress** | Single `put` up to 5 GiB; conditional `onlyIf` (`etagMatches` / `etagDoesNotMatch`); strong read-after-write consistency. |
| **Secrets Store** | Included with Workers account | Included with Workers account | 1 store/account; 100 secrets/account; 64 KiB max per secret; bound via `secrets_store_secrets` in `wrangler.jsonc` and read asynchronously with `await env.<BINDING>.get()`. |

**Capacity math for HikariSub Accounts:**
- One active user's synced footprint (settings + shortcuts + layouts + snippets/nodes + presets + style catalogues + plugin manifest + 100 cloud styles) is typically **50–300 KB** compressed, or **1–6 MB** including 20 historical versions across all kinds.
- On the **free tier** of R2 (10 GB), that supports roughly **2,000–5,000 active users** at $0/month storage and $0 egress; on Workers Paid ($5/mo), D1's 25B reads / 50M writes and 5 GB metadata storage support tens of thousands of users before any overage.
- Storing encrypted payloads in **R2** and keeping only relational metadata, ETags, counts, byte sizes, sessions, and wrapped per-account DEKs in **D1** avoids D1's 2 MB row / 100 KB SQL statement limits and keeps D1 row sizes tiny (~200–500 bytes).

### 5.2 Envelope encryption with WebCrypto (`crypto.subtle`)

Cloudflare Workers implements the W3C Web Crypto API natively in the runtime (C++/BoringSSL), making AES-256-GCM encryption of typical 10–256 KB sync payloads complete in well under 1 ms of CPU time.

- **Key hierarchy (Q1012, Q1038):**
  - **KEK (Master Key Encryption Key):** 256-bit random key stored base64url-encoded in Cloudflare Secrets Store (`MASTER_KEK_V1`, with versioned binding or versioned JSON map for rotation). Never written to D1, R2, or logs.
  - **DEK (Per-account Data Encryption Key):** 256-bit random key generated per account via `crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt", "decrypt"])`.
  - **Wrapping:** The raw 32-byte DEK is encrypted with the KEK using **AES-256-GCM** with a random 96-bit IV (`crypto.getRandomValues(new Uint8Array(12))`) and Additional Authenticated Data (AAD) = UTF-8 `"hikari:dek:v1:" + account_id + ":" + dek_version + ":" + kek_version`. The wrapped DEK (`kek_version`, `iv`, `ciphertext+tag`) is stored in D1 `accounts.wrapped_dek`. Binding `account_id`, `dek_version`, and `kek_version` in AAD prevents cross-account or version-downgrade DEK substitution attacks.
  - **Data encryption:** Every sync snapshot, history snapshot, Cloud style payload, and encrypted user profile field is encrypted with the account's unwrapped DEK using **AES-256-GCM**, a fresh CSPRNG 96-bit IV per encryption operation, and AAD binding the 8-byte `HKE1` header (`Magic || Flags || Reserved || DEK version`) concatenated with the logical context string (`account_id`, object scope/kind, object ID, and version).
- **IV uniqueness (NIST SP 800-38D §8.2.2 & §8.3):** For random 96-bit IVs under a single AES-256-GCM key, NIST caps invocations at $2^{32}$ per key to keep collision probability below $2^{-32}$. A single user account performing 1,000 writes/day would take >11 million years to approach $2^{32}$ writes under their per-account DEK. For the shared KEK wrapping DEKs, wrapping occurs only once per account creation (or KEK rotation), remaining orders of magnitude below $2^{32}$ even at millions of accounts.
- **Memory hygiene & visibility (Q1033):** The Worker unwraps the DEK inside the isolate only while serving an authenticated request for that `account_id`, decrypts/encrypts in memory, and never logs plaintext payloads, DEKs, or OAuth tokens. Only plaintext operational metadata (object counts, encrypted/plaintext byte sizes, ETags, timestamps) lives in D1 for quota enforcement and the 100-style cap.
- **Cryptographic erasure on account deletion (Q1015):** Deleting an account deletes the `accounts` row (destroying `wrapped_dek`) before/alongside deleting all D1 child rows and R2 objects; even if an R2 object deletion retries asynchronously, the ciphertext is permanently unrecoverable once `wrapped_dek` is deleted.

---

## 6. Design implications summary

All open design questions from this research were resolved by the owner in [#1668](https://github.com/altqx/hikari/issues/1668) (Q1003–Q1017, Q1028–Q1038). The resulting decisions are recorded in [ADR 0041](../adr/0041-accounts-and-sync.md) and specified in full in [docs/accounts.md](../accounts.md).
