use std::borrow::Cow;

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, MouseButton, MouseDownEvent, Render,
    SharedString, Window, div, prelude::*, px,
};
use hikari_i18n::I18n;
use hikari_plugin_protocol::project_plugins::projectable;
use hikari_shell::{
    I18nHandle, SettingsPageId, SettingsPageMeta, SettingsPageRegistration, SettingsPageState,
    SettingsSectionMeta, SettingsTab, active_theme, colour_to_rgba,
};
use hikari_theme::ThemeMetrics;

use crate::runtime::PluginRuntimeGlobal;

pub const PLUGINS_SETTINGS_PAGE_ID: &str = "plugins";
pub const PLUGINS_SETTINGS_PAGE_ORDER: u16 = 1150;

thread_local! {
    static BUNDLED_I18N: I18n = I18n::bundled();
}

fn tr(cx: &App, key: &str) -> SharedString {
    if let Some(handle) = cx.try_global::<I18nHandle>() {
        SharedString::from(handle.0.read(cx).runtime().get(key).into_owned())
    } else {
        BUNDLED_I18N.with(|r| SharedString::from(r.get(key).into_owned()))
    }
}

/// Settings › Plugins page hosting global switches and per-plugin settings (Settings › Plugins › <name>).
pub struct PluginsSettingsPageView {
    state: Entity<SettingsPageState>,
}

impl PluginsSettingsPageView {
    pub fn new(state: Entity<SettingsPageState>) -> Self {
        Self { state }
    }
}

impl Render for PluginsSettingsPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let control = colour_to_rgba(roles.control());
        let line = colour_to_rgba(roles.line());
        let page_state = self.state.read(cx).clone();
        let project_only = page_state.tab == SettingsTab::Project;

        let title = tr(cx, "plugins-plugins");
        let updates_label = tr(cx, "plugins-check-for-plugin-updates");
        let auto_update_label = tr(cx, "plugins-install-updates-automatically");
        let on_label = tr(cx, "plugins-on");
        let off_label = tr(cx, "plugins-off");

        let mut root = div()
            .id("plugins-settings-page")
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .p(px(ThemeMetrics::SPACING[3]))
            .text_color(text)
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title));

        let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
            return root;
        };

        let (check_updates, auto_update, plugins) = rt.with_state(|st| {
            let list: Vec<_> = st.plugins.values().cloned().collect();
            (st.check_updates, st.auto_update, list)
        });

        if !project_only {
            root = root
                .child(
                    div()
                        .id("plugins-setting-check-updates")
                        .flex()
                        .items_center()
                        .justify_between()
                        .py_1()
                        .border_b_1()
                        .border_color(line)
                        .child(updates_label)
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(control)
                                .text_xs()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |_this, _: &MouseDownEvent, _window, cx| {
                                        if let Some(rt) =
                                            cx.try_global::<PluginRuntimeGlobal>().cloned()
                                        {
                                            rt.with_state_mut(|st, _| {
                                                st.check_updates = !st.check_updates;
                                            });
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(if check_updates {
                                    on_label.clone()
                                } else {
                                    off_label.clone()
                                }),
                        ),
                )
                .child(
                    div()
                        .id("plugins-setting-auto-update")
                        .flex()
                        .items_center()
                        .justify_between()
                        .py_1()
                        .border_b_1()
                        .border_color(line)
                        .child(auto_update_label)
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(control)
                                .text_xs()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |_this, _: &MouseDownEvent, _window, cx| {
                                        if let Some(rt) =
                                            cx.try_global::<PluginRuntimeGlobal>().cloned()
                                        {
                                            rt.with_state_mut(|st, _| {
                                                st.auto_update = !st.auto_update;
                                            });
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(if auto_update { on_label } else { off_label }),
                        ),
                );
        }

        for (ix, plugin) in plugins.iter().enumerate() {
            let visible_settings: Vec<_> = plugin
                .manifest
                .settings
                .iter()
                .filter(|s| !project_only || projectable(s))
                .collect();
            if visible_settings.is_empty() && project_only {
                continue;
            }
            let mut section = div()
                .id(("plugins-settings-section", ix))
                .flex()
                .flex_col()
                .gap(px(ThemeMetrics::SPACING[1]))
                .pt(px(ThemeMetrics::SPACING[1]))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(plugin.name.clone()),
                );
            for s in visible_settings {
                let current = plugin
                    .settings
                    .get(&s.id)
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                section = section.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(s.title.clone())
                        .child(div().text_color(muted).child(current)),
                );
            }
            root = root.child(section);
        }

        root
    }
}

/// Registers the Settings › Plugins page (`order: 1150`, directly after Automation and before Shortcuts).
pub struct PluginsSettingsPageRegistration;

impl SettingsPageRegistration for PluginsSettingsPageRegistration {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new(PLUGINS_SETTINGS_PAGE_ID),
            title_ftl: Cow::Borrowed("plugins-plugins"),
            icon: Some(Cow::Borrowed("plugins")),
            order: PLUGINS_SETTINGS_PAGE_ORDER,
            supports_project_tab: true,
            sections: vec![
                SettingsSectionMeta {
                    id: Cow::Borrowed("plugins.updates"),
                    title_ftl: Cow::Borrowed("plugins-plugin-updates"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed("plugins.check_updates"),
                        Cow::Borrowed("plugins.auto_update"),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("plugins.installed"),
                    title_ftl: Cow::Borrowed("plugins-installed-plugins"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: true,
                    setting_ids: Vec::new(),
                },
            ],
        }
    }

    fn build(
        &self,
        state: Entity<SettingsPageState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        cx.new(|_| PluginsSettingsPageView::new(state)).into()
    }

    fn has_project_content(&self, cx: &App) -> bool {
        cx.try_global::<PluginRuntimeGlobal>().is_some_and(|rt| {
            rt.with_state(|st| {
                st.plugins
                    .values()
                    .any(|plugin| plugin.manifest.settings.iter().any(projectable))
            })
        })
    }
}
