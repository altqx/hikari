use gpui::{
    AnyElement, AnyView, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    Focusable as _, IntoElement, ParentElement as _, Pixels, Render, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use hikari_hss_session::HssBinding;
use hikari_i18n::FluentValue;
use hikari_shell::controls::{Button, Popover};
use hikari_shell::{
    ActiveDocumentChanged, I18nHandle, LocaleDirectionExt as _, StylePopoverClosed,
    StylePopoverProvider, StylePopoverRequest, TypeRole, active_theme, colour_to_rgba,
    program_direction,
};
use hikari_tools::style_manager::{document_styles, style_field};

use crate::dialog_window::{open_dialog_of, workspace_and_settings};
use crate::qt_controls::role_px;
use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::{
    EMPHASIS_FIELDS, GridCells, NumberField, STYLE_MANAGER_DIALOG_ID, StyleCatalogDir,
    StyleManagerRequest, problem_row, request_style_manager, text,
};
use crate::style_row::{missing_font, missing_font_text};

const FIELDS_WIDTH: f32 = 400.0;
const PRIMARY: usize = 0;
const BORDER: usize = 2;
const BOLD_AND_ITALIC: usize = 2;

pub(crate) struct LineStylePopovers;

impl StylePopoverProvider for LineStylePopovers {
    fn build(
        &self,
        request: StylePopoverRequest,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView> {
        let (workspace, settings) = workspace_and_settings(cx).ok()?;
        let i18n = cx.try_global::<I18nHandle>()?.0.clone();
        let catalogues = cx.try_global::<StyleCatalogDir>()?.0.clone();
        let document = workspace.read(cx).document_of(&request.session)?;
        let session = request.session.read(cx).session();
        let row = document_styles(session)?
            .iter()
            .position(|style| text(&style.name) == request.style)?;
        let is_included = HssBinding::of(session.document()).is_some_and(|binding| {
            let name = request.style.as_bytes();
            binding
                .included_style_file(session.document(), name)
                .is_some()
        });
        let manager = open_dialog_of::<StyleManagerView>(STYLE_MANAGER_DIALOG_ID, cx);
        let edits_in_manager = manager.is_some_and(|window| {
            let edits = window.update(cx, |view, _, _| view.dirty());
            edits.unwrap_or_default()
        });
        if is_included || edits_in_manager {
            return None;
        }
        let editor = cx.new(|cx| {
            let mut view = StyleManagerView::new(catalogues, workspace, settings, i18n, cx);
            view.document = Some(document);
            view.ui.in_popover = true;
            view.window_widgets(window, cx);
            view.choose(false, row, window, cx);
            view
        });
        let popover = cx.new(|cx| LineStylePopover::new(editor, request, window, cx));
        Some(popover.into())
    }
}

struct LineStylePopover {
    editor: Entity<StyleManagerView>,
    anchor: Option<Bounds<Pixels>>,
    return_focus: Option<FocusHandle>,
    on_close: Option<StylePopoverClosed>,
    _subscriptions: Vec<Subscription>,
}

impl LineStylePopover {
    fn new(
        editor: Entity<StyleManagerView>,
        request: StylePopoverRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace = editor.read(cx).workspace.clone();
        Self {
            anchor: request.anchor,
            return_focus: window.focused(cx),
            on_close: Some(request.on_close),
            _subscriptions: vec![
                cx.observe(&editor, |this, editor, cx| {
                    if !editor.read(cx).editor.active {
                        this.close(cx);
                    }
                    cx.notify();
                }),
                cx.subscribe_in(&workspace, window, Self::follow_document),
            ],
            editor,
        }
    }

    fn follow_document(
        &mut self,
        _: &Entity<hikari_shell::WorkspaceEntity>,
        _: &ActiveDocumentChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.editor.read(cx).workspace.read(cx).active_document();
        if shown == self.editor.read(cx).document || self.on_close.is_none() {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            if !editor.keep_edit(window, cx) {
                let reason = editor.name_problem(cx).unwrap_or_default();
                editor.report_dropped(reason, cx);
            }
        });
        self.close(cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(on_close) = self.on_close.take() {
            cx.defer(move |cx| on_close(cx));
        }
    }

    fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focused = window.focused(cx);
        let is_kept = (self.editor).update(cx, |editor, cx| editor.keep_edit(window, cx));
        if is_kept {
            self.close(cx);
        } else if let Some(focused) = focused {
            window.defer(cx, move |window, cx| window.focus(&focused, cx));
        }
        is_kept
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.revert(window, cx));
        self.close(cx);
    }

    fn open_in_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.editor.read(cx).edited_name();
        if !self.keep(window, cx) {
            return;
        }
        if let Some(focus) = &self.return_focus {
            window.focus(focus, cx);
        }
        let request = StyleManagerRequest::EditStyleNamed(name);
        let _ = request_style_manager(request, Some(window), cx);
    }
}

impl Render for LineStylePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let on = |act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let view = view.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| act(this, window, cx));
            }
        };
        let (name, label, fields, picker, font) = self.editor.update(cx, |editor, cx| {
            let fields = editor.line_style_fields(window, cx);
            let widgets = editor.window_widgets(window, cx);
            let (picker, font) = (widgets.colour_picker.clone(), widgets.font.clone());
            let label = editor.t("styles-open-in-style-manager", cx);
            (editor.edited_name(), label, fields, picker, font)
        });
        let manager = Button::new("lineStyleManager", label)
            .flat()
            .icon("styles")
            .on_click(cx.listener(|this, _, window, cx| this.open_in_manager(window, cx)));
        div()
            .child(
                Popover::new("lineStylePopover", self.anchor, name)
                    .show_title(true)
                    .initial_focus(&font.read(cx).focus_handle(cx))
                    .on_keep(on(|this, window, cx| {
                        this.keep(window, cx);
                    }))
                    .on_revert(on(Self::revert))
                    .children(fields)
                    .child(
                        div()
                            .flex()
                            .flex_row_for(program_direction(cx))
                            .justify_end_for(program_direction(cx))
                            .child(manager),
                    ),
            )
            .child(picker)
    }
}

impl StyleManagerView {
    fn keep_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.finish_colour_pick(window, cx);
        self.apply_edit(window, cx)
    }

    fn line_style_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.build_font_catalog_bar(window, cx);
        let roles = active_theme(cx).roles;
        let grid = GridCells::new(FIELDS_WIDTH, program_direction(cx));
        let lines = FluentValue::from(self.edited_lines() as i64);
        let lines: SharedString = self.tf("styles-line-s-use-it", &[("count", lines)], cx);
        let font = self.window_widgets(window, cx).font.clone();
        let missing = missing_font(&self.editor.draft, cx)
            .map(|shown| missing_font_text(&shown, self.i18n.read(cx)));
        let problem = self.name_problem(cx);
        let row = |labels: gpui::Div, fields: gpui::Div| {
            div()
                .w(px(FIELDS_WIDTH))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(labels)
                .child(fields.items_center())
                .into_any_element()
        };
        let mut out = vec![
            div()
                .text_size(role_px(TypeRole::SMALL, cx))
                .text_color(colour_to_rgba(roles.muted()))
                .child(lines)
                .into_any_element(),
            row(
                grid.row(vec![
                    (
                        3,
                        self.field_label("styles-font-dfe3b88c", style_field::FONT_NAME, cx),
                    ),
                    (
                        1,
                        self.field_label("styles-size-2c6d3760", style_field::FONT_SIZE, cx),
                    ),
                ]),
                grid.row(vec![
                    (3, font.into_any_element()),
                    (1, self.number_field(NumberField::Size, cx)),
                ]),
            ),
        ];
        out.extend(missing.map(|missing| {
            problem_row(missing, roles.warning(), cx)
                .w(px(FIELDS_WIDTH))
                .into_any_element()
        }));
        out.push(row(
            grid.row(vec![
                (
                    2,
                    self.field_label("styles-primary", style_field::PRIMARY, cx),
                ),
                (
                    2,
                    self.field_label("styles-border-8b15f1bb", style_field::OUTLINE, cx),
                ),
            ]),
            grid.row(vec![
                (2, self.colour_field(PRIMARY, window, cx)),
                (2, self.colour_field(BORDER, window, cx)),
            ]),
        ));
        out.push(row(
            grid.row(vec![
                (
                    1,
                    self.field_label("styles-border-8b15f1bb", style_field::OUTLINE_WIDTH, cx),
                ),
                (
                    1,
                    self.field_label("styles-shadow-8c38fec2", style_field::SHADOW_WIDTH, cx),
                ),
                (1, self.field_label("styles-emphasis", EMPHASIS_FIELDS, cx)),
                (
                    1,
                    self.field_label("styles-alignment-bf989589", style_field::ALIGNMENT, cx),
                ),
            ]),
            grid.row(vec![
                (1, self.number_field(NumberField::Outline, cx)),
                (1, self.number_field(NumberField::Shadow, cx)),
                (1, self.emphasis(BOLD_AND_ITALIC, cx)),
                (1, self.alignment_grid(window, cx)),
            ]),
        ));
        out.extend(problem.map(|problem| {
            problem_row(problem.into(), roles.danger(), cx)
                .w(px(FIELDS_WIDTH))
                .into_any_element()
        }));
        out
    }
}
