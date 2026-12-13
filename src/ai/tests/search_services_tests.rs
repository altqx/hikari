use hikari_ai::providers::{
    KeyError, KeyStore, Preset, SaveError, SearchKeys, SearchService, Wire, preset_provider,
    search_key_entry, search_service_from_id, search_service_id, searches_natively,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

#[derive(Default)]
struct SharedFakeKeys {
    keys: BTreeMap<String, String>,
    reads: usize,
}

#[derive(Clone, Default)]
struct FakeKeys(Arc<Mutex<SharedFakeKeys>>);

impl FakeKeys {
    fn key(&self, id: &str) -> Option<String> {
        self.0.lock().unwrap().keys.get(id).cloned()
    }

    fn contains(&self, id: &str) -> bool {
        self.0.lock().unwrap().keys.contains_key(id)
    }

    fn reads(&self) -> usize {
        self.0.lock().unwrap().reads
    }
}

impl KeyStore for FakeKeys {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        let mut inner = self.0.lock().unwrap();
        inner.reads += 1;
        inner.keys.get(id).cloned().ok_or(KeyError::NotFound)
    }

    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0
            .lock()
            .unwrap()
            .keys
            .insert(id.to_owned(), key.to_owned());
        Ok(())
    }

    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().keys.remove(id);
        Ok(())
    }
}

// parity: SearchServices.IdsRoundTripAndKeysLiveApartFromProviders
#[test]
fn ids_round_trip_and_keys_live_apart_from_providers() {
    for service in [
        SearchService::Brave,
        SearchService::Tavily,
        SearchService::Exa,
        SearchService::Firecrawl,
    ] {
        assert_eq!(
            search_service_from_id(search_service_id(service)),
            Some(service)
        );
    }
    assert_eq!(search_service_from_id("bing"), None);
    assert_eq!(search_key_entry(SearchService::Brave), "search:brave");
}

// parity: SearchServices.PresetsSearchNativelyOnlyOnTheirOwnWire
#[test]
fn presets_search_natively_only_on_their_own_wire() {
    let on = |preset: Preset, wire: Wire| {
        let mut provider = preset_provider(preset, "p", "P");
        provider.wire = wire;
        searches_natively(&provider)
    };
    assert!(on(Preset::Anthropic, Wire::AnthropicMessages));
    assert!(on(Preset::OpenAI, Wire::Responses));
    assert!(!on(Preset::OpenAI, Wire::ChatCompletions));
    assert!(on(Preset::Gemini, Wire::Gemini));
    assert!(on(Preset::OpenRouter, Wire::ChatCompletions));
    assert!(!on(Preset::OpenRouter, Wire::Responses));
    assert!(!on(Preset::Custom, Wire::Responses));
    assert!(!on(Preset::Custom, Wire::ChatCompletions));
}

// parity: SearchServices.AKeyIsReadFromTheKeychainOnceAndRemovedFromIt
#[test]
fn a_key_is_read_from_the_keychain_once_and_removed_from_it() {
    let store = FakeKeys::default();
    let mut keys = SearchKeys::new(store.clone());
    assert_eq!(keys.store(SearchService::Tavily, "tvly-0123"), Ok(()));
    assert_eq!(store.key("search:tavily").as_deref(), Some("tvly-0123"));

    let mut fresh = SearchKeys::new(store.clone());
    assert_eq!(
        fresh.read(SearchService::Tavily).as_deref(),
        Some("tvly-0123")
    );
    assert_eq!(
        fresh.read(SearchService::Tavily).as_deref(),
        Some("tvly-0123")
    );
    assert_eq!(store.reads(), 1);

    assert_eq!(fresh.remove(SearchService::Tavily), Ok(()));
    assert!(!store.contains("search:tavily"));
    assert_eq!(fresh.read(SearchService::Tavily), None);

    assert_eq!(keys.store(SearchService::Exa, ""), Err(SaveError::Key));
}
