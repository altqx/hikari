use std::ops::Range;
use std::time::Duration;

use gpui::{
    App, Context, EventEmitter, Pixels, Point, SharedString, Task, Window, anchored, deferred,
    point, prelude::*, px,
};
use hikari_editor_core::{CompletionQuery, EditorTextRole, utf16_range_to_utf8};
use hikari_seams::EditorField;
use hikari_shell::controls::tooltip_body;
use hikari_shell::{EditedPlace, WorkspaceHandle, line_suggestions};

use crate::ass_input::{AssInputKind, AssTextInput};
use crate::panel::EditorPanel;
use crate::problem_marks::TIP_BELOW_POINTER;

const ASK_DELAY: Duration = Duration::from_millis(500);

pub(crate) struct PointerRested {
    pub(crate) at_utf16: Option<usize>,
}

impl EventEmitter<PointerRested> for AssTextInput {}

#[derive(Clone)]
pub(crate) struct ProvidedTip {
    pub(crate) range: Range<usize>,
    pub(crate) text: SharedString,
}

impl ProvidedTip {
    fn covers(&self, at: usize) -> bool {
        self.range.is_empty() || self.range.contains(&at)
    }
}

#[derive(Default)]
pub(crate) struct ProvidedHover {
    pointer: Option<Point<Pixels>>,
    tip: Option<ProvidedTip>,
    resting: Option<Task<()>>,
}

impl AssTextInput {
    fn letter_under_pointer(&self) -> Option<usize> {
        self.text_index_under(self.provided_hover.pointer?)
            .filter(|at| *at < self.content().len())
    }

    pub(crate) fn pointer_moved_over_text(
        &mut self,
        pointer: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.kind, AssInputKind::Paragraph) {
            return;
        }
        self.provided_hover.pointer = Some(pointer);
        if self.provided_hover.tip.is_some() {
            cx.notify();
        }
        self.provided_hover.resting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ASK_DELAY).await;
            this.update(cx, |this, cx| {
                let at_utf16 = this
                    .letter_under_pointer()
                    .map(|at| this.content()[..at].encode_utf16().count());
                cx.emit(PointerRested { at_utf16 });
            })
            .ok();
        }));
    }

    pub(crate) fn pointer_left_text(&mut self, cx: &mut Context<Self>) {
        if self.provided_hover.pointer.take().is_some() {
            self.provided_hover.resting = None;
            cx.emit(PointerRested { at_utf16: None });
        }
    }

    fn set_provided_tip(&mut self, tip: Option<ProvidedTip>, cx: &mut Context<Self>) {
        if self.provided_hover.tip.is_some() || tip.is_some() {
            self.provided_hover.tip = tip;
            cx.notify();
        }
    }

    pub(crate) fn provided_tip(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let tip = self.provided_hover.tip.as_ref()?;
        let pointer = self.provided_hover.pointer?;
        if self.over_a_problem() || !tip.covers(self.letter_under_pointer()?) {
            return None;
        }
        Some(deferred(
            anchored()
                .position(pointer + point(px(0.0), TIP_BELOW_POINTER))
                .snap_to_window_with_margin(px(6.0))
                .child(tooltip_body(tip.text.clone(), window, cx)),
        ))
    }
}

impl EditorPanel {
    fn edited_place(
        &self,
        field: EditorField,
        text: &str,
        offset_utf16: usize,
        cx: &App,
    ) -> Option<EditedPlace> {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let session = self.active_session.as_ref()?.read(cx).session();
        Some(EditedPlace {
            document: workspace.active_in(self.settings_window)?,
            line: session.selection().active?,
            field,
            text: text.to_owned(),
            offset_utf16,
        })
    }

    pub(crate) fn ask_for_completions(
        &mut self,
        role: EditorTextRole,
        query: CompletionQuery,
        cx: &mut Context<Self>,
    ) {
        let place = self.edited_place(query.field, &query.text, query.caret, cx);
        let Some((offers, place)) = line_suggestions(cx).zip(place) else {
            self.state
                .tag_list_mut()
                .deliver_completions(query.request_id, Vec::new());
            return;
        };
        let rows = offers.complete(&place, query.trigger, cx);
        cx.spawn(async move |this, cx| {
            let rows = rows.await;
            this.update(cx, |this, cx| {
                let list = this.state.tag_list_mut();
                if !list.deliver_completions(query.request_id, rows) {
                    return;
                }
                if this.active_role() != role {
                    return this.close_tag_list(cx);
                }
                let caret = this.input_for(role).read(cx).caret_bounds();
                this.sync_tag_list_overlay(caret.unwrap_or_default(), cx);
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn ask_hover_text(
        &mut self,
        role: EditorTextRole,
        at_utf16: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let field = match role {
            EditorTextRole::Original => EditorField::Text,
            EditorTextRole::Translation => EditorField::Translation,
        };
        let offers = line_suggestions(cx).filter(|offers| offers.explains(field, cx));
        let text = self.input_for(role).read(cx).content().to_owned();
        let place = at_utf16.and_then(|at| self.edited_place(field, &text, at, cx));
        let Some((offers, place)) = offers.zip(place) else {
            self.state.tag_list_mut().clear_hover();
            return self.show_hover_text(cx);
        };
        let list = self.state.tag_list_mut();
        let Some(query) = list.request_hover(field, &text, place.offset_utf16, true) else {
            return;
        };
        let hover = offers.explain(&place, cx);
        cx.spawn(async move |this, cx| {
            let hover = hover.await;
            this.update(cx, |this, cx| {
                if this.state.tag_list_mut().deliver_hover(&query, hover) {
                    this.show_hover_text(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_hover_text(&mut self, cx: &mut Context<Self>) {
        let shown = self.state.tag_list().hover().map(|hover| {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", hover.text.as_str());
            args.set("arg2", hover.source.as_str());
            let i18n = self.i18n.read(cx).runtime();
            let text = SharedString::from(i18n.format("qc-notes-text-c10c16c0", &args));
            (hover.field, hover.from..hover.to, text)
        });
        for (role, field) in [
            (EditorTextRole::Original, EditorField::Text),
            (EditorTextRole::Translation, EditorField::Translation),
        ] {
            let shown = shown.clone().filter(|(on, ..)| *on == field);
            self.input_for(role).clone().update(cx, |input, cx| {
                let tip = shown.map(|(_, range, text)| ProvidedTip {
                    range: utf16_range_to_utf8(input.content(), range),
                    text,
                });
                input.set_provided_tip(tip, cx);
            });
        }
    }
}
