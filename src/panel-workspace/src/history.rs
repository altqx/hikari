use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, KeyDownEvent, ListAlignment, ListState, Render, SharedString,
    Subscription, Window, accesskit, div, prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_document::HistoryStep;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, LazyRows, ScrollBar, follow_rows, reveal_row, theme_icon, tinted_icon,
};
use hikari_shell::{
    AiStepsHandle, DocumentSessionChanged, DocumentSessionEntity, I18nEntity, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, WindowDocumentChanged,
    WorkspaceEntity, WorkspaceHandle, active_theme, colour_to_rgba, panel_padding_px, panel_window,
};
use hikari_theme::{TypeRole, UiFontStyled};
use std::borrow::Cow;

pub const PANEL_HISTORY: &str = "History";

const SPACING: f32 = 8.0;
const ROW_HEIGHT: f32 = 26.0;
const INDEX_WIDTH: f32 = 22.0;
const CURRENT_STRIPE: f32 = 3.0;
const CHECKPOINT_HEIGHT: f32 = 20.0;
const CHECKPOINT_ICON: f32 = 12.0;
const AI_ICON: f32 = 14.0;

struct AiStep {
    name: SharedString,
    before_turn: Option<SharedString>,
}

pub struct HistoryPanelView {
    workspace: Entity<WorkspaceEntity>,
    window: WindowId,
    active_session: Option<Entity<DocumentSessionEntity>>,
    i18n: Entity<I18nEntity>,
    focus_handle: FocusHandle,
    rows: ListState,
    steps: Vec<HistoryStep>,
    current_step: usize,
    selected_step: usize,
    _workspace_sub: Subscription,
    _ai_steps_sub: Option<Subscription>,
    _session_sub: Option<Subscription>,
    _i18n_sub: Subscription,
}

impl EventEmitter<PanelEvent> for HistoryPanelView {}

impl Focusable for HistoryPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryPanelView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        window: WindowId,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace_sub = cx.subscribe(
            &workspace,
            move |this, _ws, event: &WindowDocumentChanged, cx| {
                if event.window == window {
                    this.bind_session(event.session.clone(), cx);
                }
            },
        );
        let i18n_sub = cx.subscribe(&i18n, |_this, _i18n, _: &LocaleChanged, cx| {
            cx.notify();
        });
        let ai_steps_sub = cx
            .try_global::<AiStepsHandle>()
            .map(|handle| handle.0.clone())
            .map(|steps| cx.observe(&steps, |_, _, cx| cx.notify()));
        let initial_session = workspace.read(cx).active_session_in(window);
        let mut view = Self {
            workspace,
            window,
            active_session: None,
            i18n,
            focus_handle: cx.focus_handle(),
            rows: ListState::new(0, ListAlignment::Top, px(200.0)),
            steps: Vec::new(),
            current_step: 0,
            selected_step: 0,
            _workspace_sub: workspace_sub,
            _ai_steps_sub: ai_steps_sub,
            _session_sub: None,
            _i18n_sub: i18n_sub,
        };
        view.bind_session(initial_session, cx);
        view
    }

    pub fn workspace(&self) -> &Entity<WorkspaceEntity> {
        &self.workspace
    }

    pub fn title(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("main-window-history-ad218f7e")
            .into_owned()
    }

    pub fn go_to_step_label(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("main-window-go-to-step")
            .into_owned()
    }

    pub fn steps(&self) -> &[HistoryStep] {
        &self.steps
    }

    pub fn current_step(&self) -> usize {
        self.current_step
    }

    pub fn selected_step(&self) -> usize {
        self.selected_step
    }

    fn on_current_step(&self) -> bool {
        self.selected_step == self.current_step
    }

    pub fn select_step(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.steps.len() && self.selected_step != index {
            self.selected_step = index;
            reveal_row(&self.rows, index);
            cx.notify();
        }
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        if self.selected_step > 0 {
            self.select_step(self.selected_step - 1, cx);
        }
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        self.select_step(self.selected_step + 1, cx);
    }

    pub fn go_to_selected_step(&mut self, cx: &mut Context<Self>) -> bool {
        if self.on_current_step() {
            return false;
        }
        self.go_to_step(self.selected_step, cx)
    }

    fn go_to_step(&mut self, target: usize, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.active_session.clone() else {
            return false;
        };
        let moved = session.update(cx, |entity, cx| entity.go_to(target, cx));
        self.sync_from_session(cx);
        moved
    }

    fn bind_session(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        self._session_sub = session.as_ref().map(|entity| {
            cx.subscribe(
                entity,
                |this, _entity, event: &DocumentSessionChanged, cx| {
                    if event.diff.history || event.diff.document {
                        this.sync_from_session(cx);
                    }
                },
            )
        });
        self.active_session = session;
        self.sync_from_session(cx);
    }

    fn sync_from_session(&mut self, cx: &mut Context<Self>) {
        let (steps, current_step) = match &self.active_session {
            Some(session) => {
                let entity = session.read(cx);
                (entity.history_steps(), entity.session().history_cursor())
            }
            None => (Vec::new(), 0),
        };
        follow_rows(&self.rows, &mut self.steps, &steps, px(ROW_HEIGHT));
        self.current_step = current_step;
        self.selected_step = self.current_step.min(self.steps.len().saturating_sub(1));
        reveal_row(&self.rows, self.selected_step);
        cx.notify();
    }

    fn document_name(&self, cx: &App) -> Option<String> {
        let workspace = self.workspace.read(cx);
        let id = workspace.active_in(self.window)?;
        Some(
            workspace
                .destination(id)
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.i18n.read(cx).get("documents-untitled").into_owned()),
        )
    }

    fn count_label(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        if self.steps.len() == 1 {
            return i18n.get("main-window-1-step-steps-after-the").into_owned();
        }
        let mut args = FluentArgs::new();
        args.set("count", self.steps.len());
        i18n.runtime()
            .format("main-window-steps-steps-after-the-current", &args)
    }

    fn step_ai(&self, step: &HistoryStep, cx: &App) -> Option<AiStep> {
        let document = self.workspace.read(cx).active_in(self.window)?;
        let steps = cx.try_global::<AiStepsHandle>()?.0.read(cx).of(document)?;
        let turn = *steps.get(&step.content)?;
        let i18n = self.i18n.read(cx);
        let before_turn = turn.map(|number| {
            let mut args = FluentArgs::new();
            args.set("arg1", number);
            i18n.runtime().format("review-before-turn", &args).into()
        });
        Some(AiStep {
            name: i18n.get("review-ai-change").into_owned().into(),
            before_turn,
        })
    }

    fn touched_label(&self, step: &HistoryStep, cx: &App) -> Option<String> {
        let runtime = self.i18n.read(cx).runtime();
        let mut args = FluentArgs::new();
        match step.touched.lines {
            0 => None,
            1 => {
                args.set("arg1", step.touched.row);
                Some(runtime.format("main-window-line", &args))
            }
            lines => {
                args.set("count", lines);
                Some(runtime.format("main-window-lines", &args))
            }
        }
    }

    fn spoken_step(
        &self,
        name: &str,
        notes: [Option<&str>; 2],
        current: bool,
        cx: &App,
    ) -> SharedString {
        let label = notes
            .into_iter()
            .flatten()
            .fold(name.to_owned(), |label, note| format!("{label}, {note}"));
        if !current {
            return label.into();
        }
        let mut args = FluentArgs::new();
        args.set("arg1", label);
        self.i18n
            .read(cx)
            .runtime()
            .format("main-window-current-d91717a9", &args)
            .into()
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => self.select_previous(cx),
            "down" => self.select_next(cx),
            "home" => self.select_step(0, cx),
            "end" => self.select_step(self.steps.len().saturating_sub(1), cx),
            "enter" => {
                self.go_to_selected_step(cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_step(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(step) = self.steps.get(index) else {
            return div().into_any_element();
        };
        let list_focused = self.focus_handle.is_focused(window);
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let current = index == self.current_step;
        let undone = index > self.current_step;
        let highlighted = index == self.selected_step;
        let disabled = colour_to_rgba(roles.disabled());
        let ink = |colour| {
            if undone {
                disabled
            } else {
                colour_to_rgba(colour)
            }
        };
        let touched_ink = if current { roles.text() } else { roles.muted() };
        let hover = colour_to_rgba(roles.hover());
        let name = SharedString::from(String::from_utf8_lossy(&step.name).into_owned());
        let touched = self.touched_label(step, cx).map(SharedString::from);
        let ai = self.step_ai(step, cx);
        let ai_name = ai.as_ref().map(|ai| ai.name.clone());
        let ai_icon = ai
            .is_some()
            .then(|| theme_icon("ai-assistant", AI_ICON, !undone, window, cx));
        let checkpoint = ai.and_then(|ai| ai.before_turn).map(|before_turn| {
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(6.0))
                .h(px(CHECKPOINT_HEIGHT))
                .type_role(TypeRole::SMALL, cx)
                .text_color(colour_to_rgba(roles.muted()))
                .child(tinted_icon(
                    "checkpoint",
                    CHECKPOINT_ICON,
                    roles.muted(),
                    roles.muted(),
                    window,
                    cx,
                ))
                .child(div().flex_none().child(before_turn))
                .child(div().flex_1().h(px(1.0)).bg(colour_to_rgba(roles.line())))
        });

        let mut row = div()
            .id(("history-step", index))
            .role(accesskit::Role::ListItem)
            .aria_label(self.spoken_step(
                &name,
                [touched.as_deref(), ai_name.as_deref()],
                current,
                cx,
            ))
            .aria_position_in_set(index)
            .aria_selected(highlighted)
            .when(highlighted, |row| row.aria_active_descendant())
            .relative()
            .px(px(8.0))
            .flex_none()
            .w_full()
            .border_1()
            .border_color(gpui::transparent_black())
            .children(checkpoint)
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(SPACING))
                    .h(px(ROW_HEIGHT - 2.0))
                    .child(
                        div()
                            .w(px(INDEX_WIDTH))
                            .flex_none()
                            .whitespace_nowrap()
                            .flex()
                            .justify_end_for(dir)
                            .text_color(ink(roles.muted()))
                            .child(SharedString::from((index + 1).to_string())),
                    )
                    .children(ai_icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(ink(roles.text()))
                            .child(name),
                    )
                    .children(touched.map(|label| {
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(ink(touched_ink))
                            .child(label)
                    })),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select_step(index, cx);
                window.focus(&this.focus_handle, cx);
                if event.click_count() == 2 {
                    this.go_to_step(index, cx);
                }
            }));
        if current {
            row = row.bg(colour_to_rgba(roles.select())).child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .end_for(dir.flipped(), px(0.0))
                    .w(px(CURRENT_STRIPE))
                    .bg(colour_to_rgba(roles.accent())),
            );
        } else if highlighted {
            row = row.bg(hover);
        } else {
            row = row.hover(move |s| s.bg(hover));
        }
        if highlighted && list_focused {
            row = row.border_color(colour_to_rgba(roles.focus()));
        }
        row.into_any_element()
    }
}

impl BasePanel for HistoryPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_HISTORY
    }
}

impl Panel for HistoryPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        HistoryPanelView::title(self, cx)
    }
}

impl Render for HistoryPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let document_name = self.document_name(cx).map(SharedString::from);
        let count = SharedString::from(self.count_label(cx));
        let can_go = !self.steps.is_empty() && !self.on_current_step();
        let go = Button::new(
            "hikari-history-go",
            SharedString::from(self.go_to_step_label(cx)),
        )
        .primary()
        .disabled(!can_go)
        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
            this.go_to_selected_step(cx);
        }));

        div()
            .id("hikari-history-panel")
            .key_context("HistoryPanel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .p(panel_padding_px())
            .type_role(TypeRole::BODY, cx)
            .flex()
            .flex_col()
            .gap(px(SPACING))
            .text_align_for(dir)
            .text_color(colour_to_rgba(roles.text()))
            .children(document_name.map(|name| {
                div()
                    .w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name)
            }))
            .child(
                div()
                    .w_full()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(count),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .relative()
                    .p(px(1.0))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .child(
                        div()
                            .id("hikari-history-list")
                            .role(accesskit::Role::List)
                            .aria_label(
                                self.i18n
                                    .read(cx)
                                    .get("main-window-history-ad218f7e")
                                    .into_owned(),
                            )
                            .aria_size_of_set(self.steps.len())
                            .size_full()
                            .child(LazyRows::new(
                                &self.rows,
                                px(ROW_HEIGHT),
                                cx.processor(|this, index: usize, window, cx| {
                                    this.render_step(index, window, cx)
                                }),
                            )),
                    )
                    .child(ScrollBar::vertical("historyScrollBar", &self.rows).at_edge()),
            )
            .child(div().flex().flex_row_for(dir).child(go))
    }
}

pub struct HistoryPanelRegistration;

impl PanelRegistration for HistoryPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_HISTORY, "main-window-history-ad218f7e");
        desc.icon = Some(Cow::Borrowed("history"));
        desc.minimum_body_hint = gpui::size(px(220.0), px(160.0));
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_HISTORY"));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let i18n = i18n.clone();
        let window = panel_window(window, cx);
        let entity = cx.new(|cx| HistoryPanelView::new(workspace, window, i18n, cx));
        DockPanelEntry::new(meta, entity)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{App, AppContext as _, Entity};
    use hikari_settings::WindowId;
    use hikari_shell::{I18nEntity, WorkspaceEntity, install_shell_globals};

    use super::HistoryPanelView;

    const FIRST: WindowId = WindowId(0);
    const SECOND: WindowId = WindowId(1);

    fn commit_text(workspace: &Entity<WorkspaceEntity>, window: WindowId, cx: &mut App) {
        let session = workspace.read(cx).active_session_in(window).expect("tab");
        session.update(cx, |session, cx| {
            let line = session.document().lines().next().expect("line").id;
            session.edit_draft_text(line, b"changed".to_vec(), cx);
            assert!(session.commit_draft(cx));
        });
    }

    #[test]
    fn a_windows_history_goes_back_in_its_own_document_only() {
        hikari_test_support::run_headless(|session| async move {
            let (workspace, history) = session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                workspace.update(cx, |w, cx| {
                    w.create_new_in(FIRST, cx);
                    w.create_new_in(SECOND, cx);
                    w.activate_window(SECOND, cx);
                });
                let i18n = cx.new(|_| I18nEntity::bundled());
                let history =
                    cx.new(|cx| HistoryPanelView::new(workspace.clone(), FIRST, i18n, cx));
                (workspace, history)
            });
            session.update(|cx| {
                commit_text(&workspace, FIRST, cx);
                commit_text(&workspace, SECOND, cx);
            });
            session.update(|cx| {
                history.update(cx, |history, cx| {
                    history.select_previous(cx);
                    assert!(history.go_to_selected_step(cx));
                });
                let edited = |window| {
                    let tab = workspace.read(cx).active_session_in(window).expect("tab");
                    tab.read(cx).session().history_cursor() > 0
                };
                assert!(!edited(FIRST));
                assert!(edited(SECOND));
            });
            Ok(())
        })
        .expect("headless history");
    }
}
