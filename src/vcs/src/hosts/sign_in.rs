use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_seams::CredentialStore;
use serde::{Deserialize, Serialize};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::accounts::{HOST_CREDENTIAL_SERVICE, TokenGrant, refresh_grant};
use crate::hosts::{HostInstance, HostKind, HttpTransport, SignInMethod, percent_encode};

/// A token this close to its end is replaced before it is used.
const REFRESH_BEFORE_SECONDS: u64 = 60;

/// Everything one Host instance needs to stay signed in. The credential store holds it as one
/// entry, so the tokens can't come apart.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSignIn {
    pub username: String,
    pub method: SignInMethod,
    access_token: String,
    refresh_token: Option<String>,
    /// Seconds since 1970, or `None` for a token that stays valid.
    expires_at: Option<u64>,
    /// The rights the site gave, if it said.
    #[serde(default)]
    pub scopes: Vec<String>,
}

impl fmt::Debug for HostSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostSignIn")
            .field("username", &self.username)
            .field("method", &self.method)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl HostSignIn {
    pub fn new(username: String, method: SignInMethod, grant: TokenGrant) -> Self {
        Self {
            username,
            method,
            access_token: grant.access_token,
            refresh_token: grant.refresh_token,
            expires_at: grant.expires_in.map(|seconds| now() + seconds),
            scopes: grant.scopes,
        }
    }

    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    fn is_ending(&self) -> bool {
        self.expires_at
            .is_some_and(|end| end <= now() + REFRESH_BEFORE_SECONDS)
    }

    /// The header that signs an API request in.
    pub fn header(&self, kind: HostKind) -> (String, String) {
        api_header(kind, self.method, &self.access_token)
    }

    /// The user name and password that Git sends to the Host over HTTPS.
    pub fn for_git(&self, kind: HostKind) -> (&str, &str) {
        let user = match (kind, self.method) {
            (HostKind::GitLab, SignInMethod::DeviceCode | SignInMethod::BrowserPkce) => "oauth2",
            _ => &self.username,
        };
        (user, &self.access_token)
    }
}

pub(crate) fn api_header(kind: HostKind, method: SignInMethod, token: &str) -> (String, String) {
    match (kind, method) {
        (HostKind::GitLab, SignInMethod::Token) => ("PRIVATE-TOKEN".to_owned(), token.to_owned()),
        (HostKind::Forgejo, SignInMethod::Token) => {
            ("Authorization".to_owned(), format!("token {token}"))
        }
        _ => ("Authorization".to_owned(), format!("Bearer {token}")),
    }
}

/// Where [`HostSignIns::save`] keeps a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// In the system's credential store.
    Stored,
    /// In memory only, until HikariSub closes.
    UntilClosed,
}

/// The sign-ins of all Host instances, shared by every window.
///
/// A refresh token works once, so a file in `lock_folder` lets one running HikariSub at a time
/// replace the tokens of a Host, and the others take what it stored.
pub struct HostSignIns {
    credentials: Arc<dyn CredentialStore>,
    lock_folder: PathBuf,
    in_memory: Mutex<BTreeMap<String, HostSignIn>>,
}

impl HostSignIns {
    pub fn new(credentials: Arc<dyn CredentialStore>, lock_folder: PathBuf) -> Self {
        Self {
            credentials,
            lock_folder,
            in_memory: Mutex::default(),
        }
    }

    pub fn save(&self, host: &str, sign_in: &HostSignIn, keep: Keep) -> Result<(), VcsFailure> {
        match keep {
            Keep::Stored => {
                let text = serde_json::to_string(sign_in).map_err(|_| store_failure("saved"))?;
                self.credentials
                    .write(HOST_CREDENTIAL_SERVICE, host, &text)
                    .map_err(|_| store_failure("saved"))?;
                self.memory().remove(host);
            }
            Keep::UntilClosed => {
                self.memory().insert(host.to_owned(), sign_in.clone());
            }
        }
        Ok(())
    }

    /// Whether the sign-in is lost when HikariSub closes, by choice or because the credential
    /// store refused a new token.
    pub fn is_only_in_memory(&self, host: &str) -> bool {
        self.memory().contains_key(host)
    }

    /// The sign-in for `host` as it is, which may have ended.
    pub fn read(&self, host: &str) -> Result<Option<HostSignIn>, VcsFailure> {
        if let Some(sign_in) = self.memory().get(host) {
            return Ok(Some(sign_in.clone()));
        }
        let text = self
            .credentials
            .read(HOST_CREDENTIAL_SERVICE, host)
            .map_err(|_| store_failure("read"))?;
        text.map(|text| serde_json::from_str(&text).map_err(|_| store_failure("read")))
            .transpose()
    }

    /// Waits for a renewal under way, which would store its new token afterwards.
    pub fn sign_out(&self, host: &str) -> Result<bool, VcsFailure> {
        let _lock = self.lock(host);
        self.forget(host)
    }

    fn forget(&self, host: &str) -> Result<bool, VcsFailure> {
        let was_in_memory = self.memory().remove(host).is_some();
        let was_stored = self
            .credentials
            .remove(HOST_CREDENTIAL_SERVICE, host)
            .map_err(|_| store_failure("removed"))?;
        Ok(was_in_memory || was_stored)
    }

    /// The sign-in to use now, with a new token if the last one is about to end.
    /// [`VcsProblem::SignInNeeded`] says that the user has to sign in again.
    pub fn current(
        &self,
        transport: &dyn HttpTransport,
        instance: &HostInstance,
    ) -> Result<Option<HostSignIn>, VcsFailure> {
        match self.read(&instance.host)? {
            Some(sign_in) if sign_in.is_ending() => {
                self.replace(transport, instance, &sign_in).map(Some)
            }
            sign_in => Ok(sign_in),
        }
    }

    /// Another sign-in after the Host refused `spent`: one that was stored meanwhile, or a new one.
    pub fn replace(
        &self,
        transport: &dyn HttpTransport,
        instance: &HostInstance,
        spent: &HostSignIn,
    ) -> Result<HostSignIn, VcsFailure> {
        let _lock = self.lock(&instance.host)?;
        let host = &instance.host;
        let stored = self.read(host)?.ok_or_else(sign_in_again)?;
        if stored.access_token != spent.access_token && !stored.is_ending() {
            return Ok(stored);
        }
        let Some(refresh_token) = &stored.refresh_token else {
            return Err(sign_in_again());
        };
        let grant = match refresh_grant(transport, instance, refresh_token) {
            Ok(grant) => grant,
            Err(failure) if failure.problem == VcsProblem::SignInNeeded => {
                let latest = self.read(host)?;
                if let Some(latest) = latest.filter(|it| it.access_token != stored.access_token) {
                    return Ok(latest);
                }
                self.forget(host)?;
                return Err(sign_in_again());
            }
            Err(failure) => return Err(failure),
        };
        let mut next = HostSignIn::new(stored.username.clone(), stored.method, grant);
        if next.refresh_token.is_none() {
            next.refresh_token.clone_from(&stored.refresh_token);
        }
        if next.scopes.is_empty() {
            next.scopes.clone_from(&stored.scopes);
        }
        let keep = if self.is_only_in_memory(host) {
            Keep::UntilClosed
        } else {
            Keep::Stored
        };
        if self.save(host, &next, keep).is_err() {
            self.save(host, &next, Keep::UntilClosed)?;
        }
        Ok(next)
    }

    fn lock(&self, host: &str) -> Result<File, VcsFailure> {
        let open = || {
            fs::create_dir_all(&self.lock_folder)?;
            let name = format!("sign-in-{}.lock", percent_encode(host));
            let file = File::create(self.lock_folder.join(name))?;
            file.lock()?;
            Ok(file)
        };
        open().map_err(|e: std::io::Error| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!("The sign-in can't be renewed safely: {e}"),
            )
        })
    }

    fn memory(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, HostSignIn>> {
        self.in_memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn sign_in_again() -> VcsFailure {
    VcsFailure::new(VcsProblem::SignInNeeded, "The sign-in has ended.")
}

fn store_failure(what: &str) -> VcsFailure {
    VcsFailure::new(
        VcsProblem::NoCredentialStore,
        format!("The sign-in can't be {what} in the system's credential store."),
    )
}
