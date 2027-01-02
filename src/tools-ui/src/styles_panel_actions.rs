use gpui::{
    AnyElement, App, Bounds, Context, Pixels, Point, SharedString, Window, div, prelude::*, px,
};
use hikari_dock::DockToolbarRoom;
use hikari_shell::controls::{Button, ToolButton};
use hikari_shell::{
    ContextMenuSpec, LineStep, LiteralMenuItem, MenuItem, ToastLevel, active_theme, colour_to_rgba,
    measured, select_only, show_context_menu,
};
use hikari_subtitle::LineId;

use crate::style_live::has_unapplied_changes;
use crate::style_manager_window::{StyleManagerRequest, push_notice, request_style_manager};
use crate::styles_panel::StylesPanelView;

const TOOL_SIDE: f32 = 24.0;
const TOOL_GAP: f32 = 2.0;
const SEPARATOR_WIDTH: f32 = 14.0;
const TOOLS_WIDTH: f32 = 6.0 * TOOL_SIDE + 2.0 * SEPARATOR_WIDTH + 7.0 * TOOL_GAP;

pub(crate) enum MenuPlace {
    Pointer(Point<Pixels>),
    Below(Bounds<Pixels>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StyleAction {
    Apply,
    SelectLines,
    New,
    Edit,
    Duplicate,
    CopyToCatalogue,
    Manager,
    Delete,
}

impl StyleAction {
    const ALL: [Self; 8] = [
        Self::Apply,
        Self::SelectLines,
        Self::New,
        Self::Edit,
        Self::Duplicate,
        Self::CopyToCatalogue,
        Self::Manager,
        Self::Delete,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Apply => "stylesApply",
            Self::SelectLines => "stylesSelectLines",
            Self::New => "stylesNew",
            Self::Edit => "stylesEdit",
            Self::Duplicate => "stylesDuplicate",
            Self::CopyToCatalogue => "stylesCopyToCatalog",
            Self::Manager => "stylesManager",
            Self::Delete => "stylesDelete",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Apply => "style-apply",
            Self::SelectLines => "select-lines",
            Self::New => "add",
            Self::Edit => "edit",
            Self::Duplicate => "duplicate",
            Self::CopyToCatalogue => "copy-to-storage",
            Self::Manager => "styles",
            Self::Delete => "delete",
        }
    }

    fn menu_label(self) -> &'static str {
        match self {
            Self::Apply => "styles-apply-to-the-selected-lines-7ee10d8f",
            Self::SelectLines => "styles-select-lines-with-this-style",
            Self::New => "styles-new-style-83e5cf73",
            Self::Edit => "styles-edit-style-478f8bcc",
            Self::Duplicate => "styles-duplicate",
            Self::CopyToCatalogue => "styles-copy-to-catalogue",
            Self::Manager => "styles-style-manager",
            Self::Delete => "styles-delete",
        }
    }

    fn button_label(self) -> &'static str {
        match self {
            Self::New => "styles-new-style-bf78622e",
            Self::Edit => "styles-edit-style-c247fa55",
            other => other.menu_label(),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Apply => "Enter",
            Self::Delete => "Del",
            _ => "",
        }
    }
}

impl StylesPanelView {
    fn chosen_has_unapplied_changes(&self, cx: &App) -> bool {
        self.chosen_row()
            .zip(self.active_session(cx))
            .is_some_and(|(row, session)| has_unapplied_changes(&session, row, cx))
    }

    pub(crate) fn delete_from_list(&mut self, cx: &mut Context<Self>) {
        if self.can_delete(cx) {
            self.remove_chosen(cx);
        } else if self.chosen_row().is_some() {
            let (title, reason) = (
                self.t("styles-delete", cx),
                self.t("styles-apply-or-revert-first", cx),
            );
            push_notice(ToastLevel::Warning, title, reason, cx);
        }
    }

    fn can_delete(&self, cx: &App) -> bool {
        self.chosen_row().is_some() && !self.chosen_has_unapplied_changes(cx)
    }

    pub(crate) fn new_style_button(&self, cx: &mut Context<Self>) -> Button {
        let label = self.t(StyleAction::New.menu_label(), cx);
        Button::new("stylesEmptyNew", label).on_click(cx.listener(|this, _, window, cx| {
            this.run_action(StyleAction::New, window, cx);
        }))
    }

    fn action_enabled(&self, action: StyleAction, cx: &App) -> bool {
        match action {
            StyleAction::Apply => self.can_apply(),
            StyleAction::SelectLines => self.chosen_row().is_some(),
            StyleAction::New => self.available,
            StyleAction::Manager => true,
            StyleAction::Edit | StyleAction::Duplicate | StyleAction::CopyToCatalogue => {
                self.chosen_row().is_some()
            }
            StyleAction::Delete => self.can_delete(cx),
        }
    }

    fn run_action(&mut self, action: StyleAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.action_enabled(action, cx) {
            return;
        }
        let row = self.chosen_row();
        let request = match action {
            StyleAction::Apply => return self.apply_chosen(cx),
            StyleAction::SelectLines => return self.select_lines_with_chosen(cx),
            StyleAction::Delete => return self.remove_chosen(cx),
            StyleAction::Duplicate => return self.duplicate_chosen(cx),
            StyleAction::New => Some(StyleManagerRequest::NewDocumentStyle),
            StyleAction::Edit => row.map(StyleManagerRequest::EditStyleAt),
            StyleAction::CopyToCatalogue => row.map(StyleManagerRequest::CopyStyleToCatalog),
            StyleAction::Manager => Some(StyleManagerRequest::ShowAt(row)),
        };
        if let Some(request) = request {
            let _ = request_style_manager(request, Some(window), cx);
        }
    }

    pub(crate) fn open_row_menu(
        &mut self,
        place: MenuPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chosen_row().is_none() {
            return;
        }
        let groups: [&[StyleAction]; 4] = [
            &[StyleAction::Apply, StyleAction::SelectLines],
            &[
                StyleAction::New,
                StyleAction::Edit,
                StyleAction::Duplicate,
                StyleAction::CopyToCatalogue,
            ],
            &[StyleAction::Manager],
            &[StyleAction::Delete],
        ];
        self.open_menu(&groups, true, place, window, cx);
    }

    fn open_more_menu(
        &mut self,
        below: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let groups: [&[StyleAction]; 4] = [
            &[StyleAction::Apply],
            &[StyleAction::New, StyleAction::Edit, StyleAction::Duplicate],
            &[StyleAction::Manager],
            &[StyleAction::Delete],
        ];
        self.open_menu(&groups, false, MenuPlace::Below(below), window, cx);
    }

    fn open_menu(
        &self,
        groups: &[&[StyleAction]],
        keys: bool,
        place: MenuPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        for group in groups {
            if !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            items.extend(group.iter().map(|&action| {
                let item = LiteralMenuItem::new(action.id(), self.t(action.menu_label(), cx))
                    .icon(action.icon())
                    .enabled(self.action_enabled(action, cx));
                let item = match action {
                    StyleAction::Delete if self.chosen_has_unapplied_changes(cx) => {
                        item.tooltip(self.t("styles-apply-or-revert-first", cx))
                    }
                    _ => item,
                };
                MenuItem::from(if keys {
                    item.shortcut(action.key())
                } else {
                    item
                })
            }));
        }
        let menu = match place {
            MenuPlace::Pointer(at) => ContextMenuSpec::new(at, items),
            MenuPlace::Below(bounds) => {
                ContextMenuSpec::new(bounds.bottom_left(), items).below(bounds)
            }
        };
        let view = cx.entity().downgrade();
        let menu = menu.on_activate(move |command, _, window, cx| {
            let Some(action) = StyleAction::ALL.into_iter().find(|a| a.id() == command) else {
                return false;
            };
            view.update(cx, |this, cx| this.run_action(action, window, cx))
                .is_ok()
        });
        show_context_menu(window, cx, menu);
    }

    pub(crate) fn header_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let room = cx.try_global::<DockToolbarRoom>();
        if room.is_some_and(|room| room.0 + 0.5 < TOOLS_WIDTH) {
            let bounds = self.more_bounds.clone();
            let button =
                ToolButton::new("stylesMore", "menu-more", self.t("styles-more-options", cx))
                    .side(TOOL_SIDE)
                    .no_focus()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_more_menu(bounds.get(), window, cx);
                    }));
            return measured(&self.more_bounds, div().child(button)).into_any_element();
        }
        let line = colour_to_rgba(active_theme(cx).roles.line());
        let separator = || {
            div()
                .flex_none()
                .w(px(SEPARATOR_WIDTH))
                .h(px(18.0))
                .flex()
                .justify_center()
                .child(div().w(px(1.0)).h_full().bg(line))
        };
        let button = |action: StyleAction| {
            let button = ToolButton::new(
                action.id(),
                action.icon(),
                self.t(action.button_label(), cx),
            )
            .side(TOOL_SIDE)
            .no_focus()
            .disabled(!self.action_enabled(action, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_action(action, window, cx);
            }));
            match action {
                StyleAction::Apply => {
                    button.tip(self.t("styles-apply-to-the-selected-lines-a39d6fd1", cx))
                }
                StyleAction::Delete if self.chosen_has_unapplied_changes(cx) => {
                    button.tip(self.t("styles-apply-or-revert-first", cx))
                }
                _ => button,
            }
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(TOOL_GAP))
            .child(button(StyleAction::Apply))
            .child(separator())
            .child(button(StyleAction::New))
            .child(button(StyleAction::Edit))
            .child(button(StyleAction::Duplicate))
            .child(button(StyleAction::Delete))
            .child(separator())
            .child(button(StyleAction::Manager))
            .into_any_element()
    }

    fn line_step(&self, forward: bool, cx: &App) -> Option<LineStep> {
        LineStep::of(&self.active_session(cx)?, forward, cx)
    }

    fn select_line(&self, line: LineId, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session(cx) {
            session.update(cx, |session, cx| select_only(session, line, cx));
        }
    }

    pub(crate) fn apply_from_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.stepping {
            self.apply_chosen(cx);
            return;
        }
        if !self.can_apply() {
            return;
        }
        let step = self.line_step(true, cx);
        if let Some(step) = &step {
            self.select_line(step.from, cx);
        }
        self.apply_chosen(cx);
        if let Some((next, _)) = step.and_then(|step| step.next) {
            self.select_line(next, cx);
        }
        self.clear_filter(window, cx);
    }

    pub(crate) fn step_back(&self, cx: &mut Context<Self>) {
        if let Some((previous, _)) = self.line_step(false, cx).and_then(|step| step.next) {
            self.select_line(previous, cx);
        }
    }

    pub(crate) fn step_foot(&self, cx: &App) -> Option<SharedString> {
        let row = self.chosen_row().filter(|_| self.stepping)?;
        let step = self.line_step(true, cx)?;
        let name = String::from_utf8_lossy(&self.rows[row].style.name).into_owned();
        Some(step.foot(name, self.i18n.read(cx)))
    }
}
