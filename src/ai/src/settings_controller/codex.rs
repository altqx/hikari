use super::{AiSettingsController, spawn_background};
use crate::signin::{SignInFailure, SignInFlow, SignInProgress, openable, session_from_codex_auth};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const CANCELLED: &str = "cancelled";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodexState {
    pub found: bool,
    pub path: String,
    pub version: String,
    pub can_import: bool,
    /// `None` until the keychain has answered.
    pub signed_in: Option<bool>,
    pub email: String,
    /// `starting`, `code`, `browser`, or empty while no sign-in runs.
    pub state: String,
    pub user_code: String,
    pub expires_at: i64,
    pub browser_available: bool,
    pub error: String,
    pub host: String,
}

impl CodexState {
    fn sign_in_ended(&mut self) {
        self.state.clear();
        self.user_code.clear();
    }

    fn signed_in_as(&mut self, email: &str) {
        self.signed_in = Some(true);
        self.email = email.to_owned();
        self.error.clear();
        self.host.clear();
    }

    fn signed_out(&mut self) {
        self.signed_in = Some(false);
        self.email.clear();
    }

    fn failed(&mut self, failure: &SignInFailure) {
        self.error = failure.kind.clone();
        self.host = failure.host.clone();
    }
}

fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

fn ai_is_off() -> SignInFailure {
    SignInFailure::new("unavailable", "AI is off", "")
}

impl AiSettingsController {
    pub fn codex(&self) -> CodexState {
        self.inner.lock().expect("settings ctrl").codex.clone()
    }

    pub fn codex_signed_out(&self) -> bool {
        self.inner.lock().expect("settings ctrl").codex.signed_in == Some(false)
    }

    fn change_codex(&self, change: impl FnOnce(&mut CodexState)) {
        change(&mut self.inner.lock().expect("settings ctrl").codex);
        self.emit();
    }

    /// Reads the stored sign-in, and renews one that has run out.
    pub fn check_codex(&self) {
        let Some(sign_in) = self.features.sign_in() else {
            return;
        };
        let own = self.features.ports().codex_auth_path.as_deref();
        let can_import = own.and_then(session_from_codex_auth).is_some();
        let session = sign_in.codex_session();
        self.change_codex(|codex| {
            codex.can_import = can_import;
            match &session {
                Some(session) => {
                    codex.signed_in = Some(true);
                    codex.email = session.email.clone();
                }
                None => codex.signed_out(),
            }
        });
        let ran_out = session.is_some_and(|s| s.expires_at != 0 && s.expires_at <= now_ms());
        if ran_out && self.codex().state.is_empty() {
            self.renew_codex();
        }
    }

    fn renew_codex(&self) {
        let Some(sign_in) = self.features.sign_in() else {
            return;
        };
        if let Err(failure) = sign_in.refresh_codex()
            && failure.kind == "expired"
        {
            self.change_codex(|codex| {
                codex.signed_out();
                codex.failed(&failure);
            });
        }
    }

    pub fn sign_in_codex_device(&self) -> Result<String, SignInFailure> {
        self.run_codex_flow(SignInFlow::CodexDevice)
    }

    pub fn sign_in_codex_browser(&self) -> Result<String, SignInFailure> {
        self.run_codex_flow(SignInFlow::CodexBrowser)
    }

    pub fn sign_in_codex_in_background(&self, browser: bool) {
        let ctrl = self.clone();
        spawn_background(move || {
            let _ = if browser {
                ctrl.sign_in_codex_browser()
            } else {
                ctrl.sign_in_codex_device()
            };
        });
    }

    fn run_codex_flow(&self, flow: SignInFlow) -> Result<String, SignInFailure> {
        let sign_in = self.features.sign_in().ok_or_else(ai_is_off)?;
        let run = {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.codex.sign_in_ended();
            st.codex.state = "starting".to_owned();
            st.codex.error.clear();
            st.codex.host.clear();
            st.running_sign_in = Some(Arc::clone(&sign_in));
            st.codex_run += 1;
            st.codex_run
        };
        self.emit();
        let result = sign_in.run_sync(flow, |progress| self.codex_progress(run, &progress));
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            let latest = st.codex_run == run;
            if latest {
                st.codex.sign_in_ended();
                st.sign_in_page = None;
                st.running_sign_in = None;
            }
            match &result {
                Ok(signed_in) => st.codex.signed_in_as(&signed_in.email),
                Err(failure) if latest && failure.kind != CANCELLED => st.codex.failed(failure),
                Err(_) => {}
            }
        }
        self.emit();
        result.map(|signed_in| signed_in.email)
    }

    fn codex_progress(&self, run: u64, progress: &SignInProgress) {
        let open = {
            let mut st = self.inner.lock().expect("settings ctrl");
            if st.codex_run != run {
                return;
            }
            st.codex.state = progress.step.clone();
            st.codex.user_code = progress.user_code.clone();
            st.codex.expires_at = progress.expires_at;
            st.codex.browser_available = progress.browser_available;
            st.sign_in_page = Some(progress.open_url.clone());
            st.open_url.clone().filter(|_| progress.step == "browser")
        };
        if let Some(open) = open
            && openable(&progress.open_url)
        {
            open(&progress.open_url);
        }
        self.emit();
    }

    pub fn import_codex(&self) -> Result<String, SignInFailure> {
        let sign_in = self.features.sign_in().ok_or_else(ai_is_off)?;
        let path = self.features.ports().codex_auth_path.clone();
        let imported = sign_in.import_codex(&path.unwrap_or_default());
        self.change_codex(|codex| match &imported {
            Ok(signed_in) => codex.signed_in_as(&signed_in.email),
            Err(failure) => codex.failed(failure),
        });
        imported.map(|signed_in| signed_in.email)
    }

    pub fn import_codex_in_background(&self) {
        let ctrl = self.clone();
        spawn_background(move || {
            let _ = ctrl.import_codex();
        });
    }

    pub fn sign_out_codex(&self) {
        let Some(sign_in) = self.features.sign_in() else {
            return;
        };
        let signed_out = sign_in.sign_out_codex().is_ok();
        if signed_out {
            self.features.end_agent("codex");
        }
        self.change_codex(|codex| {
            if signed_out {
                codex.signed_out();
                codex.error.clear();
            } else {
                codex.error = "keychain".to_owned();
            }
        });
    }

    pub fn sign_out_codex_in_background(&self) {
        let ctrl = self.clone();
        spawn_background(move || ctrl.sign_out_codex());
    }
}
