use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Global};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::package::ContentFileChecks;
use hikari_shell::I18nHandle;

use crate::events::PluginEvents;
use crate::manager::PluginManagerController;
use crate::runtime::PluginRuntimeGlobal;
use crate::wiring::{PLUGIN_API_VERSION, load_plugin, refresh_contributions, tr};

pub type PluginHook = dyn Fn(&str, &mut App);

/// Ends everything the app runs from a plugin's folder, before its files change.
#[derive(Clone)]
pub struct PluginFilesGuard(pub Rc<PluginHook>);

impl Global for PluginFilesGuard {}

/// Supplies the checks on the graphs, layouts, styles and dictionaries in a package.
#[derive(Clone)]
pub struct PluginContentChecks(pub Rc<dyn Fn() -> ContentFileChecks>);

impl Global for PluginContentChecks {}

/// The installer of the user folder with the app's checks, or `None` for a copy without one.
pub fn plugin_installer(cx: &App) -> Option<Installer> {
    let user_folder = cx
        .try_global::<PluginRuntimeGlobal>()?
        .with_state(|st| st.user_dir.clone());
    let mut installer =
        PluginManagerController::new(user_folder, PLUGIN_API_VERSION).into_installer()?;
    installer.set_app_version(env!("CARGO_PKG_VERSION"));
    if let Some(i18n) = cx.try_global::<I18nHandle>() {
        installer.set_locale(i18n.0.read(cx).locale());
    }
    if let Some(checks) = cx.try_global::<PluginContentChecks>() {
        installer.check_content_with((checks.0)());
    }
    Some(installer)
}

/// Stops the plugin, installs the reviewed package in the background, starts what is there then and calls `done`.
///
/// `retrusted` says the user agreed to the changed signing key; without that such a package is refused.
pub fn install_reviewed(
    review: Arc<InstallReview>,
    retrusted: bool,
    done: impl FnOnce(Result<(), String>, &mut App) + 'static,
    cx: &mut App,
) {
    let (Some(installer), Some(rt)) = (
        plugin_installer(cx),
        cx.try_global::<PluginRuntimeGlobal>().cloned(),
    ) else {
        let why = tr(cx, "plugins-plugins-need-a-user-folder", &[]);
        return done(Err(why), cx);
    };
    let plugin = review.package.manifest.id.clone();
    if !take_out(&rt, &plugin, cx) {
        let why = "its files are already being changed".to_owned();
        return done(Err(not_finished(why, cx)), cx);
    }
    let installing = cx.background_executor().spawn(async move {
        let installed = installer.install(&review, retrusted);
        (installer, installed)
    });
    cx.spawn(async move |cx| {
        let (installer, installed) = installing.await;
        cx.update(|cx| {
            put_back(&rt, &installer, &plugin, cx);
            done(installed.map_err(|why| not_finished(why, cx)), cx);
        });
    })
    .detach();
}

fn not_finished(why: String, cx: &App) -> String {
    tr(cx, "plugins-hikarisub-couldn-t-finish", &[("arg1", why)])
}

fn take_out(rt: &PluginRuntimeGlobal, plugin: &str, cx: &mut App) -> bool {
    if !rt.with_state_mut(|st, bridge| st.begin_replacing(bridge, plugin)) {
        return false;
    }
    if let Some(events) = cx.try_global::<PluginEvents>() {
        events.forget(plugin);
    }
    if let Some(guard) = cx.try_global::<PluginFilesGuard>().cloned() {
        (guard.0)(plugin, cx);
    }
    show_changes(rt, plugin, cx);
    true
}

fn put_back(rt: &PluginRuntimeGlobal, installer: &Installer, plugin: &str, cx: &mut App) {
    rt.with_state_mut(|st, _| st.end_replacing(plugin));
    load_plugin(rt, installer, plugin);
    show_changes(rt, plugin, cx);
}

fn show_changes(rt: &PluginRuntimeGlobal, plugin: &str, cx: &mut App) {
    rt.sync_plugin_shortcuts_to_keymap(plugin, cx);
    refresh_contributions(rt, cx);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui::TestAppContext;
    use hikari_plugin_runtime::package::PackageFile;

    use super::*;
    use crate::wiring::load_installed_plugins;

    const ID: &str = "org.example.hello";

    fn review(version: &str, cx: &mut TestAppContext) -> Arc<InstallReview> {
        let manifest = format!(
            r#"{{"id": "{ID}", "name": "Hello", "version": "{version}", "api": 1, "wasm": "plugin.wasm", "authors": ["Ana"]}}"#
        );
        let file = |path: &str, data: &str| PackageFile {
            path: path.to_owned(),
            data: data.as_bytes().to_vec(),
        };
        let files = vec![
            file("hikari-plugin.json", &manifest),
            file("plugin.wasm", ""),
        ];
        let installer = cx.update(|cx| plugin_installer(cx)).unwrap();
        Arc::new(installer.review(b"", files, None).unwrap())
    }

    #[gpui::test]
    fn a_plugin_stays_out_while_its_files_are_replaced(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("hikari-installing-{}", std::process::id()));
        let rt = PluginRuntimeGlobal::new(Some(root.clone()));
        cx.update(|cx| cx.set_global(rt.clone()));
        let told = Rc::new(Cell::new(false));
        let tell = told.clone();
        cx.update(|cx| {
            cx.observe_global::<PluginRuntimeGlobal>(move |_| tell.set(true))
                .detach()
        });
        let loaded = || rt.with_state(|st| st.plugins.get(ID).map(|p| p.version.clone()));
        let answers = Rc::new(RefCell::new(Vec::new()));
        let install = |review, cx: &mut TestAppContext| {
            let heard = answers.clone();
            let done = move |answer: Result<(), String>, _: &mut App| {
                heard.borrow_mut().push(answer.is_ok());
            };
            cx.update(|cx| install_reviewed(review, false, done, cx));
        };

        install(review("1.0.0", cx), cx);
        cx.run_until_parked();
        assert_eq!(loaded().as_deref(), Some("1.0.0"));
        assert!(told.take());

        let update = review("2.0.0", cx);
        install(update.clone(), cx);
        load_installed_plugins(&rt);
        assert_eq!(loaded(), None);
        install(update, cx);
        assert_eq!(*answers.borrow(), [true, false]);

        cx.run_until_parked();
        assert_eq!(loaded().as_deref(), Some("2.0.0"));
        assert!(told.get());
        assert_eq!(*answers.borrow(), [true, false, true]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
