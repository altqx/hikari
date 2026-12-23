use super::{AiSettingsController, spawn_background};
use crate::broker::{ANTIGRAVITY_SECRET, AntigravitySignIn};
use crate::features::{ANTIGRAVITY_AGENT_ID, DynKeyStore};
use crate::providers::{KeyError, KeyStore as _};
use std::sync::Arc;
use url::Url;

const CANCELLED: &str = "cancelled";
const GOOGLE: &str = "accounts.google.com";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AntigravityState {
    pub signed_in: bool,
    /// `starting`, `code`, `checking`, or empty while no sign-in runs.
    pub state: String,
    pub not_on_path: bool,
    pub error: String,
}

#[derive(Default)]
pub(super) struct GoogleSignIn {
    shown: AntigravityState,
    page: Option<Url>,
    running: Option<Arc<AntigravitySignIn<DynKeyStore>>>,
}

fn is_google_page(page: &Url) -> bool {
    page.scheme() == "https" && page.host_str() == Some(GOOGLE)
}

impl AiSettingsController {
    pub fn antigravity(&self) -> AntigravityState {
        let st = self.inner.lock().expect("settings ctrl");
        st.google.shown.clone()
    }

    fn change_google<T>(&self, change: impl FnOnce(&mut GoogleSignIn) -> T) -> T {
        let changed = change(&mut self.inner.lock().expect("settings ctrl").google);
        self.emit();
        changed
    }

    /// Reads whether a Google sign-in is stored. The keychain may ask the user first.
    pub fn check_antigravity(&self) {
        let Some(keys) = self.features.keys() else {
            return;
        };
        let stored = keys.lock().expect("keys mutex").read(ANTIGRAVITY_SECRET);
        self.change_google(|google| {
            google.shown.signed_in = stored.is_ok_and(|token| !token.is_empty());
        });
    }

    pub fn sign_in_antigravity_in_background(&self) {
        let ctrl = self.clone();
        spawn_background(move || ctrl.sign_in_antigravity());
    }

    pub fn sign_in_antigravity(&self) {
        let sign_in = self.features.antigravity_sign_in().map(Arc::new);
        let started = self.change_google(|google| {
            if google.running.is_some() {
                return false;
            }
            google.page = None;
            google.shown.error.clear();
            google.shown.not_on_path = sign_in.is_none();
            if sign_in.is_some() {
                google.shown.state = "starting".to_owned();
            }
            google.running = sign_in.clone();
            true
        });
        let Some(sign_in) = sign_in.filter(|_| started) else {
            return;
        };
        let result = sign_in.run(|page| {
            let current = self.change_google(|google| {
                let current = google.runs(&sign_in);
                if current {
                    google.page = Some(page);
                    google.shown.state = "code".to_owned();
                }
                current
            });
            if current {
                self.open_google_page();
            }
        });
        self.change_google(|google| {
            google.shown.signed_in |= result.is_ok();
            if !google.runs(&sign_in) {
                return;
            }
            google.running = None;
            google.page = None;
            google.shown.state.clear();
            google.shown.error = result.err().filter(|e| e != CANCELLED).unwrap_or_default();
        });
    }

    pub fn enter_antigravity_code(&self, code: &str) {
        let running = self.change_google(|google| {
            let running = google.running.clone();
            if running.is_some() && !code.trim().is_empty() {
                google.shown.state = "checking".to_owned();
            }
            running
        });
        if let Some(sign_in) = running {
            sign_in.enter_code(code);
        }
    }

    pub fn open_google_page(&self) {
        let (page, open) = {
            let st = self.inner.lock().expect("settings ctrl");
            (st.google.page.clone(), st.open_url.clone())
        };
        if let (Some(page), Some(open)) = (page.filter(is_google_page), open) {
            open(&page);
        }
    }

    pub fn cancel_antigravity_sign_in(&self) {
        let running = self.change_google(|google| {
            google.page = None;
            google.shown.state.clear();
            google.shown.error.clear();
            google.shown.not_on_path = false;
            google.running.take()
        });
        if let Some(sign_in) = running {
            sign_in.cancel();
        }
    }

    pub fn sign_out_antigravity_in_background(&self) {
        let ctrl = self.clone();
        spawn_background(move || ctrl.sign_out_antigravity());
    }

    pub fn sign_out_antigravity(&self) {
        let Some(keys) = self.features.keys() else {
            return;
        };
        let removed = keys.lock().expect("keys mutex").remove(ANTIGRAVITY_SECRET);
        if matches!(removed, Ok(()) | Err(KeyError::NotFound)) {
            self.features
                .end_agent(&format!("acp:{ANTIGRAVITY_AGENT_ID}"));
            self.change_google(|google| google.shown.signed_in = false);
        }
    }
}

impl GoogleSignIn {
    fn runs(&self, sign_in: &Arc<AntigravitySignIn<DynKeyStore>>) -> bool {
        let running = self.running.as_ref();
        running.is_some_and(|running| Arc::ptr_eq(running, sign_in))
    }

    pub(super) fn forget(&mut self) {
        self.shown = AntigravityState::default();
    }
}
