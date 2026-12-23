use super::{AiSettingsController, REQUEST_WAIT, SearchState, save_error_id, spawn_background};
use crate::providers::{
    ErrorKind, SaveError, SearchService, error_kind_id, search_service_from_id,
};
use std::sync::mpsc;

/// The slow rest of a search key action, whose first state already shows.
#[must_use]
pub struct SearchWork(Option<Box<dyn FnOnce() + Send>>);

impl SearchWork {
    fn none() -> Self {
        Self(None)
    }

    fn new(rest: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(rest)))
    }

    pub fn wait(self) {
        if let Some(rest) = self.0 {
            rest();
        }
    }

    pub fn in_background(self) {
        if let Some(rest) = self.0 {
            spawn_background(rest);
        }
    }
}

#[derive(Clone)]
struct SearchAction {
    generation: u64,
    service: SearchService,
    name: String,
    had_key: bool,
}

impl SearchAction {
    fn state(&self, has_key: bool, state: &str, error: &str) -> SearchState {
        SearchState {
            service: self.name.clone(),
            has_key,
            state: state.to_owned(),
            error: error.to_owned(),
            ..SearchState::default()
        }
    }
}

impl AiSettingsController {
    pub fn search(&self) -> SearchState {
        self.inner.lock().expect("settings ctrl").search.clone()
    }

    pub fn check_search_key(&self, service: &str) -> SearchWork {
        let Some(action) = self.begin_search(service, "checking") else {
            self.show_search(SearchState::default());
            return SearchWork::none();
        };
        let this = self.clone();
        SearchWork::new(move || {
            let has_key = this.features.search_keys().is_some_and(|keys| {
                let mut keys = keys.lock().expect("search keys");
                keys.read(action.service).is_some()
            });
            this.settle_search(&action, action.state(has_key, "", ""));
        })
    }

    /// Tests the typed key and saves it once the service has accepted it.
    pub fn save_search_key(&self, service: &str, key: &str) -> SearchWork {
        let key = key.trim().to_owned();
        if key.is_empty() {
            if let Some(action) = self.begin_search(service, "") {
                let error = save_error_id(SaveError::Key);
                self.settle_search(&action, action.state(action.had_key, "failed", error));
            }
            return SearchWork::none();
        }
        self.start_search_test(service, Some(key))
    }

    /// Saves a typed key that failed its test, and keeps showing why it failed.
    pub fn add_search_key_anyway(&self, service: &str, key: &str) -> SearchWork {
        let key = key.trim().to_owned();
        if key.is_empty() {
            return SearchWork::none();
        }
        let shown = Some(self.search()).filter(|shown| shown.service == service);
        let Some(action) = self.begin_search(service, "saving") else {
            return SearchWork::none();
        };
        let next = SearchState {
            can_add_anyway: false,
            ..shown.unwrap_or_else(|| action.state(true, "", ""))
        };
        let this = self.clone();
        SearchWork::new(move || this.store_search_key(&action, &key, next))
    }

    pub fn test_search_key(&self, service: &str) -> SearchWork {
        self.start_search_test(service, None)
    }

    pub fn remove_search_key(&self, service: &str) -> SearchWork {
        let Some(action) = self.begin_search(service, "") else {
            return SearchWork::none();
        };
        let this = self.clone();
        SearchWork::new(move || {
            let Some(keys) = this.features.search_keys() else {
                return;
            };
            let removed = keys.lock().expect("search keys").remove(action.service);
            this.features.apply_web_search();
            let next = match removed {
                Ok(()) => action.state(false, "", ""),
                Err(error) => action.state(true, "failed", save_error_id(error)),
            };
            this.settle_search(&action, next);
        })
    }

    fn start_search_test(&self, service: &str, typed_key: Option<String>) -> SearchWork {
        let Some(providers) = self.features.providers() else {
            return SearchWork::none();
        };
        let has_provider = providers.lock().expect("prov").enabled();
        let Some(action) = self.begin_search(service, "testing") else {
            return SearchWork::none();
        };
        if !has_provider {
            let next = SearchState {
                can_add_anyway: typed_key.is_some(),
                ..action.state(action.had_key, "failed", "noProvider")
            };
            self.settle_search(&action, next);
            return SearchWork::none();
        }
        let this = self.clone();
        SearchWork::new(move || this.finish_search_test(&action, typed_key))
    }

    fn finish_search_test(&self, action: &SearchAction, typed_key: Option<String>) {
        let failed = |has_key, error: &str, http_status| SearchState {
            http_status,
            can_add_anyway: typed_key.is_some(),
            ..action.state(has_key, "failed", error)
        };
        if let Err(error) = self.install_while(&|| self.is_current_search(action)) {
            return self.settle_search(action, failed(action.had_key, &error, 0));
        }
        let Some(requests) = self.features.requests() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        requests.test_search(
            action.service,
            typed_key.clone(),
            Box::new(move |error| {
                let _ = tx.send(error);
            }),
        );
        let error = match rx.recv_timeout(REQUEST_WAIT) {
            Ok(None) => {
                let ok = action.state(true, "ok", "");
                return match &typed_key {
                    Some(key) => self.store_search_key(action, key, ok),
                    None => self.settle_search(action, ok),
                };
            }
            Ok(Some(error)) => error,
            Err(_) => {
                let error = error_kind_id(ErrorKind::Timeout);
                return self.settle_search(action, failed(action.had_key, error, 0));
            }
        };
        let key_missing = typed_key.is_none() && error.kind == ErrorKind::Key;
        let next = failed(
            action.had_key && !key_missing,
            error_kind_id(error.kind),
            error.http_status,
        );
        self.settle_search(action, next);
    }

    fn store_search_key(&self, action: &SearchAction, key: &str, next: SearchState) {
        self.settle_search(action, action.state(action.had_key, "saving", ""));
        if !self.is_current_search(action) {
            return;
        }
        let Some(keys) = self.features.search_keys() else {
            return;
        };
        let stored = keys.lock().expect("search keys").store(action.service, key);
        if let Err(error) = stored {
            let failed = action.state(action.had_key, "failed", save_error_id(error));
            return self.settle_search(action, failed);
        }
        self.features.apply_web_search();
        let saved_keys = self.search().saved_keys + 1;
        self.settle_search(
            action,
            SearchState {
                has_key: true,
                saved_keys,
                ..next
            },
        );
    }

    fn begin_search(&self, service: &str, state: &str) -> Option<SearchAction> {
        let id = search_service_from_id(service)?;
        self.features.search_keys()?;
        let action = {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.search_generation += 1;
            SearchAction {
                generation: st.search_generation,
                service: id,
                name: service.to_owned(),
                had_key: st.search.service == service && st.search.has_key,
            }
        };
        self.settle_search(&action, action.state(action.had_key, state, ""));
        Some(action)
    }

    pub(super) fn show_search(&self, next: SearchState) {
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.search_generation += 1;
            st.search = next;
        }
        self.emit();
    }

    fn is_current_search(&self, action: &SearchAction) -> bool {
        self.inner.lock().expect("settings ctrl").search_generation == action.generation
    }

    fn settle_search(&self, action: &SearchAction, next: SearchState) {
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            if st.search_generation != action.generation {
                return;
            }
            let saved_keys = st.search.saved_keys.max(next.saved_keys);
            st.search = SearchState { saved_keys, ..next };
        }
        self.emit();
    }
}
