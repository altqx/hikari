use std::rc::Rc;

use gpui::{App, Global};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::package::ContentFileChecks;
use hikari_shell::I18nHandle;

use crate::manager::PluginManagerController;
use crate::runtime::PluginRuntimeGlobal;
use crate::wiring::{PLUGIN_API_VERSION, load_plugin, refresh_plugin_menu, tr};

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

/// Stops the plugin, installs the reviewed package and starts what is there then.
///
/// `retrusted` says the user agreed to the changed signing key; without that such a package is refused.
pub fn install_reviewed(
    review: &InstallReview,
    retrusted: bool,
    cx: &mut App,
) -> Result<(), String> {
    let (Some(installer), Some(rt)) = (
        plugin_installer(cx),
        cx.try_global::<PluginRuntimeGlobal>().cloned(),
    ) else {
        return Err(tr(cx, "plugins-plugins-need-a-user-folder", &[]));
    };
    let plugin = review.package.manifest.id.as_str();
    rt.with_state_mut(|st, bridge| st.remove_plugin(bridge, plugin));
    if let Some(guard) = cx.try_global::<PluginFilesGuard>().cloned() {
        (guard.0)(plugin, cx);
    }
    let done = installer.install(review, retrusted);
    load_plugin(&rt, &installer, plugin);
    rt.sync_plugin_shortcuts_to_keymap(plugin, cx);
    rt.sync_own_icons_to_bridge(cx);
    refresh_plugin_menu(cx);
    cx.refresh_windows();
    done.map_err(|why| tr(cx, "plugins-hikarisub-couldn-t-finish", &[("arg1", why)]))
}
