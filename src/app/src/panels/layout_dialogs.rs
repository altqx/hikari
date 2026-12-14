use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    accesskit, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use hikari_settings::{SettingValue, Tier, WindowId as SettingsWindowId, ids as setting_ids};
use hikari_shell::{ContextMenuSpec, I18nEntity, MenuItem, SettingsHandle, show_context_menu};
use hikari_theme::{HikariTheme, IconBridge};

use super::{save_layout_as, saved_layout_in, saved_layout_problem, saved_layout_rows};

const LABEL_WIDTH: f32 = 56.0;
const FIELD_WIDTH: f32 = 260.0;
const ROW_SPACING: f32 = 8.0;
const NOTE_SPACING: f32 = 6.0;
const NOTE_ICON: f32 = 14.0;
const LAYOUTS_LIST: &str = "layouts";
pub(crate) const SAVE_LAYOUT_TIER: &str = "VIEW_LAYOUT_SAVE_TIER";

pub(crate) struct TextField(Entity<InputState>);

impl TextField {
    pub(crate) fn new(text: &str, window: &mut Window, cx: &mut App) -> Self {
        let text = SharedString::from(text.to_owned());
        Self(cx.new(|cx| InputState::new(window, cx).default_value(text)))
    }

    pub(crate) fn text(&self, cx: &App) -> String {
        self.0.read(cx).value().to_string()
    }

    pub(crate) fn focus_all(&self, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
    }

    pub(crate) fn state(&self) -> &Entity<InputState> {
        &self.0
    }

    pub(crate) fn element(&self, label: SharedString) -> impl IntoElement {
        Input::new(&self.0).aria_label(label)
    }
}

pub(crate) fn remembered_tier(cx: &App) -> Tier {
    let prefix = format!("{LAYOUTS_LIST}\t");
    let mine = cx.try_global::<SettingsHandle>().is_some_and(|handle| {
        handle
            .0
            .read(cx)
            .list(setting_ids::WORKSPACE_SAVE_TIERS, SettingsWindowId(0))
            .iter()
            .find(|row| row.starts_with(&prefix))
            .is_some_and(|row| row.ends_with("\tmine"))
    });
    if mine { Tier::Mine } else { Tier::Project }
}

pub(crate) fn remember_tier(tier: Tier, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let prefix = format!("{LAYOUTS_LIST}\t");
    let mut rows = settings
        .read(cx)
        .list(setting_ids::WORKSPACE_SAVE_TIERS, SettingsWindowId(0));
    rows.retain(|row| !row.starts_with(&prefix));
    rows.push(format!(
        "{prefix}{}",
        match tier {
            Tier::Project => "project",
            Tier::Mine => "mine",
        }
    ));
    let _ = settings.update(cx, |s, cx| {
        s.set(
            setting_ids::WORKSPACE_SAVE_TIERS,
            SettingValue::List(rows),
            cx,
        )
    });
}

pub(crate) enum SaveLayoutEvent {
    Accept,
}

pub(crate) struct SaveLayoutBody {
    i18n: Entity<I18nEntity>,
    name: TextField,
    tier: Tier,
}

impl EventEmitter<SaveLayoutEvent> for SaveLayoutBody {}

impl SaveLayoutBody {
    pub(crate) fn new(
        i18n: Entity<I18nEntity>,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = TextField::new(current, window, cx);
        cx.subscribe(
            name.state(),
            |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } if this.problem(cx).is_none() => {
                    cx.emit(SaveLayoutEvent::Accept)
                }
                _ => {}
            },
        )
        .detach();
        name.focus_all(window, cx);
        Self {
            i18n,
            name,
            tier: remembered_tier(cx),
        }
    }

    pub(crate) fn problem(&self, cx: &App) -> Option<String> {
        saved_layout_problem(&self.name.text(cx), "", cx)
    }

    pub(crate) fn existing(&self, cx: &App) -> Option<String> {
        saved_layout_in(self.tier, &self.name.text(cx), cx)
    }

    pub(crate) fn accept_label_ftl(&self, cx: &App) -> &'static str {
        if self.existing(cx).is_some() {
            "workspace-replace"
        } else {
            "workspace-save"
        }
    }

    pub(crate) fn set_tier(&mut self, tier: Tier, cx: &mut Context<Self>) {
        self.tier = tier;
        remember_tier(tier, cx);
        cx.notify();
    }

    pub(crate) fn tier(&self) -> Tier {
        self.tier
    }

    pub(crate) fn accept(&self, cx: &mut App) -> bool {
        let name = self.name.text(cx);
        save_layout_as(&name, self.tier, cx)
    }

    fn tier_menu_rows(&self, cx: &App) -> Vec<MenuItem> {
        let i18n = self.i18n.read(cx);
        [
            (Tier::Project, "project", "main-window-save-to-project"),
            (Tier::Mine, "mine", "main-window-save-to-yours"),
        ]
        .into_iter()
        .map(|(tier, icon, label_ftl)| {
            MenuItem::literal(SAVE_LAYOUT_TIER, i18n.get(label_ftl).into_owned())
                .args(serde_json::json!({ "tier": icon }))
                .icon(icon)
                .checked(self.tier == tier)
                .into()
        })
        .collect()
    }

    fn note(&self, cx: &App) -> Option<(String, bool)> {
        if self.name.text(cx).trim().is_empty() {
            return None;
        }
        if let Some(problem) = self.problem(cx) {
            return Some((problem, true));
        }
        let existing = self.existing(cx)?;
        let mut args = hikari_i18n::FluentArgs::new();
        args.set("arg1", hikari_i18n::FluentValue::from(existing));
        let text = self
            .i18n
            .read(cx)
            .runtime()
            .format("workspace-saving-replaces-the-layout", &args);
        Some((text, false))
    }
}

impl Render for SaveLayoutBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let i18n = self.i18n.read(cx);
        let label = |id: &str| SharedString::from(i18n.get(id).into_owned());
        let name_label = label("workspace-name");
        let save_to = label("workspace-save-to");
        let tier_text = match self.tier {
            Tier::Project => label("workspace-this-project"),
            Tier::Mine => label("workspace-yours"),
        };
        let has_project = saved_layout_rows(cx).1;
        let roles = HikariTheme::try_global(cx).map(|t| &t.resolved.roles);
        let text = roles.map(|r| r.text());
        let danger = roles.map(|r| r.danger());
        let accent = roles.map(|r| r.accent());
        let note = self.note(cx);
        let note_icon = note.as_ref().and_then(|(_, is_problem)| {
            let (role, colour, accent) = if *is_problem {
                ("notice-error", danger?, danger?)
            } else {
                ("notice-info", text?, accent?)
            };
            IconBridge::try_global(cx)?.icon_element(
                role,
                px(NOTE_ICON),
                colour,
                accent,
                false,
                window,
            )
        });
        let tier_icon = match self.tier {
            Tier::Project => "project",
            Tier::Mine => "mine",
        };
        let tier_button_icon = text.zip(accent).and_then(|(colour, accent)| {
            IconBridge::try_global(cx)?.icon_element(
                tier_icon,
                px(NOTE_ICON),
                colour,
                accent,
                false,
                window,
            )
        });
        let tier_menu = self.tier_menu_rows(cx);
        let where_to_save = label("workspace-where-to-save");

        let row = |label_text: SharedString| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ROW_SPACING))
                .child(div().w(px(LABEL_WIDTH)).child(label_text))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(ROW_SPACING))
            .child(
                row(name_label.clone()).child(
                    div()
                        .w(px(FIELD_WIDTH))
                        .child(self.name.element(name_label)),
                ),
            )
            .when(has_project, |d| {
                d.child(
                    row(save_to).child(
                        div()
                            .id("save-layout-tier")
                            .role(accesskit::Role::Button)
                            .aria_label(where_to_save)
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(NOTE_SPACING))
                            .children(tier_button_icon)
                            .child(tier_text)
                            .on_click(move |event, window, cx| {
                                let spec =
                                    ContextMenuSpec::new(event.position(), tier_menu.clone());
                                show_context_menu(window, cx, spec);
                            }),
                    ),
                )
            })
            .when_some(note, |d, (message, is_problem)| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(NOTE_SPACING))
                        .ml(px(LABEL_WIDTH + ROW_SPACING))
                        .max_w(px(FIELD_WIDTH))
                        .children(note_icon.map(|icon| div().mt(px(2.0)).child(icon)))
                        .child(
                            div()
                                .flex_1()
                                .when_some(if is_problem { danger } else { text }, |d, colour| {
                                    d.text_color(colour.to_hsla())
                                })
                                .child(message),
                        ),
                )
            })
    }
}
