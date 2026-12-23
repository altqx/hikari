use std::sync::Arc;

use gpui::{Context, Div, ParentElement as _, Styled as _, Window, div, px};
use hikari_matroska::mux::MuxPlan;
use hikari_matroska::mux::in_place::{can_edit_in_place, edit_in_place};
use hikari_shell::controls::Button;

use super::window::{MuxWindow, Stage};
use super::{CountedMux, on_own_thread};
use crate::lifecycle::dialog_window::{palette, tr};

impl MuxWindow {
    pub(super) fn in_place_row(&self, plan: &MuxPlan, cx: &Context<Self>) -> Div {
        let video = self.video.as_ref();
        let fits = video.is_some_and(|video| can_edit_in_place(plan, &video.source));
        let has_tool = self.tools.as_ref().is_some_and(|t| t.mkvpropedit.is_some());
        let weak = cx.entity().downgrade();
        let edit = Button::new("mux-edit-in-place", tr(cx, "matroska-mux-edit-in-place"))
            .disabled(!fits || !has_tool || !self.can_mux(plan, cx))
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.problem = None;
                    this.stage = Stage::AskingToEditInPlace;
                    cx.notify();
                });
            });
        let why_not = (!fits).then(|| tr(cx, "matroska-mux-needs-full-mux"));
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(edit)
            .child(div().text_color(palette(cx).muted).children(why_not))
    }

    pub(super) fn edit_in_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let plan = self.current_plan(cx);
        let (Some(video), Some(tools)) = (&self.video, self.tools.clone()) else {
            return;
        };
        let (file, source) = (video.file.clone(), video.source.clone());
        let script = Arc::clone(&self.script);
        self.stage = Stage::EditingInPlace;
        let edited = on_own_thread(move || {
            let _keep_until_done = (script, CountedMux::new());
            edit_in_place(&tools, &plan, &file, &source)
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(edited) = edited.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.finish(edited);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
