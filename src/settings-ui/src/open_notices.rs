use gpui::App;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    I18nHandle, LogNoticeRequest, LogSeverity, SettingsHandle, log_line, post_notice,
};
use hikari_tools::style_manager::{StyleCatalogs, Tier};

/// Warns when the catalogue or style that Settings › Conversion names no longer exists.
pub(crate) fn warn_of_missing_conversion_style(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let settings = settings.read(cx);
    let Some(folder) = settings
        .file_store()
        .map(|store| store.files().folder().join("catalogs"))
    else {
        return;
    };
    let missing = missing_choices(
        &StyleCatalogs::new(folder),
        &settings.text(ids::CONVERT_STYLE_CATALOG, WindowId::YOURS),
        &settings.text(ids::CONVERT_STYLE, WindowId::YOURS),
    );
    for id in missing {
        let title = text("options-settings", cx);
        let notice = LogNoticeRequest::new(LogSeverity::Warning, title, text(id, cx));
        post_notice(cx, notice);
    }
}

fn missing_choices(catalogs: &StyleCatalogs, catalog: &str, style: &str) -> Vec<&'static str> {
    let named = |name: &[u8], wanted: &str| {
        !wanted.is_empty() && String::from_utf8_lossy(name).to_lowercase() == wanted.to_lowercase()
    };
    let mine = catalogs.names_in_tier(Tier::Mine);
    let found = mine.iter().find(|name| named(name, catalog));
    let shown = found.map_or(catalogs.current(), Vec::as_slice);
    let styles = catalogs.list_in(shown, Tier::Mine).unwrap_or_default();
    let mut missing = Vec::new();
    if found.is_none() {
        missing.push("options-the-style-catalogue-chosen-for");
    }
    if !styles.iter().any(|known| named(&known.name, style)) {
        missing.push("options-the-style-chosen-for-conversion");
    }
    missing
}

/// Notes in the Log that the rules of the removed "Fix minor errors" are still in the user folder.
pub(crate) fn note_removed_rules(cx: &mut App) {
    let rules = cx.try_global::<SettingsHandle>().and_then(|settings| {
        let store = settings.0.read(cx).file_store()?;
        Some(store.files().folder().join("rules.toml"))
    });
    let Some(rules) = rules.filter(|path| path.exists()) else {
        return;
    };
    let mut args = FluentArgs::new();
    args.set("arg1", rules.display().to_string());
    let line = format("main-window-fix-minor-errors-was-removed", &args, cx);
    log_line(cx, LogSeverity::Info, "", line);
}

fn text(id: &str, cx: &App) -> String {
    format(id, &FluentArgs::new(), cx)
}

fn format(id: &str, args: &FluentArgs, cx: &App) -> String {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => i18n.0.read(cx).format(id, args),
        None => I18n::bundled().format(id, args),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_conversion_choice_that_is_gone_is_named() {
        let folder =
            std::env::temp_dir().join(format!("hikari-conversion-choice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let fresh = StyleCatalogs::new(folder.clone());
        assert!(missing_choices(&fresh, "Default", "Default").is_empty());

        let style = fs::read_to_string(folder.join("Default.sty")).unwrap();
        fs::write(folder.join("Signs.sty"), style.replace("Default", "Sign")).unwrap();
        let catalogs = StyleCatalogs::new(folder.clone());
        let catalog_gone = "options-the-style-catalogue-chosen-for";
        let style_gone = "options-the-style-chosen-for-conversion";
        for (catalog, style, expected) in [
            ("signs", "SIGN", vec![]),
            ("Signs", "Default", vec![style_gone]),
            ("Gone", "Default", vec![catalog_gone]),
            ("Gone", "Sign", vec![catalog_gone, style_gone]),
        ] {
            assert_eq!(missing_choices(&catalogs, catalog, style), expected);
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
