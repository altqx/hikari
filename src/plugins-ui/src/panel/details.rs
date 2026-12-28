use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, FontWeight, SharedString, Window, div, px,
    relative,
};
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugin_protocol::registry::InstalledPlugin;
use hikari_seams::MarkColour;
use hikari_settings::ids;
use hikari_shell::controls::{Button, CheckBox, INDICATOR, LABEL_SPACING, LinkButton, ScrollBar};
use hikari_shell::{
    I18nHandle, KeymapHandle, LocaleDirectionExt as _, active_theme, colour_to_rgba,
    program_direction,
};
use hikari_theme::{IconBridge, ThemeMetrics};

use super::installed_list::{Failure, failure, trust_text};
use super::program_rows::{programs, stopped_servers};
use super::{PluginsPanelView, open_setting, set_enabled, with_i18n};
use crate::controller::ChosenPlugin;
use crate::dev_reload::{DevProblem, dev_plugin};
use crate::files::forget_plugin_folder;
use crate::installed_icon::InstalledIcon;
use crate::installing::{
    ask_uninstall, edit_installed, install_dev_folder, no_user_folder, pick_plugin_package,
    plugin_installer, roll_back, tell,
};
use crate::manifest_text::{contribution_lines, permission_lines};
use crate::market::{MarketplaceHandle, setting};
use crate::market_view::{
    Colours, badge, heading, icon, list_bar, plugin_picture, t, text_padding,
};
use crate::marketplace::Offer;
use crate::processes::{plugin_process_state, start_plugin};
use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeGlobal, RetiredBuiltInPlugin};
use crate::sync_approval::local_file_sync_note;
use crate::wiring::{PluginMarks, PluginsUnsandboxed, clear_plugin_marks, plugin_marks, tr};

const ICON_SIDE: f32 = 32.0;
const FADED: f32 = 0.6;

fn change_installed(plugin: &str, cx: &mut App, change: impl FnOnce(&mut InstalledPlugin)) {
    if let Err(why) = edit_installed(plugin, cx, change) {
        tell("plugins-plugin-not-changed", why, cx);
    }
}

fn open_data_folder(plugin: &str, cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        tell("plugins-open-data-folder", no_user_folder(cx), cx);
        return;
    };
    let folder = installer.data_folder(plugin);
    match std::fs::create_dir_all(&folder) {
        Ok(()) => cx.open_with_system(&folder),
        Err(why) => tell("plugins-open-data-folder", why.to_string(), cx),
    }
}

fn tool_marks(plugin: &ManagedPluginSnapshot, cx: &App) -> Option<AnyElement> {
    if plugin.manifest.ai_tools.is_empty() {
        return None;
    }
    let id = plugin.id.clone();
    let trust = CheckBox::new(
        "pluginTrustToolMarks",
        t(cx, "plugins-trust-tool-marks-from", &[&plugin.name]),
    )
    .checked(plugin.trust_tool_marks)
    .on_toggle(move |on, _, cx| {
        change_installed(&id, cx, |plugin| plugin.trust_tool_marks = on);
    });
    let about = div()
        .flex_1()
        .min_w_0()
        .text_color(Colours::active(cx).muted)
        .child(t(cx, "plugins-its-tools-that-only-read", &[]));
    let under_label = div().w(px(INDICATOR + LABEL_SPACING)).flex_none();
    let marks = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(trust)
        .child(row(cx).gap_0().child(under_label).child(about));
    Some(marks.into_any_element())
}

fn points(lines: impl IntoIterator<Item = String>) -> impl Iterator<Item = AnyElement> {
    let line = |line| div().child(format!("• {line}")).into_any_element();
    lines.into_iter().map(line)
}

pub(super) fn row(cx: &App) -> Div {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
}

fn built_in(plugin: &RetiredBuiltInPlugin, window: &Window, cx: &App) -> AnyElement {
    let since = tr(
        cx,
        "plugins-built-in-since",
        &[("version", plugin.built_in_since.clone())],
    );
    row(cx)
        .child(plugin_picture(None, ICON_SIDE, window, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(title(plugin.name.clone()))
                .child(div().text_color(Colours::active(cx).muted).child(since)),
        )
        .into_any_element()
}

fn title(text: String) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(15.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn header(plugin: &ManagedPluginSnapshot, window: &mut Window, cx: &mut App) -> AnyElement {
    let c = Colours::active(cx);
    let revoked = plugin.revoked_reason.is_some();
    let picture = InstalledIcon::of(plugin).and_then(|icon| icon.picture(window, cx));
    let mut name = row(cx)
        .flex_wrap()
        .gap_y(px(0.0))
        .child(title(format!("{} {}", plugin.name, plugin.version)));
    if plugin.official {
        let label = t(cx, "plugins-by-hikarisub", &[]);
        name = name.child(badge("plugin-official", label, c.accent, window, cx));
    }
    if plugin.is_dev {
        let label = t(cx, "plugins-dev", &[]);
        name = name.child(badge("folder-open", label, c.accent, window, cx));
    }
    if let Some(previous) = plugin.rollback_version.as_ref().filter(|_| !revoked) {
        let id = plugin.id.clone();
        let link = LinkButton::new("pluginRollBack", t(cx, "plugins-roll-back-to", &[previous]));
        name = name.child(
            link.icon("undo")
                .on_click(move |_, _, cx| roll_back(&id, cx)),
        );
    }
    let authors = plugin.manifest.authors.join(", ");
    let id = plugin.id.clone();
    let is_on = plugin.is_switched_on();
    let state = if is_on { "plugins-on" } else { "plugins-off" };
    let state_text = t(cx, state, &[]);
    let state_label = div()
        .text_color(if is_on && !revoked { c.accent } else { c.muted })
        .when(is_on && !revoked, |label| {
            label.font_weight(FontWeight::SEMIBOLD)
        })
        .child(state_text.clone());
    row(cx)
        .gap(px(10.0))
        .when(revoked, |header| header.opacity(FADED))
        .child(plugin_picture(picture, ICON_SIDE, window, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(name)
                .when(!authors.is_empty(), |names| {
                    names.child(div().truncate().text_color(c.muted).child(authors))
                }),
        )
        .child(
            CheckBox::switch("plugins-detail-toggle", state_text)
                .content(state_label)
                .aria_label(plugin.name.clone())
                .checked(is_on)
                .disabled(revoked)
                .on_toggle(move |on, _, cx| set_enabled(&id, on, cx)),
        )
        .into_any_element()
}

pub(super) fn error_box(heading: SharedString, reason: String, cx: &App) -> Div {
    let c = Colours::active(cx);
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(8.0))
        .bg(c.field)
        .border_1()
        .border_color(c.danger)
        .child(
            div()
                .text_color(c.danger)
                .font_weight(FontWeight::BOLD)
                .child(heading),
        )
        .when(!reason.is_empty(), |shown| {
            shown.child(
                div()
                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                    .child(reason),
            )
        })
}

pub(super) fn copy_button(id: impl Into<SharedString>, text: String, cx: &App) -> Button {
    let id: SharedString = id.into();
    Button::new(id, t(cx, "plugins-copy-0be4419c", &[]))
        .icon("edit-copy")
        .min_width(0.0)
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })
}

fn failures(plugin: &ManagedPluginSnapshot, cx: &App) -> Vec<AnyElement> {
    let mut shown = Vec::new();
    let process = plugin_process_state(&plugin.id, cx);
    let runs = cx
        .try_global::<PluginRuntimeGlobal>()
        .is_some_and(|rt| rt.with_state(|st| st.runs(plugin)));
    if let Some(failure) = failure(plugin, runs, process) {
        let heading = match failure {
            Failure::DidNotStart => "plugins-it-didn-t-start",
            Failure::Stopped => "plugins-it-stopped",
        };
        let reason = plugin.last_error.clone().unwrap_or_default();
        let id = plugin.id.clone();
        let again = Button::new("pluginStartAgain", t(cx, "plugins-start-again", &[]))
            .icon("restart")
            .min_width(0.0)
            .disabled(process.is_none())
            .on_click(move |_, _, cx| start_plugin(&id, cx));
        let copy = copy_button("pluginCopyError", reason.clone(), cx);
        let failed = error_box(t(cx, heading, &[]), reason, cx)
            .child(row(cx).flex_wrap().child(again).child(copy));
        shown.push(failed.into_any_element());
    }
    if let Some(reason) = plugin.program_error.clone().filter(|_| runs) {
        let heading = t(cx, "plugins-a-program-didn-t-start", &[&plugin.name]);
        let copy = copy_button("pluginCopyProgramError", reason.clone(), cx);
        let failed = error_box(heading, reason, cx).child(row(cx).child(copy));
        shown.push(failed.into_any_element());
    }
    shown
}

fn permissions(
    plugin: &ManagedPluginSnapshot,
    view: &PluginsPanelView,
    cx: &App,
) -> Vec<AnyElement> {
    let lines = with_i18n(&view.i18n, cx, |i18n| {
        permission_lines(&plugin.manifest, None, i18n)
    });
    let mut lines: Vec<String> = lines.into_iter().map(|line| line.text).collect();
    if lines.is_empty() {
        lines.push(tr(cx, "plugins-it-asks-for-no-permissions", &[]));
    }
    let mut shown = vec![heading(t(cx, "plugins-permissions", &[]))];
    shown.extend(points(lines));
    let unsandboxed = cx
        .try_global::<PluginsUnsandboxed>()
        .is_some_and(|unsandboxed| unsandboxed.0);
    if unsandboxed && !plugin.manifest.wasm.is_empty() {
        let warning = div().text_color(Colours::active(cx).warning).child(t(
            cx,
            "plugins-hikarisub-keeps-it-to-these",
            &[],
        ));
        shown.push(warning.into_any_element());
    }
    shown
}

fn shortened_in_the_middle(text: SharedString) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(text)
}

fn remembered_folders(plugin: &ManagedPluginSnapshot, cx: &App) -> Vec<AnyElement> {
    let asked = plugin.manifest.permissions.files.iter();
    let rows = asked.filter_map(|asked| {
        let folder = plugin
            .remembered_folders
            .iter()
            .find(|folder| folder.handle == asked.id)?;
        let place = folder.path.display().to_string();
        let (id, handle) = (plugin.id.clone(), asked.id.clone());
        let forget = Button::new(
            SharedString::from(format!("pluginForgetFolder_{handle}")),
            t(cx, "plugins-forget", &[]),
        )
        .icon("remove")
        .min_width(0.0)
        .tooltip(t(cx, "plugins-asks-again-the-next-time", &[&plugin.name]))
        .on_click(move |_, _, cx| {
            if let Err(why) = forget_plugin_folder(&id, &handle, cx) {
                tell("plugins-plugin-not-changed", why, cx);
            }
        });
        let text = t(cx, "plugins-remembered-folder", &[&asked.title, &place]);
        let shown = row(cx).child(shortened_in_the_middle(text)).child(forget);
        Some(shown.into_any_element())
    });
    let mut shown: Vec<_> = rows.collect();
    if !shown.is_empty() {
        shown.insert(0, heading(t(cx, "plugins-remembered-folders", &[])));
    }
    shown
}

fn mark_row(plugin: &ManagedPluginSnapshot, marks: PluginMarks, cx: &App) -> AnyElement {
    let theme = active_theme(cx);
    let colour = match marks.colour {
        MarkColour::Accent => theme.roles.accent(),
        MarkColour::Warning => theme.roles.warning(),
        MarkColour::Danger => theme.roles.danger(),
        MarkColour::Success => theme.roles.success(),
        MarkColour::Muted => theme.roles.muted(),
    };
    let text = with_count(cx, "plugins-marks-line-s-in", marks.lines, &marks.file);
    let (id, document) = (plugin.id.clone(), marks.document);
    let clear = Button::new(
        SharedString::from(format!("pluginClearMarks_{document:?}")),
        t(cx, "plugins-clear-marks", &[]),
    )
    .icon("remove")
    .min_width(0.0)
    .tooltip(t(
        cx,
        "plugins-removes-s-marks-from-the",
        &[&plugin.name, &marks.file],
    ))
    .on_click(move |_, _, cx| {
        clear_plugin_marks(&id, document, cx);
        cx.refresh_windows();
    });
    row(cx)
        .child(
            div()
                .flex_none()
                .w(px(4.0))
                .h(px(12.0))
                .bg(colour_to_rgba(colour)),
        )
        .child(shortened_in_the_middle(text))
        .child(clear)
        .into_any_element()
}

fn with_count(cx: &App, id: &str, count: usize, name: &str) -> SharedString {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned().into();
    };
    let mut args = FluentArgs::new();
    args.set("count", count);
    args.set("arg1", name);
    i18n.0.read(cx).runtime().format(id, &args).into()
}

fn actions(
    plugin: &ManagedPluginSnapshot,
    offer: &Offer,
    downloading: Option<bool>,
    cx: &App,
) -> AnyElement {
    let dir = program_direction(cx);
    let mut actions = row(cx).flex_wrap().pt(px(6.0));
    let market = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone());
    if let (Some(version), Some(market)) = (&offer.update, market) {
        let id = plugin.id.clone();
        let label = if downloading == Some(true) {
            t(cx, "plugins-downloading-f881517a", &[])
        } else {
            t(cx, "plugins-update-to", &[version])
        };
        let update = Button::new("pluginUpdate", label)
            .icon("plugin-update")
            .min_width(0.0)
            .disabled(downloading.is_some());
        actions = actions.child(update.on_click(move |_, _, cx| {
            market.update(cx, |market, cx| market.download(&id, cx));
        }));
    }
    if !plugin.is_dev {
        let id = plugin.id.clone();
        let label = t(cx, "plugins-update-from-file", &[]);
        let update = Button::new("pluginUpdateFromFile", label)
            .icon("plugin-update")
            .min_width(0.0);
        actions = actions.child(update.on_click(move |_, _, cx| {
            if let Err(err) = pick_plugin_package(Some(id.clone()), cx) {
                tell("plugins-plugin-not-changed", err.to_string(), cx);
            }
        }));
    }
    let id = plugin.id.clone();
    let data = Button::new(
        "pluginOpenDataFolder",
        t(cx, "plugins-open-data-folder", &[]),
    )
    .icon("show-in-folder")
    .min_width(0.0)
    .on_click(move |_, _, cx| open_data_folder(&id, cx));
    let id = plugin.id.clone();
    let label = if plugin.is_dev {
        "plugins-unload-85f14665"
    } else {
        "plugins-uninstall-3361dfee"
    };
    let uninstall = Button::new("pluginUninstall", t(cx, label, &[]))
        .danger()
        .min_width(0.0)
        .on_click(move |_, _, cx| ask_uninstall(&id, cx));
    actions
        .child(data)
        .child(
            div()
                .flex_1()
                .flex()
                .flex_row_for(dir)
                .justify_end_for(dir)
                .child(uninstall),
        )
        .into_any_element()
}

fn bar(
    icon_role: &str,
    error: bool,
    text: SharedString,
    buttons: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    let (normal, accent) = if error {
        (roles.danger(), roles.danger())
    } else {
        (roles.text(), roles.accent())
    };
    let icon = IconBridge::try_global(cx)
        .and_then(|icons| icons.icon_element(icon_role, px(16.0), normal, accent, false, window));
    let dir = program_direction(cx);
    text_padding(div(), 10.0, 6.0, dir)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .py(px(6.0))
        .bg(colour_to_rgba(roles.raised()))
        .border_y_1()
        .border_color(colour_to_rgba(roles.line()))
        .child(
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(8.0))
                .children(icon)
                .child(div().flex_1().min_w_0().child(text)),
        )
        .when(!buttons.is_empty(), |bar| {
            let buttons = div()
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .justify_end_for(dir)
                .gap(px(8.0))
                .children(buttons);
            bar.child(buttons)
        })
        .into_any_element()
}

fn dev_bars(plugin: &str, window: &Window, cx: &App) -> Vec<AnyElement> {
    let Some(dev) = dev_plugin(plugin, cx) else {
        return Vec::new();
    };
    let mut bars = Vec::new();
    match &dev.problem {
        Some(DevProblem::Broken(why)) => {
            let text = t(cx, "plugins-its-files-changed-but-hikarisub", &[why]);
            bars.push(bar("notice-error", true, text, Vec::new(), window, cx));
        }
        Some(DevProblem::AsksForMore) => {
            let folder = dev.folder.clone();
            let review = Button::new("pluginDevReview", t(cx, "plugins-review", &[]))
                .min_width(0.0)
                .on_click(move |_, _, cx| install_dev_folder(folder.clone(), cx));
            let text = t(cx, "plugins-its-files-changed-and-ask", &[]);
            let buttons = vec![review.into_any_element()];
            bars.push(bar("plugin-update", false, text, buttons, window, cx));
        }
        None => {}
    }
    if let Some(version) = &dev.overrides {
        let text = t(cx, "plugins-the-installed-is-overridden-by", &[version]);
        bars.push(bar("folder-open", false, text, Vec::new(), window, cx));
    }
    bars
}

/// The keys the plugin asked for that something else already uses.
fn taken_shortcuts(plugin: &str, cx: &App) -> Vec<AnyElement> {
    let Some(keymap) = cx.try_global::<KeymapHandle>() else {
        return Vec::new();
    };
    let prefix = format!("plugin.{plugin}.");
    let warning = Colours::active(cx).warning;
    let taken = keymap.0.read(cx).script_registry().taken_defaults().iter();
    taken
        .filter(|(command, _)| command.starts_with(&prefix))
        .map(|(_, taken)| {
            let text = t(cx, "plugins-is-taken-by", &[&taken.keys, &taken.owner]);
            div().text_color(warning).child(text).into_any_element()
        })
        .collect()
}

impl PluginsPanelView {
    pub(super) fn details(
        &self,
        chosen: &ChosenPlugin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let shown = match chosen {
            ChosenPlugin::Installed(plugin) => self.installed_details(plugin, window, cx),
            ChosenPlugin::BuiltIn(plugin) => vec![built_in(plugin, window, cx)],
        };
        let c = Colours::active(cx);
        let bar = ScrollBar::vertical("pluginDetailsBar", &self.details);
        div()
            .relative()
            .flex_none()
            .max_h(relative(0.6))
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c.line)
            .child(
                div()
                    .id("pluginDetails")
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.details)
                    .child(
                        text_padding(div(), 0.0, ScrollBar::THICKNESS + 2.0, dir)
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .py(px(ThemeMetrics::SPACING[2]))
                            .text_color(c.text)
                            .children(shown),
                    ),
            )
            .child(list_bar(bar, dir))
            .into_any_element()
    }

    fn installed_details(
        &self,
        plugin: &ManagedPluginSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = Colours::active(cx);
        let market = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone());
        let offer = market
            .as_ref()
            .map(|market| market.read(cx).offer(&plugin.id))
            .unwrap_or_default();
        let downloading = market.as_ref().and_then(|market| {
            let downloading = market.read(cx).downloading()?;
            Some(downloading == plugin.id)
        });
        let mut shown = self.bars(plugin, &offer, downloading, window, cx);
        shown.push(header(plugin, window, cx));
        let description = if plugin.manifest.description.is_empty() {
            plugin.summary.clone()
        } else {
            plugin.manifest.description.clone()
        };
        if !description.is_empty() {
            shown.push(div().child(description).into_any_element());
        }
        let mut trust = with_i18n(&self.i18n, cx, |i18n| trust_text(plugin, i18n));
        if plugin.tier == TrustTier::Unrestricted {
            trust = format!("{trust} · {}", tr(cx, "plugins-full-trust", &[]));
        }
        let trust = row(cx)
            .gap(px(4.0))
            .children(icon("plugin-unverified", 14.0, window, cx))
            .child(div().flex_1().min_w_0().text_color(c.muted).child(trust));
        shown.push(trust.into_any_element());
        if let Some(note) = local_file_sync_note(plugin, cx) {
            shown.push(note);
        }
        if plugin.from_marketplace && market.is_some() {
            let id = plugin.id.clone();
            let label = t(cx, "plugins-install-updates-automatically", &[]);
            let automatic = CheckBox::new("pluginAutoUpdate", label)
                .checked(plugin.auto_update)
                .disabled(!setting(ids::PLUGINS_AUTO_UPDATE, cx))
                .on_toggle(move |on, _, cx| {
                    change_installed(&id, cx, |plugin| plugin.auto_update = on);
                });
            shown.push(automatic.into_any_element());
        }
        shown.extend(tool_marks(plugin, cx));
        shown.extend(failures(plugin, cx));
        shown.extend(stopped_servers(plugin, cx));
        shown.extend(permissions(plugin, self, cx));
        shown.extend(remembered_folders(plugin, cx));
        shown.extend(programs(plugin, cx));
        let marks = plugin_marks(&plugin.id, cx);
        if !marks.is_empty() {
            shown.push(heading(t(cx, "plugins-marks", &[])));
            shown.extend(marks.into_iter().map(|marks| mark_row(plugin, marks, cx)));
        }
        let adds = with_i18n(&self.i18n, cx, |i18n| {
            contribution_lines(&plugin.manifest, i18n)
        });
        if !adds.is_empty() {
            shown.push(heading(t(cx, "plugins-what-it-adds", &[])));
            shown.extend(points(adds));
        }
        shown.extend(taken_shortcuts(&plugin.id, cx));
        if let Some(first) = plugin.manifest.settings.first() {
            let link = format!("hikarisub://settings/plugin.{}.{}", plugin.id, first.id);
            let open = Button::new("pluginOpenSettings", t(cx, "plugins-open-in-settings", &[]))
                .icon("settings")
                .min_width(0.0)
                .on_click(move |_, window, cx| open_setting(&link, window, cx));
            shown.push(heading(t(cx, "plugins-settings", &[])));
            shown.push(row(cx).child(open).into_any_element());
        }
        shown.push(actions(plugin, &offer, downloading, cx));
        shown
    }

    /// What waits for the user's decision about a plugin.
    fn bars(
        &self,
        plugin: &ManagedPluginSnapshot,
        offer: &Offer,
        downloading: Option<bool>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut bars = dev_bars(&plugin.id, window, cx);
        let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) else {
            return bars;
        };
        let id = plugin.id.clone();
        let fetch = |button: &'static str, label: SharedString, last_good: bool| {
            let (market, id) = (market.clone(), id.clone());
            Button::new(button, label)
                .min_width(0.0)
                .disabled(downloading.is_some())
                .on_click(move |_, _, cx| {
                    market.update(cx, |market, cx| {
                        if last_good {
                            market.download_last_good(&id, cx);
                        } else {
                            market.download(&id, cx);
                        }
                    });
                })
                .into_any_element()
        };
        if offer.can_move && !self.not_now.contains(&id) {
            let moving = id.clone();
            let not_now = Button::new("pluginMoveNotNow", t(cx, "plugins-not-now", &[]))
                .min_width(0.0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.not_now.insert(moving.clone());
                    cx.notify();
                }));
            let label = t(cx, "plugins-move-to-the-marketplace", &[]);
            let buttons = vec![
                not_now.into_any_element(),
                fetch("pluginMove", label, false),
            ];
            let text = t(cx, "plugins-is-in-the-marketplace-signed", &[&plugin.name]);
            bars.push(bar("marketplace", false, text, buttons, window, cx));
        }
        if let Some(reason) = &plugin.revoked_reason {
            let mut buttons = Vec::new();
            if !plugin.last_good.is_empty() {
                let label = t(cx, "plugins-install-cdc12bbe", &[&plugin.last_good]);
                buttons.push(fetch("pluginInstallLastGood", label, true));
            }
            let revoked = id.clone();
            let label = t(cx, "plugins-uninstall-3361dfee", &[]);
            let uninstall = Button::new("pluginRevokedUninstall", label)
                .min_width(0.0)
                .on_click(move |_, _, cx| ask_uninstall(&revoked, cx));
            buttons.push(uninstall.into_any_element());
            let words = [plugin.version.as_str(), reason.as_str()];
            let text = t(cx, "plugins-the-marketplace-revoked-version-so", &words);
            bars.push(bar("notice-error", true, text, buttons, window, cx));
        } else if !plugin.held.is_empty() {
            let label = if downloading == Some(true) {
                t(cx, "plugins-downloading-f881517a", &[])
            } else {
                t(cx, "plugins-review", &[])
            };
            let buttons = vec![fetch("pluginHeldReview", label, false)];
            let words = [plugin.held.as_str(), plugin.version.as_str()];
            let text = t(cx, "plugins-asks-for-more-than-does", &words);
            bars.push(bar("plugin-update", false, text, buttons, window, cx));
        }
        bars
    }
}
