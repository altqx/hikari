use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, PoisonError};

use gpui::{App, Global, SharedString};
use hikari_i18n::I18n;
use hikari_plugin_protocol::manifest::Manifest;
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_protocol::text::{catalog_in_files, localize};
use hikari_plugin_runtime::installer::{InstallRefusal, InstallReview, Installer};
use hikari_plugin_runtime::package::{ContentFileChecks, Package};
use hikari_plugin_runtime::package_file::{PackageReadError, read_package};
use hikari_plugin_runtime::secrets::SecretOwner;
use hikari_shell::{
    CommandError, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nHandle,
    MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity, OpenFileRequest,
    OpenFolderRequest, ToastButton, ToastHandle, ToastLevel,
};

use crate::dev_reload::set_dev_problem;
use crate::manager::PluginManagerController;
use crate::manifest_text::{package_problem_text, package_read_text, refusal_text, say};
use crate::market_client::DownloadProblem;
use crate::marketplace::keep_current;
use crate::question::{
    INSTALL, InstallQuestion, KEEP, Origin, UNINSTALL, UNINSTALL_KEEP_DATA, uninstall_question,
    unload_question,
};
use crate::runtime::PluginRuntimeGlobal;
use crate::settings_page::plugin_secrets;
use crate::theme_copy::save_theme_copy;
use crate::wiring::{
    PLUGIN_API_VERSION, PluginsPanelRequest, ask, load_plugin, plugin_name, plugins_changed, tr,
};

pub type PluginHook = dyn Fn(&str, &mut App);

/// Ends everything the app runs from a plugin's folder, before its files change.
#[derive(Clone)]
pub struct PluginFilesGuard(pub Rc<PluginHook>);

impl Global for PluginFilesGuard {}

/// Supplies the checks on the graphs, layouts, styles and dictionaries in a package.
#[derive(Clone)]
pub struct PluginContentChecks(pub Rc<dyn Fn() -> ContentFileChecks>);

impl Global for PluginContentChecks {}

pub(crate) fn locale(cx: &App) -> String {
    cx.try_global::<I18nHandle>()
        .map(|i18n| i18n.0.read(cx).locale().to_owned())
        .unwrap_or_default()
}

pub(crate) fn text<R>(cx: &App, read: impl FnOnce(&I18n) -> R) -> Option<R> {
    let i18n = cx.try_global::<I18nHandle>()?;
    Some(read(i18n.0.read(cx).runtime()))
}

/// The installer of the user folder with the app's checks, or `None` for a copy without one.
pub fn plugin_installer(cx: &App) -> Option<Installer> {
    let user_folder = cx
        .try_global::<PluginRuntimeGlobal>()?
        .with_state(|st| st.user_dir.clone());
    let mut installer =
        PluginManagerController::new(user_folder, PLUGIN_API_VERSION).into_installer()?;
    installer.set_app_version(env!("CARGO_PKG_VERSION"));
    installer.set_locale(locale(cx));
    if let Some(checks) = cx.try_global::<PluginContentChecks>() {
        installer.check_content_with((checks.0)());
    }
    Some(installer)
}

pub(crate) fn tell(title: &str, message: String, cx: &mut App) {
    let spec = MessageBoxSpec {
        title: tr(cx, title, &[]),
        text: message,
        severity: NoticeSeverity::Error,
        choices: vec![MessageChoice::new(
            "ok",
            tr(cx, "plugins-ok", &[]),
            MessageChoiceRole::Accept,
            true,
        )],
        ..Default::default()
    };
    ask(spec, Box::new(|_, _| {}), cx);
}

pub(crate) fn tell_not_installed(message: Option<String>, cx: &mut App) {
    tell(
        "plugins-plugin-not-installed",
        message.unwrap_or_default(),
        cx,
    );
}

pub(crate) fn no_user_folder(cx: &App) -> String {
    tr(cx, "plugins-plugins-need-a-user-folder", &[])
}

fn picked(outcome: FileDialogOutcome) -> Option<PathBuf> {
    match outcome {
        FileDialogOutcome::Selected(paths) => paths.into_iter().next(),
        _ => None,
    }
}

fn file_dialogs(cx: &App) -> Result<Arc<dyn hikari_shell::FileDialogBackend>, CommandError> {
    cx.try_global::<FileDialogService>()
        .map(|service| Arc::clone(service.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))
}

/// Asks for a `.hikariplugin` file. With `updating`, it must be a version of that plugin.
pub fn pick_plugin_package(updating: Option<String>, cx: &mut App) -> Result<(), CommandError> {
    let prompt = SharedString::from(tr(cx, "plugins-choose-a-plugin-package", &[]));
    file_dialogs(cx)?.open_files(
        OpenFileRequest {
            role: FileDialogRole::Custom("pluginPackage"),
            prompt_ftl: Cow::Borrowed("plugins-choose-a-plugin-package"),
            filters: vec![FileFilter::new(
                "plugins-hikarisub-plugins-hikariplugin",
                ["hikariplugin"],
            )],
            multiple: false,
            initial_dir: None,
        },
        PathBuf::new(),
        prompt,
        cx,
        Box::new(|outcome, cx| {
            if let Some(file) = picked(outcome) {
                install_package_file(file, updating, cx);
            }
        }),
    );
    Ok(())
}

fn pick_folder(
    role: &'static str,
    prompt: &'static str,
    chosen: fn(PathBuf, &mut App),
    cx: &mut App,
) -> Result<(), CommandError> {
    let title = SharedString::from(tr(cx, prompt, &[]));
    file_dialogs(cx)?.open_folders(
        OpenFolderRequest {
            role: FileDialogRole::Custom(role),
            prompt_ftl: Cow::Borrowed(prompt),
            multiple: false,
            initial_dir: None,
        },
        PathBuf::new(),
        title,
        cx,
        Box::new(move |outcome, cx| {
            if let Some(folder) = picked(outcome) {
                chosen(folder, cx);
            }
        }),
    );
    Ok(())
}

pub(crate) fn pick_dev_folder(cx: &mut App) -> Result<(), CommandError> {
    let prompt = "plugins-choose-a-plugin-folder";
    pick_folder("pluginDev", prompt, install_dev_folder, cx)
}

pub(crate) fn pick_theme_copy_folder(cx: &mut App) -> Result<(), CommandError> {
    let prompt = "plugins-choose-where-to-save-the";
    pick_folder("pluginThemeCopy", prompt, save_theme_copy, cx)
}

type Reviewed = Result<InstallReview, InstallRefusal>;

/// Reviews a `.hikariplugin` file and asks before installing it.
pub fn install_package_file(file: PathBuf, updating: Option<String>, cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        return tell_not_installed(Some(no_user_folder(cx)), cx);
    };
    let reviewed = cx.background_executor().spawn({
        let file = file.clone();
        async move {
            read_package(&file)
                .map(|read| installer.review(&read.package, read.files, read.signature.as_deref()))
        }
    });
    cx.spawn(async move |cx| {
        let reviewed = reviewed.await;
        cx.update(|cx| offer_package(&file, reviewed, updating.as_deref(), cx));
    })
    .detach();
}

fn offer_package(
    file: &Path,
    reviewed: Result<Reviewed, PackageReadError>,
    updating: Option<&str>,
    cx: &mut App,
) {
    let reviewed = match reviewed {
        Ok(reviewed) => reviewed,
        Err(problem) => {
            let why = text(cx, |i18n| package_read_text(file, &problem, i18n));
            return tell_not_installed(why, cx);
        }
    };
    if let (Ok(review), Some(wanted)) = (&reviewed, updating)
        && wanted != review.package.manifest.id
    {
        let packed = localized(&review.package, &locale(cx)).name;
        let installed = plugin_name(wanted, cx);
        let why = text(cx, |i18n| {
            say(
                i18n,
                "plugins-this-package-is-not-an",
                &[&packed, &installed],
            )
        });
        return tell_not_installed(why, cx);
    }
    offer(reviewed, Origin::File, cx);
}

pub(crate) fn download_problem_text(problem: &DownloadProblem, i18n: &I18n) -> String {
    match problem {
        DownloadProblem::OtherOrigin => say(i18n, "plugins-the-marketplace-lists-a-download", &[]),
        DownloadProblem::Failed(why) => say(i18n, "plugins-couldn-t-download-the-plugin", &[why]),
        DownloadProblem::NotAsListed(why) => say(i18n, "plugins-the-download-isn-t-the", &[why]),
        DownloadProblem::Package(problem) => package_problem_text(problem, i18n),
    }
}

/// Asks before installing a reviewed package from the marketplace.
pub(crate) fn offer_download(
    reviewed: Result<Reviewed, DownloadProblem>,
    origin: Origin,
    cx: &mut App,
) {
    match reviewed {
        Ok(reviewed) => offer(reviewed, origin, cx),
        Err(problem) => {
            let why = text(cx, |i18n| download_problem_text(&problem, i18n));
            tell_not_installed(why, cx);
        }
    }
}

/// Reviews the plugin in `folder` and asks before loading it as a dev plugin.
pub fn install_dev_folder(folder: PathBuf, cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        return tell_not_installed(Some(no_user_folder(cx)), cx);
    };
    let reviewed = cx.background_executor().spawn({
        let folder = folder.clone();
        async move { installer.review_dev(&folder) }
    });
    cx.spawn(async move |cx| {
        let reviewed = reviewed.await;
        cx.update(|cx| offer(reviewed, Origin::Folder(folder), cx));
    })
    .detach();
}

fn offer(reviewed: Reviewed, origin: Origin, cx: &mut App) {
    match reviewed {
        Ok(review) => ask_install(review, origin, cx),
        Err(refusal) => {
            let why = text(cx, |i18n| refusal_text(&refusal, i18n));
            tell_not_installed(why, cx);
        }
    }
}

pub(crate) fn localized(package: &Package, locale: &str) -> Manifest {
    let mut manifest = package.manifest.clone();
    let texts: Vec<(String, Vec<u8>)> = package
        .files
        .iter()
        .filter(|file| file.path.starts_with("i18n/"))
        .map(|file| (file.path.clone(), file.data.clone()))
        .collect();
    if let (Ok(catalog), Ok(english)) = (
        catalog_in_files(&texts, locale),
        catalog_in_files(&texts, ""),
    ) {
        localize(&mut manifest, &catalog, &english);
    }
    manifest
}

fn ask_install(review: InstallReview, origin: Origin, cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        return tell_not_installed(Some(no_user_folder(cx)), cx);
    };
    let id = review.package.manifest.id.as_str();
    let current = if review.installed_version.is_empty() {
        None
    } else if review.source == Source::Dev {
        installer.accepted_manifest(id).ok()
    } else {
        installer.installed_manifest(id).ok()
    };
    let question = InstallQuestion {
        review: &review,
        manifest: &localized(&review.package, installer.locale()),
        current: current.as_ref(),
        origin: &origin,
        held: installer.registry().is_ok_and(|installed| {
            let held = installed.get(id).map(|plugin| plugin.held.as_str());
            held == Some(review.package.manifest.version.as_str())
        }),
    };
    let Some(spec) = text(cx, |i18n| question.message(i18n)) else {
        return;
    };
    let answered = move |answer: &str, cx: &mut App| match answer {
        INSTALL => install(review, origin, cx),
        KEEP => {
            let _ = edit_installed(&review.package.manifest.id, cx, keep_current);
        }
        _ => {}
    };
    ask(spec, Box::new(answered), cx);
}

fn install(review: InstallReview, origin: Origin, cx: &mut App) {
    let id = review.package.manifest.id.clone();
    let plugin = id.clone();
    let is_dev = matches!(origin, Origin::Folder(_));
    let change = move |installer: &Installer| match origin {
        Origin::Folder(folder) => installer.install_dev(&review, &folder),
        Origin::File | Origin::Marketplace { .. } => {
            installer.install(&review, review.needs_retrust)
        }
    };
    let done = move |installed: Result<(), String>, cx: &mut App| match installed {
        Ok(()) => {
            if is_dev {
                set_dev_problem(&id, None, cx);
            }
            cx.set_global(PluginsPanelRequest::Choose(id));
        }
        Err(why) => tell_not_installed(Some(why), cx),
    };
    change_files(&plugin, change, done, cx);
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
    let plugin = review.package.manifest.id.clone();
    let change = move |installer: &Installer| installer.install(&review, retrusted);
    change_files(&plugin, change, done, cx);
}

/// Stops the plugin, runs `change` on its files in the background, starts what is there then and calls `done`.
pub(crate) fn change_files<T: Send + 'static>(
    plugin: &str,
    change: impl FnOnce(&Installer) -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>, &mut App) + 'static,
    cx: &mut App,
) {
    let (Some(installer), Some(rt)) = (
        plugin_installer(cx),
        cx.try_global::<PluginRuntimeGlobal>().cloned(),
    ) else {
        return done(Err(no_user_folder(cx)), cx);
    };
    if !take_out(&rt, plugin, cx) {
        let why = "its files are already being changed".to_owned();
        return done(Err(not_finished(why, cx)), cx);
    }
    let plugin = plugin.to_owned();
    let changing = cx.background_executor().spawn(async move {
        let changed = change(&installer);
        (installer, changed)
    });
    cx.spawn(async move |cx| {
        let (installer, changed) = changing.await;
        cx.update(|cx| {
            put_back(&rt, &installer, &plugin, cx);
            done(changed.map_err(|why| not_finished(why, cx)), cx);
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
    show_changes(rt, plugin, cx);
    if let Some(guard) = cx.try_global::<PluginFilesGuard>().cloned() {
        (guard.0)(plugin, cx);
    }
    true
}

fn put_back(rt: &PluginRuntimeGlobal, installer: &Installer, plugin: &str, cx: &mut App) {
    rt.with_state_mut(|st, _| st.end_replacing(plugin));
    load_plugin(rt, installer, plugin, cx);
    show_changes(rt, plugin, cx);
}

fn show_changes(rt: &PluginRuntimeGlobal, plugin: &str, cx: &mut App) {
    rt.sync_plugin_shortcuts_to_keymap(plugin, cx);
    plugins_changed(cx);
    cx.refresh_windows();
}

/// Saves a change of what `plugins.json` says of a plugin whose files stay the same.
pub(crate) fn edit_installed(
    plugin: &str,
    cx: &mut App,
    change: impl FnOnce(&mut InstalledPlugin),
) -> Result<(), String> {
    let Some(installer) = plugin_installer(cx) else {
        return Err(no_user_folder(cx));
    };
    installer.edit(plugin, change)?;
    let entry = installer.registry()?.remove(plugin);
    if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
        rt.with_state_mut(|st, _| {
            if let (Some(shown), Some(entry)) = (st.plugins.get_mut(plugin), &entry) {
                shown.take_choices(entry);
            }
        });
    }
    plugins_changed(cx);
    cx.refresh_windows();
    Ok(())
}

/// Stops the plugin and starts it again as `plugins.json` says now.
pub(crate) fn reload_plugin(plugin: &str, cx: &mut App) {
    if let (Some(installer), Some(rt)) = (
        plugin_installer(cx),
        cx.try_global::<PluginRuntimeGlobal>().cloned(),
    ) && take_out(&rt, plugin, cx)
    {
        put_back(&rt, &installer, plugin, cx);
    }
}

/// Installs an update nobody has to be asked about, unless the installed version changed meanwhile.
pub(crate) fn install_update(review: InstallReview, cx: &mut App) {
    let id = review.package.manifest.id.as_str();
    let is_current = plugin_installer(cx)
        .and_then(|installer| installer.registry().ok())
        .is_some_and(|installed| {
            installed
                .get(id)
                .is_some_and(|plugin| plugin.version == review.installed_version)
        });
    if is_current {
        install_reviewed(Arc::new(review), false, |_, _| {}, cx);
    }
}

fn swap_with_previous(
    plugin: &str,
    skip_left: bool,
    swapped: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let id = plugin.to_owned();
    let change = move |installer: &Installer| installer.roll_back(&id, skip_left);
    let done = |done: Result<String, String>, cx: &mut App| match done {
        Ok(_) => swapped(cx),
        Err(why) => tell("plugins-plugin-not-rolled-back", why, cx),
    };
    change_files(plugin, change, done, cx);
}

/// Goes back to the kept earlier version, and offers to undo that.
pub(crate) fn roll_back(plugin: &str, cx: &mut App) {
    let id = plugin.to_owned();
    swap_with_previous(plugin, true, move |cx| offer_undo(id, cx), cx);
}

fn offer_undo(plugin: String, cx: &mut App) {
    let version = cx.try_global::<PluginRuntimeGlobal>().and_then(|rt| {
        rt.with_state(|st| st.plugins.get(&plugin).map(|plugin| plugin.version.clone()))
    });
    let title = [
        ("arg1", plugin_name(&plugin, cx)),
        ("arg2", version.unwrap_or_default()),
    ];
    let title = tr(cx, "plugins-rolled-back-to", &title);
    let text = tr(cx, "plugins-automatic-updates-skip-the-version", &[]);
    let undo = Arc::new(move |cx: &mut App| {
        swap_with_previous(&plugin, false, |_| {}, cx);
    });
    let actions = vec![ToastButton::new("plugins-undo", Some(undo))];
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push_notice_with_actions(ToastLevel::Info, title, text, actions, cx);
        });
    }
}

/// Asks whether to uninstall a plugin, or to unload a dev plugin.
pub fn ask_uninstall(plugin: &str, cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        return;
    };
    let is_dev = installer
        .registry()
        .ok()
        .and_then(|installed| Some(installed.get(plugin)?.source == Source::Dev));
    let Some(is_dev) = is_dev else {
        return;
    };
    let name = plugin_name(plugin, cx);
    let has_data = installer.has_data(plugin);
    let spec = text(cx, |i18n| {
        if !is_dev {
            return uninstall_question(&name, has_data, i18n);
        }
        let overridden = installer.overridden().unwrap_or_default();
        let version = overridden.get(plugin).map(|p| p.version.as_str());
        unload_question(&name, version, has_data, i18n)
    });
    let Some(spec) = spec else {
        return;
    };
    let plugin = plugin.to_owned();
    let answered = move |answer: &str, cx: &mut App| match answer {
        UNINSTALL => uninstall(&plugin, true, is_dev, cx),
        UNINSTALL_KEEP_DATA => uninstall(&plugin, false, is_dev, cx),
        _ => {}
    };
    ask(spec, Box::new(answered), cx);
}

fn uninstall(plugin: &str, remove_data: bool, is_dev: bool, cx: &mut App) {
    let id = plugin.to_owned();
    let change = move |installer: &Installer| {
        let manifest = installer.installed_manifest(&id).ok();
        let owner = installer.secret_owner(&id);
        installer.uninstall(&id, remove_data)?;
        Ok(manifest.map(|manifest| (manifest, owner)))
    };
    let done =
        move |removed: Result<Option<(Manifest, SecretOwner)>, String>, cx: &mut App| match removed
        {
            Ok(Some((manifest, owner))) => forget_secrets(&owner, &manifest, cx),
            Ok(None) => {}
            Err(why) => {
                let title = if is_dev {
                    "plugins-plugin-not-unloaded"
                } else {
                    "plugins-plugin-not-uninstalled"
                };
                tell(title, why, cx);
            }
        };
    change_files(plugin, change, done, cx);
}

fn forget_secrets(owner: &SecretOwner, manifest: &Manifest, cx: &mut App) {
    if let Some(secrets) = plugin_secrets(cx) {
        secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget(owner, manifest);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui::TestAppContext;
    use hikari_plugin_protocol::registry::Revoked;
    use hikari_plugin_runtime::package::PackageFile;

    use super::*;
    use crate::wiring::{load_installed_plugins, set_plugin_enabled};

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
        cx.update(|cx| load_installed_plugins(&rt, cx));
        assert_eq!(loaded(), None);
        install(update, cx);
        assert_eq!(*answers.borrow(), [true, false]);

        cx.run_until_parked();
        assert_eq!(loaded().as_deref(), Some("2.0.0"));
        assert!(told.get());
        assert_eq!(*answers.borrow(), [true, false, true]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[gpui::test]
    fn a_revoked_plugin_stays_off(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("hikari-revoked-{}", std::process::id()));
        let rt = PluginRuntimeGlobal::new(Some(root.clone()));
        cx.update(|cx| cx.set_global(rt.clone()));
        let first = review("1.0.0", cx);
        cx.update(|cx| {
            let installer = plugin_installer(cx).unwrap();
            installer.install(&first, false).unwrap();
            let revoke = |plugin: &mut InstalledPlugin| {
                plugin.enabled = false;
                plugin.revoked = Some(Revoked {
                    reason: "Unsafe".to_owned(),
                    last_good: String::new(),
                });
            };
            installer.edit(ID, revoke).unwrap();
            load_installed_plugins(&rt, cx);

            assert!(set_plugin_enabled(ID, true, cx).is_err());
            assert!(!rt.with_state(|st| st.plugins[ID].enabled));
            assert!(!installer.registry().unwrap()[ID].enabled);
        });
        std::fs::remove_dir_all(&root).unwrap();
    }
}
