use std::borrow::Cow;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored, deferred, div,
    point, px, size,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    I18nEntity, I18nHandle, LocaleChanged, PanelDescriptor, PanelRegistration, active_theme,
    colour_to_rgba,
};
use hikari_theme::ThemeMetrics;

use crate::commands::CMD_SHOW_AI_REVIEW;
use crate::review::{
    AiReviewHub, FileDiffLineKind, KeptFile, PANEL_REVIEW, ReviewChangeRow, ReviewFileDetail,
    ReviewFileDiff, ReviewFileRow, ReviewHubAsk, ReviewItemDetail, ReviewItemRow, ReviewItemTitle,
    ReviewTurnRow, formatted_data_size, turns_elsewhere, turns_here,
};
use crate::widgets::{
    Button, hairline, icon_tool_button, primary_button, question, themed_icon, tip,
};
use crate::{tr_cx, tr_fmt_cx};

pub struct ReviewPanelRegistration;

impl PanelRegistration for ReviewPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_REVIEW, "review-review");
        desc.icon = Some(Cow::Borrowed("review-panel"));
        desc.preferred_placement = DockPlacement::Left;
        desc.minimum_body_hint = size(px(240.0), px(160.0));
        desc.closable = true;
        desc.floatable = true;
        desc.allowed_in_sidebar = true;
        desc.toggle_command = Some(Cow::Borrowed(CMD_SHOW_AI_REVIEW));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(ReviewPanelView::new);
        DockPanelEntry::new(meta, entity)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Confirming {
    change: Option<u64>,
    item: Option<usize>,
    edited: usize,
}

pub struct ReviewPanelView {
    focus_handle: FocusHandle,
    confirming: Option<Confirming>,
    open_file: Option<u64>,
    open_diff: Option<ReviewFileDiff>,
    keeping_file: Option<u64>,
    file_not_written: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for ReviewPanelView {}

impl Focusable for ReviewPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ReviewPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_REVIEW
    }
}

impl Panel for ReviewPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tr_cx(cx, "review-review")
    }
}

fn review_hub(cx: &App) -> Option<Entity<AiReviewHub>> {
    AiReviewHub::global(cx)
}

impl ReviewPanelView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        let mut confirming = None;
        if let Some(hub) = review_hub(cx) {
            subs.push(cx.observe(&hub, |_, _, cx| cx.notify()));
            subs.push(cx.subscribe(&hub, |this, hub, ask: &ReviewHubAsk, cx| {
                if let ReviewHubAsk::All(edited) = *ask {
                    hub.update(cx, |h, _| h.take_pending_ask());
                    this.confirming = Some(Confirming {
                        change: None,
                        item: None,
                        edited,
                    });
                    cx.notify();
                }
            }));
            if let Some(ReviewHubAsk::All(edited)) = hub.update(cx, |h, _| h.take_pending_ask()) {
                confirming = Some(Confirming {
                    change: None,
                    item: None,
                    edited,
                });
            }
        }
        Self {
            focus_handle: cx.focus_handle(),
            confirming,
            open_file: None,
            open_diff: None,
            keeping_file: None,
            file_not_written: false,
            _subs: subs,
        }
    }

    fn undo(&mut self, change: Option<u64>, item: Option<usize>, cx: &mut Context<Self>) {
        let Some(hub) = review_hub(cx) else {
            return;
        };
        let edited = hub.read(cx).edited_since(change, item, cx);
        if edited > 0 {
            self.confirming = Some(Confirming {
                change,
                item,
                edited,
            });
            cx.notify();
            return;
        }
        hub.update(cx, |h, cx| h.undo(change, item, false, cx));
    }

    fn undo_anyway(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.confirming.take() else {
            return;
        };
        if let Some(hub) = review_hub(cx) {
            hub.update(cx, |h, cx| h.undo(target.change, target.item, true, cx));
        }
        cx.notify();
    }

    fn asking(&self, change: Option<u64>, item: Option<usize>) -> bool {
        self.confirming
            .is_some_and(|c| c.change == change && c.item == item)
    }

    fn keep(&mut self, change: Option<u64>, item: Option<usize>, cx: &mut Context<Self>) {
        if let Some(hub) = review_hub(cx) {
            hub.update(cx, |h, cx| h.keep(change, item, cx));
        }
    }

    fn toggle_file(&mut self, file: u64, cx: &mut Context<Self>) {
        if self.open_file == Some(file) {
            self.open_file = None;
            self.open_diff = None;
        } else {
            self.open_file = Some(file);
            self.open_diff = review_hub(cx).and_then(|h| h.read(cx).file_diff(file));
        }
        cx.notify();
    }

    fn keep_file(&mut self, file: u64, force: bool, cx: &mut Context<Self>) {
        self.keeping_file = None;
        let Some(hub) = review_hub(cx) else {
            return;
        };
        match hub.update(cx, |h, cx| h.keep_file(file, force, cx)) {
            KeptFile::Kept => {}
            KeptFile::ChangedOnDisk => self.keeping_file = Some(file),
            KeptFile::WriteFailed => self.file_not_written = true,
        }
        cx.notify();
    }

    fn row_buttons(
        &self,
        id: (&'static str, u64, usize),
        change: Option<u64>,
        item: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let undo_label = tr_cx(cx, "review-undo");
        let keep_label = tr_cx(cx, "review-keep");
        div()
            .flex()
            .flex_row()
            .gap(px(2.0))
            .flex_shrink_0()
            .child(
                icon_tool_button(
                    SharedString::from(format!("reviewUndo-{}-{}-{}", id.0, id.1, id.2)),
                    "undo",
                    true,
                    window,
                    cx,
                )
                .tooltip(tip(undo_label))
                .on_click(cx.listener(move |this, _, _, cx| this.undo(change, item, cx))),
            )
            .child(
                icon_tool_button(
                    SharedString::from(format!("reviewKeep-{}-{}-{}", id.0, id.1, id.2)),
                    "review-keep",
                    true,
                    window,
                    cx,
                )
                .tooltip(tip(keep_label))
                .on_click(cx.listener(move |this, _, _, cx| this.keep(change, item, cx))),
            )
            .into_any_element()
    }

    fn render_item(
        &self,
        change: &ReviewChangeRow,
        item: &ReviewItemRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let change_id = change.change;
        let item_id = item.item;
        let title = item_title_text(&item.title, cx);
        let detail = match &item.detail {
            ReviewItemDetail::Text(t) => SharedString::from(t.clone()),
            ReviewItemDetail::Deleted => tr_cx(cx, "review-deleted"),
            ReviewItemDetail::New => tr_cx(cx, "review-new"),
            ReviewItemDetail::Removed => tr_cx(cx, "review-removed"),
            ReviewItemDetail::None => SharedString::default(),
        };
        let stripe = if item.edited_since {
            roles.warning()
        } else {
            roles.accent()
        };
        let mut row = div()
            .id(SharedString::from(format!(
                "reviewItem-{change_id}-{item_id}"
            )))
            .relative()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .pl(px(10.0))
            .pr(px(8.0))
            .py(px(2.0))
            .cursor_pointer()
            .hover(|s| s.bg(colour_to_rgba(roles.hover())))
            .on_click(cx.listener(move |_, _, _, cx| {
                if let Some(hub) = review_hub(cx) {
                    hub.update(cx, |h, cx| h.show(change_id, Some(item_id), cx));
                }
            }))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.0))
                    .bg(colour_to_rgba(stripe)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(title),
            )
            .child(div().flex_1().min_w_0().truncate().child(detail));
        if item.edited_since {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .text_color(colour_to_rgba(roles.warning()))
                    .child(tr_cx(cx, "review-you-edited-it-since")),
            );
        }
        row = row.child(self.row_buttons(
            ("item", change_id, item_id),
            Some(change_id),
            Some(item_id),
            window,
            cx,
        ));
        let mut block = div().w_full().flex().flex_col().child(row);
        if self.asking(Some(change_id), Some(item_id)) {
            block = block.child(self.confirm_question(
                tr_cx(cx, "review-you-changed-it-after-this"),
                false,
                cx,
            ));
        }
        block.into_any_element()
    }

    fn confirm_question(
        &self,
        text: SharedString,
        all: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut actions = Vec::new();
        if all {
            actions.push(
                Button::new("reviewUndoAllAnyway", tr_cx(cx, "review-undo-all-anyway"))
                    .on_click({
                        let this = cx.entity().downgrade();
                        move |_, _, cx| {
                            let _ = this.update(cx, |v, cx| v.undo_anyway(cx));
                        }
                    })
                    .render_plain(cx),
            );
            actions.push(
                Button::new("reviewLeaveMyEdits", tr_cx(cx, "review-leave-my-edits"))
                    .on_click({
                        let this = cx.entity().downgrade();
                        move |_, _, cx| {
                            let _ = this.update(cx, |v, cx| {
                                v.confirming = None;
                                if let Some(hub) = review_hub(cx) {
                                    hub.update(cx, |h, cx| h.undo(None, None, false, cx));
                                }
                                cx.notify();
                            });
                        }
                    })
                    .render_plain(cx),
            );
        } else {
            actions.push(
                Button::new("reviewUndoAnyway", tr_cx(cx, "review-undo-anyway"))
                    .on_click({
                        let this = cx.entity().downgrade();
                        move |_, _, cx| {
                            let _ = this.update(cx, |v, cx| v.undo_anyway(cx));
                        }
                    })
                    .render_plain(cx),
            );
        }
        actions.push(
            Button::new("reviewConfirmCancel", tr_cx(cx, "review-cancel"))
                .on_click({
                    let this = cx.entity().downgrade();
                    move |_, _, cx| {
                        let _ = this.update(cx, |v, cx| {
                            v.confirming = None;
                            cx.notify();
                        });
                    }
                })
                .render_plain(cx),
        );
        question(text, actions, cx).into_any_element()
    }

    fn render_change(
        &self,
        change: &ReviewChangeRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let change_id = change.change;
        let mut block = div().w_full().flex().flex_col();
        if change.child {
            let mut args = FluentArgs::new();
            args.set("arg1", change.caller.as_str());
            block = block.child(
                div()
                    .mt(px(4.0))
                    .truncate()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_fmt_cx(cx, "review-sub-agent", &args)),
            );
        }
        let mut by_args = FluentArgs::new();
        by_args.set("arg1", change.caller.as_str());
        let by = tr_fmt_cx(cx, "review-by", &by_args);
        let mut head = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .min_h(px(24.0))
            .child(
                div()
                    .id(SharedString::from(format!("reviewChangeName-{change_id}")))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .tooltip(tip(by))
                    .child(SharedString::from(change.name.clone())),
            );
        if change.waiting > 0 {
            head = head.child(self.row_buttons(
                ("change", change_id, 0),
                Some(change_id),
                None,
                window,
                cx,
            ));
        }
        block = block.child(head);
        if self.asking(Some(change_id), None) {
            let mut args = FluentArgs::new();
            args.set("count", self.confirming.map_or(0, |c| c.edited) as i64);
            block = block.child(self.confirm_question(
                tr_fmt_cx(cx, "review-you-changed-line-s-after", &args),
                false,
                cx,
            ));
        }
        if change.waiting == 0 {
            block = block.child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "review-all-kept-or-undone")),
            );
        }
        for item in &change.items {
            block = block.child(self.render_item(change, item, window, cx));
        }
        block.into_any_element()
    }

    fn render_file(
        &self,
        file: &ReviewFileRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let file_id = file.file;
        let open = self.open_file == Some(file_id);
        let detail = file_detail_text(&file.detail, cx);
        let detail = if file.changed_on_disk {
            let mut args = FluentArgs::new();
            args.set("arg1", detail.to_string());
            tr_fmt_cx(cx, "review-changed-on-disk-since", &args)
        } else {
            detail
        };
        let mut by_args = FluentArgs::new();
        by_args.set("arg1", file.caller.as_str());
        let stripe = if file.changed_on_disk {
            roles.warning()
        } else {
            roles.accent()
        };
        let mut row = div()
            .id(SharedString::from(format!("reviewFile-{file_id}")))
            .relative()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .pl(px(10.0))
            .pr(px(8.0))
            .py(px(2.0))
            .cursor_pointer()
            .tooltip(tip(tr_fmt_cx(cx, "review-by", &by_args)))
            .hover(|s| s.bg(colour_to_rgba(roles.hover())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(file_id, cx)))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.0))
                    .bg(colour_to_rgba(stripe)),
            )
            .child(themed_icon(
                if file.is_new {
                    "review-new-file"
                } else {
                    "review-file"
                },
                16.0,
                true,
                window,
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .child(SharedString::from(file.path.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(colour_to_rgba(if file.changed_on_disk {
                                roles.warning()
                            } else {
                                roles.muted()
                            }))
                            .child(detail),
                    ),
            );
        if open {
            row = row.bg(colour_to_rgba(roles.select()));
        }
        let undo_label = tr_cx(cx, "review-undo");
        let keep_label = tr_cx(cx, "review-keep");
        row = row.child(
            div()
                .flex()
                .flex_row()
                .gap(px(2.0))
                .flex_shrink_0()
                .child(
                    icon_tool_button(
                        SharedString::from(format!("reviewFileUndo-{file_id}")),
                        "undo",
                        true,
                        window,
                        cx,
                    )
                    .tooltip(tip(undo_label))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(hub) = review_hub(cx) {
                            hub.update(cx, |h, cx| h.undo_file(file_id, cx));
                        }
                    })),
                )
                .child(
                    icon_tool_button(
                        SharedString::from(format!("reviewFileKeep-{file_id}")),
                        "review-keep",
                        true,
                        window,
                        cx,
                    )
                    .tooltip(tip(keep_label))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.keep_file(file_id, false, cx)),
                    ),
                ),
        );
        let mut block = div().w_full().flex().flex_col().child(row);
        if self.keeping_file == Some(file_id) {
            let actions = vec![
                Button::new("reviewKeepFileAnyway", tr_cx(cx, "review-keep-anyway"))
                    .on_click({
                        let this = cx.entity().downgrade();
                        move |_, _, cx| {
                            let _ = this.update(cx, |v, cx| v.keep_file(file_id, true, cx));
                        }
                    })
                    .render_plain(cx),
                Button::new("reviewKeepFileCancel", tr_cx(cx, "review-cancel"))
                    .on_click({
                        let this = cx.entity().downgrade();
                        move |_, _, cx| {
                            let _ = this.update(cx, |v, cx| {
                                v.keeping_file = None;
                                cx.notify();
                            });
                        }
                    })
                    .render_plain(cx),
            ];
            block = block.child(question(
                tr_cx(cx, "review-the-file-changed-on-disk"),
                actions,
                cx,
            ));
        }
        if open {
            let mut pane = div()
                .ml(px(10.0))
                .p(px(4.0))
                .bg(colour_to_rgba(roles.raised()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .rounded(px(ThemeMetrics::RADIUS))
                .flex()
                .flex_col();
            match &self.open_diff {
                Some(diff) if !diff.text => {
                    pane = pane.child(
                        div()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_cx(cx, "review-not-a-text-file-or")),
                    );
                }
                Some(diff) => {
                    for (kind, text) in &diff.lines {
                        let (ink, bg, strike) = match kind {
                            FileDiffLineKind::Same | FileDiffLineKind::Gap => {
                                (roles.muted(), None, false)
                            }
                            FileDiffLineKind::Removed => {
                                (roles.text(), Some(roles.danger().with_alpha(56)), true)
                            }
                            FileDiffLineKind::Added => {
                                (roles.text(), Some(roles.success().with_alpha(56)), false)
                            }
                        };
                        let shown = if *kind == FileDiffLineKind::Gap {
                            "⋯".to_owned()
                        } else {
                            text.clone()
                        };
                        let mut line = div()
                            .w_full()
                            .truncate()
                            .font_family("monospace")
                            .text_color(colour_to_rgba(ink))
                            .child(SharedString::from(shown));
                        if let Some(bg) = bg {
                            line = line.bg(colour_to_rgba(bg));
                        }
                        if strike {
                            line = line.line_through();
                        }
                        pane = pane.child(line);
                    }
                }
                None => {}
            }
            block = block.child(pane);
        }
        block.into_any_element()
    }

    fn render_turn(
        &self,
        turn: &ReviewTurnRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let turn_id = turn.turn;
        let mut args = FluentArgs::new();
        args.set("arg1", turn.number as i64);
        let mut block = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(8.0))
            .mt(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(themed_icon("checkpoint", 16.0, true, window, cx))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::BOLD)
                            .child(tr_fmt_cx(cx, "review-turn", &args)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(turn.label.clone())),
                    )
                    .child(
                        Button::new(
                            SharedString::from(format!("reviewRestore-{turn_id}")),
                            tr_cx(cx, "review-restore-checkpoint"),
                        )
                        .icon("checkpoint")
                        .enabled(turn.restorable)
                        .on_click({
                            let this = cx.entity().downgrade();
                            move |_, _, cx| {
                                let _ = this.update(cx, |_, cx| {
                                    crate::restore_dialog::open_restore_checkpoint(turn_id, cx)
                                });
                            }
                        })
                        .render(window, cx),
                    ),
            );
        for change in &turn.changes {
            block = block.child(self.render_change(change, window, cx));
        }
        for file in &turn.files {
            block = block.child(self.render_file(file, window, cx));
        }
        block.into_any_element()
    }

    fn render_file_not_written(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.file_not_written {
            return None;
        }
        let roles = active_theme(cx).roles;
        let viewport = window.viewport_size();
        let body = div()
            .id("reviewFileNotWritten")
            .occlude()
            .w(px(420.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(16.0))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .items_center()
                    .child(themed_icon("notice-error", 16.0, true, window, cx))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(tr_cx(cx, "review-the-file-couldn-t-be")),
                    ),
            )
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "review-it-stays-in-the-review")),
            )
            .child(div().flex().flex_row().justify_end().child(
                primary_button("reviewFileNotWrittenOk", "OK", true, cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.file_not_written = false;
                        cx.notify();
                    },
                )),
            ));
        Some(
            deferred(
                anchored().position(point(px(0.0), px(0.0))).child(
                    div()
                        .w(viewport.width)
                        .h(viewport.height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(colour_to_rgba(roles.background().with_alpha(110)))
                        .child(body),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl Button {
    pub(crate) fn render_plain(self, cx: &App) -> AnyElement {
        self.render_without_icon(cx).into_any_element()
    }
}

pub(crate) fn item_title_text(title: &ReviewItemTitle, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    match title {
        ReviewItemTitle::DeletedLine => tr_cx(cx, "review-deleted-line"),
        ReviewItemTitle::Line => tr_cx(cx, "review-line-24de805a"),
        ReviewItemTitle::LineAt(row) => {
            args.set("arg1", *row as i64);
            tr_fmt_cx(cx, "review-line-11b8d75f", &args)
        }
        ReviewItemTitle::NewLineAt(row) => {
            args.set("arg1", *row as i64);
            tr_fmt_cx(cx, "review-new-line", &args)
        }
        ReviewItemTitle::Style(key) => {
            args.set("arg1", key.as_str());
            tr_fmt_cx(cx, "review-style", &args)
        }
        ReviewItemTitle::Info(key) => {
            args.set("arg1", key.as_str());
            tr_fmt_cx(cx, "review-script-info", &args)
        }
    }
}

pub(crate) fn file_detail_text(detail: &ReviewFileDetail, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    match detail {
        ReviewFileDetail::ChangedBytes(bytes) => {
            args.set("arg1", formatted_data_size(*bytes));
            tr_fmt_cx(cx, "review-changed", &args)
        }
        ReviewFileDetail::NewBytes(bytes) => {
            args.set("arg1", formatted_data_size(*bytes));
            tr_fmt_cx(cx, "review-new-file", &args)
        }
        ReviewFileDetail::NewLines(lines) => {
            args.set("count", *lines as i64);
            tr_fmt_cx(cx, "review-new-file-line-s", &args)
        }
        ReviewFileDetail::Changed { added, removed } => {
            args.set("arg1", *added as i64);
            args.set("arg2", *removed as i64);
            tr_fmt_cx(cx, "review-changed-lines", &args)
        }
    }
}

impl Render for ReviewPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let root = div()
            .id("reviewPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()));
        let Some(hub) = review_hub(cx) else {
            return root;
        };
        if !hub.read(cx).on() {
            return root;
        }
        let turns = hub.read(cx).turns(cx);
        let waiting = hub.read(cx).waiting(cx);
        let here = turns_here(&turns);
        let elsewhere = turns_elsewhere(&turns);
        let title = AiReviewHub::target_title(cx);

        let waiting_text = if waiting > 0 {
            let mut args = FluentArgs::new();
            args.set("count", waiting as i64);
            tr_fmt_cx(cx, "review-change-s-to-review", &args)
        } else {
            tr_cx(cx, "review-nothing-to-review")
        };
        let header = div()
            .flex_shrink_0()
            .m(px(8.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .id("reviewWaiting")
                    .truncate()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(waiting_text),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        Button::new("reviewUndoAll", tr_cx(cx, "review-undo-all"))
                            .icon("undo")
                            .enabled(waiting > 0)
                            .on_click({
                                let this = cx.entity().downgrade();
                                move |_, _, cx| {
                                    let _ = this.update(cx, |v, cx| v.undo(None, None, cx));
                                }
                            })
                            .render(window, cx),
                    )
                    .child(
                        Button::new("reviewKeepAll", tr_cx(cx, "review-keep-all"))
                            .icon("review-keep")
                            .highlighted(true)
                            .enabled(waiting > 0)
                            .on_click({
                                let this = cx.entity().downgrade();
                                move |_, _, cx| {
                                    let _ = this.update(cx, |v, cx| v.keep(None, None, cx));
                                }
                            })
                            .render(window, cx),
                    ),
            );

        let mut list = div()
            .id("reviewScroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .pb(px(8.0));
        for turn in &here {
            list = list.child(self.render_turn(turn, window, cx));
        }
        if self.asking(None, None) {
            list = list.child(div().m(px(8.0)).child(self.confirm_question(
                tr_cx(cx, "review-you-edited-some-of-these"),
                true,
                cx,
            )));
        }
        if here.is_empty() {
            list = list.child(
                div()
                    .m(px(8.0))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "review-changes-the-ai-makes-to")),
            );
        }

        let mut root = root.child(header).child(hairline(cx)).child(list);

        if !elsewhere.is_empty() {
            let mut section = div()
                .flex_shrink_0()
                .m(px(8.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_cx(cx, "review-also-to-review")),
                );
            for row in &elsewhere {
                let document: DocumentId = row.document;
                let mut args = FluentArgs::new();
                args.set("count", row.waiting as i64);
                section = section.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::BOLD)
                                .child(SharedString::from(row.title.clone())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_color(colour_to_rgba(roles.muted()))
                                .child(tr_fmt_cx(cx, "review-change-s", &args)),
                        )
                        .child(
                            Button::new(
                                SharedString::from(format!("reviewGoToTab-{}", document.0)),
                                tr_cx(cx, "review-go-to-tab"),
                            )
                            .icon("tab-switch")
                            .on_click(move |_, _, cx| {
                                if let Some(hub) = review_hub(cx) {
                                    hub.update(cx, |h, cx| h.go_to_tab(document, cx));
                                }
                            })
                            .render(window, cx),
                        ),
                );
            }
            root = root.child(hairline(cx)).child(section);
        }
        if let Some(message) = self.render_file_not_written(window, cx) {
            root = root.child(message);
        }
        root
    }
}
