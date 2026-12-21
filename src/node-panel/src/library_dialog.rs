use gpui::{
    App, AppContext as _, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Size, TextRun,
    TitlebarOptions, Window, WindowBounds, WindowKind, WindowOptions, div, prelude::*, px,
};

use hikari_shell::{IntMargins, IntRect, IntSize, centred_dialog_rect};
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};

use crate::state::NodeEffects;
use crate::text::{tr, tr_args};
use crate::widgets::{
    CONTROL_HEIGHT, Pal, TextInput, TextKey, button, icon, popup_frame, text_field, tool_button,
};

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
    renaming: Option<TextInput>,
    refusal: String,
    asking_delete: bool,
}

const DIALOG_HEIGHT: f32 = 336.0;
const PROBLEM_ROW_WIDTH: f32 = 360.0;

/// Opens the Manage library dialog in its own window, placed over `opener` as qt-final places dialogs.
pub fn open_library_dialog(opener: &Window, cx: &mut App) {
    let effects = NodeEffects::global(cx);
    let title = SharedString::from(tr(cx, "node-effects-manage-library-af352ef4"));
    let whole = |b: Bounds<Pixels>| {
        IntRect::new(
            f32::from(b.origin.x).round() as i32,
            f32::from(b.origin.y).round() as i32,
            f32::from(b.size.width).round() as i32,
            f32::from(b.size.height).round() as i32,
        )
    };
    let over = opener.bounds();
    let screen = opener.display(cx).map_or(over, |d| d.bounds());
    let at = centred_dialog_rect(
        whole(over),
        IntSize::new(408, DIALOG_HEIGHT as i32),
        whole(screen),
        IntMargins::default(),
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::new(px(at.x as f32), px(at.y as f32)),
            size: Size::new(px(at.width as f32), px(at.height as f32)),
        })),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: WindowKind::Floating,
        is_movable: true,
        is_resizable: false,
        ..Default::default()
    };
    hikari_theme::ui_font::open_hikari_window(cx, options, move |window, cx| {
        let view = cx.new(|cx| NodeLibraryDialog::new(effects, cx));
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    })
    .detach();
}

impl NodeLibraryDialog {
    fn new(effects: Entity<NodeEffects>, cx: &mut Context<Self>) -> Self {
        cx.observe(&effects, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            effects,
            focus: cx.focus_handle(),
            current: None,
            renaming: None,
            refusal: String::new(),
            asking_delete: false,
        };
        this.current = (!this.rows(cx).is_empty()).then_some(0);
        this
    }

    fn problem_row_height(&self, problem: &str, window: &Window, cx: &App) -> f32 {
        let ui = UiFont::current(cx);
        let shape = |text: &str, wrap: Option<Pixels>| {
            let run = TextRun {
                len: text.len(),
                font: gpui::font(ui.family.clone()),
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_text(
                    SharedString::from(text.to_owned()),
                    ui.size,
                    &[run],
                    wrap,
                    None,
                )
                .map(|lines| {
                    let rows: usize = lines.iter().map(|l| l.wrap_boundaries().len() + 1).sum();
                    let width = lines.iter().map(|l| l.width()).fold(px(0.0), Pixels::max);
                    (rows, width)
                })
                .unwrap_or((1, px(0.0)))
        };
        let mut room = PROBLEM_ROW_WIDTH;
        let mut tallest = 0.0_f32;
        if !self.refusal.is_empty() && self.renaming.is_none() {
            let (_, text) = shape(&tr(cx, "node-effects-rename-6e69cb43"), None);
            room -= f32::from(text) + 24.0 + 8.0;
            tallest = CONTROL_HEIGHT;
        }
        let (rows, _) = shape(problem, Some(px(room)));
        tallest.max(rows as f32 * f32::from(ui.line_height))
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
            self.asking_delete = false;
        }
        self.current = i;
    }

    fn problem(&self, cx: &App) -> String {
        match (&self.renaming, self.current_row(cx)) {
            (Some(input), Some(row)) => self
                .effects
                .read(cx)
                .controller()
                .library_name_problem(&row.tier, &row.name, input.trimmed())
                .unwrap_or_default(),
            _ => self.refusal.clone(),
        }
    }

    fn start_rename(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.current_row(cx) {
            self.refusal.clear();
            self.renaming = Some(TextInput::selected_all(row.name));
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
        let name = input.trimmed().to_owned();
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

    fn delete(&mut self, cx: &mut Context<Self>) {
        self.asking_delete = false;
        let Some(row) = self.current_row(cx) else {
            return;
        };
        let at = self.current.unwrap_or(0);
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
            self.refusal = if to == "project" {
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

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if let Some(input) = self.renaming.as_mut() {
            match input.handle_key_with_clipboard(ks, cx) {
                TextKey::Accept => self.rename(cx),
                TextKey::Cancel => self.renaming = None,
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.asking_delete {
            match ks.key.as_str() {
                "escape" | "enter" => self.asking_delete = false,
                _ => return,
            }
            cx.notify();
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
            "delete" => self.asking_delete = self.current.is_some(),
            "f2" => self.start_rename(cx),
            "escape" | "enter" => window.remove_window(),
            _ => return,
        }
        cx.notify();
    }
}

impl Focusable for NodeLibraryDialog {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NodeLibraryDialog {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = self.problem(cx);
        let want = px(if problem.is_empty() {
            DIALOG_HEIGHT
        } else {
            DIALOG_HEIGHT + 12.0 + self.problem_row_height(&problem, window, cx)
        });
        let now = window.viewport_size();
        if (now.height - want).abs() >= px(1.0) {
            window.resize(Size::new(now.width, want));
        }
        let pal = Pal::of(cx);
        let rows = self.rows(cx);
        let headed = self.effects.read(cx).controller().has_project_library();
        let mut list = div()
            .id("node-library-list")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll();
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
            }
            let lit = self.current == Some(i);
            let editing = lit && self.renaming.is_some();
            let mut row = div()
                .id(("node-library-row", i))
                .relative()
                .w_full()
                .flex_shrink_0()
                .h(px(32.0))
                .px(px(6.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                // MUST KILL: qt-final pins a highlighted row's 24 px buttons or field to the top padding, 2 px below centre.
                .when(lit, |d| d.pt(px(4.0)).bg(pal.select))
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
                        .left_0()
                        .top_0()
                        .w(px(3.0))
                        .h_full()
                        .bg(pal.accent),
                );
            }
            if editing {
                if let Some(input) = &self.renaming {
                    row =
                        row.child(div().flex_1().child(
                            text_field("node-library-name", input, true, "", &pal).w_full(),
                        ));
                }
            } else {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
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
                                None,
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
                                None,
                                true,
                                self.asking_delete,
                                &pal,
                                window,
                                cx,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.asking_delete = true;
                                    cx.notify();
                                },
                            )),
                        );
                }
            }
            list = list.child(row);
        }
        let mut body = div()
            .flex_shrink_0()
            .pt(px(24.0))
            .px(px(24.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w(px(360.0))
                    .h(px(240.0))
                    .bg(pal.field)
                    .border_1()
                    .border_color(pal.line)
                    .child(list),
            );
        if !problem.is_empty() {
            let mut r = div()
                .w(px(360.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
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
        if self.asking_delete
            && let Some(row) = self.current_row(cx)
        {
            body = body.child(
                popup_frame(&pal)
                    .bg(pal.panel)
                    .w(px(360.0))
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon(
                                "notice-warning",
                                16.0,
                                pal.warning,
                                pal.warning,
                                window,
                                cx,
                            ))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                SharedString::from(tr(
                                    cx,
                                    "node-effects-delete-from-the-library-83750e71",
                                )),
                            )),
                    )
                    .child(SharedString::from(tr_args(
                        cx,
                        "node-effects-delete-from-the-library-691a8b98",
                        &[&row.name],
                    )))
                    .child(div().text_color(pal.muted).child(SharedString::from(tr(
                        cx,
                        "node-effects-files-that-use-it-keep",
                    ))))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                button(
                                    "node-library-confirm-delete",
                                    tr(cx, "node-effects-delete"),
                                    false,
                                    false,
                                    true,
                                    &pal,
                                )
                                .text_color(pal.danger)
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.delete(cx)),
                                ),
                            )
                            .child(
                                button(
                                    "node-library-cancel-delete",
                                    tr(cx, "node-effects-cancel"),
                                    true,
                                    false,
                                    true,
                                    &pal,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.asking_delete = false;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        }
        div()
            .id("node-library-dialog")
            .size_full()
            .flex()
            .flex_col()
            .bg(pal.panel)
            .text_color(pal.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(body)
            .child(
                div()
                    .w_full()
                    .p(px(24.0))
                    .flex()
                    .flex_row()
                    .justify_end()
                    .child(
                        button(
                            "node-library-close",
                            tr(cx, "node-effects-close-6ea9454a"),
                            true,
                            false,
                            true,
                            &pal,
                        )
                        .on_click(
                            cx.listener(|_, _: &ClickEvent, window, _| window.remove_window()),
                        ),
                    ),
            )
    }
}
