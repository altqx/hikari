use std::borrow::Cow;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, PoisonError};

use gpui::{App, Global, SharedString};
use hikari_i18n::I18n;
use hikari_minisign::MAX_SIGNATURE_BYTES;
use hikari_plugin_protocol::manifest::Manifest;
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_protocol::text::{catalog_in_files, localize};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::marketplace::{ListedVersion, Listing};
use hikari_plugin_runtime::package::{
    ContentFileChecks, MAX_PLATFORM_PACKAGE_BYTES, Package, PackageFile, PackageProblem,
    PackageProblemKind, unpack_package,
};
use hikari_shell::{
    CommandError, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nHandle,
    MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity, OpenFileRequest,
    OpenFolderRequest, ToastButton, ToastHandle, ToastLevel,
};

use crate::manager::PluginManagerController;
use crate::manifest_text::{package_problem_text, refusal_text, say, unreadable_file_text};
use crate::market_client::DownloadProblem;
use crate::marketplace::keep_current;
use crate::processes::sync_processes;
use crate::question::{
    INSTALL, InstallQuestion, KEEP, Origin, UNINSTALL, UNINSTALL_KEEP_DATA, uninstall_question,
    unload_question,
};
use crate::runtime::{PluginRuntimeGlobal, PluginRuntimeState};
use crate::settings_page::plugin_secrets;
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

struct PackageOnDisk {
    package: Vec<u8>,
    files: Vec<PackageFile>,
    signature: Option<String>,
}

enum ReadProblem {
    Unreadable,
    Package(PackageProblem),
}

fn read_at_most(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

fn read_package(path: &Path) -> Result<PackageOnDisk, ReadProblem> {
    let package =
        read_at_most(path, MAX_PLATFORM_PACKAGE_BYTES).map_err(|_| ReadProblem::Unreadable)?;
    if package.len() > MAX_PLATFORM_PACKAGE_BYTES {
        return Err(ReadProblem::Package(PackageProblem {
            limit: MAX_PLATFORM_PACKAGE_BYTES,
            ..PackageProblem::new(PackageProblemKind::TooLarge, "", "")
        }));
    }
    let files = unpack_package(&package).map_err(ReadProblem::Package)?;
    let mut beside = path.as_os_str().to_owned();
    beside.push(".minisig");
    let signature = match read_at_most(Path::new(&beside), MAX_SIGNATURE_BYTES) {
        Ok(text) => Some(String::from_utf8_lossy(&text).into_owned()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(ReadProblem::Unreadable),
    };
    Ok(PackageOnDisk {
        package,
        files,
        signature,
    })
}

pub(crate) fn locale(cx: &App) -> String {
    cx.try_global::<I18nHandle>()
        .map(|i18n| i18n.0.read(cx).locale().to_owned())
        .unwrap_or_default()
}

pub(crate) fn text<R>(cx: &App, read: impl FnOnce(&I18n) -> R) -> Option<R> {
    let i18n = cx.try_global::<I18nHandle>()?;
    Some(read(i18n.0.read(cx).runtime()))
}

/// The installer of the user folder, or `None` for a copy without one.
pub(crate) fn installer(cx: &App) -> Option<Installer> {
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

fn no_user_folder(cx: &App) -> String {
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

pub(crate) fn pick_dev_folder(cx: &mut App) -> Result<(), CommandError> {
    let prompt = SharedString::from(tr(cx, "plugins-choose-a-plugin-folder", &[]));
    file_dialogs(cx)?.open_folders(
        OpenFolderRequest {
            role: FileDialogRole::Custom("pluginDev"),
            prompt_ftl: Cow::Borrowed("plugins-choose-a-plugin-folder"),
            multiple: false,
            initial_dir: None,
        },
        PathBuf::new(),
        prompt,
        cx,
        Box::new(|outcome, cx| {
            if let Some(folder) = picked(outcome) {
                install_dev_folder(&folder, cx);
            }
        }),
    );
    Ok(())
}

/// Reviews a `.hikariplugin` file and asks before installing it.
pub fn install_package_file(file: PathBuf, updating: Option<String>, cx: &mut App) {
    let read = cx.background_executor().spawn({
        let file = file.clone();
        async move { read_package(&file) }
    });
    cx.spawn(async move |cx| {
        let read = read.await;
        cx.update(|cx| review_package(&file, read, updating.as_deref(), cx));
    })
    .detach();
}

fn review_package(
    file: &Path,
    read: Result<PackageOnDisk, ReadProblem>,
    updating: Option<&str>,
    cx: &mut App,
) {
    let Some(installer) = installer(cx) else {
        return tell_not_installed(Some(no_user_folder(cx)), cx);
    };
    let read = match read {
        Ok(read) => read,
        Err(ReadProblem::Unreadable) => {
            let why = text(cx, |i18n| unreadable_file_text(file, i18n));
            return tell_not_installed(why, cx);
        }
        Err(ReadProblem::Package(problem)) => {
            let why = text(cx, |i18n| package_problem_text(&problem, i18n));
            return tell_not_installed(why, cx);
        }
    };
    let review = match installer.review(&read.package, read.files, read.signature.as_deref()) {
        Ok(review) => review,
        Err(refusal) => {
            let why = text(cx, |i18n| refusal_text(&refusal, i18n));
            return tell_not_installed(why, cx);
        }
    };
    if let Some(wanted) = updating
        && wanted != review.package.manifest.id
    {
        let packed = localized(&review.package, installer.locale()).name;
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
    ask_install(review, Origin::File, cx);
}

fn download_problem_text(problem: &DownloadProblem, i18n: &I18n) -> String {
    match problem {
        DownloadProblem::OtherOrigin => say(i18n, "plugins-the-marketplace-lists-a-download", &[]),
        DownloadProblem::Failed(why) => say(i18n, "plugins-couldn-t-download-the-plugin", &[why]),
        DownloadProblem::NotAsListed(why) => say(i18n, "plugins-the-download-isn-t-the", &[why]),
        DownloadProblem::Package(problem) => package_problem_text(problem, i18n),
    }
}

/// Reviews a package downloaded from the marketplace and asks before installing it.
pub(crate) fn review_listed_package(
    files: Result<Vec<PackageFile>, DownloadProblem>,
    listing: &Listing,
    listed: &ListedVersion,
    allow_downgrade: bool,
    cx: &mut App,
) {
    let Some(installer) = installer(cx) else {
        return tell_not_installed(Some(no_user_folder(cx)), cx);
    };
    let files = match files {
        Ok(files) => files,
        Err(problem) => {
            let why = text(cx, |i18n| download_problem_text(&problem, i18n));
            return tell_not_installed(why, cx);
        }
    };
    match installer.review_listed(files, listing, listed, allow_downgrade) {
        Ok(review) => {
            let origin = Origin::Marketplace {
                signed_by: listing.author_name.clone(),
                changelog: listed.changelog.clone(),
            };
            ask_install(review, origin, cx);
        }
        Err(refusal) => {
            let why = text(cx, |i18n| refusal_text(&refusal, i18n));
            tell_not_installed(why, cx);
        }
    }
}

/// Reviews the plugin in `folder` and asks before loading it as a dev plugin.
pub fn install_dev_folder(folder: &Path, cx: &mut App) {
    let Some(installer) = installer(cx) else {
        return tell_not_installed(Some(no_user_folder(cx)), cx);
    };
    match installer.review_dev(folder) {
        Ok(review) => ask_install(review, Origin::Folder(folder.to_path_buf()), cx),
        Err(refusal) => {
            let why = text(cx, |i18n| refusal_text(&refusal, i18n));
            tell_not_installed(why, cx);
        }
    }
}

fn localized(package: &Package, locale: &str) -> Manifest {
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
    let Some(installer) = installer(cx) else {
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
    let answered = move |answer: &str, cx: &mut App| {
        let id = &review.package.manifest.id;
        match answer {
            INSTALL => install(&review, &origin, cx),
            KEEP => {
                let _ = edit_installed(id, cx, keep_current);
            }
            _ => {}
        }
    };
    ask(spec, Box::new(answered), cx);
}

fn install(review: &InstallReview, origin: &Origin, cx: &mut App) {
    let id = review.package.manifest.id.as_str();
    let done = change_files(id, cx, |installer| match origin {
        Origin::Folder(folder) => installer.install_dev(review, folder),
        Origin::File | Origin::Marketplace { .. } => {
            installer.install(review, review.needs_retrust)
        }
    });
    match done {
        Ok(()) => cx.set_global(PluginsPanelRequest::Choose(id.to_owned())),
        Err(why) => tell_not_installed(Some(why), cx),
    }
}

/// Stops the plugin, runs `change` on its files and starts what is there then.
fn change_files(
    plugin: &str,
    cx: &mut App,
    change: impl FnOnce(&Installer) -> Result<(), String>,
) -> Result<(), String> {
    let (Some(installer), Some(rt)) = (
        installer(cx),
        cx.try_global::<PluginRuntimeGlobal>().cloned(),
    ) else {
        return Err(no_user_folder(cx));
    };
    rt.with_state_mut(|st, bridge| st.remove_plugin(bridge, plugin));
    sync_processes(&rt.with_state(PluginRuntimeState::wanted_processes), cx);
    if let Some(guard) = cx.try_global::<PluginFilesGuard>().cloned() {
        (guard.0)(plugin, cx);
    }
    let done = change(&installer);
    load_plugin(&rt, &installer, plugin, cx);
    rt.sync_plugin_shortcuts_to_keymap(plugin, cx);
    plugins_changed(cx);
    cx.refresh_windows();
    done.map_err(|why| tr(cx, "plugins-hikarisub-couldn-t-finish", &[("arg1", why)]))
}

/// Saves a change of what `plugins.json` says of a plugin whose files stay the same.
pub(crate) fn edit_installed(
    plugin: &str,
    cx: &mut App,
    change: impl FnOnce(&mut InstalledPlugin),
) -> Result<(), String> {
    let Some(installer) = installer(cx) else {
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
    let _ = change_files(plugin, cx, |_| Ok(()));
}

/// Installs an update nobody has to be asked about, unless the installed version changed meanwhile.
pub(crate) fn install_update(review: &InstallReview, cx: &mut App) {
    let id = review.package.manifest.id.as_str();
    let is_current = installer(cx)
        .and_then(|installer| installer.registry().ok())
        .is_some_and(|installed| {
            installed
                .get(id)
                .is_some_and(|plugin| plugin.version == review.installed_version)
        });
    if is_current {
        let _ = change_files(id, cx, |installer| installer.install(review, false));
    }
}

fn swap_with_previous(plugin: &str, skip_left: bool, cx: &mut App) -> bool {
    let done = change_files(plugin, cx, |installer| {
        installer.roll_back(plugin, skip_left).map(|_| ())
    });
    if let Err(why) = &done {
        tell("plugins-plugin-not-rolled-back", why.clone(), cx);
    }
    done.is_ok()
}

/// Goes back to the kept earlier version, and offers to undo that.
pub(crate) fn roll_back(plugin: &str, cx: &mut App) {
    if !swap_with_previous(plugin, true, cx) {
        return;
    }
    let version = cx.try_global::<PluginRuntimeGlobal>().and_then(|rt| {
        rt.with_state(|st| st.plugins.get(plugin).map(|plugin| plugin.version.clone()))
    });
    let title = [
        ("arg1", plugin_name(plugin, cx)),
        ("arg2", version.unwrap_or_default()),
    ];
    let title = tr(cx, "plugins-rolled-back-to", &title);
    let text = tr(cx, "plugins-automatic-updates-skip-the-version", &[]);
    let plugin = plugin.to_owned();
    let undo = Arc::new(move |cx: &mut App| {
        swap_with_previous(&plugin, false, cx);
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
    let Some(installer) = installer(cx) else {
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
    let mut kept_secrets = None;
    let done = change_files(plugin, cx, |installer| {
        let manifest = installer.installed_manifest(plugin).ok();
        let prefix = installer.secret_prefix(plugin);
        installer.uninstall(plugin, remove_data)?;
        kept_secrets = manifest.map(|manifest| (manifest, prefix));
        Ok(())
    });
    if let Some((manifest, prefix)) = kept_secrets
        && let Some(secrets) = plugin_secrets(cx)
    {
        secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_with_prefix(&manifest, &prefix);
    }
    if let Err(why) = done {
        let title = if is_dev {
            "plugins-plugin-not-unloaded"
        } else {
            "plugins-plugin-not-uninstalled"
        };
        tell(title, why, cx);
    }
}
