use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Global, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, WeakEntity,
    Window, div, px,
};
use hikari_document::DocumentId;
use hikari_shell::controls::{Button, ControlColours, Popover, rgba};
use hikari_shell::{I18nHandle, WorkspaceHandle};
use hikari_tools_ui::{translation_mode_available, translation_mode_on, turn_on_translation_mode};

use crate::panels::in_main_window;

const WIDTH: f32 = 360.0;
const PADDING: f32 = 12.0;

struct QuestionHandle(WeakEntity<TranslationQuestion>);

impl Global for QuestionHandle {}

/// qt-final's `TranslationModeQuestion`, below the layout switcher.
pub(crate) struct TranslationQuestion {
    anchor: Rc<Cell<Bounds<Pixels>>>,
    turn_on: FocusHandle,
    return_focus: Option<FocusHandle>,
    asked_for: Option<DocumentId>,
    declined: HashSet<DocumentId>,
    _workspace: Option<Subscription>,
}

/// Offers Translation mode for the active file, unless it is on already or was declined before.
pub(crate) fn ask_translation_mode(cx: &mut App) {
    let Some(question) = cx
        .try_global::<QuestionHandle>()
        .and_then(|h| h.0.upgrade())
    else {
        return;
    };
    let Some(document) = active_document(cx) else {
        return;
    };
    if !translation_mode_available(cx)
        || translation_mode_on(cx)
        || question.read(cx).declined.contains(&document)
    {
        return;
    }
    in_main_window(cx, move |_, window, cx| {
        window.activate_window();
        question.update(cx, |question, cx| {
            question.asked_for = Some(document);
            question.return_focus = window.focused(cx);
            cx.notify();
        });
    });
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_document()
}

impl TranslationQuestion {
    pub(crate) fn new(anchor: Rc<Cell<Bounds<Pixels>>>, cx: &mut App) -> Entity<Self> {
        let workspace = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone());
        let question = cx.new(|cx| Self {
            anchor,
            turn_on: cx.focus_handle(),
            return_focus: None,
            asked_for: None,
            declined: HashSet::new(),
            _workspace: workspace
                .map(|ws| cx.observe(&ws, |this: &mut Self, _, cx| this.drop_if_stale(cx))),
        });
        cx.set_global(QuestionHandle(question.downgrade()));
        question
    }

    fn drop_if_stale(&mut self, cx: &mut Context<Self>) {
        if self.asked_for.is_some() && self.asked_for != active_document(cx) {
            self.asked_for = None;
            cx.notify();
        }
    }

    fn answer(&mut self, turn_on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.asked_for.take() else {
            return;
        };
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        if !turn_on {
            self.declined.insert(document);
        } else if active_document(cx) == Some(document) {
            cx.defer(|cx| {
                turn_on_translation_mode(cx);
            });
        }
        cx.notify();
    }
}

impl Render for TranslationQuestion {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.asked_for.is_none() {
            return div();
        }
        let i18n = cx.global::<I18nHandle>().0.clone();
        let text = |key: &str| SharedString::from(i18n.read(cx).get(key).into_owned());
        let muted = ControlColours::active(cx).muted;
        let (title, detail) = (
            text("translation-turn-on-translation-mode-for"),
            text("translation-each-line-keeps-its-text"),
        );
        let (not_now, turn_on) = (text("translation-not-now"), text("translation-turn-on"));
        let (keep, revert) = (cx.entity().downgrade(), cx.entity().downgrade());
        div().child(
            Popover::new("translation-mode-question", Some(self.anchor.get()), title)
                .show_title(true)
                .padding(PADDING)
                .stays_open()
                .initial_focus(&self.turn_on)
                .on_keep(move |window, cx| {
                    let _ = keep.update(cx, |this, cx| this.answer(true, window, cx));
                })
                .on_revert(move |window, cx| {
                    let _ = revert.update(cx, |this, cx| this.answer(false, window, cx));
                })
                .child(
                    div()
                        .w(px(WIDTH - 2.0 * PADDING))
                        .text_color(rgba(muted))
                        .child(detail),
                )
                .child(
                    div()
                        .mt(px(4.0))
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            Button::new("translation-mode-not-now", not_now)
                                .flat()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.answer(false, window, cx)
                                })),
                        )
                        .child(
                            Button::new("translation-mode-turn-on", turn_on)
                                .primary()
                                .track_focus(&self.turn_on)
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.answer(true, window, cx)
                                    }),
                                ),
                        ),
                ),
        )
    }
}
