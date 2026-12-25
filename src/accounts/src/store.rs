use std::fmt;
use std::hint::black_box;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_seams::CredentialStore;
use serde::{Deserialize, Serialize};

use crate::error::AccountError;
use crate::state::AccountProfile;

/// Keychain service identifier for HikariSub account credentials.
pub const ACCOUNT_CREDENTIAL_SERVICE: &str = "hikarisub.account";
/// Keychain account key for the primary HikariSub session token bundle.
pub const SESSION_CREDENTIAL_ACCOUNT: &str = "session";
/// Keychain account key reserved for the read-only GitHub Clone App grant.
pub const GITHUB_APP_CREDENTIAL_ACCOUNT: &str = "github-clone-app";

const REFRESH_LEEWAY_SECS: u64 = 60;

/// Stored HikariSub bearer/refresh token pair and cached profile.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTokens {
    access_token: String,
    refresh_token: String,
    access_expires_at: u64,
    pub account: AccountProfile,
}

impl SessionTokens {
    pub fn new(
        access_token: String,
        refresh_token: String,
        expires_in_secs: u64,
        account: AccountProfile,
    ) -> Self {
        Self {
            access_token,
            refresh_token,
            access_expires_at: unix_now().saturating_add(expires_in_secs),
            account,
        }
    }

    pub fn with_expiry(
        access_token: String,
        refresh_token: String,
        access_expires_at: u64,
        account: AccountProfile,
    ) -> Self {
        Self {
            access_token,
            refresh_token,
            access_expires_at,
            account,
        }
    }

    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    pub fn refresh_token(&self) -> &str {
        &self.refresh_token
    }

    pub fn access_expires_at(&self) -> u64 {
        self.access_expires_at
    }

    /// Returns whether the access token is expired or within the refresh leeway window.
    pub fn is_expiring_soon(&self) -> bool {
        self.access_expires_at <= unix_now().saturating_add(REFRESH_LEEWAY_SECS)
    }

    pub fn with_rotated_tokens(
        &self,
        access_token: String,
        refresh_token: String,
        expires_in_secs: u64,
    ) -> Self {
        Self::new(
            access_token,
            refresh_token,
            expires_in_secs,
            self.account.clone(),
        )
    }
}

impl fmt::Debug for SessionTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionTokens")
            .field("access_token", &"[redacted]")
            .field("refresh_token", &"[redacted]")
            .field("access_expires_at", &self.access_expires_at)
            .field("account", &self.account)
            .finish()
    }
}

impl Drop for SessionTokens {
    fn drop(&mut self) {
        zeroize_string(&mut self.access_token);
        zeroize_string(&mut self.refresh_token);
    }
}

/// Non-roaming local keychain wrapper for HikariSub account tokens.
pub struct LocalAccountStore {
    credentials: Arc<dyn CredentialStore>,
}

impl fmt::Debug for LocalAccountStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalAccountStore").finish_non_exhaustive()
    }
}

impl LocalAccountStore {
    /// Creates a store backed by a non-roaming local [`CredentialStore`] (such as
    /// `hikari_os_hooks::local_only_key_store()`).
    pub fn new(credentials: Arc<dyn CredentialStore>) -> Self {
        Self { credentials }
    }

    pub fn load_session(&self) -> Result<Option<SessionTokens>, AccountError> {
        let Some(mut raw) = self.read_secret(SESSION_CREDENTIAL_ACCOUNT)? else {
            return Ok(None);
        };
        let parsed = serde_json::from_str::<SessionTokens>(&raw)
            .map_err(|e| AccountError::CredentialStore(format!("corrupt session entry: {e}")));
        zeroize_string(&mut raw);
        parsed.map(Some)
    }

    pub fn save_session(&self, session: &SessionTokens) -> Result<(), AccountError> {
        let mut encoded = serde_json::to_string(session)
            .map_err(|e| AccountError::CredentialStore(format!("failed to encode session: {e}")))?;
        let write_result = self.write_secret(SESSION_CREDENTIAL_ACCOUNT, &encoded);
        zeroize_string(&mut encoded);
        write_result
    }

    pub fn clear_session(&self) -> Result<bool, AccountError> {
        let session_result = self.remove_secret(SESSION_CREDENTIAL_ACCOUNT);
        let github_result = self.remove_secret(GITHUB_APP_CREDENTIAL_ACCOUNT);
        match (session_result, github_result) {
            (Ok(removed_session), Ok(removed_github)) => Ok(removed_session || removed_github),
            (Err(err), _) | (_, Err(err)) => Err(err),
        }
    }

    /// Reads an arbitrary secret under the HikariSub account keychain service.
    pub fn read_secret(&self, account_key: &str) -> Result<Option<String>, AccountError> {
        self.credentials
            .read(ACCOUNT_CREDENTIAL_SERVICE, account_key)
            .map_err(|e| AccountError::CredentialStore(e.to_string()))
    }

    /// Stores an arbitrary secret under the HikariSub account keychain service.
    pub fn write_secret(&self, account_key: &str, secret: &str) -> Result<(), AccountError> {
        self.credentials
            .write(ACCOUNT_CREDENTIAL_SERVICE, account_key, secret)
            .map_err(|e| AccountError::CredentialStore(e.to_string()))
    }

    /// Removes an arbitrary secret under the HikariSub account keychain service.
    pub fn remove_secret(&self, account_key: &str) -> Result<bool, AccountError> {
        self.credentials
            .remove(ACCOUNT_CREDENTIAL_SERVICE, account_key)
            .map_err(|e| AccountError::CredentialStore(e.to_string()))
    }
}

pub(crate) fn zeroize_string(secret: &mut String) {
    let mut bytes = std::mem::take(secret).into_bytes();
    bytes.fill(0);
    black_box(&bytes);
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
