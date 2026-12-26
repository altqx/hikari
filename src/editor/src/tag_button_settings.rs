use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, IntoElement, KeyDownEvent,
    Pixels, Render, ScrollHandle, SharedString, Subscription, Window, accesskit, div, prelude::*,
    px,
};
use hikari_editor_core::{MAX_TAG_BUTTONS, TagButton};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    ControlColours, ICON, ScrollBar, ToolButton, focus_outline, icon_element, rgba, tab_focused,
};
use hikari_shell::{
    I18nEntity, I18nHandle, LocaleDirectionExt as _, SettingsHandle, SettingsPageRegistry,
    program_direction,
};

use crate::tag_buttons::{TagButtonSettingsList, tag_button_accessible_name};

const SECTION: &str = "lineEditor.tagButtons";
const ROW_HEIGHT: f32 = 28.0;
const NAME_WIDTH: f32 = 120.0;
const INDENT: f32 = 24.0;

type ButtonBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

/// Adds the "Tag buttons" list to the Settings window's Line editor page.
pub fn register_tag_button_settings(cx: &mut App) {
    if !cx.has_global::<SettingsPageRegistry>() {
        cx.set_global(SettingsPageRegistry::new());
    }
    cx.update_global::<SettingsPageRegistry, _>(|pages, _| {
        pages.register_section(SECTION, |_, cx| {
            let settings = cx.try_global::<SettingsHandle>()?.0.clone();
            let i18n = cx.try_global::<I18nHandle>()?.0.clone();
            let list = cx
                .new(|cx| TagButtonSettingsList::new(settings, i18n.clone(), WindowId::YOURS, cx));
            Some(
                cx.new(|cx| TagButtonSettingsView::new(list, i18n, cx))
                    .into(),
            )
        });
    });
}

struct TagButtonSettingsView {
    list: Entity<TagButtonSettingsList>,
    i18n: Entity<I18nEntity>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    add_at: ButtonBounds,
    edit_at: ButtonBounds,
    _list_changes: Subscription,
}

impl TagButtonSettingsView {
    fn new(
        list: Entity<TagButtonSettingsList>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _list_changes = cx.observe(&list, |_, _, cx| cx.notify());
        Self {
            list,
            i18n,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            add_at: ButtonBounds::default(),
            edit_at: ButtonBounds::default(),
            _list_changes,
        }
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(id).into_owned().into()
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.list
            .update(cx, |list, cx| list.set_current_index(Some(index), cx));
        self.scroll.scroll_to_item(index);
    }

    fn change(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut TagButtonSettingsList, &mut Context<TagButtonSettingsList>) -> bool,
    ) {
        self.list.update(cx, change);
        if let Some(index) = self.list.read(cx).current_index() {
            self.scroll.scroll_to_item(index);
        }
    }

    fn open_editor(&mut self, editing: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = if editing.is_some() {
            self.edit_at.get()
        } else {
            self.add_at.get()
        };
        let list = self.list.read(cx);
        let button = editing.and_then(|index| Some((index, list.button(index)?.clone())));
        list.popover().clone().update(cx, |popover, cx| {
            let editing = button.as_ref().map(|(index, button)| (*index, button));
            popover.open(anchor, editing, window, cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.list.read(cx).count();
        if count == 0 || event.keystroke.modifiers.modified() {
            return;
        }
        let current = self.list.read(cx).current_index();
        let next = match (event.keystroke.key.as_str(), current) {
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", at) => at.map_or(0, |at| (at + 1).min(count - 1)),
            _ => return,
        };
        self.select(next, cx);
        cx.stop_propagation();
    }

    fn render_row(
        &self,
        index: usize,
        button: &TagButton,
        chosen: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        div()
            .id(("settings-tag-button", index))
            .role(accesskit::Role::ListBoxOption)
            .aria_label(tag_button_accessible_name(button).to_owned())
            .aria_selected(chosen)
            .relative()
            .flex_shrink_0()
            .h(px(ROW_HEIGHT))
            .px(px(8.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .when(chosen && self.focus.is_focused(window), |el| {
                el.aria_active_descendant()
            })
            .when(chosen, |el| {
                el.bg(rgba(c.select)).child(
                    div()
                        .absolute()
                        .end_for(dir.flipped(), px(0.0))
                        .top_0()
                        .bottom_0()
                        .w(px(3.0))
                        .bg(rgba(c.accent)),
                )
            })
            .child(div().size(px(ICON)).flex_shrink_0().children(icon_element(
                &button.icon,
                ICON,
                c.text,
                false,
                window,
                cx,
            )))
            .child(
                div()
                    .w(px(NAME_WIDTH))
                    .flex_shrink_0()
                    .truncate()
                    .child(button.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgba(c.muted))
                    .child(button.tag.clone()),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select(index, cx);
                if event.click_count() == 2 {
                    this.open_editor(Some(index), window, cx);
                }
            }))
            .into_any_element()
    }

    fn render_list(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let buttons = self.list.read(cx).buttons().to_vec();
        let current = self.list.read(cx).current_index();
        let rows: Vec<_> = buttons
            .iter()
            .enumerate()
            .map(|(index, button)| {
                self.render_row(index, button, current == Some(index), window, cx)
            })
            .collect();
        let shown = buttons.len().clamp(2, 6);
        div()
            .relative()
            .h(px(ROW_HEIGHT * shown as f32))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line))
            .child(
                div()
                    .id("settings-tag-buttons")
                    .role(accesskit::Role::ListBox)
                    .aria_label(self.tr("options-tag-buttons", cx))
                    .track_focus(&self.focus)
                    .track_scroll(&self.scroll)
                    .on_key_down(cx.listener(Self::on_key))
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .when(buttons.is_empty(), |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgba(c.muted))
                        .child(self.tr("options-no-tag-buttons", cx)),
                )
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .end_for(program_direction(cx), px(0.0))
                    .h_full()
                    .child(ScrollBar::vertical(
                        "settings-tag-buttons-bar",
                        &self.scroll,
                    )),
            )
            .when(tab_focused(&self.focus, window, cx), |el| {
                el.child(focus_outline(0.0, 0.0, &c))
            })
            .into_any_element()
    }

    fn render_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.list.read(cx).count();
        let current = self.list.read(cx).current_index();
        let tool = |id: &'static str, icon: &'static str, text: &str, on: bool| {
            ToolButton::new(id, icon, self.tr(text, cx)).disabled(!on)
        };
        let add = tool(
            "settings-add-tag-button",
            "add",
            "options-add-a-tag-button",
            count < MAX_TAG_BUTTONS,
        );
        let edit = tool(
            "settings-edit-tag-button",
            "edit",
            "options-edit-the-tag-button",
            current.is_some(),
        );
        let up = tool(
            "settings-move-tag-button-up",
            "move-up",
            "options-move-up",
            current.is_some_and(|at| at > 0),
        );
        let down = tool(
            "settings-move-tag-button-down",
            "move-down",
            "options-move-down",
            current.is_some_and(|at| at + 1 < count),
        );
        let remove = tool(
            "settings-remove-tag-button",
            "remove",
            "options-remove-the-tag-button",
            current.is_some(),
        );
        let add = add.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.open_editor(None, window, cx);
        }));
        let edit = edit.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            let current = this.list.read(cx).current_index();
            this.open_editor(current, window, cx);
        }));
        let up = up.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.change(cx, TagButtonSettingsList::move_up);
        }));
        let down = down.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.change(cx, TagButtonSettingsList::move_down);
        }));
        let remove = remove.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.change(cx, TagButtonSettingsList::remove_current);
        }));
        div()
            .flex()
            .flex_row_for(program_direction(cx))
            .gap(px(2.0))
            .child(measured(&self.add_at, add))
            .child(measured(&self.edit_at, edit))
            .children([up, down, remove])
            .into_any_element()
    }
}

fn measured(at: &ButtonBounds, button: ToolButton) -> impl IntoElement + use<> {
    let at = Rc::clone(at);
    div()
        .on_children_prepainted(move |children, _, _| at.set(children.first().copied()))
        .child(button)
}

impl Render for TagButtonSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .ms_for(program_direction(cx), px(INDENT))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(self.render_list(window, cx))
            .child(self.render_tools(cx))
            .child(self.list.read(cx).popover().clone())
    }
}
