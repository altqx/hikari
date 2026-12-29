use std::fmt;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

const ACCOUNT_CACHE_SUBDIR: &str = "account";
const AVATAR_CACHE_FILE: &str = "avatar.img";

/// Authenticated HikariSub user profile returned by the accounts service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub id: String,
    pub github_login: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub created_at: u64,
}

impl AccountProfile {
    /// Display name when non-empty, otherwise the GitHub handle.
    pub fn best_name(&self) -> &str {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.github_login)
    }

    /// One- or two-character monogram for offline avatar fallback.
    pub fn initials(&self) -> String {
        let name = self.best_name();
        let mut parts = name
            .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.'))
            .filter(|part| !part.is_empty());
        let first = parts.next().and_then(|p| p.chars().next());
        let second = parts.next().and_then(|p| p.chars().next());
        let mut out = String::new();
        if let Some(ch) = first {
            out.extend(ch.to_uppercase());
        }
        if let Some(ch) = second {
            out.extend(ch.to_uppercase());
        } else if out.is_empty() {
            out.push('?');
        }
        out
    }
}

/// Account metadata and quota snapshot returned by `GET /v1/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSummary {
    pub account: AccountProfile,
    #[serde(default)]
    pub sync_epoch: String,
    #[serde(default)]
    pub cloud_style_count: u32,
    #[serde(default = "default_cloud_style_limit")]
    pub cloud_style_limit: u32,
    #[serde(default)]
    pub storage_bytes: u64,
    #[serde(default)]
    pub storage_limit_bytes: u64,
}

const fn default_cloud_style_limit() -> u32 {
    100
}

/// Current sign-in lifecycle state of the HikariSub account.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AccountStatus {
    #[default]
    SignedOut,
    SigningIn {
        authorize_url: String,
    },
    SignedIn(AccountProfile),
}

/// High-level sync badge surfaced in the title bar and account menu by sync consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncBadgeStatus {
    #[default]
    Off,
    Idle {
        last_synced_at: Option<u64>,
    },
    Syncing,
    Paused,
    Conflict,
    Offline,
    SessionExpired,
}

impl SyncBadgeStatus {
    /// Whether the title-bar avatar should show a warning indicator.
    pub const fn needs_attention(self) -> bool {
        matches!(self, Self::Conflict | Self::SessionExpired)
    }
}

/// Disk-backed cache for the signed-in user's avatar image under the cache directory.
#[derive(Debug, Clone, Default)]
pub struct AvatarCache {
    cache_dir: Option<PathBuf>,
}

impl AvatarCache {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        Self { cache_dir }
    }

    pub fn account_cache_dir(&self) -> Option<PathBuf> {
        self.cache_dir
            .as_ref()
            .map(|dir| dir.join(ACCOUNT_CACHE_SUBDIR))
    }

    pub fn avatar_path(&self) -> Option<PathBuf> {
        self.account_cache_dir()
            .map(|dir| dir.join(AVATAR_CACHE_FILE))
    }

    pub fn load_cached(&self) -> Option<Vec<u8>> {
        let path = self.avatar_path()?;
        fs::read(path).ok().filter(|bytes| !bytes.is_empty())
    }

    pub fn save_cached(&self, bytes: &[u8]) -> std::io::Result<()> {
        let Some(dir) = self.account_cache_dir() else {
            return Ok(());
        };
        fs::create_dir_all(&dir)?;
        let target = dir.join(AVATAR_CACHE_FILE);
        let tmp = dir.join("avatar.img.tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &target)?;
        Ok(())
    }

    pub fn clear(&self) {
        if let Some(dir) = self.account_cache_dir() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Observable client-side state for the user's HikariSub account, avatar cache, and badges.
pub struct AccountState {
    status: AccountStatus,
    sync_status: SyncBadgeStatus,
    cloud_style_usage: Option<(u32, u32)>,
    avatar_bytes: Option<Vec<u8>>,
    avatar_cache: AvatarCache,
}

impl fmt::Debug for AccountState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountState")
            .field("status", &self.status)
            .field("sync_status", &self.sync_status)
            .field("cloud_style_usage", &self.cloud_style_usage)
            .field("has_avatar", &self.avatar_bytes.is_some())
            .finish()
    }
}

impl AccountState {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        Self {
            status: AccountStatus::SignedOut,
            sync_status: SyncBadgeStatus::Off,
            cloud_style_usage: None,
            avatar_bytes: None,
            avatar_cache: AvatarCache::new(cache_dir),
        }
    }

    pub fn avatar_cache(&self) -> &AvatarCache {
        &self.avatar_cache
    }

    pub fn status(&self) -> &AccountStatus {
        &self.status
    }

    pub fn profile(&self) -> Option<&AccountProfile> {
        match &self.status {
            AccountStatus::SignedIn(profile) => Some(profile),
            _ => None,
        }
    }

    pub fn is_signed_in(&self) -> bool {
        matches!(self.status, AccountStatus::SignedIn(_))
    }

    pub fn sync_status(&self) -> SyncBadgeStatus {
        self.sync_status
    }

    pub fn set_sync_status(&mut self, status: SyncBadgeStatus) {
        self.sync_status = status;
    }

    pub fn cloud_style_usage(&self) -> Option<(u32, u32)> {
        self.cloud_style_usage
    }

    pub fn set_cloud_style_usage(&mut self, count: u32, limit: u32) {
        self.cloud_style_usage = Some((count, limit));
    }

    pub fn avatar_bytes(&self) -> Option<&[u8]> {
        self.avatar_bytes.as_deref()
    }

    pub fn begin_sign_in(&mut self, authorize_url: String) {
        self.status = AccountStatus::SigningIn { authorize_url };
    }

    pub fn cancel_sign_in(&mut self) {
        if matches!(self.status, AccountStatus::SigningIn { .. }) {
            self.status = AccountStatus::SignedOut;
        }
    }

    pub fn complete_sign_in(&mut self, profile: AccountProfile) {
        if self.avatar_bytes.is_none() {
            self.avatar_bytes = self.avatar_cache.load_cached();
        }
        self.status = AccountStatus::SignedIn(profile);
    }

    pub fn apply_summary(&mut self, summary: AccountSummary) {
        self.cloud_style_usage = Some((summary.cloud_style_count, summary.cloud_style_limit));
        self.status = AccountStatus::SignedIn(summary.account);
    }

    pub fn set_avatar_bytes(&mut self, bytes: Vec<u8>) {
        let _ = self.avatar_cache.save_cached(&bytes);
        self.avatar_bytes = Some(bytes);
    }

    /// Clears session state and removes cached account artifacts without touching local user files.
    pub fn sign_out_cleanup(&mut self) {
        self.sync_status = SyncBadgeStatus::Off;
        self.cloud_style_usage = None;
        self.avatar_bytes = None;
        self.avatar_cache.clear();
        self.status = AccountStatus::SignedOut;
    }
}
