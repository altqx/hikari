use std::sync::Arc;

use gpui::{
    AnyView, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render,
    SharedString, Size, Styled as _, Window, div, px, size,
};
use hikari_ai::inline_controller::{
    CustomInlineAction, InlineAiController, InlineAsk, InlineNotice, InlineProgress,
    InlineResultRow, SynonymsState, make_custom_ask, make_inline_ask, make_rewrite_ask,
    make_translate_ask,
};
use hikari_shell::{
    InlineAnchorTarget, InlineOverlayPlacement, InlineOverlaySpec, active_theme, colour_to_rgba,
};
use hikari_theme::ThemeMetrics;

pub const INLINE_AI_OVERLAY_ID: &str = "inline-ai-box";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineAiMenuItem {
    Action {
        id: String,
        label: String,
        enabled: bool,
        ask: Option<InlineAsk>,
    },
    Separator {
        id: String,
        visible: bool,
    },
    Synonyms {
        id: String,
        label: String,
        enabled: bool,
    },
    EditActions {
        id: String,
        label: String,
    },
}

pub fn build_inline_ai_menu(
    controller: &InlineAiController,
    editor: bool,
    synonym_word: Option<&str>,
) -> Vec<InlineAiMenuItem> {
    if !controller.on() {
        return Vec::new();
    }
    let ready = controller.ready();
    let mut items = vec![
        InlineAiMenuItem::Action {
            id: "inlineAiRewrite".to_owned(),
            label: "Rewrite…".to_owned(),
            enabled: ready.chat,
            ask: Some(make_rewrite_ask("")),
        },
        InlineAiMenuItem::Action {
            id: "inlineAiShorten".to_owned(),
            label: "Shorten".to_owned(),
            enabled: ready.chat,
            ask: Some(make_inline_ask("shorten")),
        },
        InlineAiMenuItem::Action {
            id: "inlineAiSpelling".to_owned(),
            label: "Fix spelling".to_owned(),
            enabled: ready.reviewer,
            ask: Some(make_inline_ask("spelling")),
        },
        InlineAiMenuItem::Action {
            id: "inlineAiTranslate".to_owned(),
            label: format!("Translate to {}", controller.translate_to()),
            enabled: ready.translator,
            ask: Some(make_translate_ask("")),
        },
    ];
    if editor {
        items.push(InlineAiMenuItem::Synonyms {
            id: "inlineAiSynonyms".to_owned(),
            label: "Suggest synonyms".to_owned(),
            enabled: ready.chat && synonym_word.is_some(),
        });
    }
    let custom: Vec<CustomInlineAction> = controller.actions();
    items.push(InlineAiMenuItem::Separator {
        id: "inlineAiCustomSeparator".to_owned(),
        visible: !custom.is_empty(),
    });
    for (idx, action) in custom.iter().enumerate() {
        let role_ready = match action.parsed_role() {
            hikari_ai::providers::Role::Translator => ready.translator,
            hikari_ai::providers::Role::Reviewer => ready.reviewer,
            _ => ready.chat,
        };
        items.push(InlineAiMenuItem::Action {
            id: format!("inlineAiCustom{idx}"),
            label: action.display_label(),
            enabled: role_ready,
            ask: Some(make_custom_ask(idx, &action.instruction)),
        });
    }
    items.push(InlineAiMenuItem::EditActions {
        id: "inlineAiSettings".to_owned(),
        label: "Edit actions".to_owned(),
    });
    items
}

pub fn format_inline_money(dollars: f64) -> String {
    if dollars < 0.1 {
        format!("${dollars:.3}")
    } else {
        format!("${dollars:.2}")
    }
}

pub fn format_inline_doing(progress: &InlineProgress) -> String {
    let n = progress.total;
    let noun = if n == 1 { "line" } else { "lines" };
    match progress.action.as_str() {
        "rewrite" => format!("Rewriting {n} {noun}"),
        "shorten" => format!("Shortening {n} {noun}"),
        "spelling" => format!("Fixing spelling in {n} {noun}"),
        "translate" => format!("Translating {n} {noun}"),
        _ => format!("{}: {n} {noun}", progress.label),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineAiBarEvent {
    SettingsRequested,
    Applied(Vec<u64>),
    Discarded,
    Dismissed,
    ShowLine(u64),
}

pub struct InlineAiBarView {
    controller: InlineAiController,
    translation_shown_elsewhere: bool,
    selected_keys: Vec<u64>,
}

impl EventEmitter<InlineAiBarEvent> for InlineAiBarView {}

impl InlineAiBarView {
    pub fn new(controller: InlineAiController) -> Self {
        Self {
            controller,
            translation_shown_elsewhere: false,
            selected_keys: Vec::new(),
        }
    }

    pub fn set_translation_shown_elsewhere(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.translation_shown_elsewhere = shown;
        cx.notify();
    }

    pub fn controller(&self) -> &InlineAiController {
        &self.controller
    }

    pub fn progress(&self) -> InlineProgress {
        self.controller.progress()
    }

    pub fn notice(&self) -> InlineNotice {
        self.controller.notice()
    }

    pub fn notice_text(&self) -> String {
        self.controller.notice().notice_text()
    }

    pub fn results(&self) -> Vec<InlineResultRow> {
        self.controller.results()
    }

    pub fn is_visible(&self) -> bool {
        if !self.controller.on() {
            return false;
        }
        let progress = self.controller.progress();
        let notice = self.controller.notice();
        let running = progress.running;
        let noticed = !running && !notice.is_empty();
        let shown_here = !(self.translation_shown_elsewhere && progress.action == "translate");
        (running || noticed) && shown_here
    }

    pub fn apply_all_fresh(&mut self, cx: &mut Context<Self>) -> bool {
        let keys: Vec<u64> = self
            .controller
            .results()
            .into_iter()
            .filter(|r| !r.stale)
            .map(|r| r.key)
            .collect();
        let ok = self.controller.apply(&keys);
        if ok {
            self.selected_keys.clear();
            cx.emit(InlineAiBarEvent::Applied(keys));
        }
        cx.notify();
        ok
    }

    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.controller.discard();
        self.selected_keys.clear();
        cx.emit(InlineAiBarEvent::Discarded);
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.controller.dismiss();
        cx.emit(InlineAiBarEvent::Dismissed);
        cx.notify();
    }
}

impl Render for InlineAiBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_visible() {
            return div().id("inlineAiBarHidden");
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let progress = self.controller.progress();
        let notice = self.controller.notice();
        let results = self.controller.results();

        let mut root = div()
            .id("inlineAiBar")
            .flex()
            .flex_col()
            .w_full()
            .gap(px(4.0))
            .text_color(colour_to_rgba(roles.text()));

        if progress.running {
            let status_text = format!(
                "{} ({}/{}) · {}",
                format_inline_doing(&progress),
                progress.done,
                progress.total,
                format_inline_money(progress.cost)
            );
            root = root.child(
                div()
                    .id("inlineAiProgress")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(colour_to_rgba(roles.select()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.accent()))
                    .rounded(px(2.0))
                    .child(SharedString::from(status_text))
                    .child(
                        div()
                            .id("inlineAiStop")
                            .cursor_pointer()
                            .px(px(6.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.controller.stop();
                                    cx.notify();
                                }),
                            )
                            .child("Stop"),
                    ),
            );
        } else if !notice.is_empty() {
            let text = notice.notice_text();
            root = root.child(
                div()
                    .id("inlineAiNotice")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(if notice.warns() {
                        roles.warning()
                    } else {
                        roles.line()
                    }))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .child(SharedString::from(text))
                    .child(
                        div()
                            .id("inlineAiDismiss")
                            .cursor_pointer()
                            .px(px(6.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.dismiss(cx)),
                            )
                            .child("Dismiss"),
                    ),
            );
        }

        if !results.is_empty() {
            let mut list = div()
                .id("inlineAiResults")
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p(px(6.0))
                .bg(colour_to_rgba(roles.panel()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .rounded(px(ThemeMetrics::RADIUS));
            for row in &results {
                let key = row.key;
                let summary = format!(
                    "Line {}: {} → {}{}",
                    row.row,
                    row.before,
                    row.after,
                    if row.stale { " (edited)" } else { "" }
                );
                list = list.child(
                    div()
                        .id(SharedString::from(format!("inlineAiResult_{key}")))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.controller.show(key);
                                cx.emit(InlineAiBarEvent::ShowLine(key));
                            }),
                        )
                        .child(SharedString::from(summary)),
                );
            }
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .pt(px(4.0))
                    .child(
                        div()
                            .id("inlineAiApply")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(colour_to_rgba(roles.accent()))
                            .text_color(colour_to_rgba(roles.on_accent()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.apply_all_fresh(cx);
                                }),
                            )
                            .child("Apply"),
                    )
                    .child(
                        div()
                            .id("inlineAiDiscard")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(3.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.discard(cx)),
                            )
                            .child("Discard"),
                    ),
            );
            root = root.child(list);
        }

        root
    }
}

pub struct InlineAiBoxView {
    focus_handle: FocusHandle,
    controller: InlineAiController,
    ask: InlineAsk,
    editor: bool,
    instruction: String,
}

impl Focusable for InlineAiBoxView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InlineAiBoxView {
    pub fn new(
        controller: InlineAiController,
        ask: InlineAsk,
        editor: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let instruction = ask.instruction.clone();
        Self {
            focus_handle: cx.focus_handle(),
            controller,
            ask,
            editor,
            instruction,
        }
    }

    pub fn set_instruction(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.instruction = text.into();
        self.ask.instruction = self.instruction.clone();
        cx.notify();
    }

    pub fn synonyms(&self) -> Option<SynonymsState> {
        self.controller.synonyms()
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) -> bool {
        let ok = self
            .controller
            .start(&self.ask, self.editor, None, None, None);
        cx.notify();
        ok
    }

    pub fn into_overlay_spec(
        body: AnyView,
        anchor: InlineAnchorTarget,
        preferred_size: Size<Pixels>,
    ) -> InlineOverlaySpec {
        InlineOverlaySpec {
            id: INLINE_AI_OVERLAY_ID.to_owned(),
            anchor,
            placement: InlineOverlayPlacement::Below,
            preferred_size,
            dismissible_with_escape: true,
            body,
        }
    }

    pub fn open_overlay(
        controller: InlineAiController,
        ask: InlineAsk,
        editor: bool,
        anchor: InlineAnchorTarget,
        cx: &mut App,
    ) -> InlineOverlaySpec {
        let view = cx.new(|cx| Self::new(controller, ask, editor, cx));
        Self::into_overlay_spec(view.into(), anchor, size(px(360.0), px(88.0)))
    }
}

impl Render for InlineAiBoxView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let plan = self.controller.plan(&self.ask, self.editor);
        let hint = format!(
            "{} line(s) · {}",
            plan.send,
            if plan.model.is_empty() {
                "No model".to_owned()
            } else {
                plan.model
            }
        );
        div()
            .id("inlineAiBox")
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(8.0))
            .text_color(colour_to_rgba(roles.text()))
            .child(SharedString::from(self.instruction.clone()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(SharedString::from(hint))
                    .child(
                        div()
                            .id("inlineAiBoxRun")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(colour_to_rgba(roles.accent()))
                            .text_color(colour_to_rgba(roles.on_accent()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.submit(cx);
                                }),
                            )
                            .child("Run"),
                    ),
            )
    }
}

pub fn attach_inline_notify(
    controller: &InlineAiController,
    on_change: Arc<dyn Fn() + Send + Sync>,
) {
    controller.on_changed(Arc::clone(&on_change));
    controller.on_run_changed(Arc::clone(&on_change));
    controller.on_synonyms_changed(on_change);
}
