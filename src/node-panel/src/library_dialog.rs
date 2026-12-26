use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, ScrollHandle, SharedString, Window, accesskit, div,
    prelude::*, px,
};

use std::rc::Rc;

use gpui_component::input::InputEvent;
use hikari_shell::controls::{ScrollBar, TextField, scroll_area};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, I18nEntity, I18nHandle,
    LocaleDirectionExt as _, MessageBoxSpec, MessageChoice, MessageChoiceRole, MessageHost,
    Modality, NoticeSeverity, open_dialog_window,
};
use hikari_theme::ui_font::{TypeRole, UiFontStyled as _};

use crate::field_inputs::{FieldInputs, FieldKey, FieldText, with_field_keys};
use crate::state::NodeEffects;
use crate::text::{tr, tr_args};
use crate::widgets::{Pal, button, tool_button};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    tier: String,
    name: String,
}

/// The Manage library dialog: rename, delete and move saved graphs (`NodeLibraryDialog.qml`).
pub struct NodeLibraryDialog {
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    current: Option<usize>,
    scroll: ScrollHandle,
    show_current: bool,
    renaming: Option<String>,
    fields: FieldInputs<()>,
    refusal: String,
    messages: Entity<MessageHost>,
    dialog: Option<DialogWindowHandle>,
}

/// Opens the Manage library dialog over `window`, which must render a [`hikari_shell::DialogHost`].
pub fn open_library_dialog(window: &mut Window, cx: &mut App) {
    let effects = NodeEffects::of(window, cx);
    let view = cx.new(|cx| NodeLibraryDialog::new(effects, cx));
    let mut spec = DialogWindowSpec::new(
        "nodeLibrary",
        tr(cx, "node-effects-manage-library-af352ef4"),
    );
    spec.modality = Modality::Window;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    let closing = view.downgrade();
    spec.on_enter = Some(Rc::new(move |_, cx| {
        closing.update(cx, |this, cx| this.close(cx)).ok();
    }));
    let dialog = open_dialog_window(window, cx, view.clone(), spec);
    view.update(cx, |this, _| this.dialog = dialog);
}

pub(crate) fn message_host(cx: &mut App) -> Entity<MessageHost> {
    let i18n = cx
        .try_global::<I18nHandle>()
        .map(|handle| handle.0.clone())
        .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
    cx.new(|cx| MessageHost::new(i18n, cx))
}

impl NodeLibraryDialog {
    fn new(effects: Entity<NodeEffects>, cx: &mut Context<Self>) -> Self {
        cx.observe(&effects, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            effects,
            focus: cx.focus_handle(),
            current: None,
            scroll: ScrollHandle::new(),
            show_current: false,
            renaming: None,
            fields: FieldInputs::default(),
            refusal: String::new(),
            messages: message_host(cx),
            dialog: None,
        };
        this.current = (!this.rows(cx).is_empty()).then_some(0);
        this
    }

    fn close(&self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog.clone() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        self.effects
            .read(cx)
            .controller()
            .library()
            .into_iter()
            .flat_map(|t| {
                let tier = t.tier.clone();
                t.graphs.into_iter().map(move |name| Row {
                    tier: tier.clone(),
                    name,
                })
            })
            .collect()
    }

    fn current_row(&self, cx: &App) -> Option<Row> {
        self.rows(cx).get(self.current?).cloned()
    }

    fn select(&mut self, tier: &str, name: &str, cx: &App) {
        self.current = self
            .rows(cx)
            .iter()
            .position(|r| r.tier == tier && r.name == name);
    }

    fn set_current(&mut self, i: Option<usize>) {
        if i != self.current {
            self.renaming = None;
            self.refusal.clear();
            self.show_current = true;
        }
        self.current = i;
    }

    fn problem(&self, cx: &App) -> String {
        match (&self.renaming, self.current_row(cx)) {
            (Some(input), Some(row)) => self
                .effects
                .read(cx)
                .controller()
                .library_name_problem(&row.tier, &row.name, input.trim())
                .map(|p| tr(cx, p.message_id()))
                .unwrap_or_default(),
            _ => self.refusal.clone(),
        }
    }

    fn start_rename(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.current_row(cx) {
            self.refusal.clear();
            self.renaming = Some(row.name);
            cx.notify();
        }
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        let (Some(row), Some(input)) = (self.current_row(cx), self.renaming.clone()) else {
            return;
        };
        if !self.problem(cx).is_empty() {
            return;
        }
        let name = input.trim().to_owned();
        self.renaming = None;
        if name != row.name
            && self
                .effects
                .read(cx)
                .controller()
                .rename_in_library(&row.tier, &row.name, &name)
        {
            self.refresh_library(cx);
            self.select(&row.tier, &name, cx);
        }
        cx.notify();
    }

    fn refresh_library(&mut self, cx: &mut Context<Self>) {
        self.effects.update(cx, |e, cx| {
            e.request(crate::state::NodeEffectsEvent::Changed, cx)
        });
    }

    fn ask_delete(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.current_row(cx) else {
            return;
        };
        let spec = MessageBoxSpec {
            title: tr(cx, "node-effects-delete-from-the-library-83750e71"),
            text: tr_args(
                cx,
                "node-effects-delete-from-the-library-691a8b98",
                &[&row.name],
            ),
            detail: Some(tr(cx, "node-effects-files-that-use-it-keep")),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "delete",
                    tr(cx, "node-effects-delete"),
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new(
                    "cancel",
                    tr(cx, "node-effects-cancel"),
                    MessageChoiceRole::Reject,
                    true,
                ),
            ],
            ..Default::default()
        };
        let this = cx.entity().downgrade();
        self.messages.update(cx, |messages, cx| {
            messages.ask(
                spec,
                Some(Box::new(move |outcome, _, cx| {
                    if outcome.choice_id == "delete" {
                        this.update(cx, |this, cx| this.delete(&row, cx)).ok();
                    }
                })),
                cx,
            );
        });
        cx.notify();
    }

    fn delete(&mut self, row: &Row, cx: &mut Context<Self>) {
        let at = self.rows(cx).iter().position(|r| r == row).unwrap_or(0);
        self.effects
            .read(cx)
            .controller()
            .remove_from_library(&row.tier, &row.name);
        self.refresh_library(cx);
        let n = self.rows(cx).len();
        self.current = if n == 0 { None } else { Some(at.min(n - 1)) };
        cx.notify();
    }

    fn move_row(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.current_row(cx) else {
            return;
        };
        let to = if row.tier == "project" {
            "user"
        } else {
            "project"
        };
        self.refusal.clear();
        if self
            .effects
            .read(cx)
            .controller()
            .move_in_library(&row.tier, &row.name)
        {
            self.refresh_library(cx);
            self.select(to, &row.name, cx);
        } else {
            let taken = self
                .effects
                .read(cx)
                .controller()
                .library_holds(to, &row.name);
            self.refusal = if !taken {
                tr_args(cx, "node-effects-couldn-t-move", &[&row.name])
            } else if to == "project" {
                tr_args(
                    cx,
                    "node-effects-this-project-already-has-rename",
                    &[&row.name],
                )
            } else {
                tr_args(
                    cx,
                    "node-effects-yours-already-has-rename-one",
                    &[&row.name],
                )
            };
        }
        cx.notify();
    }

    fn name_event(&mut self, _: &(), event: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) && self.renaming.is_some() {
            self.renaming = self.fields.text(&(), cx);
            cx.notify();
        }
    }

    fn name_key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            FieldKey::Accept { .. } => self.rename(cx),
            FieldKey::Cancel => self.renaming = None,
            _ => return false,
        }
        true
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.renaming.is_some() {
            return;
        }
        let n = self.rows(cx).len();
        match ks.key.as_str() {
            "up" => self.set_current(
                self.current
                    .map_or(if n > 0 { Some(0) } else { None }, |i| {
                        Some(i.saturating_sub(1))
                    }),
            ),
            "down" if n > 0 => {
                self.set_current(Some(self.current.map_or(0, |i| (i + 1).min(n - 1))))
            }
            "delete" => self.ask_delete(cx),
            "f2" => self.start_rename(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl DialogContent for NodeLibraryDialog {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            hikari_shell::controls::Button::new(
                "node-library-close",
                tr(cx, "node-effects-close-6ea9454a"),
            )
            .primary()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))
            .into_any_element(),
        ]
    }
}

impl Focusable for NodeLibraryDialog {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NodeLibraryDialog {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = self.problem(cx);
        let pal = Pal::of(cx);
        let rows = self.rows(cx);
        let headed = self.effects.read(cx).controller().has_project_library();
        let mut list = div()
            .id("node-library-list")
            .role(accesskit::Role::List)
            .aria_label(tr(cx, "node-effects-saved-graphs"))
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let mut drawn = 0;
        for (i, r) in rows.iter().enumerate() {
            if headed && (i == 0 || rows[i - 1].tier != r.tier) {
                list = list.child(
                    div()
                        .px(px(12.0))
                        .pt(px(4.0))
                        .pb(px(2.0))
                        .type_role(TypeRole::NOTE_BOLD, cx)
                        .text_color(pal.muted)
                        .child(SharedString::from(tr(
                            cx,
                            if r.tier == "project" {
                                "node-effects-this-project"
                            } else {
                                "node-effects-yours"
                            },
                        ))),
                );
                drawn += 1;
            }
            let lit = self.current == Some(i);
            let editing = lit && self.renaming.is_some();
            let mut row = div()
                .id(("node-library-row", i))
                .role(accesskit::Role::ListItem)
                .aria_label(r.name.clone())
                .aria_selected(lit)
                .relative()
                .w_full()
                .flex_shrink_0()
                .h(px(32.0))
                .px(px(6.0))
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(4.0))
                .when(lit, |d| d.bg(pal.select))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.set_current(Some(i));
                        if ev.click_count >= 2 {
                            this.start_rename(cx);
                        }
                        cx.notify();
                    }),
                );
            if lit {
                row = row.child(
                    div()
                        .absolute()
                        .when(!pal.dir.is_rtl(), |d| d.left_0())
                        .when(pal.dir.is_rtl(), |d| d.right_0())
                        .top_0()
                        .w(px(3.0))
                        .h_full()
                        .bg(pal.accent),
                );
            }
            if editing {
                if let Some(name) = self.renaming.clone() {
                    let state = self.fields.opened(
                        &(),
                        FieldText {
                            text: name,
                            ..FieldText::default()
                        },
                        true,
                        Self::name_event,
                        window,
                        cx,
                    );
                    let field = TextField::new("node-library-name", &state)
                        .aria_label(tr(cx, "node-effects-name"))
                        .aria_description(problem.clone());
                    row = row.child(div().flex_1().child(with_field_keys(
                        field,
                        Self::name_key,
                        cx,
                    )));
                }
            } else {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_align_by(&r.name)
                        .child(SharedString::from(r.name.clone())),
                );
                if lit {
                    if headed {
                        row = row.child(
                            button(
                                "node-library-move",
                                tr(
                                    cx,
                                    if r.tier == "project" {
                                        "node-effects-move-to-yours"
                                    } else {
                                        "node-effects-move-to-project"
                                    },
                                ),
                                false,
                                true,
                                true,
                                &pal,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_row(cx))),
                        );
                    }
                    row = row
                        .child(
                            tool_button(
                                "node-library-rename",
                                "edit",
                                tr(cx, "node-effects-rename-194fe08b"),
                                true,
                                false,
                                &pal,
                                window,
                                cx,
                            )
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.start_rename(cx)),
                            ),
                        )
                        .child(
                            tool_button(
                                "node-library-delete",
                                "delete",
                                tr(cx, "node-effects-delete"),
                                true,
                                false,
                                &pal,
                                window,
                                cx,
                            )
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.ask_delete(cx)),
                            ),
                        );
                }
            }
            if lit && std::mem::take(&mut self.show_current) {
                self.scroll.scroll_to_item(drawn);
            }
            list = list.child(row);
            drawn += 1;
        }
        self.fields.drop_undrawn(&self.focus, window, cx);
        let mut body = div()
            .id("node-library-dialog")
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_align_for(pal.dir)
            .child(scroll_area(
                div()
                    .w(px(360.0))
                    .h(px(240.0))
                    .bg(pal.field)
                    .border_1()
                    .border_color(pal.line),
                list,
                ScrollBar::vertical("node-library-scroll-bar", &self.scroll),
            ));
        if !problem.is_empty() {
            let mut r = div()
                .w(px(360.0))
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("node-library-problem")
                        .role(accesskit::Role::Alert)
                        .aria_label(problem.clone())
                        .flex_1()
                        .min_w_0()
                        .text_color(pal.danger)
                        .child(SharedString::from(problem)),
                );
            if !self.refusal.is_empty() && self.renaming.is_none() {
                r = r.child(
                    button(
                        "node-library-refusal-rename",
                        tr(cx, "node-effects-rename-6e69cb43"),
                        false,
                        false,
                        true,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_rename(cx))),
                );
            }
            body = body.child(r);
        }
        body.child(
            div()
                .absolute()
                .child(self.messages.read(cx).box_view().clone()),
        )
    }
}
