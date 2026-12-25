# Accounts, sync, cloud styles and GitHub cloning

Technical and UX specification for HikariSub's account system ([#1668](https://github.com/altqx/hikari/issues/1668), [ADR 0041](adr/0041-accounts-and-sync.md), [research](research/accounts-and-sync.md)).

The plugin API, plugin format, and protocol versions remain **1**.

---

## 1. Scope and terminology

- **HikariSub account:** A user's optional sign-in to `https://accounts.hikarisub.org`, authenticated via GitHub profile read only. Provides opt-in settings/plugin sync, up to 100 Cloud styles, and GitHub repository cloning. Contains **zero AI features** (no hosted models, no AI chat/thread sync, no AI billing).
- **Host account (ADR 0035):** A user's sign-in to a Source Control Host instance (`github.com`, `gitlab.com`, `codeberg.org`, or self-hosted) under Settings › Accounts (`src/vcs/src/hosts/sign_in.rs`). Used for push, pull, pull requests, and checks. Separate from the HikariSub account.
- **Offline-first invariant (Q1004):** No feature in HikariSub requires a HikariSub account. Signed-out and offline behaviour is unchanged.

---

## 2. Service architecture and encryption

The backend runs on **Cloudflare Workers + D1 + R2 + Secrets Store** at `https://accounts.hikarisub.org`, in the same Cloudflare account as `hikarisub.org` and `marketplace.hikarisub.org`, in its own public MIT repository (`altqx/hikari-accounts`). Free for users (Q1011).

### 2.1 Envelope encryption (Q1012, Q1033, Q1038)

All user data is encrypted at rest using per-account envelope encryption. **This is not end-to-end encryption**: the service holds the wrapped account keys and decrypts data in Worker isolate memory only while serving an authenticated request.

- **KEK (Key Encryption Key) and auxiliary Secrets Store keys:**
  - `MASTER_KEK` (`env.MASTER_KEK.get()`): versioned JSON `{ "active": 1, "keys": { "1": "<base64url-32B>" } }` holding 256-bit CSPRNG KEKs to support key rotation without downtime. Never logged or written to D1/R2.
  - `GITHUB_LOOKUP_KEY` (`env.GITHUB_LOOKUP_KEY.get()`): 256-bit CSPRNG HMAC-SHA256 key used to derive `accounts.github_user_hmac` so a D1 dump cannot resolve GitHub profiles via `https://api.github.com/user/<id>`.
  - `OAUTH_COOKIE_KEY` (`env.OAUTH_COOKIE_KEY.get()`): 256-bit CSPRNG HMAC-SHA256 key authenticating short-lived `__Host-` OAuth state cookies.
- **DEK (Data Encryption Key):** Unique 256-bit AES-GCM key generated on account creation (`crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt", "decrypt"])`). In v1, `dek_version` is locked to `1`; KEK rotation re-wraps the existing DEK with `keys[active]` (lazily on authenticated requests and via an operator batch job) without changing `dek_version` or re-encrypting R2 objects.
- **DEK wrapping (stored in D1 `accounts.wrapped_dek`):**
  - Cipher: AES-256-GCM with fresh CSPRNG 12-byte IV.
  - AAD: UTF-8 `hikari:dek:v1:<account_id>:<dek_version>:<kek_version>`.
  - Wire/storage format: base64url JSON `{ "v": 1, "kek": <u16>, "iv": "<b64u-12B>", "ct": "<b64u-48B>" }` (32-byte raw DEK + 16-byte GCM tag).
- **Blob encryption (stored in R2 and encrypted D1 columns):**
  - Plaintext is UTF-8 JSON compressed with `gzip` (when > 512 bytes; header flag records `compression: "none" | "gzip"`).
  - Cipher: AES-256-GCM with fresh CSPRNG 12-byte IV per write.
  - Binary envelope (`HKE1`, `application/octet-stream`):

```text
Offset  Size  Field
0       4     Magic: b"HKE1"
4       1     Flags: bit 0 = gzip compressed (0=raw JSON, 1=gzip JSON); bits 1..7 = 0
5       1     Reserved (0x00)
6       2     DEK version (u16 big-endian, 1 in v1)
8       12    AES-256-GCM 96-bit IV (CSPRNG)
20      N+16  AES-256-GCM ciphertext || 16-byte authentication tag
```

  - **AAD (authenticates both the 8-byte header and logical context):** `header[0..8] || utf8(context_string)` — binding `Magic`, `Flags` (`gzip` bit), `Reserved`, and `DEK version` so none can be tampered with without invalidating the GCM tag. The `context_string` per object type is:
    - Sync snapshot / history: `hikari:sync:v1:<account_id>:<kind>:<version_id>`
    - Cloud style: `hikari:style:v1:<account_id>:<style_id>:<etag>`
    - Encrypted profile fields in D1 (`accounts.profile_enc`): `hikari:profile:v1:<account_id>`
    - Ephemeral GitHub Clone App grant in D1 (`auth_codes.payload_enc`, 60 s single-use handoff only, never persisted): `hikari:authcode:v1:<account_id>:<code_hash>`

- **Plaintext visibility boundary (Q1033):** D1 stores unencrypted only operational metadata needed to serve requests and enforce quotas: `account_id` (random UUIDv4, never derived from GitHub ID), `github_user_hmac` (keyed HMAC-SHA256 of the GitHub numeric user ID for OAuth lookup without exposing the resolvable numeric ID), timestamps, sync `epoch`, `cloud_styles_etag`, resource `kind`, `etag`, `version_id`, `plaintext_bytes`, `ciphertext_bytes`, active Cloud style count (`<= 100`), and hashed session/auth tokens (SHA-256). GitHub numeric user ID, display name, GitHub handle, avatar URL, sync settings, style names, font names, and plugin lists are stored **encrypted** and decrypted only in Worker memory during an authenticated request.

### 2.2 D1 relational schema

```sql
-- Accounts: one row per GitHub user
CREATE TABLE accounts (
  id                      TEXT PRIMARY KEY,          -- random UUIDv4
  github_user_hmac        TEXT NOT NULL UNIQUE,      -- HMAC-SHA256(GITHUB_LOOKUP_KEY, "github:user:" || id)
  profile_enc             BLOB NOT NULL,             -- HKE1-encrypted { github_user_id, login, name, avatar_url }
  wrapped_dek             TEXT NOT NULL,             -- JSON { v, kek, iv, ct }
  dek_version             INTEGER NOT NULL DEFAULT 1,-- locked to 1 in v1; KEK rotation re-wraps wrapped_dek
  sync_epoch              TEXT NOT NULL,             -- random UUIDv4, rotated on Reset sync
  total_bytes             INTEGER NOT NULL DEFAULT 0,-- sum of sync_history + cloud_styles ciphertext bytes
  cloud_style_count       INTEGER NOT NULL DEFAULT 0,-- enforced <= 100 in transaction
  cloud_styles_etag       TEXT NOT NULL,             -- CSPRNG 128-bit hex, rotated on any Cloud style PUT/DELETE
  cloud_styles_updated_at INTEGER NOT NULL,          -- Unix seconds
  created_at              INTEGER NOT NULL,          -- Unix seconds
  updated_at              INTEGER NOT NULL
);

-- Short-lived PKCE authorization codes (60s TTL, single-use)
CREATE TABLE auth_codes (
  code_hash         TEXT PRIMARY KEY,          -- SHA-256 hex of opaque code
  account_id        TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  code_challenge    TEXT NOT NULL,             -- PKCE S256 challenge
  redirect_port     INTEGER NOT NULL,
  purpose           TEXT NOT NULL,             -- 'sign_in' | 'github_app'
  payload_enc       BLOB,                      -- optional HKE1 payload (60s github_app ghu/ghr handoff only)
  expires_at        INTEGER NOT NULL,
  consumed_at       INTEGER
);
CREATE INDEX idx_auth_codes_expires ON auth_codes(expires_at);

-- Sessions: per-machine opaque bearer + rotating refresh token (hashes only)
CREATE TABLE sessions (
  id                TEXT PRIMARY KEY,          -- random UUIDv4
  account_id        TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  access_hash       TEXT NOT NULL UNIQUE,      -- SHA-256 hex
  refresh_hash      TEXT NOT NULL UNIQUE,      -- SHA-256 hex
  access_expires_at INTEGER NOT NULL,          -- +1 hour
  refresh_expires_at INTEGER NOT NULL,         -- +90 days (sliding on refresh)
  created_at        INTEGER NOT NULL,
  last_used_at      INTEGER NOT NULL,
  revoked_at        INTEGER
);
CREATE INDEX idx_sessions_account ON sessions(account_id);

-- Current pointer per (account, sync kind)
CREATE TABLE sync_resources (
  account_id        TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  kind              TEXT NOT NULL,             -- settings | shortcuts | layouts | snippets_and_nodes | presets | style_catalogues | plugins
  current_version   TEXT NOT NULL,             -- monotonic ULID/UUIDv7 of latest history entry
  etag              TEXT NOT NULL,             -- CSPRNG 128-bit hex (quoted in HTTP)
  plaintext_bytes   INTEGER NOT NULL,
  ciphertext_bytes  INTEGER NOT NULL,
  updated_at        INTEGER NOT NULL,
  PRIMARY KEY (account_id, kind)
);

-- Rolling 20-version history per (account, kind), ordered and pruned by monotonic version_id DESC
CREATE TABLE sync_history (
  account_id        TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  kind              TEXT NOT NULL,
  version_id        TEXT NOT NULL,             -- monotonic ULID/UUIDv7 (lexicographically time-ordered)
  etag              TEXT NOT NULL,             -- CSPRNG 128-bit hex
  r2_key            TEXT NOT NULL,
  plaintext_bytes   INTEGER NOT NULL,
  ciphertext_bytes  INTEGER NOT NULL,
  created_at        INTEGER NOT NULL,
  PRIMARY KEY (account_id, kind, version_id)
);

-- Cloud styles (max 100 rows per account)
CREATE TABLE cloud_styles (
  account_id        TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  style_id          TEXT NOT NULL,             -- client UUIDv4
  etag              TEXT NOT NULL,             -- CSPRNG 128-bit hex
  r2_key            TEXT NOT NULL,
  plaintext_bytes   INTEGER NOT NULL,
  ciphertext_bytes  INTEGER NOT NULL,
  created_at        INTEGER NOT NULL,
  updated_at        INTEGER NOT NULL,
  PRIMARY KEY (account_id, style_id)
);

-- Pending two-step account deletion confirmation tokens (10 min TTL)
CREATE TABLE delete_tokens (
  token_hash        TEXT PRIMARY KEY,
  account_id        TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  expires_at        INTEGER NOT NULL
);
```

### 2.3 R2 object key layout

Bucket binding: `SYNC_BLOBS` (private, no public domain).

- Sync resource snapshots (latest and up to 20 historical versions):
  `v1/accounts/<account_id>/sync/<kind>/<version_id>.hke1`
- Cloud styles:
  `v1/accounts/<account_id>/styles/<style_id>/<etag>.hke1`

Every accepted `PUT` MUST generate a fresh **128-bit CSPRNG random hex `etag`** (32 lowercase hex chars, never a content hash), guaranteeing that a Cloud style update always writes to a distinct R2 key so deleting the previous `<style_id>/<old_etag>.hke1` object can never delete the newly written object on a no-op write.

Every R2 object carries custom metadata `{ "account_id": "<account_id>", "kind": "<kind|style>" }` and zero plaintext user attributes. When a write succeeds and history exceeds 20 versions for `(account_id, kind)`, the Worker prunes older rows in D1 ordered by monotonic `version_id DESC` (avoiding 1-second `created_at` ties) and deletes their R2 keys in `ctx.waitUntil(...)` (plus a daily cron trigger sweeps any orphaned R2 keys).

---

## 3. HTTP API contract (`https://accounts.hikarisub.org`)

All endpoints require TLS 1.2+. All JSON requests/responses use `Content-Type: application/json; charset=utf-8` unless noted.

### 3.1 Standard headers and error format

- **Authentication:** `Authorization: Bearer <access_token>` (omitted only on browser-initiated and unauthenticated endpoints: `/v1/auth/start`, `/v1/auth/callback`, `/v1/auth/exchange`, `/v1/auth/refresh`, `/v1/github-app/install/start`, and `/v1/github-app/callback`).
- **Client identification:** `User-Agent: HikariSub/<semver> (<os>; <arch>)` — **never** includes a machine ID, `privacy.usageDataId`, or crash ID (Q1016).
- **Concurrency headers:**
  - Responses for manifest, sync resources, and Cloud styles return a strong quoted `ETag: "<32-hex>"` generated from 128-bit CSPRNG random bytes on every accepted write (never a content hash).
  - Conditional reads accept `If-None-Match: "<etag>"` and return `304 Not Modified` with empty body when unchanged.
  - Mutations (`PUT`, `DELETE`) **require** `If-Match: "<etag>"` (or `If-None-Match: *` for first-time creation of a resource/style that does not exist yet). Missing precondition returns `428 Precondition Required`; mismatched `If-Match` OR failed `If-None-Match: *` (when the object already exists, per RFC 9110 §13.1.2) returns `412 Precondition Failed` with the current `ETag` header and `current_etag` in the JSON error body.
- **Error response envelope:**

```json
{
  "error": {
    "code": "precondition_failed",
    "message": "Resource has changed on another machine.",
    "current_etag": "9f8e7d6c5b4a3210fedcba9876543210"
  }
}
```

| HTTP | `error.code` | Meaning |
| --- | --- | --- |
| `400` | `invalid_request` | Malformed JSON, unknown `kind`, invalid PKCE/state, invalid ASS style schema |
| `401` | `unauthorized` | Missing, expired, or revoked bearer token; client refreshes or prompts sign-in |
| `403` | `forbidden` | Account mismatch or invalid deletion confirmation |
| `404` | `not_found` | Resource, version, or Cloud style does not exist |
| `412` | `precondition_failed` | `If-Match` ETag mismatch, or `If-None-Match: *` failed because object already exists (RFC 9110 §13.1.2; `current_etag` returned) |
| `413` | `payload_too_large` | Single resource exceeds per-kind byte limit or account storage quota |
| `422` | `cloud_style_limit_reached` | Attempted to create a 101st Cloud style |
| `428` | `precondition_required` | Write omitted `If-Match` / `If-None-Match` |
| `429` | `rate_limited` | Per-IP or per-account limit exceeded (`Retry-After` header included) |

### 3.2 Authentication endpoints (Zed-style loopback + PKCE S256)

1. **`GET /v1/auth/start`** *(opened in user's browser)*
   - Query params: `port=<1024..65535>&state=<b64u-16B>&code_challenge=<b64u-sha256>&code_challenge_method=S256`
   - Validates `port` (`1024..65535`) and PKCE params, generates a 128-bit `oauth_state`, sets an **HMAC-SHA256-authenticated** `__Host-hikari_oauth` cookie (`Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=600`, signed with `OAUTH_COOKIE_KEY`) binding `{ oauth_state, port, client_state, code_challenge, exp }`, and returns `302` to `https://github.com/login/oauth/authorize?client_id=<id>&scope=read:user&state=<oauth_state>&redirect_uri=https://accounts.hikarisub.org/v1/auth/callback`.
2. **`GET /v1/auth/callback`** *(GitHub OAuth redirect target)*
   - Verifies the HMAC signature, expiry, and `oauth_state` of `__Host-hikari_oauth` in constant time (and clears the cookie), exchanges GitHub `code` at `https://github.com/login/oauth/access_token` using server-side `GITHUB_OAUTH_CLIENT_SECRET`, calls `GET https://api.github.com/user` to read `{ id, login, name, avatar_url }`, and **immediately discards** the GitHub access token.
   - Computes `github_user_hmac = HMAC-SHA256(GITHUB_LOOKUP_KEY, "github:user:" || id)` and upserts `accounts` (generating a fresh DEK wrapped by `MASTER_KEK` on first sign-in; encrypting `{ github_user_id: id, login, name, avatar_url }` into `profile_enc`).
   - Inserts a 60-second single-use `auth_codes` row (`purpose = 'sign_in'`) bound to `code_challenge` and `redirect_port`.
   - Redirects browser (`302`) to `http://127.0.0.1:<port>/callback?code=<opaque_code>&state=<client_state>`.
   - The desktop app's loopback listener validates `state` in constant time, responds `302` to `https://accounts.hikarisub.org/signed-in` (a static "Signed in — you may close this tab" page), shuts down the loopback socket, and calls `/v1/auth/exchange`.
3. **`POST /v1/auth/exchange`**
   - Request: `{ "code": "<opaque_code>", "code_verifier": "<b64u-32B>", "redirect_port": 54321 }`
   - Atomically checks and consumes the code in D1 (`UPDATE auth_codes SET consumed_at = ? WHERE code_hash = ? AND purpose = 'sign_in' AND redirect_port = ? AND expires_at >= ? AND consumed_at IS NULL RETURNING account_id, code_challenge`), then verifies `SHA-256(code_verifier) == code_challenge` in constant time (rejecting replay, expiry, port mismatch, or cross-purpose `github_app` codes with `400`). Creates a `sessions` row and returns `200`:
     ```json
     {
       "access_token": "hka_...",
       "refresh_token": "hkr_...",
       "expires_in": 3600,
       "account": {
         "id": "<account_uuid>",
         "github_login": "octocat",
         "display_name": "The Octocat",
         "avatar_url": "https://avatars.githubusercontent.com/u/583231",
         "created_at": 1766678400
       }
     }
     ```
4. **`POST /v1/auth/refresh`**
   - Request: `{ "refresh_token": "hkr_..." }`
   - Atomically rotates both `access_token` and `refresh_token` in D1. Reuse of an already-rotated refresh token revokes that session immediately (`401`). Returns `200` with new `{ access_token, refresh_token, expires_in }`.
5. **`POST /v1/auth/sign-out`** *(authenticated)*
   - Revokes the calling session (`revoked_at = now`). Returns `204 No Content`.
6. **`GET /v1/me`** *(authenticated)*
   - Returns `200` with decrypted `account` profile, `sync_epoch`, `cloud_style_count`, `cloud_style_limit: 100`, `storage_bytes`, `storage_limit_bytes`.

### 3.3 Settings and user-data sync endpoints

Valid `:kind` path values: `settings`, `shortcuts`, `layouts`, `snippets_and_nodes`, `presets`, `style_catalogues`, `plugins`.

1. **`GET /v1/sync/manifest`** *(authenticated, supports `If-None-Match`)*
   - Response `200` (with `ETag`):
     ```json
     {
       "sync_epoch": "<uuid>",
       "resources": {
         "settings": { "etag": "a1b2...", "version_id": "01J...", "updated_at": 1766678400, "bytes": 4820 },
         "shortcuts": { "etag": "c3d4...", "version_id": "01J...", "updated_at": 1766678400, "bytes": 1240 }
       },
       "cloud_styles": {
         "etag": "e5f6...",
         "count": 12,
         "limit": 100,
         "updated_at": 1766678400
       }
     }
     ```
2. **`GET /v1/sync/resources/:kind/latest`** *(authenticated, supports `If-None-Match`)*
   - Fetches R2 object for `sync_resources.current_version`, unwraps DEK in memory, decrypts + verifies AAD, returns `200` with `ETag: "<etag>"`, `X-Hikari-Version-Id: <version_id>`, and the plaintext JSON payload (schema in §4). Returns `404` if `:kind` has never been synced.
3. **`PUT /v1/sync/resources/:kind`** *(authenticated, requires `If-Match: "<etag>"` or `If-None-Match: *`)*
   - Validates JSON schema and size limit, generates a fresh CSPRNG 128-bit hex `etag` and monotonic `version_id` (ULID/UUIDv7), encrypts the payload with the per-account DEK into a new `version_id` R2 object, then atomically updates `sync_resources` (`WHERE etag = ?`, or inserts when `If-None-Match: *`) and inserts into `sync_history` in D1.
   - If `If-Match` misses or `If-None-Match: *` finds an existing row, deletes the newly written R2 object and returns `412 Precondition Failed` with current `ETag` and `current_etag`.
   - Trims `sync_history` for `(account_id, kind)` to the **20 most recent** versions ordered by monotonic `version_id DESC` (Q1010), updates `accounts.total_bytes` (adding the new `sync_history` ciphertext size and subtracting any pruned versions), and schedules R2 deletion of pruned keys.
   - Returns `200` (or `201` on first create) with new `ETag`, `version_id`, `updated_at`, `bytes`.
4. **`GET /v1/sync/resources/:kind/history`** *(authenticated)*
   - Returns up to 20 version headers ordered newest-first (`version_id DESC`):
     ```json
     {
       "kind": "settings",
       "versions": [
         { "version_id": "01J...", "etag": "a1b2...", "created_at": 1766678400, "bytes": 4820 }
       ]
     }
     ```
5. **`GET /v1/sync/resources/:kind/history/:version_id`** *(authenticated)*
   - Decrypts and returns that historical snapshot (`200`) with `ETag` and `X-Hikari-Version-Id`. Restoring a historical version in the UI simply pushes the restored payload through normal `PUT /v1/sync/resources/:kind` with the current `If-Match`, preserving history monotonicity.
6. **`POST /v1/sync/reset`** *(authenticated)*
   - Request: `{ "kinds": ["settings", ...] }` (optional; empty/omitted resets all synced kinds, never touching Cloud styles).
   - Rotates `accounts.sync_epoch` (when resetting all), deletes `sync_resources` and `sync_history` rows + R2 objects for the specified kinds, and returns `200 { "sync_epoch": "<new_uuid>" }`. The calling machine immediately uploads its local state as the fresh baseline (`If-None-Match: *`); other machines detect the new `sync_epoch` in `/v1/sync/manifest`, drop their stale local base snapshots, and pull the new baseline (or prompt if they have unsynced local changes).

### 3.4 Cloud styles endpoints (max 100 per account, Q1009)

1. **`GET /v1/styles`** *(authenticated, supports `If-None-Match` against `accounts.cloud_styles_etag`)*
   - Checks `accounts.cloud_styles_etag` first (returning `304 Not Modified` without scanning `cloud_styles` rows when unchanged); otherwise decrypts and returns all Cloud styles for the account (at most 100 items, ~25–80 KB total):
     ```json
     {
       "count": 2,
       "limit": 100,
       "styles": [
         {
           "id": "550e8400-e29b-41d4-a716-446655440000",
           "etag": "7a8b...",
           "updated_at": 1766678400,
           "style": { "...": "see §4.2" },
           "fonts": ["Noto Sans", "Source Han Sans JP"]
         }
       ]
     }
     ```
2. **`PUT /v1/styles/:style_id`** *(authenticated, requires `If-Match` or `If-None-Match: *`)*
   - Validates `style_id` (UUIDv4), full 23-field ASS style, and `fonts` array (family name strings only, max 16 names, max 128 chars each; rejects binary/base64 payloads).
   - Generates a fresh CSPRNG 128-bit hex `new_etag` (and a fresh `accounts.cloud_styles_etag`).
   - On creation (`If-None-Match: *`), rejects with `412 Precondition Failed` (returning current `ETag`) if `:style_id` already exists; otherwise atomically increments `accounts.cloud_style_count` with `WHERE cloud_style_count < 100` and rotates `accounts.cloud_styles_etag` / `cloud_styles_updated_at` (if 0 rows updated because count == 100, returns `422 cloud_style_limit_reached`).
   - On update (`If-Match: "<etag>"`), checks ETag match (`412` on mismatch), writes encrypted R2 object at `v1/accounts/<account_id>/styles/<style_id>/<new_etag>.hke1`, updates D1 row + `accounts.cloud_styles_etag` / `cloud_styles_updated_at` / `total_bytes`, and removes the previous `<old_etag>.hke1` R2 object.
   - Returns `200` (or `201`) with `ETag`, `id`, `updated_at`.
3. **`DELETE /v1/styles/:style_id`** *(authenticated, requires `If-Match: "<etag>"`)*
   - Atomically deletes row in `cloud_styles`, decrements `accounts.cloud_style_count`, rotates `accounts.cloud_styles_etag` / `cloud_styles_updated_at`, updates `total_bytes`, deletes R2 object, returns `204 No Content`.

### 3.5 GitHub Clone App endpoints (read-only private repos, Q1013, Q1028)

A separate GitHub App (`hikarisub-clone`) is registered by the owner with **only** repository permissions `Contents: Read-only` and `Metadata: Read-only`, and user-to-server token expiration enabled. The HikariSub desktop client holds the user's `ghu_` / `ghr_` token pair in its local non-roaming OS keychain; our Worker acts purely as the confidential OAuth broker (holding `GITHUB_APP_CLIENT_SECRET`) and never persistently stores GitHub repo tokens in D1 or R2 (only holding the initial grant encrypted inside `auth_codes.payload_enc` for the 60-second single-use loopback handoff).

1. **`GET /v1/github-app/install/start`** *(opened in browser, unauthenticated; query: `port=<1024..65535>&state=<b64u-16B>&code_challenge=<b64u-sha256>&code_challenge_method=S256`)*
   - Validates `port` (`1024..65535`) and PKCE params, generates a 128-bit `oauth_state`, sets an **HMAC-SHA256-authenticated** `__Host-hikari_ghapp` cookie (`Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=600`, signed with `OAUTH_COOKIE_KEY`) binding `{ oauth_state, port, client_state, code_challenge, exp }`, and redirects (`302`) with `state=<oauth_state>` to `https://github.com/apps/hikarisub-clone/installations/new` (configured with "Request user authorization (OAuth) during installation" enabled so installing grants a `code` in one browser trip) or `https://github.com/login/oauth/authorize?client_id=<app_client_id>&state=<oauth_state>&...` when already installed.
2. **`GET /v1/github-app/callback`** *(GitHub App redirect target, unauthenticated)*
   - Verifies the HMAC signature, expiry, and `oauth_state` of `__Host-hikari_ghapp` in constant time (and clears the cookie).
   - Exchanges GitHub `code` using `GITHUB_APP_CLIENT_SECRET` for `{ access_token: "ghu_...", expires_in: 28800, refresh_token: "ghr_...", refresh_token_expires_in: ... }`.
   - Calls `GET https://api.github.com/user` with the returned `ghu_` token to read numeric `id`, computes `github_user_hmac`, and looks up `accounts.id` + `wrapped_dek` in D1 (rejecting with an error page if no matching HikariSub account exists).
   - Unwraps that account's DEK in memory, generates a fresh opaque `code` (`code_hash = SHA-256(code)`), encrypts the grant JSON into `auth_codes.payload_enc` using `HKE1` with AAD `header[0..8] || utf8("hikari:authcode:v1:" + account_id + ":" + code_hash)`, inserts a 60-second single-use `auth_codes` row (`purpose = 'github_app'`, `account_id`, `code_challenge`, `redirect_port`), and redirects (`302`) to `http://127.0.0.1:<port>/callback?code=<opaque_code>&state=<client_state>`.
3. **`POST /v1/github-app/exchange`** *(authenticated)*
   - Request: `{ "code": "<opaque_code>", "code_verifier": "<b64u-32B>", "redirect_port": 54321 }`
   - Atomically checks and consumes `auth_codes` in D1 (`UPDATE auth_codes SET consumed_at = ? WHERE code_hash = ? AND purpose = 'github_app' AND account_id = ? AND redirect_port = ? AND expires_at >= ? AND consumed_at IS NULL RETURNING code_challenge, payload_enc`, binding `account_id = caller_session.account_id` so a browser signed into a different GitHub account can never inject its token into another HikariSub account's session; mismatches return `403` or `400`).
   - Verifies `SHA-256(code_verifier) == code_challenge` in constant time, decrypts `payload_enc` using the caller's DEK, deletes the `auth_codes` row immediately, and returns `{ access_token, expires_in, refresh_token, refresh_token_expires_in }` once.
4. **`POST /v1/github-app/refresh`** *(authenticated)*
   - Request: `{ "refresh_token": "ghr_..." }`
   - Calls `POST https://github.com/login/oauth/access_token` with `client_id`, `GITHUB_APP_CLIENT_SECRET`, `grant_type=refresh_token`, `refresh_token`, and streams back the rotated `{ access_token, expires_in, refresh_token, refresh_token_expires_in }` without storing it.

### 3.6 Data rights endpoints (Q1015)

1. **`GET /v1/account/export`** *(authenticated)*
   - Rate-limited (1 request per 5 minutes).
   - Decrypts in memory and streams a single UTF-8 JSON document (`Content-Disposition: attachment; filename="hikarisub-account-export-<date>.json"`) containing: `exported_at`, `account` (decrypted profile + counts), `resources` (latest decrypted payload + all up-to-20 decrypted history entries per kind), and `cloud_styles` (all decrypted styles).
2. **`POST /v1/account/delete-token`** *(authenticated)*
   - Issues a 10-minute confirmation token (`delete_token`) after verifying active session; returns `{ "delete_token": "...", "confirm_handle": "<github_login>", "expires_in": 600 }`.
3. **`DELETE /v1/account`** *(authenticated)*
   - Request: `{ "delete_token": "...", "confirm_handle": "<github_login>" }`.
   - Verifies both `delete_token` and exact handle match.
   - Lists all R2 keys for `account_id`, deletes the `accounts` row in D1 first (cascading to `sessions`, `auth_codes`, `sync_resources`, `sync_history`, `cloud_styles`, `delete_tokens` and immediately destroying `wrapped_dek` for cryptographic erasure), then batch-deletes all R2 objects. Returns `204 No Content`.

---

## 4. Payload schemas and never-sync rules

### 4.1 Sync resource payloads

Every synced resource payload shares a common envelope:

```json
{
  "schema_version": 1,
  "entries": {
    "<stable_key>": {
      "value": {},
      "updated_at": 1766678400,
      "deleted": false
    }
  }
}
```

Using a map of `<stable_key> -> { value, updated_at, deleted }` across all 7 kinds gives uniform per-entry 3-way merge, tombstones (pruned after 30 days), and clean diff rendering in Compare.

| Kind | Local source (`UserFolder`) | Key (`<stable_key>`) | Value schema |
| --- | --- | --- | --- |
| `settings` | `settings.toml` (`hikari-settings`) | Setting ID (e.g. `"appearance.theme"`) | Typed JSON matching `SettingValue` (`bool`, `i64`, `string`, `string[]`). |
| `shortcuts` | `hotkeys.toml` (`hikari-hotkeys`) | `"<window>:<action>"` or `"automation:<id>"` | `{ "shortcut": "Ctrl+Shift+T", "window": "global", "name"?: "...", "script_sha256"?: "..." }` |
| `layouts` | `layouts.json` (`hikari-panel-layouts`, Yours tier) | Layout name | Saved `WorkspaceLayout` JSON object (dock split tree + panel visibility). |
| `snippets_and_nodes` | `snippets.toml` & `node-effects/*.json` (`hikari-node-effects`) | `"snippet:<name>"` or `"node:<name>"` | Snippet definition or `NodeGraph` JSON. **Lua approval flags never sync** (`lua_approved` resets to `false` on receiving machines so the Lua trust bar still triggers). |
| `presets` | `presets/` (`karaoke`, `templates`, `shift-times`, `postprocessor`, `dialogs`) | `"<category>:<name>"` | Preset body text/JSON (max 256 KB per preset). |
| `style_catalogues` | `catalogs/*.ass` (`hikari-tools` `StyleCatalogs`, Yours tier) | `"<catalogue_name>"` | `{ "styles": [ <StyleValues JSON>, ... ] }` (user-tier catalogues only; Project-tier `.hikari/catalogs/` and plugin catalogues never sync). |
| `plugins` | `plugins.json` + non-secret plugin settings (`hikari-plugin-runtime`) | Plugin ID (e.g. `"hikarisub.macro-chains"`) | `{ "source": "marketplace" \| "file", "name": "...", "version": "1.2.0", "enabled": true, "auto_update": true, "settings": { "<id>": <non-secret JSON> } }` |

### 4.2 Cloud style payload (Q1009)

Matches `hikari_subtitle::style::StyleValues` (`src/subtitle/src/style.rs`) 1-to-1, plus font family names:

```json
{
  "schema_version": 1,
  "style": {
    "name": "OP Sign",
    "fontname": "Noto Sans JP",
    "fontsize": "48",
    "primary": { "r": 255, "g": 255, "b": 255, "a": 0 },
    "secondary": { "r": 255, "g": 0, "b": 0, "a": 0 },
    "outline": { "r": 0, "g": 0, "b": 0, "a": 0 },
    "back": { "r": 0, "g": 0, "b": 0, "a": 128 },
    "bold": true,
    "italic": false,
    "underline": false,
    "strike_out": false,
    "scale_x": "100",
    "scale_y": "100",
    "spacing": "0",
    "angle": "0",
    "border_style": 1,
    "outline_width": "2",
    "shadow": "1",
    "alignment": "2",
    "margin_left": "20",
    "margin_right": "20",
    "margin_vertical": "20",
    "encoding": "1"
  },
  "fonts": ["Noto Sans JP"]
}
```

Font files (`.ttf`, `.otf`, `.ttc`, `.woff2`) are **never** uploaded. `fonts` contains family names only (primary `fontname` plus any additional family names referenced by the user's style metadata).

### 4.3 Never-sync rules (Q1006)

`hikari-settings` adds a `pub fn syncable(&self) -> bool` classification on `SettingDefinition` (`src/settings/src/schema.rs`). The following are **unconditionally excluded** from sync on both upload and download (even if present in a tampered remote blob, the client drops them before applying):

1. **All secrets:** OS keychain entries (AI provider API keys, plugin `secret: true` settings, Source Control Host tokens, HikariSub account tokens, GitHub Clone App tokens), `.hikari/credentials.toml`, MCP secret env vars.
2. **Trust & security boundaries (`GIVEN_HERE_ONLY`):** `trust.folders`, `trust.hssLua`, plugin pinned keys, plugin folder/network/full-trust grants, Lua script approvals.
3. **Machine-only settings:** Settings marked "this machine only" in schema (`src/settings/src/ids.rs` / `definitions.rs`) — hardware/OS device and rendering picks (`audio.outputHostApi`, `audio.outputDevice`, `audio.outputDeviceName`, `video.hardwareDecoding`, `video.gpuConversion`, `video.subtitleProvider`, `appearance.titleBar`), local filesystem paths (`fonts.externalDirectory`, `fontCollector.directory`, `scm.gitPath`, `mux.mkvToolNixFolder`), `privacy.usageDataId`, `updater.*` machine flags, and `account.sync.*` per-machine toggles.
4. **Recent files & session/window state:** `state.json`, everything matching `recent.*`, `starPrompt.*`, `REMEMBERED_IDS` (`src/settings/src/files.rs`), open windows/tabs, `recovery/` autosaves, `home.whatsNewClosed`, `home.aiCardClosed`.
5. **AI data:** All AI settings/providers/models/threads/budgets (no AI sync per #1668).

---

## 5. Client sync engine, merge, conflicts and plugin trust

### 5.1 Sync loop and triggers

- **Triggers:** App startup (after first window paints), debounced 5 s after a local edit to any enabled kind, periodic background manifest poll every 15 minutes while idle, and explicit **Sync now** from the Account menu.
- **Manifest check:** `GET /v1/sync/manifest` with `If-None-Match`. On `304`, stop immediately (zero R2 reads, minimal D1 work).
- **Per-kind cycle:**
  1. If `manifest.sync_epoch != local_state.sync_epoch`: another machine ran **Reset sync**. Clear local base snapshots for reset kinds; if local has unpushed edits since last sync, raise a **Sync conflict** notice; otherwise pull remote cleanly.
  2. For each enabled kind where `local_dirty || remote_etag != local_etag`:
     - Pull `GET /v1/sync/resources/:kind/latest` (if `remote_etag != local_etag`).
     - Run 3-way merge of `(base, local, remote)` (§5.2).
     - If conflicts exist: save conflict record locally, set kind status to `Conflict`, show the visible **Sync conflict** notice, and pause pushes for that kind until the user resolves it.
     - If clean merge: apply remote winners locally (atomically via `write_file_atomically`), then if merged differs from remote, `PUT /v1/sync/resources/:kind` with `If-Match: "<remote_etag>"` (or `If-None-Match: *`).
     - On `412 Precondition Failed`: re-fetch latest and retry merge up to **3 times**; if still contending, back off with jitter and retry on the next tick.
     - Persist updated `(base, etag, version_id, sync_epoch)` in `UserFolder::cache()/account/sync-state.json`.

### 5.2 Per-entry 3-way merge and conflict rule (Q1010, Q1034)

For each key `k` in `base ∪ local ∪ remote`:
- Changed on local only (`remote == base`): take `local`.
- Changed on remote only (`local == base`): take `remote`.
- Changed identically on both (`local == remote`): take either, keep newer `updated_at`.
- Changed differently on both sides (`local != base && remote != base && local != remote`):
  - **Scalar settings (`settings`, `shortcuts`):** if `|local.updated_at - remote.updated_at| > 60 s`, newest change wins automatically (Q1010). If edited concurrently within 60 s (or when both machines edited the same composite document such as a `layouts` arrangement, `snippets_and_nodes` graph, `presets` body, or `style_catalogues` style with no prior base), record an explicit **conflict entry** for `k`.
- **Conflict resolution:**
  - **Keep this machine's:** takes `local` for all conflicted keys in that kind, pushes with `If-Match: "<remote_etag>"`.
  - **Keep the other's:** takes `remote` for all conflicted keys in that kind, applies locally, updates `base`.
  - **Compare:** opens a modal listing each conflicted key with side-by-side **This machine** vs **Other machine** values and per-item **Use mine / Use other's** toggles plus **Apply resolution**.

### 5.3 Plugin sync and trust enforcement (Q1008, Q1030)

When `plugins` sync applies a remote plugin manifest on Machine B:

1. **Removed/disabled plugins:** If a previously synced marketplace plugin was toggled off or uninstalled remotely (and untouched locally), mirror the on/off toggle or uninstall locally.
2. **Non-secret plugin settings:** Filter incoming settings through the installed plugin's `Manifest::settings`, accepting only declared keys where `!setting.secret()`. Never write to `PluginSecrets` (`src/plugin-runtime/src/secrets.rs`).
3. **File-installed plugins (`source == "file"`):** Never downloaded or installed. Displayed in Plugins › Installed under a muted **"From another machine (installed from file)"** section with plugin name and version so the user knows what to sideload manually.
4. **Missing marketplace plugins (`source == "marketplace"`):**
   - Look up `<id>` in HikariSub's locally verified, minisign-signed `index.json` (`marketplace.hikarisub.org`). If absent or revoked in the signed index, skip and surface a muted notice in Plugins.
   - Download the `.hikariplugin` package and `.minisig` from `marketplace.hikarisub.org`, verify SHA-256 and minisign signature against the author's public key in the signed index, and run `InstallReview` (`src/plugin-runtime/src/installer.rs`).
   - **Strict trust boundary (Q1030):**
     - If the plugin is **Restricted** (or data-only) and requests **no extra permissions** (no network hosts, no folder grants, no `documents.all`, no programs, no unrestricted tier) and passes signature verification: pin its author public key on this machine, install it, apply its non-secret settings and synced on/off state automatically (Q1008).
     - If the plugin requests **any extra permission**, is **Unrestricted** (full trust), or its author key differs from an existing local pin (`needs_retrust`): **do not enable it automatically**. Stage it as **"Waiting for approval (synced)"** and show a non-blocking banner/badge in the Plugins panel that opens the standard install permission confirmation dialog (ADR 0028). Only once the user approves on *this* machine is the key pinned, permissions granted, and the plugin enabled.

---

## 6. User experience surfaces

All surfaces follow Quiet (`docs/ux/visual-language.md`) and Fluent `.ftl` localisation (`i18n/locales/en/accounts.ftl`).

### 6.1 Title-bar account button and menu (Q1014)

Positioned at the trailing end of the main window title bar (`src/app/src/chrome.rs`), immediately to the left of the custom window controls (minimise/maximise/close) — or at the trailing end of the menu bar row when using the system title bar (`appearance.titleBar == "system"`).

- **Signed out:** Quiet compact button labelled **"Sign in"** (with `account` glyph). Clicking launches the browser loopback sign-in flow.
- **Signing in:** Button reads **"Signing in…"**; clicking opens a tiny popover with **"Open browser again"** and **"Cancel sign-in"**.
- **Signed in:** Circular 22 px avatar button (cached locally from `avatar_url`; initials monogram fallback when offline). Shows a small `warning` dot when there is an unresolved **Sync conflict** or expired session.
- **Account popover menu** (zero AI items):
  1. Header (non-interactive): Display name (semibold) + `@github_login` (`muted`), plus one-line status (`"Synced 2 min ago"` / `"Sync paused"` / `"Sync conflict"` / `"Offline"`).
  2. **Sync** — triggers **Sync now** (or opens **Resolve sync conflict…** when conflicted; subtitle shows enabled/paused).
  3. **Cloud styles** — opens the Style manager focused on the **Cloud** tier (`"12 / 100"`).
  4. **Manage account** — opens Settings › **Account**.
  5. Separator.
  6. **Sign out** — revokes session on server, deletes local keychain entry, removes cached Cloud styles from memory/cache, leaves all local settings/files/plugins intact.

### 6.2 First-time sync opt-in prompt (Q1005)

Immediately after a fresh sign-in succeeds (once per machine), a modal dialog titled **"Turn on sync?"** appears:

- Short subtitle: `"Choose what to sync across your computers. Secrets, local paths, trusted folders, recent files and open sessions never sync."`
- Seven checkboxes, **all ticked by default**:
  - ☑ Settings
  - ☑ Shortcuts
  - ☑ Layouts
  - ☑ Personal snippets and node library
  - ☑ Karaoke and template presets
  - ☑ Personal style catalogues
  - ☑ Plugins (list, on/off state and non-secret settings)
- Buttons: **Not now** (leaves sync off; Cloud styles and GitHub cloning still work), **Turn on sync** (primary).

### 6.3 Sync conflict notice, Compare, History and Reset sync (Q1010, Q1034)

- **Sync conflict notice:** Shown in the main window's `BannerStrip` (`src/app/src/banners.rs`) with a `warning` edge whenever any synced kind enters `Conflict`:
  - Text: `"Sync conflict in <kind(s)>."`
  - Actions: **Keep this machine's**, **Keep the other's**, **Compare…**.
- **Compare dialog:** Two-column diff of conflicted keys (`This machine` vs `Other machine`), per-row radio toggle, and **Apply**.
- **Settings › Account (Manage account):**
  - Account card: avatar, name, `@handle`, **Sign out**.
  - **Sync** section: master toggle, per-kind checkboxes, **Sync now**, **History…** (opens a drawer listing the 20 server-side versions per kind with timestamp, size, preview diff, and **Restore this version**), and **Reset sync…** (confirmation dialog explaining *"Start over from this machine: replaces synced data on the server with this machine's copy"*).
  - **GitHub cloning** section: shows whether the read-only **HikariSub Repository Reader** GitHub App is connected, with **Connect private repositories…** or **Disconnect**.
  - **Your data & privacy** section:
    - Plain-language disclosure box: *"Your synced data and Cloud styles are encrypted on our servers using keys held by HikariSub, and decrypted in memory only when you request them. This is **not** end-to-end encrypted. Your account is never linked to crash reports or usage analytics."* + link to `https://hikarisub.org/privacy`.
    - **Download my data…** (downloads JSON export via `GET /v1/account/export`).
    - **Delete my account…** (danger button; fetches `delete_token`, requires typing `@handle` to confirm, calls `DELETE /v1/account`, signs out locally).

### 6.4 Cloud tier in Style manager (Q1009)

Extends `docs/ux/style-manager.md` (`src/tools-ui/src/style_manager_window.rs`):

- When signed in, the left column's catalogue picker gains a **Cloud** tier section (with `cloud` chip and `"N / 100"` count) alongside **This project** and **Yours** catalogues.
- Users can **Copy to Cloud** from **This file** or any catalogue, **Copy to this file** from **Cloud**, edit a Cloud style in the standard Style manager editor (syncing via `PUT /v1/styles/:id` with `If-Match`), and **Delete** from Cloud.
- When the account is at `100 / 100`, **Copy to Cloud** and **New cloud style** disable with tooltip `"Cloud style limit reached (100 of 100)"`.
- Missing fonts render with the existing `notice-warning` badge (`"Font not installed: shown in <fallback>"`, Q738) using the style's stored `fonts` names; font files are never uploaded.
- Offline behaviour: shows the last locally cached Cloud styles read-only with a muted `"Offline"` pill until reconnected.

### 6.5 Clone repository… from GitHub (Q1013, Q1028)

Extends `source_control.clone` (Global 5378, `docs/ux/source-control.md`, `src/vcs-panel/src/source_control/clone.rs`) on **Home** (More menu + discoverable tile/action when signed in) and **File › Clone repository…**:

- Dialog shows:
  1. **Repository URL** field (accepts any Git HTTPS/SSH URL as today).
  2. When signed in to a HikariSub account, an inline searchable **"Your GitHub repositories"** list (live filter by name/owner/description):
     - Lists the user's public repositories immediately (no extra permissions needed).
     - Shows a subtle row/button **"Include private repositories…"** until the `hikarisub-clone` GitHub App (`Contents: read`, `Metadata: read`) is installed; clicking opens the GitHub App installation flow in the browser, returns to `127.0.0.1:<port>/callback`, stores the `ghu_`/`ghr_` grant in the local non-roaming keychain, and refreshes the list with accessible private repositories (via `GET /user/installations` → `GET /user/installations/{id}/repositories`).
  3. **Parent folder**, **Folder name**, and **Trust this folder** checkbox (off by default per ADR 0030 / Q877).
  4. **Clone** (primary).
- **Clone execution & askpass:** Runs `git clone --progress` via `hikari-vcs` with `AskpassBridge` (`src/vcs/src/askpass.rs`). When cloning a private `github.com` HTTPS repository using the HikariSub clone app, `AskpassBridge` answers Git's HTTPS prompt with username `x-access-token` and the `ghu_` token (auto-refreshing via `POST /v1/github-app/refresh` if expiring within 60 s), disables user credential helpers for that run so the token is never persisted in plaintext, and never sends the token to any non-`github.com` host/redirect/submodule.
- On completion, opens the cloned folder as a **Project** (ADR 0030). Commit, push, pull, and PR operations continue to use Source Control's Host accounts (ADR 0035).

---

## 7. Client crate architecture and Wave 2 disjoint seams

To enable Wave 2 to implement the 6 streams in parallel with clean compilation boundaries and minimal merge conflicts, ownership is split into disjoint crates and modules:

| Stream | Owner crate / repo | Disjoint files / modules | Consumes (read-only contract) |
| --- | --- | --- | --- |
| **(a) Cloudflare service** | `altqx/hikari-accounts` (separate repo) | `wrangler.jsonc` (`MASTER_KEK`, `GITHUB_LOOKUP_KEY`, `OAUTH_COOKIE_KEY`, OAuth secrets), `migrations/`, `src/worker.ts`, `src/crypto.ts`, `src/auth.ts`, `src/sync.ts`, `src/styles.ts`, `src/github_app.ts`, Vitest tests | §2 & §3 HTTP/D1/R2/HKE1 spec |
| **(b) Foundation, sign-in & title bar** | `src/os-hooks`, new `src/accounts`, new `src/accounts-ui`, thin hooks in `src/app/src/chrome.rs`, `src/settings-ui/src/`, `src/crash-report/src/scrub.rs` | `src/os-hooks/src/credentials.rs` (`local_only_key_store()`), `src/accounts/src/{lib,auth,client,store,state,error}.rs`, `src/accounts-ui/src/{lib,title_bar_button,account_menu,manage_view}.rs`, Settings › Account page registration in `src/settings-ui/src/`, token-prefix scrubbing in `src/crash-report/src/scrub.rs` | `ureq`, `httparse`, `sha2`, `getrandom`, `hikari-seams::CredentialStore` |
| **(c) Settings sync, history & conflicts** | `src/settings/src/schema.rs` (`syncable()`), `src/accounts/src/sync/{mod,engine,kinds,merge,history}.rs`, `src/accounts-ui/src/sync_ui.rs`, `src/app/src/banners.rs` | Sync adapters for `settings`, `shortcuts`, `layouts`, `snippets_and_nodes`, `presets`, `style_catalogues`; opt-in dialog; Sync conflict `BannerStrip` hook in `src/app/src/banners.rs` & Compare dialog | Stream (b) `AccountClient` & `AccountState` |
| **(d) Cloud styles tier** | `src/accounts/src/cloud_styles.rs`, `src/tools/src/style_manager.rs` (Cloud tier slot), `src/tools-ui/src/style_manager_window.rs` | `CloudStyleStore`, local cache, Style manager **Cloud** tier rows/actions/100-cap UI | Stream (b) `AccountClient`; `hikari-subtitle::style::StyleValues` |
| **(e) Plugin sync** | `src/accounts/src/sync/plugins.rs`, `src/plugin-runtime/src/sync_bridge.rs`, `src/plugins-ui/src/sync_approval.rs` | Plugin manifest serializer/applier, non-secret setting filter, approval queue for permissioned/unrestricted/retrust plugins, read-only sideload rows | Stream (c) `SyncKind` trait; `hikari-plugin-runtime::installer` |
| **(f) GitHub Clone Repository** | `src/accounts/src/github_clone.rs`, `src/vcs-panel/src/source_control/clone.rs`, `src/panel-home/src/` | GitHub App install/refresh client, repo search provider, `AskpassBridge` token hook for `github.com` clone | Stream (b) `AccountClient` + `LocalCredentialStore`; `hikari-vcs::askpass::AskpassBridge` |

### Crate safety & dependency rules

- `hikari-accounts` and `hikari-accounts-ui` carry `#![forbid(unsafe_code)]`.
- Zero new cryptography or HTTP server crates are required: PKCE uses existing `sha2` + `getrandom`, loopback callback uses `std::net::TcpListener` + existing `httparse`, HTTPS client uses existing `ureq` (keeping Tokio out of GPUI's executor per ADR 0040).
- `hikari-os-hooks` adds `pub fn local_only_key_store() -> Arc<dyn CredentialStore>` returning `OsCredentialStore` directly on Windows (`CRED_PERSIST_LOCAL_MACHINE`), `OsCredentialStore` (`oo7`) on Linux, and `ThisDeviceOnly` Keychain on macOS — never wrapping `FileKeyStore` on Windows.
- `hikari-telemetry` and `hikari-crash-report` **must never** depend on `hikari-accounts`. `src/crash-report/src/scrub.rs` adds redaction patterns for `hka_`, `hkr_`, `ghu_`, and `ghr_` token prefixes.

---

## 8. Security boundaries, quotas, rate limits and privacy

### 8.1 Quotas and limits

| Limit | Value | Enforcement |
| --- | --- | --- |
| Cloud styles per account | **100** | Atomic D1 counter (`422 cloud_style_limit_reached`) |
| History versions per sync kind | **20** | Pruned in D1 + R2 on every `PUT` |
| Max single `settings` / `shortcuts` / `plugins` payload | **512 KB** plaintext | Worker validation (`413`) |
| Max single `layouts` / `snippets_and_nodes` / `presets` / `style_catalogues` payload | **2 MB** plaintext | Worker validation (`413`) |
| Max single Cloud style payload | **16 KB** plaintext | Worker validation (`413`) |
| Total encrypted storage per account (active + history + styles) | **25 MB** | D1 `accounts.total_bytes` check (`413`) |
| Loopback auth code TTL | **60 seconds**, single-use | D1 `expires_at` + `consumed_at` |
| Access token TTL | **1 hour** | D1 `sessions.access_expires_at` |
| Refresh token TTL | **90 days** sliding, single-use rotation | D1 `sessions.refresh_expires_at` |

### 8.2 Rate limits (Cloudflare Workers Rate Limiting / WAF)

- `/v1/auth/*` and `/v1/github-app/*`: **20 requests / minute / IP**.
- `/v1/sync/manifest`: **60 requests / minute / account**.
- `/v1/sync/resources/*` & `/v1/styles/*`: **60 writes / minute / account**, **120 reads / minute / account**.
- `/v1/account/export`: **1 request / 5 minutes / account**.
- `/v1/account` (`DELETE`): **3 requests / hour / account**.

### 8.3 Security & privacy checklist

- **Loopback CSRF & hijacking:** Bind strictly to `127.0.0.1:0` (never `0.0.0.0`); verify 128-bit `state` in constant time; enforce PKCE `S256` on exchange; close listener immediately after one valid callback or 120 s timeout.
- **No roaming credentials (Q1029):** Windows `CRED_PERSIST_LOCAL_MACHINE`; Linux `oo7` local keyring; macOS `ThisDeviceOnly` without `kSecAttrSynchronizable`. Never write tokens to files or logs.
- **No telemetry linkage (Q1016):** Never send `privacy.usageDataId`, machine UUID, or crash report ID to `accounts.hikarisub.org`, and never attach account ID or GitHub handle to analytics or crash uploads.
- **Plain privacy disclosure (Q1038):** Both `https://hikarisub.org/privacy` and Settings › Account state plainly that synced data and Cloud styles use server-managed envelope encryption at rest and are **not** end-to-end encrypted.
- **Token isolation:** GitHub identity OAuth token (`read:user`) is discarded on the server immediately after login; GitHub Clone App token (`Contents: read`) is delivered only via `AskpassBridge` to `https://github.com` and never exposed to plugins or AI tools.
