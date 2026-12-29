use std::borrow::Cow;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ListAlignment, ListOffset, ListState,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, list, prelude::FluentBuilder as _, px, size,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, ButtonKind, HkTooltip as _, ScrollBar, ToolButton, control_scope,
};
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LocaleChanged, MessageBoxSpec, MessageHost,
    NoticeSeverity, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_theme::{Colour, ThemeMetrics, UiFontStyled as _};

use crate::commands::CMD_SHOW_AI_REVIEW;
use crate::direction::{flow_row, padded};
use crate::review::{
    AiReviewHub, FileDiffLineKind, KeptFile, PANEL_REVIEW, ReviewChangeRow, ReviewElsewhereRow,
    ReviewFileDetail, ReviewFileDiff, ReviewFileRow, ReviewHubAsk, ReviewHubChanged,
    ReviewItemDetail, ReviewItemRow, ReviewItemTitle, ReviewRows, ReviewTurnRow,
    formatted_data_size,
};
use crate::widgets::{ICON_PX, hairline, item_row, question, themed_icon, tnum};
use crate::{tr_cx, tr_fmt_cx};

pub(crate) fn files_not_kept_message(cx: &App) -> MessageBoxSpec {
    MessageBoxSpec {
        title: tr_cx(cx, "review-keep-all").to_string(),
        text: tr_cx(cx, "review-some-files-weren-t-kept").to_string(),
        detail: Some(tr_cx(cx, "review-they-changed-on-disk-after").to_string()),
        severity: NoticeSeverity::Warning,
        ..MessageBoxSpec::default()
    }
}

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
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| ReviewPanelView::new(window, cx));
        DockPanelEntry::new(meta, entity)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Confirming {
    change: Option<u64>,
    item: Option<usize>,
    edited: usize,
}

impl Confirming {
    fn all(edited: usize) -> Self {
        Self {
            change: None,
            item: None,
            edited,
        }
    }
}

const ITEM_ROW_HEIGHT: f32 = 28.0;
const DRAWN_PAST_EDGE: f32 = 200.0;
const TURN_GAP: f32 = 4.0;
const TURN_TOP: f32 = 6.0;
const BLOCK_GAP: f32 = 2.0;

/// What the panel shows, read again only when the review, the target tab or a title changes.
#[derive(Debug, Default, PartialEq, Eq)]
struct Shown {
    title: String,
    waiting: usize,
    rows: ReviewRows,
}

/// One row of the panel's list, as indices into [`ReviewRows::turns`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelRow {
    Turn(usize),
    Change(usize, usize),
    Item(usize, usize, usize),
    File(usize, usize),
    UndoAllQuestion,
}

/// What a [`PanelRow`] stands for, whatever rows come and go around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKey {
    Turn(u64),
    Change(u64),
    Item(u64, usize),
    File(u64),
    Other,
}

impl RowKey {
    fn of(row: PanelRow, turns: &[ReviewTurnRow]) -> Self {
        match row {
            PanelRow::Turn(turn) => Self::Turn(turns[turn].turn),
            PanelRow::Change(turn, change) => Self::Change(turns[turn].changes[change].change),
            PanelRow::Item(turn, change, item) => {
                let change = &turns[turn].changes[change];
                Self::Item(change.change, change.items[item].item)
            }
            PanelRow::File(turn, file) => Self::File(turns[turn].files[file].file),
            PanelRow::UndoAllQuestion => Self::Other,
        }
    }
}

fn panel_rows(turns: &[ReviewTurnRow], asks_undo_all: bool) -> Vec<PanelRow> {
    let mut rows = Vec::new();
    for (t, turn) in turns.iter().enumerate() {
        rows.push(PanelRow::Turn(t));
        for (c, change) in turn.changes.iter().enumerate() {
            rows.push(PanelRow::Change(t, c));
            rows.extend((0..change.items.len()).map(|i| PanelRow::Item(t, c, i)));
        }
        rows.extend((0..turn.files.len()).map(|f| PanelRow::File(t, f)));
    }
    if asks_undo_all {
        rows.push(PanelRow::UndoAllQuestion);
    }
    rows
}

pub struct ReviewPanelView {
    focus_handle: FocusHandle,
    shown: Option<Shown>,
    list_rows: Vec<PanelRow>,
    list: ListState,
    confirming: Option<Confirming>,
    open_file: Option<u64>,
    open_diff: Option<ReviewFileDiff>,
    keeping_file: Option<u64>,
    messages: Option<Entity<MessageHost>>,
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
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
        if let Some(i18n) = &i18n {
            subs.push(cx.subscribe(i18n, |this, _, _: &LocaleChanged, cx| {
                this.follow(cx);
                cx.notify();
            }));
        }
        let mut confirming = None;
        if let Some(hub) = review_hub(cx) {
            subs.push(cx.subscribe(&hub, |this, _, _: &ReviewHubChanged, cx| this.follow(cx)));
            subs.push(cx.subscribe(&hub, |this, hub, ask: &ReviewHubAsk, cx| {
                if let ReviewHubAsk::All(edited) = *ask {
                    hub.update(cx, |h, _| h.take_pending_ask());
                    this.confirm(Some(Confirming::all(edited)), cx);
                }
            }));
            if let Some(ReviewHubAsk::All(edited)) = hub.update(cx, |h, _| h.take_pending_ask()) {
                confirming = Some(Confirming::all(edited));
            }
            subs.push(cx.observe_window_activation(window, move |_, window, cx| {
                if window.is_window_active() {
                    hub.update(cx, |hub, cx| hub.check_files(cx));
                }
            }));
        }
        let mut panel = Self {
            focus_handle: cx.focus_handle(),
            shown: None,
            list_rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(DRAWN_PAST_EDGE)),
            confirming,
            open_file: None,
            open_diff: None,
            keeping_file: None,
            messages: i18n.map(|i18n| cx.new(|cx| MessageHost::new(i18n, cx))),
            _subs: subs,
        };
        panel.follow(cx);
        panel
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let hub = review_hub(cx).filter(|hub| hub.read(cx).on());
        let shown = hub.map(|hub| {
            let hub = hub.read(cx);
            Shown {
                title: AiReviewHub::target_title(cx),
                waiting: hub.waiting(cx),
                rows: hub.rows(cx),
            }
        });
        if self.shown != shown {
            self.change_rows(|this| this.shown = shown);
            cx.notify();
        }
    }

    fn turns(&self) -> &[ReviewTurnRow] {
        self.shown.as_ref().map_or(&[], |shown| &shown.rows.turns)
    }

    /// Makes `change`, then lists the rows anew with the row at the top staying there.
    fn change_rows(&mut self, change: impl FnOnce(&mut Self)) {
        let top = self.list.logical_scroll_top();
        let row_at_top = self.list_rows.get(top.item_ix);
        let key_at_top = row_at_top.map(|row| RowKey::of(*row, self.turns()));
        change(self);
        let rows = panel_rows(self.turns(), self.asking(None, None));
        if rows == self.list_rows {
            return;
        }
        self.list_rows = rows;
        self.list
            .reset_with_uniform_height(self.list_rows.len(), px(ITEM_ROW_HEIGHT));
        let still_there = key_at_top.and_then(|key| self.row_of(key));
        self.list.scroll_to(ListOffset {
            item_ix: still_there.unwrap_or(top.item_ix.min(self.list_rows.len().saturating_sub(1))),
            offset_in_item: still_there.map_or(px(0.0), |_| top.offset_in_item),
        });
    }

    fn row_of(&self, key: RowKey) -> Option<usize> {
        let turns = self.turns();
        self.list_rows
            .iter()
            .position(|row| RowKey::of(*row, turns) == key)
    }

    fn confirm(&mut self, confirming: Option<Confirming>, cx: &mut Context<Self>) {
        self.change_rows(|this| this.confirming = confirming);
        cx.notify();
    }

    fn undo(&mut self, change: Option<u64>, item: Option<usize>, cx: &mut Context<Self>) {
        let Some(hub) = review_hub(cx) else {
            return;
        };
        let edited = hub.read(cx).edited_since(change, item, cx);
        if edited > 0 {
            let confirming = Confirming {
                change,
                item,
                edited,
            };
            self.confirm(Some(confirming), cx);
            return;
        }
        hub.update(cx, |h, cx| h.undo(change, item, false, cx));
    }

    fn undo_anyway(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.confirming else {
            return;
        };
        self.confirm(None, cx);
        if let Some(hub) = review_hub(cx) {
            hub.update(cx, |h, cx| h.undo(target.change, target.item, true, cx));
        }
    }

    fn asking(&self, change: Option<u64>, item: Option<usize>) -> bool {
        self.confirming
            .is_some_and(|c| c.change == change && c.item == item)
    }

    fn keep(&mut self, change: Option<u64>, item: Option<usize>, cx: &mut Context<Self>) {
        let Some(hub) = review_hub(cx) else {
            return;
        };
        if !hub.update(cx, |h, cx| h.keep(change, item, cx)) {
            self.tell(files_not_kept_message(cx), cx);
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
            KeptFile::WriteFailed => self.tell_file_not_written(cx),
        }
        cx.notify();
    }

    fn tell_file_not_written(&self, cx: &mut Context<Self>) {
        let message = MessageBoxSpec {
            title: tr_cx(cx, "review-keep").to_string(),
            text: tr_cx(cx, "review-the-file-couldn-t-be").to_string(),
            detail: Some(tr_cx(cx, "review-it-stays-in-the-review").to_string()),
            severity: NoticeSeverity::Error,
            ..MessageBoxSpec::default()
        };
        self.tell(message, cx);
    }

    fn tell(&self, message: MessageBoxSpec, cx: &mut Context<Self>) {
        if let Some(messages) = &self.messages {
            messages.update(cx, |messages, cx| messages.ask(message, None, cx));
        }
    }

    fn row_buttons(
        &self,
        id: &str,
        undo: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        keep: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        flow_row(cx)
            .gap(px(2.0))
            .flex_shrink_0()
            .child(
                ToolButton::new(format!("reviewUndo-{id}"), "undo", tr_cx(cx, "review-undo"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        undo(this, cx);
                    })),
            )
            .child(
                ToolButton::new(
                    format!("reviewKeep-{id}"),
                    "review-keep",
                    tr_cx(cx, "review-keep"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    keep(this, cx);
                })),
            )
    }

    fn render_item(
        &self,
        change: u64,
        item: &ReviewItemRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let roles = active_theme(cx).roles;
        let item_id = item.item;
        let title = item_title_text(&item.title, cx);
        let detail = match &item.detail {
            ReviewItemDetail::Text(t) => SharedString::from(t.clone()),
            ReviewItemDetail::Deleted => tr_cx(cx, "review-deleted"),
            ReviewItemDetail::New => tr_cx(cx, "review-new"),
            ReviewItemDetail::Removed => tr_cx(cx, "review-removed"),
            ReviewItemDetail::None => SharedString::default(),
        };
        let name = format!("{title} {detail}");
        let (row, focus) = item_row(
            format!("reviewItem-{change}-{item_id}").into(),
            name,
            window,
            cx,
        );
        self.reveal_when_tabbed_to(RowKey::Item(change, item_id), &focus, window, cx);
        let row = padded(row, 10.0, 8.0, cx)
            .gap(px(8.0))
            .py(px(2.0))
            .on_click(cx.listener(move |_, _, _, cx| {
                if let Some(hub) = review_hub(cx) {
                    hub.update(cx, |h, cx| h.show(change, Some(item_id), cx));
                }
            }))
            .child(stripe(if item.edited_since {
                roles.warning()
            } else {
                roles.accent()
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(title),
            )
            .child(div().flex_1().min_w_0().truncate().child(detail))
            .when(item.edited_since, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_color(colour_to_rgba(roles.warning()))
                        .child(tr_cx(cx, "review-you-edited-it-since")),
                )
            })
            .child(self.row_buttons(
                &format!("item-{change}-{item_id}"),
                move |this, cx| this.undo(Some(change), Some(item_id), cx),
                move |this, cx| this.keep(Some(change), Some(item_id), cx),
                cx,
            ));
        let block = div().w_full().flex().flex_col().child(row);
        if !self.asking(Some(change), Some(item_id)) {
            return block;
        }
        block.child(self.confirm_question(tr_cx(cx, "review-you-changed-it-after-this"), cx))
    }

    fn confirm_question(&self, text: SharedString, cx: &mut Context<Self>) -> Div {
        let anyway = Button::new("reviewUndoAnyway", tr_cx(cx, "review-undo-anyway"))
            .on_click(cx.listener(|this, _, _, cx| this.undo_anyway(cx)))
            .into_any_element();
        question(text, vec![anyway, self.cancel_button(cx)], cx)
    }

    fn undo_all_question(&self, cx: &mut Context<Self>) -> Div {
        let anyway = Button::new("reviewUndoAllAnyway", tr_cx(cx, "review-undo-all-anyway"))
            .on_click(cx.listener(|this, _, _, cx| this.undo_anyway(cx)))
            .into_any_element();
        let leave = Button::new("reviewLeaveMyEdits", tr_cx(cx, "review-leave-my-edits"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm(None, cx);
                if let Some(hub) = review_hub(cx) {
                    hub.update(cx, |h, cx| h.undo(None, None, false, cx));
                }
            }))
            .into_any_element();
        question(
            tr_cx(cx, "review-you-edited-some-of-these"),
            vec![anyway, leave, self.cancel_button(cx)],
            cx,
        )
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("reviewConfirmCancel", tr_cx(cx, "review-cancel"))
            .on_click(cx.listener(|this, _, _, cx| this.confirm(None, cx)))
            .into_any_element()
    }

    fn render_change(&self, change: &ReviewChangeRow, cx: &mut Context<Self>) -> Div {
        let muted = colour_to_rgba(active_theme(cx).roles.muted());
        let id = change.change;
        let mut caller = FluentArgs::new();
        caller.set("arg1", change.caller.as_str());
        let head = flow_row(cx)
            .w_full()
            .items_center()
            .gap(px(6.0))
            .min_h(px(24.0))
            .child(
                div()
                    .id(SharedString::from(format!("reviewChangeName-{id}")))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(change.name.clone()))
                    .hk_tooltip(tr_fmt_cx(cx, "review-by", &caller)),
            )
            .when(!change.items.is_empty(), |head| {
                head.child(self.row_buttons(
                    &format!("change-{id}"),
                    move |this, cx| this.undo(Some(id), None, cx),
                    move |this, cx| this.keep(Some(id), None, cx),
                    cx,
                ))
            });
        div()
            .w_full()
            .flex()
            .flex_col()
            .when(change.child, |block| {
                block.child(
                    div()
                        .mt(px(4.0))
                        .truncate()
                        .text_color(muted)
                        .child(tr_fmt_cx(cx, "review-sub-agent", &caller)),
                )
            })
            .child(head)
            .when(self.asking(Some(id), None), |block| {
                let mut args = FluentArgs::new();
                args.set("count", self.confirming.map_or(0, |c| c.edited) as i64);
                let text = tr_fmt_cx(cx, "review-you-changed-line-s-after", &args);
                block.child(self.confirm_question(text, cx))
            })
            .when(change.items.is_empty(), |block| {
                block.child(
                    div()
                        .text_color(muted)
                        .child(tr_cx(cx, "review-all-kept-or-undone")),
                )
            })
    }

    fn render_file(
        &self,
        file: &ReviewFileRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let roles = active_theme(cx).roles;
        let file_id = file.file;
        let open = self.open_file == Some(file_id);
        let mut detail = file_detail_text(&file.detail, cx);
        if file.changed_on_disk {
            let mut args = FluentArgs::new();
            args.set("arg1", detail.to_string());
            detail = tr_fmt_cx(cx, "review-changed-on-disk-since", &args);
        }
        let mut caller = FluentArgs::new();
        caller.set("arg1", file.caller.as_str());
        let icon = if file.is_new {
            "review-new-file"
        } else {
            "review-file"
        };
        let (row, focus) = item_row(
            format!("reviewFile-{file_id}").into(),
            format!("{} {detail}", file.path),
            window,
            cx,
        );
        self.reveal_when_tabbed_to(RowKey::File(file_id), &focus, window, cx);
        let (stripe_ink, detail_ink) = if file.changed_on_disk {
            (roles.warning(), roles.warning())
        } else {
            (roles.accent(), roles.muted())
        };
        let row = padded(row, 10.0, 8.0, cx)
            .gap(px(8.0))
            .py(px(2.0))
            .when(open, |row| row.bg(colour_to_rgba(roles.select())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(file_id, cx)))
            .child(stripe(stripe_ink))
            .child(themed_icon(icon, ICON_PX, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_ellipsis_middle()
                            .child(SharedString::from(file.path.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(colour_to_rgba(detail_ink))
                            .child(detail),
                    ),
            )
            .child(self.row_buttons(
                &format!("file-{file_id}"),
                move |_, cx| {
                    if let Some(hub) = review_hub(cx) {
                        hub.update(cx, |h, cx| h.undo_file(file_id, cx));
                    }
                },
                move |this, cx| this.keep_file(file_id, false, cx),
                cx,
            ))
            .hk_tooltip(tr_fmt_cx(cx, "review-by", &caller));
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(row)
            .when(self.keeping_file == Some(file_id), |block| {
                block.child(self.keep_anyway_question(file_id, cx))
            })
            .when(open, |block| {
                block.children(self.open_diff.as_ref().map(|diff| file_diff(diff, cx)))
            })
    }

    fn keep_anyway_question(&self, file: u64, cx: &mut Context<Self>) -> Div {
        let keep = Button::new("reviewKeepFileAnyway", tr_cx(cx, "review-keep-anyway"))
            .on_click(cx.listener(move |this, _, _, cx| this.keep_file(file, true, cx)))
            .into_any_element();
        let cancel = Button::new("reviewKeepFileCancel", tr_cx(cx, "review-cancel"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.keeping_file = None;
                cx.notify();
            }))
            .into_any_element();
        question(
            tr_cx(cx, "review-the-file-changed-on-disk"),
            vec![keep, cancel],
            cx,
        )
    }

    fn render_turn(&self, turn: &ReviewTurnRow, window: &Window, cx: &mut Context<Self>) -> Div {
        let turn_id = turn.turn;
        let mut args = FluentArgs::new();
        args.set("arg1", turn.number as i64);
        flow_row(cx)
            .w_full()
            .items_center()
            .gap(px(6.0))
            .child(themed_icon("checkpoint", ICON_PX, window, cx))
            .child(
                div()
                    .flex_shrink_0()
                    .font_features(tnum())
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
                .disabled(!turn.restorable)
                .on_click(move |_, _, cx| {
                    crate::restore_dialog::open_restore_checkpoint(turn_id, cx);
                }),
            )
    }

    fn render_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(&row), turns) = (self.list_rows.get(index), self.turns()) else {
            return div().into_any_element();
        };
        let in_turn = div().w_full().px(panel_padding_px());
        match row {
            PanelRow::Turn(turn) => in_turn
                .pt(px(TURN_TOP + if turn > 0 { TURN_GAP } else { 0.0 }))
                .child(self.render_turn(&turns[turn], window, cx)),
            PanelRow::Change(turn, change) => in_turn
                .pt(px(BLOCK_GAP))
                .child(self.render_change(&turns[turn].changes[change], cx)),
            PanelRow::Item(turn, change, item) => {
                let change = &turns[turn].changes[change];
                in_turn.child(self.render_item(change.change, &change.items[item], window, cx))
            }
            PanelRow::File(turn, file) => in_turn.pt(px(BLOCK_GAP)).child(self.render_file(
                &turns[turn].files[file],
                window,
                cx,
            )),
            PanelRow::UndoAllQuestion => div()
                .w_full()
                .p(panel_padding_px())
                .child(self.undo_all_question(cx)),
        }
        .into_any_element()
    }

    fn reveal_when_tabbed_to(
        &self,
        key: RowKey,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = format!("reveal-{key:?}");
        let panel = cx.weak_entity();
        let focus = focus.clone();
        window.use_keyed_state(id, cx, move |window, cx| {
            window.on_focus_in(&focus, cx, move |_, cx| {
                let _ = panel.update(cx, |panel, cx| panel.reveal(key, cx));
            })
        });
    }

    fn reveal(&mut self, key: RowKey, cx: &mut Context<Self>) {
        let Some(row) = self.row_of(key) else {
            return;
        };
        let seen = self.list.viewport_bounds();
        let is_seen = self
            .list
            .bounds_for_item(row)
            .is_some_and(|row| row.top() >= seen.top() && row.bottom() <= seen.bottom());
        if !is_seen {
            self.list.scroll_to_reveal_item(row);
            cx.notify();
        }
    }
}

fn stripe(ink: Colour) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(px(3.0))
        .bg(colour_to_rgba(ink))
}

fn file_diff(diff: &ReviewFileDiff, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    let pane = div()
        .ml(px(10.0))
        .p(px(4.0))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .rounded(px(ThemeMetrics::RADIUS))
        .flex()
        .flex_col();
    if !diff.text {
        return pane.child(
            div()
                .text_color(colour_to_rgba(roles.muted()))
                .child(tr_cx(cx, "review-not-a-text-file-or")),
        );
    }
    pane.children(diff.lines.iter().map(|(kind, text)| {
        let line = div().w_full().truncate().mono_font(cx);
        let ink = match kind {
            FileDiffLineKind::Same | FileDiffLineKind::Gap => roles.muted(),
            FileDiffLineKind::Removed | FileDiffLineKind::Added => roles.text(),
        };
        let line = line.text_color(colour_to_rgba(ink));
        match kind {
            FileDiffLineKind::Same => line.child(SharedString::from(text.clone())),
            FileDiffLineKind::Gap => line.child("⋯"),
            FileDiffLineKind::Removed => line
                .bg(colour_to_rgba(roles.danger().with_alpha(56)))
                .line_through()
                .child(SharedString::from(text.clone())),
            FileDiffLineKind::Added => line
                .bg(colour_to_rgba(roles.success().with_alpha(56)))
                .child(SharedString::from(text.clone())),
        }
    }))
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
        ReviewItemTitle::Attachment(key) => SharedString::from(key.clone()),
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

impl ReviewPanelView {
    fn render_header(&self, shown: &Shown, cx: &mut Context<Self>) -> Div {
        let waiting_text = if shown.waiting > 0 {
            let mut args = FluentArgs::new();
            args.set("count", shown.waiting as i64);
            tr_fmt_cx(cx, "review-change-s-to-review", &args)
        } else {
            tr_cx(cx, "review-nothing-to-review")
        };
        let undo_all = Button::new("reviewUndoAll", tr_cx(cx, "review-undo-all"))
            .icon("undo")
            .disabled(shown.waiting == 0)
            .on_click(cx.listener(|this, _, _, cx| this.undo(None, None, cx)));
        let keep_all = Button::new("reviewKeepAll", tr_cx(cx, "review-keep-all"))
            .icon("review-keep")
            .kind(ButtonKind::Highlighted)
            .disabled(shown.waiting == 0)
            .on_click(cx.listener(|this, _, _, cx| this.keep(None, None, cx)));
        div()
            .flex_shrink_0()
            .m(panel_padding_px())
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(shown.title.clone())),
            )
            .child(
                div()
                    .truncate()
                    .font_features(tnum())
                    .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
                    .child(waiting_text),
            )
            .child(
                flow_row(cx)
                    .mt(px(6.0))
                    .justify_end()
                    .gap(px(8.0))
                    .child(undo_all)
                    .child(keep_all),
            )
    }

    fn render_list(&self, cx: &mut Context<Self>) -> Div {
        let rows = list(self.list.clone(), cx.processor(Self::render_row));
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(rows.size_full().pb(panel_padding_px()))
            .child(ScrollBar::vertical("reviewScrollBar", &self.list).at_edge())
    }
}

fn nothing_to_review(text: SharedString) -> Div {
    let empty = EmptyStateView::new(text).with_icon("review-panel");
    div().flex_1().min_h_0().child(empty)
}

fn elsewhere_row(row: &ReviewElsewhereRow, cx: &App) -> Div {
    let document: DocumentId = row.document;
    let mut args = FluentArgs::new();
    args.set("count", row.waiting as i64);
    flow_row(cx)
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
                .font_features(tnum())
                .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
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
            }),
        )
}

fn elsewhere(rows: &[ReviewElsewhereRow], cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .m(panel_padding_px())
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
                .child(tr_cx(cx, "review-also-to-review")),
        )
        .children(rows.iter().map(|row| elsewhere_row(row, cx)))
}

impl Render for ReviewPanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let root = control_scope(div().id("reviewPanel"))
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()));
        let Some(shown) = &self.shown else {
            return root.child(nothing_to_review(tr_cx(cx, "review-nothing-to-review")));
        };
        let list = if self.list_rows.is_empty() {
            nothing_to_review(tr_cx(cx, "review-changes-the-ai-makes-to"))
        } else {
            self.render_list(cx)
        };
        let messages = self.messages.as_ref();
        root.child(self.render_header(shown, cx))
            .child(hairline(cx))
            .child(list)
            .when(!shown.rows.elsewhere.is_empty(), |root| {
                root.child(hairline(cx))
                    .child(elsewhere(&shown.rows.elsewhere, cx))
            })
            .children(messages.map(|messages| messages.read(cx).box_view().clone()))
    }
}
