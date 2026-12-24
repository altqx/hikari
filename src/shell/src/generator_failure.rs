use hikari_hss::GeneratorFailure;
use hikari_i18n::{FluentArgs, I18n};

/// Why a block of a `.hss` made no Lines, in the interface language or the script's own words.
pub fn generator_failure_text(i18n: &I18n, failure: &GeneratorFailure) -> String {
    match failure {
        GeneratorFailure::LuaNotAllowed => i18n.get("hss-failure-lua").into_owned(),
        GeneratorFailure::Stopped => i18n.get("hss-failure-stopped").into_owned(),
        GeneratorFailure::NotSupported => i18n.get("hss-failure-not-supported").into_owned(),
        GeneratorFailure::NoFrameTimes => i18n.get("hss-failure-frame-times").into_owned(),
        GeneratorFailure::Field(key) => {
            let mut args = FluentArgs::new();
            args.set("key", key.as_str());
            i18n.format("hss-failure-field", &args)
        }
        GeneratorFailure::Tool(message) => i18n.get(message).into_owned(),
        GeneratorFailure::Script(words) => words.clone(),
    }
}
