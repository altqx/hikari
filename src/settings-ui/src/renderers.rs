use std::path::{Path, PathBuf};

use gpui::{App, Global};
use hikari_i18n::{FluentArgs, I18n};
use hikari_video::selection::{is_vsfilter_mod, ordered_providers};

const VSFILTERMOD_PROVIDER: &str = "vsfiltermod_textsub";
const VSFILTERMOD_ENV: &str = "HIKARI_VSFILTERMOD";

#[cfg(windows)]
const VSFILTERMOD_LIBRARY: &str = "vsfiltermod.dll";
#[cfg(target_os = "macos")]
const VSFILTERMOD_LIBRARY: &str = "vsfiltermod.dylib";
#[cfg(not(any(windows, target_os = "macos")))]
const VSFILTERMOD_LIBRARY: &str = "vsfiltermod.so";

/// Subtitle renderer names offered by `video.subtitleProvider`, set by whoever discovers the
/// installed renderers; without it Settings looks for the VSFilterMod library itself.
pub struct SubtitleRenderers(pub Vec<String>);

impl Global for SubtitleRenderers {}

/// Installed renderers with `libass` first; the Settings row is shown only when there are two or more.
pub fn subtitle_renderers(cx: &App) -> Vec<String> {
    if let Some(renderers) = cx.try_global::<SubtitleRenderers>() {
        let names: Vec<&str> = renderers.0.iter().map(String::as_str).collect();
        return ordered_providers(&names);
    }
    let external: &[&str] = if vsfiltermod_library().is_some() {
        &[VSFILTERMOD_PROVIDER]
    } else {
        &[]
    };
    ordered_providers(external)
}

pub(crate) fn renderer_label(name: &str, i18n: &I18n) -> String {
    if !is_vsfilter_mod(name) {
        return name.to_owned();
    }
    let mut args = FluentArgs::new();
    args.set("arg1", name.to_owned());
    i18n.format("options-slow-only-for-vsfiltermod-tags", &args)
}

fn vsfiltermod_library() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(VSFILTERMOD_ENV) {
        return Some(PathBuf::from(path)).filter(|p| p.is_file());
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("Csri"), dir.to_path_buf()]
        .into_iter()
        .map(|d: PathBuf| d.join(VSFILTERMOD_LIBRARY))
        .find(|p: &PathBuf| Path::is_file(p))
}
