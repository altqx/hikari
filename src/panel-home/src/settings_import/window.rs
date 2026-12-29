use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::accesskit::{Role, Toggled};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_settings_import::{ImportStatus, SharedMacroProblemFn};
use hikari_shell::controls::{Button, FooterRole, footer_order};
use hikari_shell::widgets::icon;
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, FileDialogOutcome, FileDialogRole,
    FileDialogService, I18nHandle, LastDirMemory, LocaleDirectionExt as _, MessageBoxSpec,
    MessageChoice, MessageChoiceRole, MessageHost, Modality, NoticeSeverity, OpenFolderRequest,
    SettingsHandle, active_theme, colour_to_rgba, dialog_body, dialog_text_size,
    open_dialog_window,
};

use super::{ImportReview, importer, interpretation_row, problem_row, status_text, tr, tr_args};
use crate::home_view::direction;

const BODY_WIDTH: f32 = 770.0;
const PAGE_HEIGHT: f32 = 420.0;
const ROOT_HEIGHT: f32 = 52.0;
const ROOTS_SHOWN: usize = 4;
const FOLDER_ROLE: FileDialogRole = FileDialogRole::Custom("settingsImport");
const CHOOSE_FOLDER_TITLE: &str = "settings-import-choose-a-hikarisub-0-0";

/// Opens qt-final's `SettingsImportDialog` over `window`; `roll_back` starts with the question
/// whether to undo the last import.
pub fn open_settings_import(
    user_folder: &Path,
    renderers: &[String],
    macro_problem: SharedMacroProblemFn,
    roll_back: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let importer = importer(user_folder, renderers, macro_problem, cx);
    let view = cx.new(|cx| {
        let review = cx.new(|cx| ImportReview::new(importer, cx));
        SettingsImportWindow::new(review, cx)
    });
    let entered = view.downgrade();
    let mut spec =
        DialogWindowSpec::new("settingsImport", tr("settings-import-import-settings", cx));
    spec.modality = Modality::Window;
    spec.resizable = true;
    spec.default_button = Some(view.read(cx).primary_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        entered.update(cx, |this, cx| this.go_on(cx)).ok();
    }));
    let Some(dialog) = open_dialog_window(window, cx, view.clone(), spec) else {
        eprintln!("import settings: the window has no dialog host");
        return;
    };
    view.update(cx, |this, cx| {
        this.dialog = Some(dialog);
        if roll_back {
            this.ask_roll_back(cx);
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Source,
    Review,
    Result,
}

impl Step {
    const ALL: [Self; 3] = [Self::Source, Self::Review, Self::Result];

    fn title(self) -> &'static str {
        match self {
            Self::Source => "settings-import-source",
            Self::Review => "settings-import-review",
            Self::Result => "settings-import-import",
        }
    }
}

struct SettingsImportWindow {
    review: Entity<ImportReview>,
    step: Step,
    root: Option<usize>,
    problem: ImportStatus,
    kept_edits: Vec<String>,
    imported: usize,
    rolled_back: bool,
    primary_focus: FocusHandle,
    roots_focus: FocusHandle,
    roots_scroll: ScrollHandle,
    messages: Entity<MessageHost>,
    dialog: Option<DialogWindowHandle>,
}

impl SettingsImportWindow {
    fn new(review: Entity<ImportReview>, cx: &mut Context<Self>) -> Self {
        cx.observe(&review, |_, _, cx| cx.notify()).detach();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let kept_edits = review.read(cx).importer().kept_edits();
        let has_roots = !review.read(cx).importer().roots().is_empty();
        let mut this = Self {
            review,
            step: Step::Source,
            root: None,
            problem: ImportStatus::Clear,
            kept_edits,
            imported: 0,
            rolled_back: false,
            primary_focus: cx.focus_handle(),
            roots_focus: cx.focus_handle().tab_stop(true),
            roots_scroll: ScrollHandle::new(),
            messages: cx.new(|cx| MessageHost::new(i18n, cx)),
            dialog: None,
        };
        if has_roots {
            this.choose_root(0, cx);
        }
        this
    }

    fn choose_root(&mut self, index: usize, cx: &mut Context<Self>) {
        let roots = self.review.read(cx).importer().roots();
        let Some(root) = roots.get(index) else {
            return;
        };
        self.root = Some(index);
        self.roots_scroll.scroll_to_item(index);
        self.problem = self
            .review
            .update(cx, |review, cx| review.choose(&root.path, cx));
        cx.notify();
    }

    fn add_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let added = self
            .review
            .update(cx, |review, _| review.add_root(&folder.to_string_lossy()));
        let importer = self.review.read(cx).importer();
        if added {
            let last = importer.roots().len() - 1;
            self.choose_root(last, cx);
        } else {
            self.problem = importer.status().clone();
            cx.notify();
        }
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let folder = start_folder(cx);
        let request = OpenFolderRequest {
            role: FOLDER_ROLE,
            prompt_ftl: CHOOSE_FOLDER_TITLE.into(),
            multiple: false,
            initial_dir: Some(folder.clone()),
        };
        let prompt = tr(CHOOSE_FOLDER_TITLE, cx).into();
        let backend = Arc::clone(cx.global::<FileDialogService>().backend());
        let this = cx.weak_entity();
        backend.open_folders(
            request,
            folder,
            prompt,
            cx,
            Box::new(move |outcome, cx| {
                if let FileDialogOutcome::Selected(paths) = outcome
                    && let Some(folder) = paths.first()
                {
                    this.update(cx, |this, cx| this.add_folder(folder, cx)).ok();
                }
            }),
        );
    }

    fn ask_roll_back(&mut self, cx: &mut Context<Self>) {
        let edits = self.review.read(cx).importer().rollback_edits();
        let detail = if edits.is_empty() {
            tr("settings-import-they-take-effect-the-next", cx)
        } else {
            tr_args(
                "settings-import-these-settings-you-changed-since",
                &[("arg1", edits.join(", "))],
                cx,
            )
        };
        let spec = MessageBoxSpec {
            title: tr("settings-import-roll-back-import", cx),
            text: tr("settings-import-go-back-to-the-settings", cx),
            detail: Some(detail),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "rollback",
                    tr("settings-import-roll-back-f0189322", cx),
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new(
                    "cancel",
                    tr("settings-import-cancel", cx),
                    MessageChoiceRole::Reject,
                    true,
                ),
            ],
            ..Default::default()
        };
        let this = cx.weak_entity();
        self.messages.update(cx, |messages, cx| {
            messages.ask(
                spec,
                Some(Box::new(move |outcome, _, cx| {
                    if outcome.choice_id == "rollback" {
                        cx.defer(move |cx| {
                            this.update(cx, |this, cx| this.roll_back(cx)).ok();
                        });
                    }
                })),
                cx,
            );
        });
        cx.notify();
    }

    fn roll_back(&mut self, cx: &mut Context<Self>) {
        if self.review.update(cx, |review, cx| review.roll_back(cx)) {
            self.rolled_back = true;
            self.problem = ImportStatus::Clear;
        } else {
            self.problem = self.review.read(cx).importer().status().clone();
        }
        cx.notify();
    }

    fn can_go_on(&self, cx: &App) -> bool {
        let importer = self.review.read(cx).importer();
        match self.step {
            Step::Source => !importer.rows().is_empty(),
            Step::Review => !importer.chosen().is_empty(),
            Step::Result => true,
        }
    }

    /// What the step's own button does: Next, Import or Close.
    fn go_on(&mut self, cx: &mut Context<Self>) {
        if !self.can_go_on(cx) {
            return;
        }
        match self.step {
            Step::Source => {
                self.step = Step::Review;
                self.problem = ImportStatus::Clear;
                self.review.update(cx, |review, _| review.show_first());
            }
            Step::Review => {
                let chosen = self.review.read(cx).importer().chosen().len();
                if self.review.update(cx, |review, cx| review.import(cx)) {
                    self.imported = chosen;
                    self.rolled_back = false;
                    self.step = Step::Result;
                    self.problem = ImportStatus::Clear;
                } else {
                    self.problem = self.review.read(cx).importer().status().clone();
                }
            }
            Step::Result => self.close(cx),
        }
        cx.notify();
    }

    fn close(&self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog.clone() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }

    fn on_roots_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.root.unwrap_or(0);
        match event.keystroke.key.as_str() {
            "up" => self.choose_root(at.saturating_sub(1), cx),
            "down" => self.choose_root(at + 1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_steps(&self, window: &Window, cx: &App) -> AnyElement {
        let roles = active_theme(cx).roles;
        let row = || div().flex().flex_row_for(direction(cx)).items_center();
        let steps = Step::ALL.into_iter().enumerate().map(|(index, step)| {
            let current = step == self.step;
            let done = step < self.step;
            let number = (index + 1).to_string();
            let title = tr(step.title(), cx);
            let circle = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(22.0))
                .rounded_full()
                .border_1()
                .border_color(colour_to_rgba(if step <= self.step {
                    roles.accent()
                } else {
                    roles.control()
                }))
                .bg(colour_to_rgba(if current {
                    roles.accent()
                } else {
                    roles.panel()
                }))
                .text_color(colour_to_rgba(if current {
                    roles.on_accent()
                } else {
                    roles.muted()
                }))
                .font_weight(FontWeight::SEMIBOLD)
                .when(!done, |d| d.child(number.clone()))
                .when(done, |d| {
                    d.children(icon(
                        "commit",
                        14.0,
                        roles.accent(),
                        roles.accent(),
                        window,
                        cx,
                    ))
                });
            row()
                .gap(px(8.0))
                .when(step != Step::Result, |d| d.flex_1())
                .child(circle)
                .child(
                    div()
                        .id(("settings-import-step", index))
                        .role(Role::Label)
                        .aria_label(tr_args(
                            "settings-import-step-of-3",
                            &[("arg1", number), ("arg2", title.clone())],
                            cx,
                        ))
                        .text_color(colour_to_rgba(if step <= self.step {
                            roles.text()
                        } else {
                            roles.muted()
                        }))
                        .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(title),
                )
                .when(step != Step::Result, |d| {
                    d.child(
                        div()
                            .h(px(1.0))
                            .flex_1()
                            .max_w(px(140.0))
                            .bg(colour_to_rgba(if done {
                                roles.accent()
                            } else {
                                roles.line()
                            })),
                    )
                })
        });
        row()
            .flex_none()
            .gap(px(10.0))
            .mb(px(18.0))
            .children(steps)
            .into_any_element()
    }

    fn render_root(
        &self,
        index: usize,
        path: String,
        files: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = direction(cx);
        let rtl = dir.is_rtl();
        let accent = colour_to_rgba(roles.accent());
        let hover = colour_to_rgba(roles.hover());
        let chosen = self.root == Some(index);
        div()
            .id(("settings-import-root", index))
            .role(Role::RadioButton)
            .aria_label(path.clone())
            .aria_toggled(if chosen {
                Toggled::True
            } else {
                Toggled::False
            })
            .relative()
            .flex()
            .flex_none()
            .flex_row_for(dir)
            .items_center()
            .gap(px(10.0))
            .h(px(ROOT_HEIGHT))
            .px(px(10.0))
            .cursor_pointer()
            .when(chosen, |d| {
                d.bg(colour_to_rgba(roles.select())).child(
                    div()
                        .absolute()
                        .when(rtl, |s| s.right_0())
                        .when(!rtl, |s| s.left_0())
                        .top_0()
                        .bottom_0()
                        .w(px(3.0))
                        .bg(accent),
                )
            })
            .when(!chosen, |d| d.hover(move |s| s.bg(hover)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.roots_focus, cx);
                this.choose_root(index, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.0))
                    .rounded_full()
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(if chosen {
                        accent
                    } else {
                        colour_to_rgba(roles.control())
                    })
                    .when(chosen, |d| {
                        d.child(div().size(px(8.0)).rounded_full().bg(accent))
                    }),
            )
            .children(icon(
                "folder-open",
                16.0,
                roles.text(),
                roles.accent(),
                window,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(div().truncate().child(path))
                    .child(
                        div()
                            .truncate()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(files),
                    ),
            )
            .into_any_element()
    }

    fn render_roots(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let roots = self.review.read(cx).importer().roots();
        let shown = roots.len().clamp(1, ROOTS_SHOWN) as f32;
        let empty = roots.is_empty().then(|| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(colour_to_rgba(roles.muted()))
                .child(tr("settings-import-nothing-to-import-was-found", cx))
        });
        let rows: Vec<AnyElement> = roots
            .into_iter()
            .enumerate()
            .map(|(index, root)| self.render_root(index, root.path, root.files, window, cx))
            .collect();
        div()
            .id("settings-import-roots")
            .role(Role::List)
            .aria_label(tr("settings-import-places-to-import-from", cx))
            .track_focus(&self.roots_focus)
            .on_key_down(cx.listener(Self::on_roots_key))
            .track_scroll(&self.roots_scroll)
            .overflow_y_scroll()
            .flex()
            .flex_none()
            .flex_col()
            .h(px(shown * ROOT_HEIGHT + 2.0))
            .mt(px(6.0))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .children(rows)
            .children(empty)
            .into_any_element()
    }

    fn roll_back_button(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id, tr("settings-import-roll-back-fc487af3", cx))
            .icon("undo")
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.ask_roll_back(cx)))
    }

    /// What the last import is doing, with the way back.
    fn render_last_import(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let importer = self.review.read(cx).importer();
        let (pending, can_roll_back) = (importer.pending(), importer.can_roll_back());
        if !pending && !can_roll_back {
            return None;
        }
        let text = if !pending {
            tr("settings-import-the-last-import-is-in", cx)
        } else if self.kept_edits.is_empty() {
            tr("settings-import-an-import-waits-for-the-71644d2b", cx)
        } else {
            tr_args(
                "settings-import-an-import-waits-for-the-b8014ecb",
                &[("arg1", self.kept_edits.join(", "))],
                cx,
            )
        };
        let roles = active_theme(cx).roles;
        let (ink, accent) = (roles.text(), roles.accent());
        Some(
            div()
                .flex()
                .flex_none()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(8.0))
                .py(px(6.0))
                .pl(px(10.0))
                .pr(px(6.0))
                .bg(colour_to_rgba(roles.raised()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .children(icon("notice-info", 16.0, ink, accent, window, cx))
                .child(
                    div()
                        .id("settings-import-state")
                        .role(Role::Alert)
                        .aria_label(text.clone())
                        .flex_1()
                        .min_w_0()
                        .child(text),
                )
                .when(can_roll_back, |d| {
                    d.child(self.roll_back_button("settings-import-roll-back-bar", cx))
                })
                .into_any_element(),
        )
    }

    fn render_problem(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        (self.problem != ImportStatus::Clear)
            .then(|| problem_row(status_text(&self.problem, cx), 6.0, None, window, cx))
    }

    fn render_source(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let choose = Button::new(
            "settings-import-choose-folder",
            tr("settings-import-choose-folder", cx),
        )
        .icon("folder-open")
        .disabled(!self.review.read(cx).importer().available())
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_folder(cx)));
        let mut page = vec![
            self.render_roots(window, cx),
            div()
                .flex()
                .flex_row_for(direction(cx))
                .mt(px(2.0))
                .child(choose)
                .into_any_element(),
        ];
        page.extend(self.render_problem(window, cx));
        page.extend(
            interpretation_row(&self.review, cx)
                .map(|row| div().mt(px(8.0)).child(row).into_any_element()),
        );
        page.push(div().flex_1().into_any_element());
        page.extend(self.render_last_import(window, cx));
        page
    }

    fn render_result(&self, window: &Window, cx: &App) -> AnyElement {
        let roles = active_theme(cx).roles;
        let importer = self.review.read(cx).importer();
        let changed = self.rolled_back || importer.pending();
        let (role, ink) = if changed {
            ("commit", roles.accent())
        } else {
            ("notice-warning", roles.warning())
        };
        let result = if self.rolled_back {
            tr("settings-import-rolled-back-to-the-settings", cx)
        } else if importer.pending() {
            tr_count("settings-import-setting-s-imported", self.imported, cx)
        } else {
            tr("settings-import-nothing-was-imported", cx)
        };
        div()
            .flex()
            .flex_row_for(direction(cx))
            .items_start()
            .gap(px(16.0))
            .children(icon(role, 32.0, ink, ink, window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.0))
                    .child(heading(result, cx))
                    .child(muted(status_text(importer.status(), cx), cx)),
            )
            .into_any_element()
    }
}

fn heading(text: String, cx: &App) -> gpui::Stateful<gpui::Div> {
    div()
        .id("settings-import-heading")
        .role(Role::Heading)
        .aria_label(text.clone())
        .text_size(dialog_text_size(14.0, cx))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn muted(text: String, cx: &App) -> gpui::Div {
    div()
        .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
        .child(text)
}

fn tr_count(id: &str, count: usize, cx: &App) -> String {
    let mut fluent = FluentArgs::new();
    fluent.set("count", count);
    cx.global::<I18nHandle>().0.read(cx).format(id, &fluent)
}

fn start_folder(cx: &App) -> PathBuf {
    let memory = cx
        .try_global::<LastDirMemory>()
        .cloned()
        .unwrap_or_default();
    let settings = cx.try_global::<SettingsHandle>().map(|s| s.0.read(cx));
    let store = settings.and_then(|s| s.file_store());
    memory.resolve(FOLDER_ROLE, None, None, store, WindowId(0))
}

impl DialogContent for SettingsImportWindow {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.step {
            Step::Review => vec![
                Button::new("settings-import-back", tr("settings-import-back", cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.step = Step::Source;
                        cx.notify();
                    }))
                    .into_any_element(),
            ],
            Step::Result if self.review.read(cx).importer().can_roll_back() => vec![
                self.roll_back_button("settings-import-roll-back", cx)
                    .into_any_element(),
            ],
            _ => Vec::new(),
        }
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let label = match self.step {
            Step::Source => tr("settings-import-next", cx),
            Step::Review => {
                let chosen = self.review.read(cx).importer().chosen().len();
                tr_count("settings-import-import-setting-s", chosen, cx)
            }
            Step::Result => tr("settings-import-close", cx),
        };
        let go_on = Button::new("settings-import-go-on", label)
            .primary()
            .disabled(!self.can_go_on(cx))
            .track_focus(&self.primary_focus)
            .tab_index(1)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_on(cx)))
            .into_any_element();
        if self.step == Step::Result {
            return vec![go_on];
        }
        let cancel = Button::new("settings-import-cancel", tr("settings-import-cancel", cx))
            .tab_index(2)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))
            .into_any_element();
        if footer_order(&[FooterRole::Accept, FooterRole::Reject]) == [0, 1] {
            vec![go_on, cancel]
        } else {
            vec![cancel, go_on]
        }
    }
}

impl Render for SettingsImportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, about) = match self.step {
            Step::Source => (
                "settings-import-choose-what-to-import-from",
                "settings-import-hikarisub-0-0-x-installations",
            ),
            Step::Review if self.review.read(cx).conflicts_only() => (
                "settings-import-review-what-to-import",
                "settings-import-a-conflict-is-a-setting",
            ),
            Step::Review => (
                "settings-import-review-what-to-import",
                "settings-import-every-record-read-with-its",
            ),
            Step::Result => ("", ""),
        };
        let page = match self.step {
            Step::Source => self.render_source(window, cx),
            Step::Review => self
                .render_problem(window, cx)
                .into_iter()
                .chain([self.review.clone().into_any_element()])
                .collect(),
            Step::Result => vec![self.render_result(window, cx)],
        };
        let content = div()
            .flex()
            .flex_col()
            .child(self.render_steps(window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(PAGE_HEIGHT))
                    .gap(px(6.0))
                    .when(!title.is_empty(), |d| {
                        d.child(heading(tr(title, cx), cx))
                            .child(muted(tr(about, cx), cx))
                    })
                    .children(page),
            )
            .child(self.messages.read(cx).box_view().clone());
        dialog_body(BODY_WIDTH, content)
    }
}
