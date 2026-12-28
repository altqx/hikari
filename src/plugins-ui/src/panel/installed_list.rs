use std::ops::Range;
use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, div, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::I18n;
use hikari_minisign::parse_public_key;
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugin_runtime::process::ProcessState;
use hikari_shell::controls::{CheckBox, ScrollBar, TextField, with_tooltip};
use hikari_shell::{EmptyStateView, LocaleDirectionExt as _, program_direction};

use super::{PluginsPanelView, set_enabled};
use crate::controller::{PluginsTab, SelectedPluginTarget};
use crate::installed_icon::InstalledIcon;
use crate::installing::ask_uninstall;
use crate::manifest_text::say;
use crate::market_view::{Colours, badge, chosen_mark, icon, list_bar, plugin_picture, t};
use crate::processes::plugin_process_state;
use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeState, WindowProject};

const ROW_HEIGHT: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Muted,
    Accent,
    Warning,
    Danger,
}

pub(super) struct ListRow {
    target: SelectedPluginTarget,
    title: SharedString,
    trust: String,
    state: Option<(String, Tone)>,
    icon: Option<InstalledIcon>,
    enabled: bool,
    revoked: bool,
    official: bool,
    is_dev: bool,
    /// The untrusted Project of this window says something about it.
    is_locked: bool,
}

pub(super) fn trust_text(plugin: &ManagedPluginSnapshot, i18n: &I18n) -> String {
    if plugin.is_dev {
        let folder = plugin.package_root.display().to_string();
        return say(i18n, "plugins-dev-plugin-runs-from", &[&folder]);
    }
    if plugin.from_marketplace {
        return say(i18n, "plugins-from-the-marketplace", &[]);
    }
    match plugin.pinned_key.as_deref().and_then(parse_public_key) {
        Some(key) => say(i18n, "plugins-unverified-signed-by-key", &[&key.id_text()]),
        None => say(i18n, "plugins-unverified-unsigned", &[]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    DidNotStart,
    Stopped,
}

/// Why a plugin that should run doesn't. One made for an older or a newer HikariSub never runs, on or off.
pub(super) fn failure(
    plugin: &ManagedPluginSnapshot,
    runs: bool,
    process: Option<ProcessState>,
) -> Option<Failure> {
    let has_error = plugin.last_error.is_some();
    if plugin.manifest.has_only_old_code() || plugin.needed_hikari.is_some() {
        return has_error.then_some(Failure::DidNotStart);
    }
    match process {
        _ if !runs => None,
        Some(ProcessState::Stopped) => Some(Failure::Stopped),
        Some(ProcessState::LoadFailed) => Some(Failure::DidNotStart),
        Some(ProcessState::Starting | ProcessState::Ready) => None,
        Some(ProcessState::Idle) | None => has_error.then_some(Failure::DidNotStart),
    }
}

fn state_text(
    plugin: &ManagedPluginSnapshot,
    runs: bool,
    process: Option<ProcessState>,
    i18n: &I18n,
) -> Option<(String, Tone)> {
    let turned_off = ("plugins-turned-off-206b6f8c", Tone::Muted);
    let (id, tone) = if plugin.revoked_reason.is_some() {
        ("plugins-revoked", Tone::Danger)
    } else if !plugin.held.is_empty() {
        let waits = say(i18n, "plugins-waits-for-you", &[&plugin.held]);
        return Some((waits, Tone::Accent));
    } else if plugin.waits_for_review {
        let waits = say(i18n, "plugins-waits-for-you", &[&plugin.manifest.version]);
        return Some((waits, Tone::Accent));
    } else if !plugin.enabled && !runs {
        turned_off
    } else if let Some(failure) = failure(plugin, runs, process) {
        match failure {
            Failure::DidNotStart => ("plugins-didn-t-start-1830168e", Tone::Danger),
            Failure::Stopped => ("plugins-stopped-52e7f157", Tone::Danger),
        }
    } else if !plugin.enabled {
        turned_off
    } else if plugin.tier == TrustTier::Unrestricted {
        ("plugins-full-trust", Tone::Warning)
    } else {
        return None;
    };
    Some((say(i18n, id, &[]), tone))
}

fn matches_filter(plugin: &ManagedPluginSnapshot, words: &str) -> bool {
    let authors = plugin.manifest.authors.join(", ");
    [&plugin.name, &authors, &plugin.manifest.description]
        .iter()
        .any(|text| text.to_lowercase().contains(words))
}

fn list_rows(
    state: &PluginRuntimeState,
    view: PluginsTab,
    in_view: impl Fn(&ManagedPluginSnapshot) -> bool,
    filter: &str,
    locked: Option<&WindowProject>,
    process: impl Fn(&str) -> Option<ProcessState>,
    i18n: &I18n,
) -> Vec<ListRow> {
    let words = filter.trim().to_lowercase();
    let installed = state
        .listed_plugins()
        .into_values()
        .filter(|plugin| in_view(plugin) && matches_filter(plugin, &words))
        .map(|plugin| ListRow {
            target: SelectedPluginTarget::Installed(plugin.id.clone()),
            title: format!("{} {}", plugin.name, plugin.version).into(),
            trust: trust_text(plugin, i18n),
            state: state_text(plugin, state.runs(plugin), process(&plugin.id), i18n),
            icon: InstalledIcon::of(plugin),
            enabled: plugin.is_switched_on(),
            revoked: plugin.revoked_reason.is_some(),
            official: plugin.official,
            is_dev: plugin.is_dev,
            is_locked: locked.is_some_and(|project| project.names(&plugin.id)),
        });
    let built_in = state
        .retired_built_ins
        .iter()
        .filter(|_| view == PluginsTab::Installed)
        .filter(|retired| retired.name.to_lowercase().contains(&words))
        .map(|retired| ListRow {
            target: SelectedPluginTarget::RetiredBuiltIn(retired.id.clone()),
            title: retired.name.clone().into(),
            trust: built_in_text(&retired.built_in_since, i18n),
            state: None,
            icon: None,
            enabled: true,
            revoked: false,
            official: true,
            is_dev: false,
            is_locked: false,
        });
    installed.chain(built_in).collect()
}

fn built_in_text(version: &str, i18n: &I18n) -> String {
    let mut args = hikari_i18n::FluentArgs::new();
    args.set("version", version.to_owned());
    i18n.format("plugins-built-in-since", &args)
}

/// The filter field and the list of the Installed view.
pub(super) struct InstalledList {
    filter: Entity<InputState>,
    rows: UniformListScrollHandle,
    pub(super) focus: FocusHandle,
    _filtering: Subscription,
}

impl InstalledList {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PluginsPanelView>) -> Self {
        let hint = t(cx, "plugins-filter", &[]);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let filtering = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            filter,
            rows: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            _filtering: filtering,
        }
    }

    pub(super) fn clear_filter(&self, window: &mut Window, cx: &mut App) {
        self.filter
            .update(cx, |filter, cx| filter.set_value("", window, cx));
    }

    pub(super) fn shown(
        &self,
        state: &PluginRuntimeState,
        view: PluginsTab,
        in_view: impl Fn(&ManagedPluginSnapshot) -> bool,
        locked: Option<&WindowProject>,
        i18n: &I18n,
        cx: &App,
    ) -> Vec<ListRow> {
        let filter = self.filter.read(cx).value();
        list_rows(
            state,
            view,
            in_view,
            &filter,
            locked,
            |id| plugin_process_state(id, cx),
            i18n,
        )
    }

    pub(super) fn filter_field(&self, cx: &App) -> AnyElement {
        let list = self.focus.clone();
        let field = TextField::new("pluginManagerFilter", &self.filter);
        div()
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "down" {
                    window.focus(&list, cx);
                }
            })
            .child(field.aria_label(t(cx, "plugins-filter-plugins", &[])))
            .into_any_element()
    }

    pub(super) fn list(
        &self,
        shown: Rc<Vec<ListRow>>,
        empty: Option<EmptyStateView>,
        cx: &mut Context<PluginsPanelView>,
    ) -> AnyElement {
        let c = Colours::active(cx);
        let keys = Rc::clone(&shown);
        let frame = div()
            .id("pluginManagerList")
            .role(Role::List)
            .aria_label(t(cx, "plugins-installed-plugins", &[]))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, event, _, cx| this.on_list_key(event, &keys, cx)))
            .relative()
            .flex_1()
            .min_h(px(ROW_HEIGHT))
            .bg(c.field)
            .border_1()
            .border_color(c.line);
        if shown.is_empty() {
            let empty = empty.unwrap_or_else(|| {
                EmptyStateView::new(t(cx, "plugins-no-plugin-matches-the-filter", &[]))
            });
            return frame.child(empty).into_any_element();
        }
        let rows = uniform_list(
            "pluginManagerRows",
            shown.len(),
            cx.processor(move |this, range: Range<usize>, window, cx| {
                range
                    .map(|index| this.list_row(index, &shown[index], window, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.rows)
        .size_full();
        let handle = self.rows.0.borrow().base_handle.clone();
        let bar = ScrollBar::vertical("pluginManagerListBar", &handle);
        let bar = list_bar(bar, program_direction(cx));
        frame.child(rows).child(bar).into_any_element()
    }
}

impl PluginsPanelView {
    fn on_list_key(&mut self, event: &KeyDownEvent, shown: &[ListRow], cx: &mut Context<Self>) {
        let at = shown
            .iter()
            .position(|row| Some(&row.target) == self.controller.selected.as_ref());
        match (event.keystroke.key.as_str(), at) {
            ("up", Some(at)) if at > 0 => self.choose_row(at - 1, shown, cx),
            ("down", None) => self.choose_row(0, shown, cx),
            ("down", Some(at)) => self.choose_row(at + 1, shown, cx),
            ("up", _) => {}
            ("delete", Some(at)) => {
                if let SelectedPluginTarget::Installed(id) = &shown[at].target {
                    ask_uninstall(id, cx);
                }
            }
            ("space", Some(at)) => {
                if let SelectedPluginTarget::Installed(id) = &shown[at].target {
                    set_enabled(id, !shown[at].enabled, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn choose_row(&mut self, index: usize, shown: &[ListRow], cx: &mut Context<Self>) {
        let Some(row) = shown.get(index) else {
            return;
        };
        self.controller.select(Some(row.target.clone()));
        if let Some(list) = &self.installed {
            list.rows.scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn list_row(
        &self,
        index: usize,
        row: &ListRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = Colours::active(cx);
        let chosen = self.controller.selected.as_ref() == Some(&row.target);
        let by_hikarisub = t(cx, "plugins-by-hikarisub", &[]);
        let dir = program_direction(cx);
        let line = div().flex().flex_row_for(dir).items_center();
        let mut title = line.gap(px(4.0)).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(!row.enabled, |title| title.text_color(c.muted))
                .child(row.title.clone()),
        );
        if row.official {
            let mark = div()
                .id(("pluginOfficial", index))
                .flex_none()
                .children(icon("plugin-official", 14.0, window, cx));
            title = title.child(with_tooltip(mark, Some(by_hikarisub.clone())));
        }
        if row.is_dev {
            let label = t(cx, "plugins-dev", &[]);
            title = title.child(badge("folder-open", label, c.accent, window, cx));
        }
        let state = row.state.as_ref().map(|(text, tone)| {
            let colour = match tone {
                Tone::Muted => c.muted,
                Tone::Accent => c.accent,
                Tone::Warning => c.warning,
                Tone::Danger => c.danger,
            };
            div()
                .flex_none()
                .text_size(px(12.0))
                .text_color(colour)
                .child(text.clone())
        });
        let description = [
            row.official.then(|| by_hikarisub.to_string()),
            Some(row.trust.clone()),
            row.state.as_ref().map(|(text, _)| text.clone()),
        ];
        let description = description.into_iter().flatten().collect::<Vec<_>>();
        let target = row.target.clone();
        let toggle = match &row.target {
            SelectedPluginTarget::Installed(id) => {
                let id = id.clone();
                let state_key = if row.enabled {
                    "plugins-on"
                } else {
                    "plugins-off"
                };
                Some(
                    CheckBox::switch(("pluginRowToggle", index), "")
                        .no_focus()
                        .no_padding()
                        .aria_label(format!("{}, {}", row.title, t(cx, state_key, &[])))
                        .checked(row.enabled)
                        .disabled(row.revoked)
                        .on_toggle(move |on, _, cx| set_enabled(&id, on, cx)),
                )
            }
            SelectedPluginTarget::RetiredBuiltIn(_) => None,
        };
        let picture = row.icon.as_ref().and_then(|icon| icon.picture(window, cx));
        div()
            .id(("pluginRow", index))
            .role(Role::ListItem)
            .aria_label(format!("{}, {}", row.title, description.join(", ")))
            .aria_selected(chosen)
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(8.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .when(chosen, |item| item.bg(c.select).child(chosen_mark(c, dir)))
            .when(!chosen, |item| item.hover(move |s| s.bg(c.hover)))
            .child(plugin_picture(picture, 24.0, window, cx))
            .children(
                row.is_locked
                    .then(|| icon("untrusted", 16.0, window, cx))
                    .flatten(),
            )
            .child(
                div().flex_1().min_w_0().child(title).child(
                    div()
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(c.muted)
                        .child(row.trust.clone()),
                ),
            )
            .children(state)
            .children(toggle)
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(list) = &this.installed {
                    window.focus(&list.focus, cx);
                }
                this.controller.select(Some(target.clone()));
                cx.notify();
            }))
            .into_any_element()
    }
}
