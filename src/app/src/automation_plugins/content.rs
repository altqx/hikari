use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gpui::App;
use hikari_plugin_protocol::manifest::ContentFile;
use hikari_plugins_ui::{
    ManagedPluginSnapshot, PluginRuntimeGlobal, on_plugins_changed, package_file,
};
use hikari_shell::{
    PluginContent, PluginContentFile, PluginDictionaryFiles, PluginLayoutFile, PluginTextSnippet,
    set_plugin_content,
};

/// Shows what the plugins that are on bring in the app's own lists, now and whenever they change.
pub(super) fn install(cx: &mut App) {
    refresh(cx);
    if let Some(watch) = on_plugins_changed(cx, refresh) {
        watch.detach();
    }
}

fn refresh(cx: &mut App) {
    let Some(runtime) = cx.try_global::<PluginRuntimeGlobal>() else {
        return;
    };
    let plugins: Vec<ManagedPluginSnapshot> =
        runtime.with_state(|state| state.plugins.values().cloned().collect());
    set_plugin_content(content_of(&plugins), cx);
}

fn written_at(file: &Path) -> Option<SystemTime> {
    file.metadata().ok()?.modified().ok()
}

fn content_of(plugins: &[ManagedPluginSnapshot]) -> PluginContent {
    let mut content = PluginContent::default();
    for plugin in plugins.iter().filter(|plugin| plugin.shows_content()) {
        let root = plugin.package_root.as_path();
        let files = |listed: &[ContentFile]| {
            let known = listed.iter().filter_map(|file| {
                let path = package_file(root, &file.path)?;
                Some(PluginContentFile {
                    plugin: plugin.id.clone(),
                    plugin_name: plugin.name.clone(),
                    title: file.title.clone(),
                    changed: written_at(&path),
                    file: path,
                })
            });
            known.collect::<Vec<_>>()
        };
        let manifest = &plugin.manifest;
        content.style_catalogues.extend(files(&manifest.styles));
        content
            .karaoke_presets
            .extend(files(&manifest.karaoke_presets));
        content.node_graphs.extend(files(&manifest.graphs));
        let dictionaries = manifest.dictionaries.iter().filter_map(|dictionary| {
            let aff = package_file(root, &dictionary.aff)?;
            let dic = package_file(root, &dictionary.dic)?;
            Some(PluginDictionaryFiles {
                plugin: plugin.id.clone(),
                plugin_name: plugin.name.clone(),
                title: dictionary.title.clone(),
                language: dictionary.language.clone(),
                changed: [written_at(&aff), written_at(&dic)],
                aff,
                dic,
            })
        });
        content.dictionaries.extend(dictionaries);
        let layouts = manifest.layouts.iter().map(|layout| PluginLayoutFile {
            plugin_name: plugin.name.clone(),
            title: layout.title.clone(),
            folder: root.to_owned(),
            file: PathBuf::from(&layout.path),
            changed: package_file(root, &layout.path).and_then(|file| written_at(&file)),
        });
        content.layouts.extend(layouts);
        let snippets = manifest.snippets.iter().map(|snippet| PluginTextSnippet {
            plugin: plugin.id.clone(),
            plugin_name: plugin.name.clone(),
            title: snippet.title.clone(),
            prefix: snippet.prefix.clone(),
            insert: snippet.insert.clone(),
            description: snippet.description.clone(),
        });
        content.snippets.extend(snippets);
    }
    content
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use hikari_plugin_protocol::manifest::parse_manifest;
    use hikari_plugin_protocol::registry::InstalledPlugin;
    use hikari_plugins_ui::PluginRuntimeState;

    use super::*;

    const MANIFEST: &str = r#"{
        "id": "org.example.pack", "name": "Pack", "version": "1.0.0", "api": 1, "authors": ["Ana"],
        "contributes": {
            "styles": [{"id": "signs", "title": "Signs", "path": "signs.sty"}],
            "graphs": [{"id": "burst", "title": "Burst", "path": "burst.json"}],
            "layouts": [{"id": "desk", "title": "Desk", "path": "desk.json"}]
        }
    }"#;

    #[test]
    fn a_plugin_brings_its_files_only_while_it_is_on() {
        let root = env::temp_dir().join(format!("hikari-plugin-content-{}", process::id()));
        let package = root.join("package");
        fs::create_dir_all(&package).unwrap();
        fs::write(package.join("signs.sty"), "Style: Signs").unwrap();
        fs::write(root.join("burst.json"), "{}").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("burst.json"), package.join("burst.json")).unwrap();

        let mut plugin = PluginRuntimeState::snapshot_from_installed(
            "org.example.pack",
            &InstalledPlugin {
                enabled: true,
                ..InstalledPlugin::default()
            },
            parse_manifest(MANIFEST, 1).unwrap(),
            root.join("data"),
        );
        plugin.package_root = package.clone();
        let mut plugins = [plugin];

        let content = content_of(&plugins);
        assert_eq!(content.style_catalogues[0].file, package.join("signs.sty"));
        assert!(content.node_graphs.is_empty(), "a link leaves the package");
        let layout = &content.layouts[0];
        assert_eq!(layout.folder.join(&layout.file), package.join("desk.json"));

        let updated = fs::File::options()
            .write(true)
            .open(package.join("signs.sty"))
            .unwrap();
        updated.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        assert_ne!(content_of(&plugins), content, "an update keeps the path");

        plugins[0].enabled = false;
        assert_eq!(content_of(&plugins), PluginContent::default());
        fs::remove_dir_all(&root).unwrap();
    }
}
