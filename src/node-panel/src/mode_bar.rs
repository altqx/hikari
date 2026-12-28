use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Anchor, AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Pixels, Point, SharedString, Subscription, Window, WindowId,
    accesskit, anchored, deferred, div, point, prelude::*, px,
};
use gpui_component::input::{Enter as InputEnter, InputEvent, InputState};
use hikari_shell::controls::{
    Button, ComboBox, FooterRole, TextField, control_scope, footer_order, int_input,
};
use hikari_shell::{
    CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec, LocaleDirectionExt as _,
    MessageBoxSpec, MessageChoice, MessageChoiceRole, MessageHost, Modality, NoticeSeverity,
    dialog_body, open_dialog_window, program_direction,
};

use crate::controller::ProblemItem;
use crate::field_inputs::{FieldInputs, FieldText};
use crate::graph_menus::{library_entries, pick_graph_source, preset_entries};
use crate::library_dialog::message_host;
use crate::state::{COMMAND_NODE_EFFECTS, NodeEffects, NodeEffectsEvent};
use crate::text::{dispatch_global_key, tr, tr_args, tr_count};
use crate::widgets::{
    CONTROL_HEIGHT, Menu, MenuEntry, MenuItem, MenuKey, Pal, alpha, button, icon, label,
    menu_popup, on_press, popup_frame, primary_button, tab_stop, tnum, tool_button,
};

const RENAME_DIALOG_ID: &str = "nodeRenameGraph";
const RENAME_DIALOG_WIDTH: f32 = 380.0;

#[derive(Debug, Clone, PartialEq)]
enum Popover {
    Problems,
    Export(Vec<ProblemItem>),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum BarField {
    Seed,
}

struct RenameGraphDialogView {
    effects: Entity<NodeEffects>,
    opener_window: WindowId,
    fields_window: Option<WindowId>,
    draft: String,
    input: Option<Entity<InputState>>,
    _input_sub: Option<Subscription>,
    committed: bool,
    dialog: Option<DialogWindowHandle>,
}

impl RenameGraphDialogView {
    fn current_value(&self, cx: &App) -> String {
        self.input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_else(|| self.draft.clone())
    }

    fn problem(&self, cx: &App) -> String {
        let value = self.current_value(cx);
        let c = self.effects.read(cx).controller();
        if value == c.name() {
            String::new()
        } else {
            c.graph_name_problem(&value)
                .map(|p| tr(cx, p.message_id()))
                .unwrap_or_default()
        }
    }

    fn ensure_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let here = window.window_handle().window_id();
        if self.fields_window == Some(here)
            && let Some(input) = &self.input
        {
            return input.clone();
        }
        let value = self.current_value(cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |i, cx| i.set_value(value, window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => {
                if let Some(input) = &this.input {
                    this.draft = input.read(cx).value().to_string();
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.commit(cx),
            _ => {}
        });
        self.fields_window = Some(here);
        self.input = Some(input.clone());
        self._input_sub = Some(sub);
        if here != self.opener_window {
            let focus_input = input.clone();
            window.defer(cx, move |window, cx| {
                focus_input.update(cx, |i, cx| {
                    i.select_all(window, cx);
                    i.focus(window, cx);
                });
            });
        }
        input
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        if !self.problem(cx).is_empty() {
            return;
        }
        self.committed = true;
        let text = self.current_value(cx);
        let current = self.effects.read(cx).controller().name();
        if text != current {
            self.effects.update(cx, |e, cx| {
                e.edit(cx, |c, s| c.rename_graph(&text, s));
            });
        }
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.accept(cx));
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }
}

impl Render for RenameGraphDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = Pal::of(cx);
        let input = self.ensure_input(window, cx);
        let problem = self.problem(cx);
        let error = !problem.is_empty();
        let line = if error {
            problem
        } else {
            tr(cx, "node-effects-graph-name")
        };
        let field = TextField::new("node-rename-field", &input)
            .error(error)
            .height(28.0)
            .aria_label(tr(cx, "node-effects-graph-name"));
        let body = div()
            .id("node-rename-graph")
            .on_action(|_: &InputEnter, _, _| {})
            .text_align_for(pal.dir)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(field)
            .child(
                div()
                    .flex()
                    .flex_row_for(pal.dir)
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(if error { pal.danger } else { pal.muted })
                    .child(if error {
                        icon("notice-error", 16.0, pal.danger, pal.danger, window, cx)
                    } else {
                        div().into_any_element()
                    })
                    .child(div().flex_1().min_w_0().child(SharedString::from(line))),
            );
        dialog_body(RENAME_DIALOG_WIDTH, body)
    }
}

impl DialogContent for RenameGraphDialogView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let invalid = !self.problem(cx).is_empty();
        let buttons = [
            Button::new("node-rename-cancel", tr(cx, "node-effects-cancel"))
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                .into_any_element(),
            Button::new(
                "node-rename-confirm",
                tr(cx, "node-effects-rename-6e69cb43"),
            )
            .primary()
            .disabled(invalid)
            .on_click(cx.listener(|this, _, _, cx| this.commit(cx)))
            .into_any_element(),
        ];
        let mut slots: Vec<Option<AnyElement>> = buttons.into_iter().map(Some).collect();
        footer_order(&[FooterRole::Reject, FooterRole::Accept])
            .into_iter()
            .filter_map(|i| slots[i].take())
            .collect()
    }
}

/// The bar over the dock area in Node effects mode: graph, style, seed, sources, problems and
/// Apply (`NodeModeBar.qml`). The window places it full width above the docks while
/// [`NodeEffects::mode_on`] holds.
pub struct NodeModeBarView {
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    fields: FieldInputs<BarField>,
    menu: Option<Menu>,
    popover: Option<Popover>,
    rename_dialog: Option<(Entity<RenameGraphDialogView>, DialogWindowHandle)>,
    keyboard_before: Option<FocusHandle>,
    messages: Entity<MessageHost>,
    anchors: std::collections::HashMap<&'static str, Point<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

fn save_graph(effects: &Entity<NodeEffects>, tier: &str, cx: &mut App) {
    effects.update(cx, |e, cx| {
        e.edit(cx, |c, s| c.save_to_library(tier, s));
    });
}

impl NodeModeBarView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let effects = NodeEffects::of(window, cx);
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.observe(&effects, |_, _, cx| cx.notify()),
            cx.on_release(|this: &mut Self, cx| {
                if let Some((_, dialog)) = this.rename_dialog.take() {
                    dialog.reject(cx);
                }
            }),
        ];
        Self {
            effects,
            focus,
            fields: FieldInputs::default(),
            menu: None,
            popover: None,
            rename_dialog: None,
            keyboard_before: None,
            messages: message_host(cx),
            anchors: std::collections::HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    fn editable(&self, cx: &App) -> bool {
        let c = self.effects.read(cx).controller();
        c.editable() && !c.newer_format()
    }

    fn field_event(
        &mut self,
        field: &BarField,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (field, event) {
            (BarField::Seed, InputEvent::Change) => self.fields.mark_retyped(field),
            (BarField::Seed, InputEvent::PressEnter { .. } | InputEvent::Blur) => {
                self.finish_seed(cx);
            }
            _ => return,
        }
        cx.notify();
    }

    fn finish_seed(&mut self, cx: &mut Context<Self>) {
        let typed = self.fields.take_retyped(&BarField::Seed, cx);
        if let Some(n) = typed.and_then(|text| text.trim().parse::<i64>().ok())
            && n != self.effects.read(cx).controller().seed()
        {
            self.effects.update(cx, |e, cx| {
                e.with_document(cx, |c, s| c.set_seed(n, s));
            });
        }
        self.effects.update(cx, |e, cx| e.commit(cx));
    }

    fn karaoke_lines(&self, n: usize, cx: &App) -> String {
        if self.effects.read(cx).controller().typesetting() {
            if n == 1 {
                tr(cx, "node-effects-1-selected-line")
            } else {
                tr_count(cx, "node-effects-selected-lines", n, &[])
            }
        } else if n == 1 {
            tr(cx, "node-effects-1-karaoke-line")
        } else {
            tr_count(cx, "node-effects-karaoke-lines", n, &[])
        }
    }

    fn graph_menu_entries(&self, cx: &App) -> Vec<MenuEntry> {
        let c = self.effects.read(cx).controller();
        let editable = self.editable(cx);
        let has_graph = c.has_graph();
        let library = library_entries(c, false, cx);
        let library_empty =
            c.library().iter().all(|t| t.graphs.is_empty()) && c.plugin_library().is_empty();
        let mut out = vec![
            MenuItem::new("new", tr(cx, "node-effects-new-graph"))
                .icon("add")
                .enabled(c.editable())
                .entry(),
            MenuEntry::Submenu {
                icon: Some("node-editor"),
                text: tr(cx, "node-effects-from-a-preset"),
                enabled: c.editable(),
                entries: preset_entries(cx),
            },
            MenuEntry::Submenu {
                icon: Some("node-library"),
                text: tr(cx, "node-effects-from-the-library"),
                enabled: c.editable() && !library_empty,
                entries: library,
            },
            MenuEntry::Separator,
            MenuItem::new("rename", tr(cx, "node-effects-rename-194fe08b"))
                .icon("edit")
                .enabled(c.current().is_some() && editable)
                .entry(),
            MenuItem::new("duplicate", tr(cx, "node-effects-duplicate"))
                .icon("duplicate")
                .enabled(has_graph && c.editable())
                .entry(),
        ];
        if !c.has_project_library() {
            out.push(
                MenuItem::new("save:user", tr(cx, "node-effects-save-to-the-library"))
                    .icon("save-as")
                    .enabled(has_graph)
                    .help(tr(cx, "node-effects-keeps-a-copy-of-this"))
                    .entry(),
            );
        }
        out.extend([
            MenuEntry::Submenu {
                icon: Some("save-as"),
                text: tr(cx, "node-effects-save-to-the-library"),
                enabled: has_graph && c.has_project_library(),
                entries: vec![
                    MenuItem::new("save:project", tr(cx, "node-effects-this-project"))
                        .icon("save-as")
                        .help(tr(cx, "node-effects-keeps-a-copy-in-the"))
                        .entry(),
                    MenuItem::new("save:user", tr(cx, "node-effects-yours"))
                        .icon("save-as")
                        .help(tr(cx, "node-effects-keeps-a-copy-of-this"))
                        .entry(),
                ],
            },
            MenuEntry::Submenu {
                icon: Some("export"),
                text: tr(cx, "node-effects-export-as-template-lines"),
                enabled: has_graph && c.editable() && !c.applies_itself(),
                entries: vec![
                    MenuItem::new("export:karaok", tr(cx, "node-effects-karaok-templates"))
                        .icon("export")
                        .help(tr(cx, "node-effects-uses-karaok-template-syntax-runs"))
                        .entry(),
                    MenuItem::new(
                        "export:stock",
                        tr(cx, "node-effects-aegisub-3-2-2-templates"),
                    )
                    .icon("export")
                    .help(tr(cx, "node-effects-adds-template-lines-after-the"))
                    .entry(),
                ],
            },
            MenuEntry::Separator,
            MenuItem::new("delete", tr(cx, "node-effects-delete-graph"))
                .icon("delete")
                .enabled(c.current().is_some() && c.editable())
                .help(tr(
                    cx,
                    if c.applies_itself() {
                        "node-effects-removes-the-graph-and-its-lines"
                    } else {
                        "node-effects-removes-the-graph-line-and"
                    },
                ))
                .entry(),
        ]);
        out
    }

    fn apply_menu_entries(&self, cx: &App) -> Vec<MenuEntry> {
        let c = self.effects.read(cx).controller();
        let mut out = Vec::new();
        if !c.typesetting() {
            out.push(
                MenuItem::new(
                    "apply:every",
                    tr(cx, "node-effects-apply-to-every-karaoke-line"),
                )
                .icon("karaoke")
                .help(tr(cx, "node-effects-runs-on-every-karaoke-line"))
                .entry(),
            );
        }
        out.push(
            MenuItem::new(
                "apply:selected",
                tr(cx, "node-effects-apply-to-the-selected-lines"),
            )
            .icon("select-lines")
            .enabled(c.can_apply_selected())
            .help(tr(
                cx,
                if c.can_apply_selected() {
                    "node-effects-only-the-lines-selected-in"
                } else if c.typesetting() {
                    "node-effects-select-lines-in-source-lines"
                } else {
                    "node-effects-select-karaoke-lines-in-source"
                },
            ))
            .entry(),
        );
        let has_video = self
            .effects
            .read(cx)
            .media(cx)
            .is_some_and(|media| media.read(cx).timeline().video_path().is_some());
        out.push(
            MenuItem::new(
                "apply:playhead",
                tr(cx, "node-effects-apply-to-the-line-at"),
            )
            .icon("play-line")
            .enabled(has_video)
            .entry(),
        );
        out
    }

    fn pick(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let effects = self.effects.clone();
        match id {
            "new" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.new_graph(s));
                    e.request(NodeEffectsEvent::FocusGraph, cx);
                });
            }
            "rename" => {
                self.open_rename_dialog(window, cx);
            }
            "duplicate" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.duplicate_graph(s));
                });
            }
            "delete" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.delete_graph(s));
                });
            }
            "apply:every" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.apply_to_every(s));
                });
            }
            "apply:selected" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.apply(true, s));
                });
            }
            "apply:playhead" => {
                let ms = effects
                    .read(cx)
                    .media(cx)
                    .map_or(-1, |media| media.read(cx).position_ms(Instant::now()));
                if ms >= 0 {
                    effects.update(cx, |e, cx| {
                        e.edit(cx, |c, s| c.apply_at(ms, s));
                    });
                }
            }
            _ => {
                if let Some(tier) = id.strip_prefix("save:") {
                    self.save_to_library(tier, cx);
                } else if let Some(kind) = id.strip_prefix("export:") {
                    let karaok = kind == "karaok";
                    let result = effects.update(cx, |e, cx| {
                        e.edit(cx, |c, s| c.export_as_template(karaok, s))
                    });
                    if let Some(r) = result
                        && !r.blockers.is_empty()
                    {
                        self.popover = Some(Popover::Export(r.blockers));
                    }
                } else {
                    pick_graph_source(&effects, id, cx);
                }
            }
        }
        cx.notify();
    }

    fn save_to_library(&mut self, tier: &str, cx: &mut Context<Self>) {
        let c = self.effects.read(cx).controller();
        if c.library_holds(tier, &c.name()) {
            self.ask_replace(tier, cx);
        } else {
            save_graph(&self.effects, tier, cx);
        }
    }

    fn ask_replace(&mut self, tier: &str, cx: &mut Context<Self>) {
        let name = self.effects.read(cx).controller().name();
        let question = if tier == "project" {
            "node-effects-replace-in-this-project-s"
        } else {
            "node-effects-replace-in-your-library"
        };
        let spec = MessageBoxSpec {
            title: tr(cx, "node-effects-save-to-the-library"),
            text: tr_args(cx, question, &[&name]),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "replace",
                    tr(cx, "node-effects-replace"),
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
        let effects = self.effects.clone();
        let tier = tier.to_owned();
        self.messages.update(cx, |messages, cx| {
            messages.ask(
                spec,
                Some(Box::new(move |outcome, _, cx| {
                    if outcome.choice_id == "replace" {
                        save_graph(&effects, &tier, cx);
                    }
                })),
                cx,
            );
        });
    }

    pub fn open_rename_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, handle)) = &self.rename_dialog
            && handle.is_open(cx)
        {
            handle.raise(cx);
            return;
        }
        self.rename_dialog = None;
        let current = self.effects.read(cx).controller().name();
        let opener_window = window.window_handle().window_id();
        let view = cx.new(|_| RenameGraphDialogView {
            effects: self.effects.clone(),
            opener_window,
            fields_window: None,
            draft: current,
            input: None,
            _input_sub: None,
            committed: false,
            dialog: None,
        });
        let mut spec = DialogWindowSpec::titled(RENAME_DIALOG_ID, "node-effects-rename-6e69cb43");
        spec.modality = Modality::Window;
        let enter_view = view.downgrade();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            let _ = enter_view.update(cx, |this, cx| this.commit(cx));
        }));
        let bar = cx.entity().downgrade();
        let clear = |view: gpui::WeakEntity<RenameGraphDialogView>| {
            let bar = bar.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = bar.update(cx, |this, cx| {
                    if this
                        .rename_dialog
                        .as_ref()
                        .is_some_and(|(v, _)| Some(v) == view.upgrade().as_ref())
                    {
                        this.rename_dialog = None;
                        cx.notify();
                    }
                });
            })
        };
        spec.on_accept = Some(clear(view.downgrade()));
        spec.on_reject = Some(clear(view.downgrade()));
        if let Some(handle) = open_dialog_window(window, cx, view.clone(), spec) {
            view.update(cx, |this, _| this.dialog = Some(handle.clone()));
            self.rename_dialog = Some((view, handle));
        }
        cx.notify();
    }

    fn open_menu(
        &mut self,
        key: &'static str,
        entries: Vec<MenuEntry>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popover = None;
        self.menu = Some(Menu::new(key, entries, at));
        self.take_keyboard(window, cx);
    }

    fn take_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keyboard_before.is_none() {
            self.keyboard_before = window.focused(cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn give_keyboard_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() || self.popover.is_some() {
            return;
        }
        if let Some(before) = self.keyboard_before.take()
            && self.focus.contains_focused(window, cx)
        {
            cx.defer_in(window, move |_, window, cx| window.focus(&before, cx));
        }
    }

    fn menu_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.menu.as_mut() else {
            return;
        };
        match m.handle_key(&ev.keystroke, program_direction(cx)) {
            MenuKey::Close => self.menu = None,
            MenuKey::Pick(id) => {
                self.menu = None;
                self.pick(&id, window, cx);
            }
            MenuKey::Handled => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.popover.is_some() && ks.key == "escape" {
            self.popover = None;
        } else if !dispatch_global_key(ks, self.fields.typing(window, cx), window, cx) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_problems(
        &self,
        problems: &[ProblemItem],
        pal: &Pal,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_error = problems.iter().any(|p| p.severity == "error");
        let apply_waits = has_error && !self.effects.read(cx).controller().applies_itself();
        let heading = if apply_waits {
            tr_count(
                cx,
                "node-effects-problem-s-apply-waits-until",
                problems.len(),
                &[],
            )
        } else {
            tr_count(cx, "node-effects-problem-s", problems.len(), &[])
        };
        let mut col = popup_frame(pal)
            .bg(pal.panel)
            .occlude()
            .w(px(420.0))
            .p(px(8.0))
            .text_align_for(pal.dir)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .ms_for(pal.dir, px(8.0))
                    .mb(px(4.0))
                    .text_color(pal.muted)
                    .child(SharedString::from(heading)),
            );
        for (i, p) in problems.iter().enumerate() {
            let (role, colour) = match p.severity.as_str() {
                "error" => ("notice-error", pal.danger),
                "info" => ("notice-info", pal.accent),
                _ => ("notice-warning", pal.warning),
            };
            let place = if p.port.is_empty() {
                p.node.clone()
            } else {
                format!("{} · {}", p.node, p.port)
            };
            let mut message = p.message.clone();
            if let Some(f) = message.get(..1) {
                message = f.to_uppercase() + &message[1..];
            }
            let node = p.view_node.clone();
            let hover = pal.hover;
            col = col.child(
                div()
                    .id(("node-problem", i))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .flex()
                    .flex_row_for(pal.dir)
                    .items_start()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(
                        div()
                            .mt(px(1.0))
                            .child(icon(role, 14.0, colour, colour, window, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .when(!place.is_empty(), |d| {
                                d.child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(SharedString::from(place)),
                                )
                            })
                            .child(
                                div()
                                    .text_color(pal.muted)
                                    .child(SharedString::from(message)),
                            ),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.popover = None;
                        this.choose_problem(&node, cx);
                    })),
            );
        }
        col.into_any_element()
    }

    fn choose_problem(&mut self, node: &str, cx: &mut Context<Self>) {
        if node.is_empty() {
            return;
        }
        let node = node.to_owned();
        self.effects.update(cx, |e, cx| {
            e.controller_mut(cx).set_selection(vec![node.clone()]);
            e.request(NodeEffectsEvent::Changed, cx);
            e.request(NodeEffectsEvent::CentreOn(node), cx);
        });
    }

    fn render_popover(
        &mut self,
        pal: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pop = self.popover.clone()?;
        let (content, at, corner): (AnyElement, Point<Pixels>, Anchor) = match &pop {
            Popover::Problems => (
                self.render_problems(
                    &self.effects.read(cx).controller().problems(),
                    pal,
                    window,
                    cx,
                ),
                self.anchors.get("problems").copied().unwrap_or_default() + point(px(0.0), px(4.0)),
                Anchor::TopRight,
            ),
            Popover::Export(blockers) => {
                let mut col = popup_frame(pal)
                    .bg(pal.panel)
                    .occlude()
                    .w(px(420.0))
                    .p(px(8.0))
                    .text_align_for(pal.dir)
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(tr(
                                cx,
                                "node-effects-these-nodes-have-no-form",
                            ))),
                    );
                for (i, b) in blockers.iter().enumerate() {
                    let node = b.view_node.clone();
                    let hover = pal.hover;
                    col = col.child(
                        div()
                            .id(("node-export-blocker", i))
                            .w_full()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .flex()
                            .flex_row_for(pal.dir)
                            .flex_wrap()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .child(SharedString::from(format!("{}:", b.node))),
                            )
                            .child(SharedString::from(b.message.clone()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.popover = None;
                                this.choose_problem(&node, cx);
                            })),
                    );
                }
                (
                    col.into_any_element(),
                    self.anchors.get("graph-menu").copied().unwrap_or_default(),
                    Anchor::TopLeft,
                )
            }
        };
        let content = div()
            .child(content)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.popover = None;
                cx.notify();
            }));
        Some(
            deferred(
                anchored()
                    .position(at)
                    .anchor(corner)
                    .snap_to_window_with_margin(px(8.0))
                    .child(content),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn render_apply(
        &self,
        can_apply: bool,
        arrow_enabled: bool,
        pal: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .flex()
            .flex_row_for(pal.dir)
            .child(
                primary_button(
                    "node-apply",
                    tr(cx, "node-effects-apply"),
                    can_apply,
                    false,
                    pal,
                )
                .map(|d| {
                    if pal.dir.is_rtl() {
                        d.rounded_l(px(0.0))
                    } else {
                        d.rounded_r(px(0.0))
                    }
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.effects.update(cx, |e, cx| {
                        e.edit(cx, |c, s| c.apply(false, s));
                    });
                })),
            )
            .child(
                primary_button("node-apply-arrow", "⌄", arrow_enabled, !can_apply, pal)
                    .aria_label(tr(cx, "node-effects-apply-options"))
                    .relative()
                    .w(px(24.0))
                    .min_w(px(24.0))
                    .px(px(4.0))
                    .map(|d| {
                        if pal.dir.is_rtl() {
                            d.rounded_r(px(0.0))
                        } else {
                            d.rounded_l(px(0.0))
                        }
                    })
                    .when(arrow_enabled && can_apply, |d| {
                        d.child(
                            div()
                                .absolute()
                                .end_for(pal.dir.flipped(), px(0.0))
                                .top(px(5.0))
                                .bottom(px(5.0))
                                .w(px(1.0))
                                .bg(if pal.high_contrast {
                                    pal.on_accent
                                } else {
                                    alpha(pal.on_accent, 0.4)
                                }),
                        )
                    })
                    .when(arrow_enabled, |d| {
                        on_press(
                            d,
                            cx.listener(|this, _: &(), window, cx| {
                                let entries = this.apply_menu_entries(cx);
                                let at = this.anchors.get("apply").copied().unwrap_or_default();
                                this.popover = None;
                                this.menu = Some(
                                    Menu::new("apply-menu", entries, at)
                                        .hung_from(gpui::Anchor::TopRight),
                                );
                                this.take_keyboard(window, cx);
                            }),
                        )
                    }),
            )
            .child(self.anchor_probe("apply", Anchor::BottomRight, cx))
            .into_any_element()
    }

    fn anchor_probe(
        &self,
        key: &'static str,
        corner: Anchor,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        gpui::canvas(
            move |b, _, cx| {
                let at = b.corner(corner);
                let _ = view.update(cx, |this, _| {
                    this.anchors.insert(key, at);
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl NodeEffects {
    /// The current file's styles, as the mode bar's Style box lists them.
    pub fn controller_styles(&self, cx: &App) -> Vec<String> {
        self.document(cx)
            .map(|d| self.controller().styles(d))
            .unwrap_or_default()
    }
}

impl EventEmitter<()> for NodeModeBarView {}

impl Focusable for NodeModeBarView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NodeModeBarView {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.give_keyboard_back(window, cx);
        let pal = Pal::of(cx);
        let editable = self.editable(cx);
        let e = self.effects.read(cx);
        let c = e.controller();
        let has_graph = c.has_graph();
        let graphs = c.graphs();
        let name = c.name();
        let typesetting = c.typesetting();
        let styles = e.controller_styles(cx);
        let all_styles = c.all_styles();
        let style = c.style();
        let chosen = c.chosen_count();
        let applying = c.applying().is_some();
        let can_apply = c.can_apply();
        let applies_itself = c.applies_itself();
        let problems = c.problems();
        let newer = c.newer_format();
        let export_notice = c.export_notice();
        let last = c.last_apply().cloned();
        let current = c.current();
        let available = e.has_document();

        let mut row = div()
            .w_full()
            .h(px(36.0))
            .px(px(8.0))
            .flex()
            .flex_row_for(pal.dir)
            .items_center()
            .gap(px(6.0))
            .child(icon("node-editor", 16.0, pal.text, pal.accent, window, cx))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .whitespace_nowrap()
                    .child(SharedString::from(tr(cx, "node-effects-node-effects"))),
            );
        if graphs.is_empty() {
            row = row.child(label(tr(cx, "node-effects-no-graph"), pal.muted));
        } else {
            let names = graphs.iter().map(|g| g.name.clone().into()).collect();
            let lines: Vec<_> = graphs.iter().map(|g| g.line).collect();
            let at = graphs.iter().position(|g| Some(g.line) == current);
            let pick = cx.listener(move |this, i: &usize, _, cx| {
                let Some(&line) = lines.get(*i) else {
                    return;
                };
                this.effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.set_current(line, s));
                });
            });
            row = row.child(
                div().w(px(180.0)).flex_shrink_0().child(
                    ComboBox::new("node-graph-box", names, at)
                        .display_text(name.clone())
                        .aria_label(tr(cx, "node-effects-graph-8163805a"))
                        .on_select(move |i, window, cx| pick(&i, window, cx)),
                ),
            );
        }
        let graph_menu_open = self.menu.as_ref().is_some_and(|m| m.key == "graph-menu");
        row = row.child(
            div()
                .relative()
                .flex()
                .child(on_press(
                    tool_button(
                        "node-graph-menu",
                        "panel-menu",
                        tr(cx, "node-effects-more-options"),
                        available,
                        graph_menu_open,
                        &pal,
                        window,
                        cx,
                    ),
                    cx.listener(|this, _: &(), window, cx| {
                        if !this.effects.read(cx).has_document() {
                            return;
                        }
                        let entries = this.graph_menu_entries(cx);
                        let at = this.anchors.get("graph-menu").copied().unwrap_or_default();
                        this.open_menu("graph-menu", entries, at, window, cx);
                    }),
                ))
                .child(self.anchor_probe("graph-menu", Anchor::BottomLeft, cx)),
        );
        if has_graph {
            row = row.child(div().w(px(1.0)).h(px(20.0)).bg(pal.line));
            if !typesetting {
                let shown = if all_styles {
                    tr(cx, "node-effects-all-styles-47cacef4")
                } else {
                    style.clone()
                };
                let mut items = vec![tr(cx, "node-effects-all-styles-47cacef4").into()];
                items.extend(styles.iter().cloned().map(SharedString::from));
                let at = if all_styles {
                    Some(0)
                } else {
                    styles.iter().position(|s| *s == style).map(|i| i + 1)
                };
                let styles = styles.clone();
                let pick = cx.listener(move |this, i: &usize, _, cx| {
                    let style = i.checked_sub(1).and_then(|i| styles.get(i));
                    this.effects.update(cx, |e, cx| {
                        e.edit(cx, |c, s| {
                            c.set_all_styles(style.is_none(), s);
                            if let Some(style) = style {
                                c.set_style(style, s);
                            }
                        });
                    });
                });
                row = row
                    .child(label(tr(cx, "node-effects-style"), pal.text))
                    .child(
                        div().w(px(130.0)).flex_shrink_0().child(
                            ComboBox::new("node-style-box", items, at)
                                .display_text(shown)
                                .aria_label(tr(cx, "node-effects-style"))
                                .disabled(!editable)
                                .on_select(move |i, window, cx| pick(&i, window, cx)),
                        ),
                    );
            }
            let seed = self.fields.line(
                &BarField::Seed,
                FieldText {
                    text: self.effects.read(cx).controller().seed().to_string(),
                    ..FieldText::default()
                },
                Self::field_event,
                window,
                cx,
            );
            row = row
                .child(label(tr(cx, "node-effects-seed"), pal.text))
                .child(
                    div().w(px(80.0)).flex_shrink_0().child(
                        TextField::new("node-seed", &seed)
                            .aria_label(tr(cx, "node-effects-seed"))
                            .filter(|text| int_input(text, 0, i64::from(i32::MAX)))
                            .disabled(!editable),
                    ),
                )
                .child(
                    tool_button(
                        "node-new-graph-seed",
                        "refresh",
                        tr(cx, "node-effects-new-seed"),
                        editable,
                        false,
                        &pal,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.with_document(cx, |c, s| c.new_seed(s));
                            e.commit(cx);
                        });
                    })),
                )
                .child(
                    button(
                        "node-sources",
                        tr_count(cx, "node-effects-sources-chosen-line-s", chosen, &[]),
                        false,
                        true,
                        true,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.request(NodeEffectsEvent::SourcesRequested, cx)
                        });
                    })),
                );
        }
        row = row.child(div().flex_1());
        if let Some(a) = &last {
            let text = if a.changed_meanwhile {
                tr(cx, "node-effects-the-file-changed-while-applying")
            } else if a.failed {
                tr(cx, "node-effects-apply-stopped-with-a-problem")
            } else {
                let ms = if a.ms < 10.0 {
                    format!("{:.1}", a.ms)
                } else {
                    format!("{}", a.ms.round())
                };
                tr_count(
                    cx,
                    "node-effects-applied-lines-from-in",
                    a.lines,
                    &[
                        &self.karaoke_lines(a.sources, cx),
                        &tr_args(cx, "node-effects-ms-128e54c8", &[&ms]),
                    ],
                )
            };
            row = row.child(
                div()
                    .max_w(px(320.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(if a.failed { pal.danger } else { pal.muted })
                    .child(SharedString::from(text)),
            );
            if a.changed_meanwhile {
                row = row.child(
                    button(
                        "node-apply-again",
                        tr(cx, "node-effects-apply-again"),
                        false,
                        true,
                        !applying,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.edit(cx, |c, s| c.apply_again(s));
                        });
                    })),
                );
            }
        }
        if has_graph {
            let count = problems.len();
            let has_error = problems.iter().any(|p| p.severity == "error");
            let has_warning = problems
                .iter()
                .any(|p| p.severity == "warning" || p.severity.is_empty());
            let colour = if has_error {
                pal.danger
            } else if has_warning {
                pal.warning
            } else {
                pal.accent
            };
            let role = if has_error {
                "notice-error"
            } else if has_warning {
                "notice-warning"
            } else {
                "notice-info"
            };
            let text = match count {
                0 => tr(cx, "node-effects-no-problems"),
                1 => tr(cx, "node-effects-1-problem"),
                n => tr_count(cx, "node-effects-problems-0b2e6b50", n, &[]),
            };
            let down = self.popover == Some(Popover::Problems);
            let hover = pal.hover;
            let mut pill = div()
                .id("node-problems")
                .role(accesskit::Role::Button)
                .aria_label(text.clone())
                .relative()
                .h(px(CONTROL_HEIGHT))
                .px(px(10.0))
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(5.0))
                .rounded(px(CONTROL_HEIGHT / 2.0))
                .bg(if down { pal.pressed } else { pal.raised })
                .border_1()
                .border_color(if count > 0 {
                    colour
                } else {
                    alpha(colour, 0.0)
                })
                .when(count > 0, |d| {
                    d.child(icon(role, 14.0, colour, colour, window, cx))
                })
                .child(label(text, if count > 0 { colour } else { pal.text }).font_features(tnum()))
                .child(self.anchor_probe("problems", Anchor::BottomRight, cx));
            if count > 0 {
                pill = on_press(
                    tab_stop(pill, &pal)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover)),
                    cx.listener(|this, _: &(), window, cx| {
                        this.menu = None;
                        this.popover = if this.popover == Some(Popover::Problems) {
                            None
                        } else {
                            Some(Popover::Problems)
                        };
                        this.take_keyboard(window, cx);
                    }),
                );
            }
            row = row.child(pill);
        }
        if !applies_itself {
            let arrow_enabled = has_graph && editable && !applying;
            row = row.child(self.render_apply(can_apply, arrow_enabled, &pal, cx));
        } else if has_graph {
            let text = tr(cx, "node-effects-applied-as-you-edit");
            row = row.child(label(text, pal.muted));
        }
        row = row.child(
            tool_button(
                "node-leave",
                "exit",
                tr(cx, "node-effects-leave-node-effects"),
                true,
                false,
                &pal,
                window,
                cx,
            )
            .on_click(|_: &ClickEvent, window, cx| {
                let _ = CommandRegistry::dispatch_global(
                    COMMAND_NODE_EFFECTS,
                    &serde_json::Value::Null,
                    Some(window),
                    cx,
                );
            }),
        );

        let mut col = control_scope(div())
            .id("node-mode-bar")
            .w_full()
            .flex()
            .flex_col()
            .bg(pal.panel)
            .text_color(pal.text)
            .text_align_for(pal.dir)
            .track_focus(&self.focus)
            .child(self.anchor_probe("bar", Anchor::TopLeft, cx))
            .capture_key_down(cx.listener(Self::menu_key))
            .on_key_down(cx.listener(Self::key_down))
            .child(row)
            .child(div().w_full().h(px(1.0)).bg(pal.line));
        let notice = |text: String, dismiss: bool, this: &Self, cx: &mut Context<Self>| {
            let mut r = div()
                .w_full()
                .p(px(8.0))
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(8.0))
                .child(icon(
                    "notice-info",
                    16.0,
                    pal.accent,
                    pal.accent,
                    window,
                    cx,
                ))
                .child(div().flex_1().child(SharedString::from(text)));
            if dismiss {
                r = r.child(
                    button(
                        "node-export-notice-dismiss",
                        tr(cx, "node-effects-dismiss"),
                        false,
                        true,
                        true,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.controller_mut(cx).dismiss_export_notice();
                            e.request(NodeEffectsEvent::Changed, cx);
                        });
                    })),
                );
            }
            let _ = this;
            r
        };
        let mut shown_notice = false;
        if newer {
            col = col.child(notice(
                tr(cx, "node-effects-this-graph-was-saved-by"),
                false,
                self,
                cx,
            ));
            shown_notice = true;
        } else if let Some(lines) = export_notice {
            col = col.child(notice(
                tr_count(cx, "node-effects-exported-template-line-s-text", lines, &[]),
                true,
                self,
                cx,
            ));
            shown_notice = true;
        }
        if shown_notice {
            col = col.child(div().w_full().h(px(1.0)).bg(pal.line));
        }
        if let Some(m) = &self.menu {
            col = col.child(menu_popup(
                m,
                &pal,
                window,
                cx,
                |v: &mut Self| &mut v.menu,
                |this, id, window, cx| this.pick(id, window, cx),
            ));
        }
        if let Some(p) = self.render_popover(&pal, window, cx) {
            col = col.child(p);
        }
        self.fields.drop_undrawn(&self.focus, window, cx);
        col
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use hikari_i18n::I18n;
    use hikari_settings::WindowId as SettingsWindowId;
    use hikari_shell::{
        DialogHost, I18nEntity, I18nHandle, WorkspaceEntity, WorkspaceHandle,
        ensure_theme_initialized, register_shell_window,
    };

    use super::*;

    #[gpui::test]
    fn rename_graph_dialog_opens_native_window_validates_and_commits_once(cx: &mut TestAppContext) {
        struct Host {
            bar: Entity<NodeModeBarView>,
            dialogs: Entity<DialogHost>,
        }
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(self.bar.clone())
                    .child(self.dialogs.clone())
            }
        }

        let workspace = cx.new(|_| WorkspaceEntity::new());
        let i18n = cx.update(|cx| {
            gpui_component::init(cx);
            ensure_theme_initialized(cx);
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let entity = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(entity.clone()));
            entity
        });
        workspace.update(cx, |w, cx| w.create_new_in(SettingsWindowId(0), cx));
        let (root, vcx) = cx.add_window_view(|window, cx| {
            register_shell_window(window, cx);
            Host {
                bar: cx.new(|cx| NodeModeBarView::new(window, cx)),
                dialogs: cx.new(|_| DialogHost::new(i18n.clone())),
            }
        });
        let (bar, dialogs) = vcx.read(|cx| {
            let r = root.read(cx);
            (r.bar.clone(), r.dialogs.clone())
        });
        let effects = vcx.read(|cx| bar.read(cx).effects.clone());
        let settle = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        settle(vcx);

        effects.update(vcx, |e, cx| {
            e.set_mode(true, cx);
            assert_eq!(e.edit(cx, |c, s| c.new_graph(s)), Some(true));
        });
        let initial_name = vcx.read(|cx| effects.read(cx).controller().name());

        vcx.update(|window, cx| {
            bar.update(cx, |b, cx| {
                b.open_rename_dialog(window, cx);
                b.open_rename_dialog(window, cx);
            });
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some(RENAME_DIALOG_ID.to_owned())
        );

        let first_win = vcx.read(|cx| dialogs.read(cx).dialog_windows()[0]);
        let mut in_first = VisualTestContext::from_window(first_win, vcx);
        in_first.run_until_parked();
        in_first.simulate_keystrokes("escape");
        in_first.run_until_parked();
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);
        assert!(vcx.read(|cx| bar.read(cx).rename_dialog.is_none()));
        assert_eq!(
            vcx.read(|cx| effects.read(cx).controller().name()),
            initial_name
        );

        vcx.update(|window, cx| {
            bar.update(cx, |b, cx| b.open_rename_dialog(window, cx));
        });
        settle(vcx);
        let dialog_view = vcx.read(|cx| {
            bar.read(cx)
                .rename_dialog
                .as_ref()
                .expect("rename dialog open")
                .0
                .clone()
        });
        let dialog_win = vcx.read(|cx| dialogs.read(cx).dialog_windows()[0]);
        let mut in_dialog = VisualTestContext::from_window(dialog_win, vcx);
        in_dialog.run_until_parked();
        in_dialog.update(|window, cx| window.draw(cx).clear(cx));
        in_dialog.run_until_parked();

        in_dialog.update(|window, cx| {
            dialog_view.update(cx, |d, cx| {
                if let Some(input) = &d.input {
                    input.update(cx, |i, cx| i.set_value(String::new(), window, cx));
                }
                d.draft.clear();
                assert!(!d.problem(cx).is_empty());
                d.commit(cx);
            });
        });
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).depth()),
            1,
            "invalid empty graph name must keep dialog open"
        );

        in_dialog.update(|window, cx| {
            dialog_view.update(cx, |d, cx| {
                d.draft = "Opening Glow".to_owned();
                if let Some(input) = &d.input {
                    input.update(cx, |i, cx| {
                        i.set_value("Opening Glow".to_owned(), window, cx);
                        i.focus(window, cx);
                    });
                }
            });
        });
        in_dialog.update(|window, cx| window.draw(cx).clear(cx));
        in_dialog.run_until_parked();
        in_dialog.simulate_keystrokes("enter");
        in_dialog.run_until_parked();
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);
        assert!(vcx.read(|cx| bar.read(cx).rename_dialog.is_none()));
        assert_eq!(
            vcx.read(|cx| effects.read(cx).controller().name()),
            "Opening Glow"
        );
    }
}
