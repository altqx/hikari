use super::{
    AiSettingsController, DraftState, Probed, ProviderForm, ProviderStatus, REQUEST_WAIT, fresh_id,
    same_endpoint, save_error_id, spawn_background,
};
use crate::providers::{
    ErrorKind, KeyError, KeyStore as _, Preset, Provider, SaveError, Wire, error_kind_id,
    preset_from_id, preset_provider, save_error_of, wire_from_id,
};
use crate::signin::{SignInFailure, SignInFlow, openable};
use std::sync::{Arc, mpsc};
use url::Url;

const CANCELLED: &str = "cancelled";

struct DraftTest {
    generation: u64,
    provider: Provider,
    key: String,
    editing: bool,
}

struct DraftSave {
    generation: u64,
    provider: Provider,
    key: String,
    editing: bool,
    tested: bool,
}

struct DraftSignIn {
    generation: u64,
    provider: Provider,
    editing: bool,
}

fn failed(error: &str) -> DraftState {
    DraftState {
        state: "failed".to_owned(),
        error: error.to_owned(),
        ..DraftState::default()
    }
}

fn status(state: &str, error: &str) -> ProviderStatus {
    ProviderStatus {
        state: state.to_owned(),
        error: error.to_owned(),
        ..ProviderStatus::default()
    }
}

fn without_key(detail: &str, key: &str) -> String {
    if key.is_empty() {
        detail.to_owned()
    } else {
        detail.replace(key, "…")
    }
}

impl AiSettingsController {
    pub fn open_draft(&self) {
        self.begin_draft("");
        self.features.set_drafting(true);
        if self.component_needed() && self.download().size == 0 {
            self.features.request_describe();
        }
    }

    /// Drops the form's state and stops its sign-in and the install it started.
    pub fn close_draft(&self) {
        let (signing_in, installing) = {
            let mut st = self.inner.lock().expect("settings ctrl");
            (
                st.draft.state == "signingIn",
                std::mem::take(&mut st.draft_installs),
            )
        };
        if signing_in {
            self.cancel_sign_in();
        }
        self.begin_draft("");
        self.features.set_drafting(false);
        if installing {
            self.features.cancel_component();
        }
    }

    /// Tests the form's provider and blocks until the result is known.
    pub fn test_draft(&self, form: &ProviderForm) -> DraftState {
        match self.start_test(form) {
            Ok(test) => self.finish_test(test),
            Err(state) => state,
        }
    }

    pub fn test_draft_in_background(&self, form: &ProviderForm) {
        if let Ok(test) = self.start_test(form) {
            let this = self.clone();
            spawn_background(move || {
                this.finish_test(test);
            });
        }
    }

    /// Saves the form's provider and its key, and blocks while the key store asks the user.
    pub fn save_draft(&self, form: &ProviderForm) -> Result<String, DraftState> {
        self.finish_save(self.start_save(form)?)
    }

    /// Saves the form, then tests the provider when the form had not been tested.
    pub fn save_draft_in_background(&self, form: &ProviderForm) {
        if let Ok(save) = self.start_save(form) {
            let this = self.clone();
            spawn_background(move || this.save_and_test(save));
        }
    }

    /// Signs in to OpenRouter in the browser, saves the form with the key it returns and tests it.
    pub fn sign_in_draft(&self, form: &ProviderForm) {
        if let Some(sign_in) = self.start_sign_in(form) {
            self.finish_sign_in(sign_in);
        }
    }

    pub fn sign_in_draft_in_background(&self, form: &ProviderForm) {
        if let Some(sign_in) = self.start_sign_in(form) {
            let this = self.clone();
            spawn_background(move || this.finish_sign_in(sign_in));
        }
    }

    pub fn test_provider(&self, provider_id: &str) -> ProviderStatus {
        if !self.provider_exists(provider_id) {
            return ProviderStatus::default();
        }
        self.set_provider_status(provider_id, status("testing", ""));
        let result = self.probe_saved(provider_id);
        self.set_provider_status(provider_id, result)
    }

    pub fn test_provider_in_background(&self, provider_id: &str) {
        if !self.provider_exists(provider_id) {
            return;
        }
        self.set_provider_status(provider_id, status("testing", ""));
        let this = self.clone();
        let id = provider_id.to_owned();
        spawn_background(move || {
            let result = this.probe_saved(&id);
            this.set_provider_status(&id, result);
        });
    }

    pub fn remove_provider(&self, provider_id: &str) -> Result<(), SaveError> {
        let (Some(providers), Some(keys)) = (self.features.providers(), self.features.keys())
        else {
            return Err(SaveError::Config);
        };
        providers.lock().expect("prov").forget(provider_id)?;
        self.inner
            .lock()
            .expect("settings ctrl")
            .status
            .remove(provider_id);
        self.emit();
        let removed = keys.lock().expect("keys").remove(provider_id);
        match removed {
            Ok(()) | Err(KeyError::NotFound) => Ok(()),
            Err(error) => Err(save_error_of(error)),
        }
    }

    pub fn remove_provider_in_background(&self, provider_id: &str) {
        let this = self.clone();
        let id = provider_id.to_owned();
        spawn_background(move || {
            let _ = this.remove_provider(&id);
        });
    }

    pub fn sign_out_provider(&self, provider_id: &str) -> Result<(), SaveError> {
        let result = self.remove_signed_in_key(provider_id);
        let error = result.map_or_else(save_error_id, |()| error_kind_id(ErrorKind::Key));
        self.set_provider_status(provider_id, status("failed", error));
        result
    }

    pub fn sign_out_provider_in_background(&self, provider_id: &str) {
        let this = self.clone();
        let id = provider_id.to_owned();
        spawn_background(move || {
            let _ = this.sign_out_provider(&id);
        });
    }

    fn remove_signed_in_key(&self, provider_id: &str) -> Result<(), SaveError> {
        let (Some(providers), Some(keys)) = (self.features.providers(), self.features.keys())
        else {
            return Err(SaveError::Config);
        };
        let removed = keys.lock().expect("keys").remove(provider_id);
        match removed {
            Ok(()) | Err(KeyError::NotFound) => {}
            Err(error) => return Err(save_error_of(error)),
        }
        providers.lock().expect("prov").mark_signed_out(provider_id)
    }

    fn provider_exists(&self, provider_id: &str) -> bool {
        self.features.providers().is_some_and(|p| {
            p.lock()
                .expect("prov")
                .config()
                .provider(provider_id)
                .is_some()
        })
    }

    pub(super) fn begin_draft(&self, state: &str) -> u64 {
        let generation = {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.draft_generation += 1;
            st.probed = None;
            st.draft = DraftState {
                state: state.to_owned(),
                ..DraftState::default()
            };
            st.draft_generation
        };
        self.emit();
        generation
    }

    fn is_current(&self, generation: u64) -> bool {
        self.inner.lock().expect("settings ctrl").draft_generation == generation
    }

    fn settle_draft(&self, generation: u64, next: DraftState) -> DraftState {
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            if st.draft_generation == generation {
                st.draft = next.clone();
            }
        }
        self.emit();
        next
    }

    fn reject_draft(&self, error: &str) -> DraftState {
        let generation = self.begin_draft("");
        self.settle_draft(generation, failed(error))
    }

    fn parse_draft_provider(&self, form: &ProviderForm) -> Option<Provider> {
        let provs = self.features.providers()?;
        let cfg = provs.lock().expect("prov").config().clone();
        let key = form.key.trim();
        let mut p = if !form.id.is_empty()
            && let Some(existing) = cfg.provider(&form.id)
        {
            let mut copy = existing.clone();
            if !key.is_empty() {
                copy.signed_in = false;
            }
            copy
        } else {
            let preset = preset_from_id(&form.preset)?;
            let mut created = preset_provider(preset, fresh_id(&cfg, preset), "");
            if preset == Preset::Custom {
                created.needs_key = !key.is_empty();
            }
            created
        };
        let name = form.name.trim();
        if name.is_empty() {
            return None;
        }
        p.name = name.to_owned();
        if p.preset == Preset::Custom {
            let base = form.base_url.trim();
            let parsed = Url::parse(base).ok()?;
            if parsed.host_str().is_none()
                || (parsed.scheme() != "https" && parsed.scheme() != "http")
            {
                return None;
            }
            p.base_url = base.to_owned();
            if let Some(wire) = wire_from_id(&form.wire)
                && matches!(wire, Wire::Responses | Wire::ChatCompletions)
            {
                p.wire = wire;
            }
            if !key.is_empty() {
                p.needs_key = true;
            }
        }
        Some(p)
    }

    fn start_test(&self, form: &ProviderForm) -> Result<DraftTest, DraftState> {
        let Some(provider) = self.parse_draft_provider(form) else {
            return Err(self.reject_draft("form"));
        };
        let editing = self.provider_exists(&provider.id);
        let key = form.key.trim().to_owned();
        if provider.needs_key && key.is_empty() && !editing {
            return Err(self.reject_draft("key"));
        }
        self.features.set_drafting(true);
        Ok(DraftTest {
            generation: self.begin_draft("testing"),
            provider,
            key,
            editing,
        })
    }

    fn finish_test(&self, test: DraftTest) -> DraftState {
        let generation = test.generation;
        if let Err(error) = self.install_for_draft(generation) {
            let next = if error == CANCELLED {
                DraftState::default()
            } else {
                failed(&error)
            };
            return self.settle_draft(generation, next);
        }
        let key = if !test.key.is_empty() || !test.provider.needs_key || !test.editing {
            Some(test.key.clone())
        } else {
            self.stored_key(&test.provider.id)
        };
        let Some(key) = key else {
            return self.settle_draft(generation, failed(error_kind_id(ErrorKind::Key)));
        };
        let Some(requests) = self.features.requests() else {
            return self.settle_draft(generation, failed("noSidecar"));
        };
        let (tx, rx) = mpsc::channel();
        requests.probe(
            test.provider.clone(),
            key.clone(),
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        let next = match rx.recv_timeout(REQUEST_WAIT) {
            Ok(Ok(models)) => {
                let count = models.len();
                let mut st = self.inner.lock().expect("settings ctrl");
                if st.draft_generation == generation {
                    st.probed = Some(Probed {
                        provider: test.provider,
                        typed_key: test.key,
                        models,
                    });
                }
                DraftState {
                    state: "ok".to_owned(),
                    models: count,
                    ..DraftState::default()
                }
            }
            Ok(Err(error)) => DraftState {
                http_status: error.http_status,
                detail: without_key(&error.detail, &key),
                ..failed(error_kind_id(error.kind))
            },
            Err(_) => failed(error_kind_id(ErrorKind::Timeout)),
        };
        self.settle_draft(generation, next)
    }

    fn install_for_draft(&self, generation: u64) -> Result<(), String> {
        if self.component_needed() {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.draft_installs = st.draft_generation == generation;
        }
        let result = self.install_while(&|| self.is_current(generation));
        let mut st = self.inner.lock().expect("settings ctrl");
        if st.draft_generation == generation {
            st.draft_installs = false;
        }
        result
    }

    fn start_save(&self, form: &ProviderForm) -> Result<DraftSave, DraftState> {
        let Some(mut provider) = self.parse_draft_provider(form) else {
            return Err(self.reject_draft("form"));
        };
        let editing = self.provider_exists(&provider.id);
        let key = form.key.trim().to_owned();
        if provider.needs_key && key.is_empty() && !editing {
            return Err(self.reject_draft("key"));
        }
        let probed = self
            .inner
            .lock()
            .expect("settings ctrl")
            .probed
            .take()
            .filter(|probed| probed.typed_key == key && same_endpoint(&probed.provider, &provider));
        let tested = probed.is_some();
        if let Some(probed) = probed {
            provider.models = probed.models;
        }
        Ok(DraftSave {
            generation: self.begin_draft("saving"),
            provider,
            key,
            editing,
            tested,
        })
    }

    fn finish_save(&self, save: DraftSave) -> Result<String, DraftState> {
        let id = save.provider.id.clone();
        if let Err(error) = self.store_provider(save.provider, &save.key, save.editing) {
            return Err(self.settle_draft(save.generation, failed(save_error_id(error))));
        }
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            if save.tested {
                st.status.insert(id.clone(), status("ok", ""));
            } else {
                st.status.remove(&id);
            }
        }
        if self.is_current(save.generation) {
            self.features.set_drafting(false);
        }
        self.settle_draft(
            save.generation,
            DraftState {
                state: "saved".to_owned(),
                ..DraftState::default()
            },
        );
        Ok(id)
    }

    fn save_and_test(&self, save: DraftSave) {
        let tested = save.tested;
        if let Ok(id) = self.finish_save(save)
            && !tested
        {
            self.test_provider(&id);
        }
    }

    fn store_provider(
        &self,
        provider: Provider,
        key: &str,
        editing: bool,
    ) -> Result<(), SaveError> {
        let (Some(providers), Some(keys)) = (self.features.providers(), self.features.keys())
        else {
            return Err(SaveError::Config);
        };
        let id = provider.id.clone();
        if !key.is_empty() {
            keys.lock()
                .expect("keys")
                .write(&id, key)
                .map_err(save_error_of)?;
        }
        let new_key = (!editing || !key.is_empty()).then_some(key);
        let placed = providers.lock().expect("prov").place(provider, new_key);
        if placed.is_err() && !editing && !key.is_empty() {
            let _ = keys.lock().expect("keys").remove(&id);
        }
        placed
    }

    fn start_sign_in(&self, form: &ProviderForm) -> Option<DraftSignIn> {
        let provider = self
            .parse_draft_provider(form)
            .filter(|provider| provider.preset == Preset::OpenRouter);
        let (Some(provider), Some(sign_in)) = (provider, self.features.sign_in()) else {
            self.reject_draft("form");
            return None;
        };
        self.features.set_drafting(true);
        let generation = self.begin_draft("signingIn");
        self.inner.lock().expect("settings ctrl").running_sign_in = Some(sign_in);
        Some(DraftSignIn {
            generation,
            editing: self.provider_exists(&provider.id),
            provider,
        })
    }

    fn finish_sign_in(&self, draft: DraftSignIn) {
        let generation = draft.generation;
        let result = self.run_open_router(generation);
        if self.is_current(generation) {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.sign_in_page = None;
            st.running_sign_in = None;
        }
        match result {
            Ok(key) if self.is_current(generation) => {
                let mut provider = draft.provider;
                provider.signed_in = true;
                self.save_and_test(DraftSave {
                    generation: self.begin_draft("saving"),
                    provider,
                    key,
                    editing: draft.editing,
                    tested: false,
                });
            }
            Ok(_) => {}
            Err(failure) if failure.kind == CANCELLED => {
                self.settle_draft(generation, DraftState::default());
            }
            Err(failure) => {
                self.settle_draft(
                    generation,
                    DraftState {
                        detail: failure.kind,
                        ..failed("signIn")
                    },
                );
            }
        }
    }

    fn run_open_router(&self, generation: u64) -> Result<String, SignInFailure> {
        let sign_in = {
            let st = self.inner.lock().expect("settings ctrl");
            st.running_sign_in
                .clone()
                .filter(|_| st.draft_generation == generation)
                .ok_or_else(|| SignInFailure::new(CANCELLED, CANCELLED, ""))?
        };
        let flow = Arc::clone(&sign_in);
        sign_in
            .run_sync(SignInFlow::OpenRouter, |progress| {
                if !self.is_current(generation) {
                    flow.cancel();
                    return;
                }
                let open = {
                    let mut st = self.inner.lock().expect("settings ctrl");
                    st.sign_in_page = Some(progress.open_url.clone());
                    st.open_url.clone()
                };
                if let Some(open) = open
                    && openable(&progress.open_url)
                {
                    open(&progress.open_url);
                }
                self.emit();
            })
            .map(|signed_in| signed_in.key)
    }

    fn stored_key(&self, provider_id: &str) -> Option<String> {
        let providers = self.features.providers()?;
        {
            let mut p = providers.lock().expect("prov");
            if !p.config().provider(provider_id)?.needs_key || p.has_cached_key(provider_id) {
                return p.read_key(provider_id);
            }
        }
        let keys = self.features.keys()?;
        let key = keys.lock().expect("keys").read(provider_id).ok()?;
        providers
            .lock()
            .expect("prov")
            .remember_key(provider_id, &key);
        Some(key)
    }

    fn probe_saved(&self, provider_id: &str) -> ProviderStatus {
        if let Err(error) = self.install_component() {
            return if error == CANCELLED {
                ProviderStatus::default()
            } else {
                status("failed", &error)
            };
        }
        let Some(key) = self.stored_key(provider_id) else {
            return status("failed", error_kind_id(ErrorKind::Key));
        };
        let Some(requests) = self.features.requests() else {
            return status("failed", "noSidecar");
        };
        let (tx, rx) = mpsc::channel();
        requests.refresh_models(
            provider_id,
            Box::new(move |err| {
                let _ = tx.send(err);
            }),
        );
        match rx.recv_timeout(REQUEST_WAIT) {
            Ok(None) => status("ok", ""),
            Ok(Some(error)) => ProviderStatus {
                http_status: error.http_status,
                detail: without_key(&error.detail, &key),
                ..status("failed", error_kind_id(error.kind))
            },
            Err(_) => status("failed", error_kind_id(ErrorKind::Timeout)),
        }
    }

    fn set_provider_status(&self, provider_id: &str, next: ProviderStatus) -> ProviderStatus {
        if self.provider_exists(provider_id) {
            self.inner
                .lock()
                .expect("settings ctrl")
                .status
                .insert(provider_id.to_owned(), next.clone());
        }
        self.emit();
        next
    }
}
