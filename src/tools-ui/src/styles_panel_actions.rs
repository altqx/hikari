use gpui::{
    AnyElement, App, Bounds, Context, Pixels, Point, SharedString, Window, div, prelude::*, px,
};
use hikari_dock::DockToolbarRoom;
use hikari_document::Selection;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::controls::ToolButton;
use hikari_shell::{
    ContextMenuSpec, LiteralMenuItem, MenuItem, active_theme, colour_to_rgba, show_context_menu,
};
use hikari_subtitle::LineId;

use crate::shown_lines;
use crate::style_manager_window::{
    StyleManagerRequest, request_style_manager, style_manager_is_editing,
};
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
            Self::CopyToCatalogue => "styles-copy-to-the-catalogue",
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

/// Where Enter goes from the active line while "Step through lines" is on.
struct LineStep {
    from: LineId,
    from_number: usize,
    next: Option<(LineId, usize)>,
}

impl StylesPanelView {
    /// Whether the Style manager leaves the file's styles free to change here.
    pub(crate) fn can_change(&self, cx: &App) -> bool {
        self.available && !style_manager_is_editing(cx)
    }

    fn action_enabled(&self, action: StyleAction, cx: &App) -> bool {
        match action {
            StyleAction::Apply => self.can_apply(),
            StyleAction::SelectLines => self.chosen_row().is_some(),
            StyleAction::New => self.can_change(cx),
            StyleAction::Manager => true,
            StyleAction::Edit
            | StyleAction::Duplicate
            | StyleAction::CopyToCatalogue
            | StyleAction::Delete => self.chosen_row().is_some() && self.can_change(cx),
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
            StyleAction::New => Some(StyleManagerRequest::NewDocumentStyle),
            StyleAction::Edit => row.map(StyleManagerRequest::EditStyleAt),
            StyleAction::Duplicate => row.map(StyleManagerRequest::DuplicateDocumentStyle),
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
            let measured = self.more_bounds.clone();
            return div()
                .child(
                    ToolButton::new("stylesMore", "menu-more", self.t("styles-more-options", cx))
                        .side(TOOL_SIDE)
                        .no_focus()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_more_menu(bounds.get(), window, cx);
                        })),
                )
                .on_children_prepainted(move |children, _, _| {
                    if let Some(first) = children.first() {
                        measured.set(*first);
                    }
                })
                .into_any_element();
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
        let session = self.active_session(cx)?;
        let session = session.read(cx).session();
        let from = session.selection().active?;
        let shown = shown_lines(cx);
        let stops: Vec<(LineId, usize)> = session
            .document()
            .lines()
            .zip(1..)
            .map(|(line, number)| (line.id, number))
            .collect();
        let at = stops.iter().position(|(id, _)| *id == from)?;
        let is_shown =
            |stop: &&(LineId, usize)| shown.as_ref().is_none_or(|shown| shown.contains(&stop.0));
        let next = if !is_shown(&&stops[at]) {
            stops.iter().find(is_shown).filter(|_| forward)
        } else if forward {
            stops[at + 1..].iter().find(is_shown)
        } else {
            stops[..at].iter().rev().find(is_shown)
        };
        Some(LineStep {
            from,
            from_number: stops[at].1,
            next: next.copied(),
        })
    }

    fn select_line(&self, line: LineId, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session(cx) {
            let selection = Selection {
                active: Some(line),
                anchor: Some(line),
                extent: None,
                selected: [line].into(),
            };
            session.update(cx, |session, cx| session.set_selection(selection, cx));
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
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(name));
        args.set("arg2", FluentValue::from(step.from_number as i64));
        let key = match step.next {
            Some((_, number)) => {
                args.set("arg3", FluentValue::from(number as i64));
                "styles-enter-applies-to-line-and"
            }
            None => "styles-enter-applies-to-line",
        };
        Some(self.i18n.read(cx).format(key, &args).into())
    }
}
