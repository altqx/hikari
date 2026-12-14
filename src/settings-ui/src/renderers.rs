use gpui::{App, Global};
use hikari_i18n::{FluentArgs, I18n};
use hikari_video::selection::{is_vsfilter_mod, ordered_providers};

/// Subtitle renderer names offered by `video.subtitleProvider`, set by the app from renderer discovery.
pub struct SubtitleRenderers(pub Vec<String>);

impl Global for SubtitleRenderers {}

/// Installed renderers with `libass` first; the Settings row is shown only when there are two or more.
pub fn subtitle_renderers(cx: &App) -> Vec<String> {
    let names: Vec<&str> = cx
        .try_global::<SubtitleRenderers>()
        .map(|r| r.0.iter().map(String::as_str).collect())
        .unwrap_or_default();
    ordered_providers(&names)
}

pub(crate) fn renderer_label(name: &str, i18n: &I18n) -> String {
    if !is_vsfilter_mod(name) {
        return name.to_owned();
    }
    let mut args = FluentArgs::new();
    args.set("arg1", name.to_owned());
    i18n.format("options-renderer-slow-only-for-vsfiltermod", &args)
}
