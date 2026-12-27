use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{App, AsyncApp, Global, Task};
use hikari_plugin_protocol::manifest::{Manifest, permission_increase};
use hikari_plugin_protocol::registry::Source;
use hikari_plugin_runtime::installer::{InstallRefusal, InstallReview, Installer};
use hikari_shell::{LogSeverity, log_line};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::installing::{change_files, plugin_installer, text};
use crate::manifest_text::refusal_text;
use crate::wiring::{plugin_name, tr};

const QUIET_FOR: Duration = Duration::from_millis(300);

/// Why the changed files of a dev plugin don't run yet.
#[derive(Clone)]
pub(crate) enum DevProblem {
    Broken(String),
    AsksForMore,
}

pub(crate) struct DevPlugin {
    pub(crate) folder: PathBuf,
    /// The installed version it stands in for.
    pub(crate) overrides: Option<String>,
    pub(crate) problem: Option<DevProblem>,
    _watch: Task<()>,
}

#[derive(Default)]
struct DevPlugins(BTreeMap<String, DevPlugin>);

impl Global for DevPlugins {}

pub(crate) fn dev_plugin<'a>(plugin: &str, cx: &'a App) -> Option<&'a DevPlugin> {
    cx.try_global::<DevPlugins>()?.0.get(plugin)
}

/// Watches the folders of exactly the dev plugins that are loaded now.
pub(crate) fn watch_dev_plugins(cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        return;
    };
    let Ok(registry) = installer.registry() else {
        return;
    };
    let overridden = installer.overridden().unwrap_or_default();
    let mut watched = std::mem::take(&mut cx.default_global::<DevPlugins>().0);
    let mut loaded = BTreeMap::new();
    for (id, entry) in registry {
        if entry.source != Source::Dev {
            continue;
        }
        let folder = PathBuf::from(entry.path);
        let known = watched.remove(&id).filter(|known| known.folder == folder);
        let mut plugin = known.unwrap_or_else(|| DevPlugin {
            _watch: watch(id.clone(), folder.clone(), cx),
            folder,
            overrides: None,
            problem: waits_for_review(&installer, &id).then_some(DevProblem::AsksForMore),
        });
        plugin.overrides = overridden.get(&id).map(|under| under.version.clone());
        loaded.insert(id, plugin);
    }
    cx.default_global::<DevPlugins>().0 = loaded;
}

pub(crate) fn set_dev_problem(plugin: &str, problem: Option<DevProblem>, cx: &mut App) {
    if let Some(plugin) = cx.default_global::<DevPlugins>().0.get_mut(plugin) {
        plugin.problem = problem;
        cx.refresh_windows();
    }
}

/// Whether `manifest` asks for more than the user said yes to when the dev plugin was loaded.
pub(crate) fn asks_for_more(installer: &Installer, plugin: &str, manifest: &Manifest) -> bool {
    !installer
        .accepted_manifest(plugin)
        .is_ok_and(|accepted| !permission_increase(&accepted, manifest).any())
}

/// Whether the files in a dev plugin's folder ask for more than the user said yes to.
pub(crate) fn waits_for_review(installer: &Installer, plugin: &str) -> bool {
    installer
        .installed_manifest(plugin)
        .is_ok_and(|manifest| asks_for_more(installer, plugin, &manifest))
}

fn watch(plugin: String, folder: PathBuf, cx: &App) -> Task<()> {
    let (changed, changes) = mpsc::unbounded();
    let starting = cx.background_executor().spawn({
        let folder = folder.clone();
        async move { watcher(folder, changed) }
    });
    cx.spawn(async move |cx| {
        let Some(_watcher) = starting.await else {
            return;
        };
        // Drop `changes` before `_watcher`: `notify` drops `changed` on its own thread.
        let mut changes = changes;
        while changes.next().await.is_some() {
            loop {
                cx.background_executor().timer(QUIET_FOR).await;
                let mut is_quiet = true;
                while changes.try_recv().is_ok() {
                    is_quiet = false;
                }
                if is_quiet {
                    break;
                }
            }
            reload(&plugin, &folder, cx).await;
        }
    })
}

fn watcher(folder: PathBuf, changed: mpsc::UnboundedSender<()>) -> Option<RecommendedWatcher> {
    let root = folder.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|event| {
            event.need_rescan()
                || !event.kind.is_access() && event.paths.iter().any(|path| is_part(path, &root))
        }) {
            let _ = changed.unbounded_send(());
        }
    })
    .ok()?;
    watcher.watch(&folder, RecursiveMode::Recursive).ok()?;
    Some(watcher)
}

/// Hidden files and folders are not part of a plugin.
fn is_part(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|inside| {
        !inside
            .iter()
            .any(|name| name.to_string_lossy().starts_with('.'))
    })
}

enum Held {
    Refused(InstallRefusal),
    OtherId(String),
    AsksForMore,
}

/// Reviews the changed files of a dev plugin, which may only replace the running ones when they ask for no more than
/// the user said yes to.
fn review_change(
    installer: &Installer,
    plugin: &str,
    folder: &Path,
) -> Result<InstallReview, Held> {
    let review = installer.review_dev(folder).map_err(Held::Refused)?;
    let manifest = &review.package.manifest;
    if manifest.id != plugin {
        return Err(Held::OtherId(manifest.id.clone()));
    }
    if asks_for_more(installer, plugin, manifest) {
        return Err(Held::AsksForMore);
    }
    Ok(review)
}

async fn reload(plugin: &str, folder: &Path, cx: &mut AsyncApp) {
    let Some(installer) = cx.update(|cx| plugin_installer(cx)) else {
        return;
    };
    let reviewed = cx.background_executor().spawn({
        let (plugin, folder) = (plugin.to_owned(), folder.to_path_buf());
        async move { review_change(&installer, &plugin, &folder) }
    });
    let problem = match reviewed.await {
        Ok(review) => {
            let (done, loaded) = oneshot::channel();
            let folder = folder.to_path_buf();
            let change = move |installer: &Installer| installer.install_dev(&review, &folder);
            let tell = move |installed: Result<(), String>, _: &mut App| {
                let _ = done.send(installed);
            };
            cx.update(|cx| change_files(plugin, change, tell, cx));
            match loaded.await {
                Ok(Err(why)) => Some(DevProblem::Broken(why)),
                _ => None,
            }
        }
        Err(Held::AsksForMore) => Some(DevProblem::AsksForMore),
        Err(Held::OtherId(id)) => {
            Some(DevProblem::Broken(cx.update(|cx| {
                tr(cx, "plugins-its-manifest-now-says-the", &[("arg1", id)])
            })))
        }
        Err(Held::Refused(refusal)) => {
            Some(DevProblem::Broken(cx.update(|cx| {
                text(cx, |i18n| refusal_text(&refusal, i18n)).unwrap_or_default()
            })))
        }
    };
    cx.update(|cx| {
        if let Some(problem) = &problem {
            let why = match problem {
                DevProblem::Broken(why) => why.clone(),
                DevProblem::AsksForMore => tr(cx, "plugins-it-asks-for-more-than-f7459256", &[]),
            };
            log_line(cx, LogSeverity::Error, plugin_name(plugin, cx), why);
        }
        set_dev_problem(plugin, problem, cx);
    });
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_plugin_runtime::installer::InstallRefusalKind;

    use super::*;
    use crate::runtime::PluginRuntimeGlobal;
    use crate::wiring::{load_installed_plugins, set_plugin_enabled};

    const ID: &str = "org.example.hello";

    #[gpui::test]
    fn changed_files_run_only_when_they_ask_for_no_more(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("hikari-dev-reload-{}", std::process::id()));
        let folder = root.join("source");
        std::fs::create_dir_all(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        std::fs::write(folder.join("plugin.wasm"), "").unwrap();
        let write = |id: &str, version: &str, permissions: &str| {
            let manifest = format!(
                r#"{{"id": "{id}", "name": "Hello", "version": "{version}", "api": 1, "wasm": "plugin.wasm", "authors": ["Ana"], "permissions": {{{permissions}}}}}"#
            );
            std::fs::write(folder.join("hikari-plugin.json"), manifest).unwrap();
        };
        let rt = PluginRuntimeGlobal::new(Some(root.join("user")));
        cx.update(|cx| cx.set_global(rt.clone()));
        write(ID, "1.0.0", "");
        cx.update(|cx| {
            let installer = plugin_installer(cx).unwrap();
            let review = installer.review_dev(&folder).unwrap();
            installer.install_dev(&review, &folder).unwrap();
            load_installed_plugins(&rt, cx);
            let unwatched = DevPlugin {
                folder: folder.clone(),
                overrides: None,
                problem: None,
                _watch: Task::ready(()),
            };
            let loaded = &mut cx.default_global::<DevPlugins>().0;
            loaded.insert(ID.to_owned(), unwatched);
        });

        let reload = |cx: &mut TestAppContext| {
            let folder = folder.clone();
            cx.spawn(async move |mut cx| reload(ID, &folder, &mut cx).await)
                .detach();
            cx.run_until_parked();
            let version = rt.with_state(|st| st.plugins[ID].version.clone());
            let problem = cx.update(|cx| dev_plugin(ID, cx).unwrap().problem.clone());
            (version, problem)
        };

        write(ID, "1.1.0", "");
        assert!(matches!(reload(cx), (version, None) if version == "1.1.0"));

        write(
            ID,
            "1.2.0",
            r#""network": {"hosts": ["example.org"], "reason": "Looks words up"}"#,
        );
        assert!(matches!(
            reload(cx),
            (version, Some(DevProblem::AsksForMore)) if version == "1.1.0"
        ));

        write("org.example.other", "1.3.0", "");
        assert!(matches!(
            reload(cx),
            (version, Some(DevProblem::Broken(_))) if version == "1.1.0"
        ));

        write(ID, "1.4.0", "");
        assert!(matches!(reload(cx), (version, None) if version == "1.4.0"));

        write(
            ID,
            "1.5.0",
            r#""network": {"hosts": ["example.org"], "reason": "Looks words up"}"#,
        );
        cx.update(|cx| {
            load_installed_plugins(&rt, cx);
            assert!(!rt.with_state(|st| st.runs(&st.plugins[ID])));
            assert!(set_plugin_enabled(ID, true, cx).is_err());

            let installer = plugin_installer(cx).unwrap();
            let review = installer.review_dev(&folder).unwrap();
            installer.install_dev(&review, &folder).unwrap();
            load_installed_plugins(&rt, cx);
            assert!(rt.with_state(|st| st.runs(&st.plugins[ID])));

            let file = folder.join("hikari-plugin.json");
            let manifest = std::fs::read_to_string(&file).unwrap();
            let for_later = r#""api": 1, "hikari": ">=99.0.0""#;
            std::fs::write(&file, manifest.replace(r#""api": 1"#, for_later)).unwrap();
            load_installed_plugins(&rt, cx);
            assert!(!rt.with_state(|st| st.runs(&st.plugins[ID])));
            assert!(set_plugin_enabled(ID, true, cx).is_err());
            let refused = installer.review_dev(&folder).unwrap_err();
            assert_eq!(refused.kind, InstallRefusalKind::NeedsNewerHikari);
        });
        std::fs::remove_dir_all(&root).unwrap();
    }
}
