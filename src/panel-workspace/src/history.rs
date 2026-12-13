use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent,
    Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_document::HistoryStep;
use hikari_shell::{
    ActiveDocumentChanged, DocumentSessionChanged, DocumentSessionEntity, I18nEntity,
    LocaleChanged, LocaleDirectionExt as _, WorkspaceEntity, active_theme, colour_to_rgba,
};
use hikari_theme::ThemeMetrics;

pub const PANEL_HISTORY: &str = "History";

/// Dockable undo/redo history panel listing committed steps for the active document.
pub struct HistoryPanelView {
    workspace: Entity<WorkspaceEntity>,
    active_session: Option<Entity<DocumentSessionEntity>>,
    i18n: Entity<I18nEntity>,
    focus_handle: FocusHandle,
    steps: Vec<HistoryStep>,
    current_step: usize,
    selected_step: usize,
    _workspace_sub: Subscription,
    _session_sub: Option<Subscription>,
    _i18n_sub: Subscription,
}

impl Focusable for HistoryPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryPanelView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace_sub = cx.subscribe(
            &workspace,
            |this, _ws, event: &ActiveDocumentChanged, cx| {
                this.bind_session(event.session.clone(), cx);
            },
        );
        let i18n_sub = cx.subscribe(&i18n, |_this, _i18n, _: &LocaleChanged, cx| {
            cx.notify();
        });
        let initial_session = workspace.read(cx).active_session_entity();
        let mut view = Self {
            workspace,
            active_session: None,
            i18n,
            focus_handle: cx.focus_handle(),
            steps: Vec::new(),
            current_step: 0,
            selected_step: 0,
            _workspace_sub: workspace_sub,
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

    pub fn select_step(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.steps.len() && self.selected_step != index {
            self.selected_step = index;
            cx.notify();
        }
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        if self.selected_step > 0 {
            self.selected_step -= 1;
            cx.notify();
        }
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        if self.selected_step + 1 < self.steps.len() {
            self.selected_step += 1;
            cx.notify();
        }
    }

    pub fn go_to_selected_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.active_session.clone() else {
            return false;
        };
        let target = self.selected_step;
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
        if let Some(session) = &self.active_session {
            let entity = session.read(cx);
            self.steps = entity.history_steps();
            self.current_step = entity.session().history_cursor();
            self.selected_step = self.current_step.min(self.steps.len().saturating_sub(1));
        } else {
            self.steps.clear();
            self.current_step = 0;
            self.selected_step = 0;
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => self.select_previous(cx),
            "down" => self.select_next(cx),
            "enter" => {
                self.go_to_selected_step(cx);
            }
            _ => {}
        }
    }
}

impl Render for HistoryPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.background());
        let raised = colour_to_rgba(roles.raised());
        let select = colour_to_rgba(roles.select());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let dir = self.i18n.read(cx).direction();

        let title = SharedString::from(self.title(cx));
        let go_label = SharedString::from(self.go_to_step_label(cx));

        let mut list = div()
            .id("hikari-history-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));

        for (idx, step) in self.steps.iter().enumerate() {
            let is_selected = idx == self.selected_step;
            let is_current = idx == self.current_step;
            let row_bg = if is_selected {
                select
            } else if is_current {
                raised
            } else {
                bg
            };
            let label = SharedString::from(String::from_utf8_lossy(&step.name).into_owned());
            list = list.child(
                div()
                    .id(("history-step", idx))
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(4.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(row_bg)
                    .text_color(if is_selected || is_current {
                        text
                    } else {
                        muted
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.select_step(idx, cx);
                        }),
                    )
                    .child(label),
            );
        }

        let go_btn = div()
            .id("hikari-history-go")
            .px(px(ThemeMetrics::SPACING[2]))
            .py(px(4.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(accent)
            .text_color(on_accent)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                    this.go_to_selected_step(cx);
                }),
            )
            .child(go_label);

        div()
            .id("hikari-history-panel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .bg(bg)
            .text_color(text)
            .p(px(ThemeMetrics::SPACING[2]))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(border)
                    .pb(px(ThemeMetrics::SPACING[1]))
                    .child(title)
                    .child(go_btn),
            )
            .child(list)
    }
}
