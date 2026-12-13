use hikari_ai::providers::{
    Preset, SearchService, Wire, preset_provider, search_key_entry, search_service_from_id,
    search_service_id, searches_natively,
};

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
