use std::collections::HashMap;

use gpui::{App, Global};
use hikari_plugin_protocol::manifest::{ColourTheme as ListedTheme, IconTheme};
use hikari_plugin_protocol::text::{Catalog, catalog_in_dir, localized};
use hikari_plugin_runtime::media::interface_icon_problem;
use hikari_plugin_runtime::package::PackageFile;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    LogSeverity, SettingsHandle, ToastLevel, builtin_theme_title, log_line, theme_pair_setting,
};
use hikari_theme::{
    BuiltinTheme, ColourTheme, IconBridge, IconManifest, PluginColourThemes, PluginIconTheme,
    ThemeName, ThemeType, load,
};

use crate::installing::locale;
use crate::package_files::read_package_file;
use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeGlobal};
use crate::wiring::{toast, tr};

const MAX_THEME_BYTES: u64 = 256 * 1024;
const MAX_ICON_BYTES: u64 = 64 * 1024;
const MAX_ICON_THEME_BYTES: u64 = 4 * 1024 * 1024;
const BUILT_IN_ICONS: &str = "hikarisub";

/// Why themes couldn't be loaded, as the Log already says.
#[derive(Default)]
struct LoggedProblems(Vec<String>);

impl Global for LoggedProblems {}

fn theme_id(plugin: &str, theme: &str) -> String {
    format!("plugin:{plugin}/{theme}")
}

fn plugin_of(theme_id: &str) -> &str {
    let id = theme_id.strip_prefix("plugin:").unwrap_or(theme_id);
    id.split_once('/').map_or(id, |(plugin, _)| plugin)
}

fn colour_theme(
    plugin: &ManagedPluginSnapshot,
    theme: &ListedTheme,
    texts: &Catalog,
) -> Result<ColourTheme, String> {
    let json = read_package_file(&plugin.package_root, &theme.path, MAX_THEME_BYTES)
        .and_then(|data| String::from_utf8(data).ok())
        .unwrap_or_default();
    let mut file = load(&json)
        .map_err(|problem| format!("{}: {} {}", theme.title, problem.path, problem.message))?;
    for accent in &mut file.accents {
        accent.title = localized(&accent.title, texts).to_owned();
    }
    Ok(ColourTheme {
        id: theme_id(&plugin.id, &theme.id),
        name: ThemeName::Plugin {
            title: theme.title.clone(),
            plugin: plugin.name.clone(),
        },
        file,
    })
}

/// Reads the icons of the roles HikariSub has, and leaves out the rest and those a package may not hold.
fn icon_theme(plugin: &ManagedPluginSnapshot, theme: &IconTheme) -> PluginIconTheme {
    let folder = theme.folder.trim_end_matches('/');
    let mut room = MAX_ICON_THEME_BYTES;
    let mut icons = HashMap::new();
    for role in IconManifest::global().roles() {
        let path = format!("{folder}/{role}.svg");
        let Some(data) = read_package_file(&plugin.package_root, &path, room.min(MAX_ICON_BYTES))
        else {
            continue;
        };
        let icon = PackageFile { path, data };
        if interface_icon_problem(&icon).is_none() {
            room -= icon.data.len() as u64;
            icons.insert(role.clone(), icon.data);
        }
    }
    PluginIconTheme {
        id: theme_id(&plugin.id, &theme.id),
        title: theme.title.clone(),
        plugin: plugin.name.clone(),
        icons,
    }
}

/// Makes the themes of the plugins that are on choosable, and every other plugin theme go. A theme
/// in use that goes gives way to a built-in one, and a notice says so.
pub(crate) fn sync_plugin_themes(rt: &PluginRuntimeGlobal, cx: &mut App) {
    let plugins: Vec<ManagedPluginSnapshot> = rt.with_state(|st| {
        let with_themes = st.plugins.values().filter(|plugin| {
            !plugin.manifest.themes.is_empty() || !plugin.manifest.icon_themes.is_empty()
        });
        with_themes.cloned().collect()
    });
    let stays = |theme: &str| rt.with_state(|st| st.is_being_replaced(plugin_of(theme)));
    let (on, off): (Vec<_>, Vec<_>) = plugins.iter().partition(|plugin| plugin.shows_content());
    sync_colour_themes(&on, &off, stays, cx);
    sync_icon_themes(&on, &off, stays, cx);
}

fn sync_colour_themes(
    on: &[&ManagedPluginSnapshot],
    off: &[&ManagedPluginSnapshot],
    stays: impl Fn(&str) -> bool,
    cx: &mut App,
) {
    let had = cx
        .try_global::<PluginColourThemes>()
        .map(|themes| themes.0.clone())
        .unwrap_or_default();
    let locale = locale(cx);
    let mut themes: Vec<ColourTheme> = had.iter().filter(|t| stays(&t.id)).cloned().collect();
    let mut problems = Vec::new();
    for plugin in on {
        let texts = catalog_in_dir(&plugin.package_root, &locale).unwrap_or_default();
        for theme in &plugin.manifest.themes {
            match colour_theme(plugin, theme, &texts) {
                Ok(theme) => themes.push(theme),
                Err(problem) => problems.push(problem),
            }
        }
    }
    themes.sort_by(|a, b| plugin_of(&a.id).cmp(plugin_of(&b.id)));
    log_problems(problems, cx);

    let gone = had
        .iter()
        .filter(|theme| themes.iter().all(|kept| kept.id != theme.id));
    let mut leaving: Vec<(String, ThemeName, ThemeType)> = gone
        .map(|theme| (theme.id.clone(), theme.name.clone(), theme.file.theme_type))
        .collect();
    for plugin in off {
        leaving.extend(plugin.manifest.themes.iter().filter_map(|theme| {
            let name = ThemeName::Plugin {
                title: theme.title.clone(),
                plugin: plugin.name.clone(),
            };
            let kind = ThemeType::from_name(&theme.theme_type)?;
            Some((theme_id(&plugin.id, &theme.id), name, kind))
        }));
    }
    if themes != had {
        cx.set_global(PluginColourThemes(themes));
    }
    for (id, name, kind) in leaving {
        fall_back_from(&id, &name, kind, cx);
    }
}

fn log_problems(problems: Vec<String>, cx: &mut App) {
    let logged = std::mem::take(&mut cx.default_global::<LoggedProblems>().0);
    for problem in problems.iter().filter(|p| !logged.contains(p)) {
        let text = tr(cx, "plugins-a-theme-can-t-be", &[("arg1", problem.clone())]);
        let title = tr(cx, "plugins-plugins", &[]);
        log_line(cx, LogSeverity::Error, title, text);
    }
    cx.set_global(LoggedProblems(problems));
}

/// Puts a built-in theme wherever the settings name the colour theme `id`.
fn fall_back_from(id: &str, name: &ThemeName, kind: ThemeType, cx: &mut App) {
    let ThemeName::Plugin { title, plugin } = name else {
        return;
    };
    let sides = BuiltinTheme::ALL.map(|theme| (theme_pair_setting(theme.theme_type()), theme));
    let chosen = (ids::APPEARANCE_THEME, BuiltinTheme::of_type(kind));
    let places = std::iter::once(chosen).chain(sides);
    if replace_setting(id, places.map(|(key, theme)| (key, theme.id())), cx) {
        let instead = tr(cx, builtin_theme_title(BuiltinTheme::of_type(kind)), &[]);
        let args = [
            ("theme", title.clone()),
            ("plugin", plugin.clone()),
            ("instead", instead),
        ];
        let text = tr(cx, "plugins-theme-gone", &args);
        toast(ToastLevel::Info, text, cx);
    }
}

fn sync_icon_themes(
    on: &[&ManagedPluginSnapshot],
    off: &[&ManagedPluginSnapshot],
    stays: impl Fn(&str) -> bool,
    cx: &mut App,
) {
    let Some(bridge) = IconBridge::try_global(cx) else {
        return;
    };
    let mut leaving = bridge.plugin_themes();
    let shown = on.iter().flat_map(|plugin| {
        let themes = plugin.manifest.icon_themes.iter();
        themes.map(|theme| icon_theme(plugin, theme))
    });
    let before = bridge.generation();
    bridge.set_plugin_themes(shown.collect(), stays);
    let changed = bridge.generation() != before;
    let kept = bridge.plugin_themes();
    leaving.retain(|(id, ..)| kept.iter().all(|(kept, ..)| kept != id));
    leaving.extend(off.iter().flat_map(|plugin| {
        let themes = plugin.manifest.icon_themes.iter();
        themes.map(|theme| {
            let id = theme_id(&plugin.id, &theme.id);
            (id, theme.title.clone(), plugin.name.clone())
        })
    }));
    if changed {
        cx.refresh_windows();
    }
    for (id, title, plugin) in leaving {
        let place = [(ids::APPEARANCE_ICON_THEME, BUILT_IN_ICONS)];
        if replace_setting(&id, place, cx) {
            let text = tr(
                cx,
                "plugins-icon-theme-gone",
                &[("theme", title), ("plugin", plugin)],
            );
            toast(ToastLevel::Info, text, cx);
        }
    }
}

/// Writes the given value to each setting that names the theme `id`; `false` if none does.
fn replace_setting(
    id: &str,
    places: impl IntoIterator<Item = (&'static str, &'static str)>,
    cx: &mut App,
) -> bool {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return false;
    };
    let stored = settings.read(cx);
    let changes: Vec<_> = places
        .into_iter()
        .filter(|(key, _)| stored.text(key, WindowId::YOURS) == id)
        .map(|(key, instead)| (key, SettingValue::Text(instead.to_owned())))
        .collect();
    let named = !changes.is_empty();
    if named {
        let _ = settings.update(cx, |settings, cx| settings.apply_batch(changes, cx));
    }
    named
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nEntity, SettingsEntity, ToastHandle, ToastHost, ensure_theme_initialized,
    };
    use hikari_theme::{bundled_icon_svg, colour_themes};

    use super::*;
    use crate::installing::plugin_installer;
    use crate::theme_copy::write_theme_plugin;
    use crate::wiring::{load_installed_plugins, set_plugin_enabled};

    const PLUGIN: &str = "local.high-contrast-white-copy";
    const COLOURS: &str = "plugin:local.high-contrast-white-copy/high-contrast-white";
    const ICONS: &str = "plugin:local.high-contrast-white-copy/round";

    #[gpui::test]
    fn a_plugins_themes_come_and_go_with_it(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("hikari-themes-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let white = ColourTheme::from(BuiltinTheme::HighContrastWhite);
        let write =
            |taken: &str| write_theme_plugin(&white, "White", "Ana", &root, |id| id == taken);
        let folder = write("").unwrap();
        assert!(
            write("local.high-contrast-white-copy-2")
                .unwrap()
                .ends_with("high-contrast-white-copy-3")
        );

        let roles = IconManifest::global().roles();
        let icons = folder.join("round");
        fs::create_dir(&icons).unwrap();
        for role in roles {
            fs::write(
                icons.join(format!("{role}.svg")),
                bundled_icon_svg(role).unwrap(),
            )
            .unwrap();
        }
        let manifest = folder.join("hikari-plugin.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
        json["contributes"]["iconThemes"] =
            serde_json::json!([{"id": "round", "title": "Round", "path": "round"}]);
        fs::write(&manifest, json.to_string()).unwrap();

        let rt = PluginRuntimeGlobal::new(Some(root.join("user")));
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let toasts = cx.update(|cx| {
            ensure_theme_initialized(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            let toasts = cx.new(|_| ToastHost::new(i18n));
            cx.set_global(SettingsHandle(settings.clone()));
            cx.set_global(ToastHandle(toasts.clone()));
            cx.set_global(rt.clone());
            let installer = plugin_installer(cx).unwrap();
            let review = installer.review_dev(&folder).unwrap();
            installer.install_dev(&review, &folder).unwrap();
            load_installed_plugins(&rt, cx);
            sync_plugin_themes(&rt, cx);
            toasts
        });
        let listed = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let colours = colour_themes(cx)
                    .into_iter()
                    .any(|theme| theme.id == COLOURS);
                let icons = IconBridge::global(cx).plugin_themes();
                (colours, icons.iter().any(|(id, ..)| id == ICONS))
            })
        };
        let stored = |cx: &mut TestAppContext| {
            let places = [
                ids::APPEARANCE_THEME,
                ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME,
                ids::APPEARANCE_ICON_THEME,
            ];
            settings.read_with(cx, |s, _| places.map(|key| s.text(key, WindowId::YOURS)))
        };
        assert_eq!(listed(cx), (true, true));

        settings.update(cx, |settings, cx| {
            let chosen = [
                (ids::APPEARANCE_THEME, COLOURS),
                (ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME, COLOURS),
                (ids::APPEARANCE_ICON_THEME, ICONS),
            ];
            let chosen = chosen.map(|(key, id)| (key, SettingValue::Text(id.to_owned())));
            settings.apply_batch(chosen, cx).unwrap();
        });
        rt.with_state_mut(|st, bridge| st.begin_replacing(bridge, PLUGIN));
        cx.update(|cx| sync_plugin_themes(&rt, cx));
        assert_eq!(
            listed(cx),
            (true, true),
            "an update keeps the themes in use"
        );
        assert_eq!(stored(cx), [COLOURS, COLOURS, ICONS]);

        rt.with_state_mut(|st, _| st.end_replacing(PLUGIN));
        cx.update(|cx| {
            load_installed_plugins(&rt, cx);
            set_plugin_enabled(PLUGIN, false, cx).unwrap();
        });
        assert_eq!(listed(cx), (false, false));
        assert_eq!(
            stored(cx),
            ["highContrastWhite", "highContrastWhite", "hikarisub"]
        );
        assert_eq!(toasts.read_with(cx, |toasts, _| toasts.len()), 2);

        let [linked, large, kept] = [0, 1, 2].map(|i| icons.join(format!("{}.svg", roles[i])));
        fs::rename(&linked, root.join("outside.svg")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("outside.svg"), &linked).unwrap();
        let padded = format!("<!--{}-->", " ".repeat(MAX_ICON_BYTES as usize));
        fs::write(&large, padded + &fs::read_to_string(&kept).unwrap()).unwrap();
        let theme = rt.with_state(|st| {
            let plugin = &st.plugins[PLUGIN];
            icon_theme(plugin, &plugin.manifest.icon_themes[0])
        });
        assert_eq!(theme.icons.len(), roles.len() - 2);
        assert!(theme.icons.contains_key(&roles[2]));
        fs::remove_dir_all(&root).unwrap();
    }
}
