use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, IntoElement, Render, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_theme::{TypeRole, UiFontStyled as _};

use crate::adapters::I18nEntity;
use crate::controls::{
    Button, ControlColours, FieldInput, ScrollBar, Segment, SegmentedButtons, TextField,
    label_width, rgba,
};
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::overlays::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, Modality, open_dialog_window,
};

const NAME_WIDTH: f32 = 120.0;
const DIFFERENCE_WIDTH: f32 = 150.0;
const HEADER_HEIGHT: f32 = 28.0;
const ROW_HEIGHT: f32 = 44.0;
const TEXT_WIDTH: f32 = 640.0;
const NEW_NAME_WIDTH: f32 = 120.0;
const GAP: f32 = 10.0;

/// What to do with one item in a [`open_clash_review`] window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClashAction {
    Merge,
    #[default]
    Replace,
    Rename,
    Skip,
}

impl ClashAction {
    const fn label(self) -> &'static str {
        match self {
            Self::Merge => "main-window-merge",
            Self::Replace => "main-window-replace",
            Self::Rename => "main-window-rename",
            Self::Skip => "main-window-skip",
        }
    }
}

/// One item whose name the destination already has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClashRow {
    pub name: SharedString,
    /// Which of several items of the same name this is.
    pub occurrence: usize,
    pub difference: SharedString,
    /// The free name offered when the user picks Rename.
    pub suggestion: SharedString,
}

/// The answer for one [`ClashRow`]; `new_name` counts only for [`ClashAction::Rename`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClashRowResult {
    pub name: SharedString,
    pub occurrence: usize,
    pub action: ClashAction,
    pub new_name: String,
}

/// The Apply button's text for the number of items that will be written.
pub type ClashAcceptText = Rc<dyn Fn(usize) -> SharedString>;

/// Whether a new name is taken, given the new names of the other renamed rows.
pub type ClashNameTaken = Rc<dyn Fn(&str, &[&str], &App) -> bool>;

/// One result per row in order, or `None` when cancelled.
pub type ClashReviewCallback = Box<dyn FnOnce(Option<Vec<ClashRowResult>>, &mut Window, &mut App)>;

/// The options of qt-final's `ClashReview.review()`.
pub struct ClashReviewSpec {
    pub dialog_id: String,
    pub title: SharedString,
    pub text: SharedString,
    pub detail: SharedString,
    pub rows: Vec<ClashRow>,
    /// Items without a clash, which are written whatever the user picks.
    pub added: usize,
    /// The action every row starts with.
    pub action: ClashAction,
    pub can_merge: bool,
    pub can_rename: bool,
    /// Whether a new name may contain a comma, which ASS style names can't.
    pub allow_commas: bool,
    /// "Name" when unset.
    pub name_heading: Option<SharedString>,
    /// "Difference" when unset.
    pub difference_heading: Option<SharedString>,
    /// "Apply" when unset.
    pub accept_text: Option<ClashAcceptText>,
    pub name_taken: Option<ClashNameTaken>,
}

impl ClashReviewSpec {
    pub fn new(
        dialog_id: impl Into<String>,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        rows: Vec<ClashRow>,
    ) -> Self {
        Self {
            dialog_id: dialog_id.into(),
            title: title.into(),
            text: text.into(),
            detail: SharedString::default(),
            rows,
            added: 0,
            action: ClashAction::Replace,
            can_merge: false,
            can_rename: true,
            allow_commas: false,
            name_heading: None,
            difference_heading: None,
            accept_text: None,
            name_taken: None,
        }
    }

    fn actions(&self) -> Vec<ClashAction> {
        [
            (self.can_merge, ClashAction::Merge),
            (true, ClashAction::Replace),
            (self.can_rename, ClashAction::Rename),
            (true, ClashAction::Skip),
        ]
        .into_iter()
        .filter_map(|(offered, action)| offered.then_some(action))
        .collect()
    }
}

struct Row {
    clash: ClashRow,
    action: ClashAction,
    new_name: SharedString,
    field: Option<(Entity<InputState>, Subscription)>,
}

struct ClashReview {
    i18n: Entity<I18nEntity>,
    text: SharedString,
    detail: SharedString,
    actions: Vec<ClashAction>,
    rows: Vec<Row>,
    added: usize,
    allow_commas: bool,
    name_heading: Option<SharedString>,
    difference_heading: Option<SharedString>,
    accept_text: Option<ClashAcceptText>,
    name_taken: Option<ClashNameTaken>,
    callback: Option<ClashReviewCallback>,
    handle: Option<DialogWindowHandle>,
    apply_focus: FocusHandle,
    scroll: ScrollHandle,
}

/// qt-final's `ClashReview`: asks what to do with each item whose name the destination already has.
/// Returns whether it opened; `window` must render a [`DialogHost`](crate::DialogHost).
pub fn open_clash_review(
    spec: ClashReviewSpec,
    i18n: Entity<I18nEntity>,
    window: &mut Window,
    cx: &mut App,
    callback: impl FnOnce(Option<Vec<ClashRowResult>>, &mut Window, &mut App) + 'static,
) -> bool {
    let actions = spec.actions();
    let view = cx.new(|cx| ClashReview {
        i18n,
        text: spec.text,
        detail: spec.detail,
        actions,
        added: spec.added,
        allow_commas: spec.allow_commas,
        name_heading: spec.name_heading,
        difference_heading: spec.difference_heading,
        accept_text: spec.accept_text,
        rows: spec
            .rows
            .into_iter()
            .map(|clash| Row {
                action: spec.action,
                new_name: clash.suggestion.clone(),
                clash,
                field: None,
            })
            .collect(),
        name_taken: spec.name_taken,
        callback: Some(Box::new(callback)),
        handle: None,
        apply_focus: cx.focus_handle().tab_stop(true),
        scroll: ScrollHandle::new(),
    });
    let (enter, accept, reject) = (view.downgrade(), view.clone(), view.clone());
    let mut dialog = DialogWindowSpec::new(spec.dialog_id, spec.title);
    dialog.modality = Modality::Window;
    dialog.resizable = true;
    dialog.default_button = Some(view.read(cx).apply_focus.clone());
    dialog.on_enter = Some(Rc::new(move |_, cx| {
        enter.update(cx, |view, cx| view.apply(cx)).ok();
    }));
    dialog.on_accept = Some(Rc::new(move |window, cx| {
        answer(&accept, true, window, cx);
    }));
    dialog.on_reject = Some(Rc::new(move |window, cx| {
        answer(&reject, false, window, cx);
    }));
    let handle = open_dialog_window(window, cx, view.clone(), dialog);
    let opened = handle.is_some();
    view.update(cx, |view, _| view.handle = handle);
    opened
}

fn answer(view: &Entity<ClashReview>, accepted: bool, window: &mut Window, cx: &mut App) {
    let (callback, choices) = view.update(cx, |view, _| {
        let choices = accepted.then(|| {
            view.rows
                .iter()
                .map(|row| ClashRowResult {
                    name: row.clash.name.clone(),
                    occurrence: row.clash.occurrence,
                    action: row.action,
                    new_name: row.new_name.trim().to_owned(),
                })
                .collect()
        });
        (view.callback.take(), choices)
    });
    if let Some(callback) = callback {
        callback(choices, window, cx);
    }
}

impl ClashReview {
    fn word(&self, key: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(key).into_owned().into()
    }

    /// Wide enough for a row that asks for a new name, whatever the action words' length.
    fn natural_width(&self, window: &Window, cx: &App) -> f32 {
        if !self.actions.contains(&ClashAction::Rename) {
            return TEXT_WIDTH;
        }
        let actions =
            SegmentedButtons::new("clashActionWidth", self.segments(cx), 0).least_width(window);
        let mut columns = vec![NAME_WIDTH, DIFFERENCE_WIDTH, actions, NEW_NAME_WIDTH];
        if self.name_taken.is_some() {
            let taken = self.word("main-window-already-exists", cx);
            columns.push(label_width(&taken, FontWeight::NORMAL, window));
        }
        let gaps = GAP * (columns.len() + 1) as f32;
        let borders = 2.0;
        (columns.iter().sum::<f32>() + gaps + borders).max(TEXT_WIDTH)
    }

    fn word_for(&self, key: &str, name: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", name);
        self.i18n.read(cx).format(key, &args).into()
    }

    fn renamed(&self, index: usize) -> Option<&str> {
        let row = &self.rows[index];
        (row.action == ClashAction::Rename).then(|| row.new_name.trim())
    }

    fn taken(&self, index: usize, cx: &App) -> bool {
        let (Some(taken), Some(name)) = (&self.name_taken, self.renamed(index)) else {
            return false;
        };
        let others: Vec<&str> = (0..self.rows.len())
            .filter(|other| *other != index)
            .filter_map(|other| self.renamed(other))
            .collect();
        !name.is_empty() && taken(name, &others, cx)
    }

    fn complete(&self, cx: &App) -> bool {
        (0..self.rows.len()).all(|index| {
            self.renamed(index)
                .is_none_or(|name| !name.is_empty() && !self.taken(index, cx))
        })
    }

    fn written(&self) -> usize {
        let kept = self.rows.iter().filter(|r| r.action != ClashAction::Skip);
        self.added + kept.count()
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.complete(cx)
            && let Some(handle) = self.handle.clone()
        {
            handle.accept(cx);
        }
    }

    fn set_action(
        &mut self,
        index: usize,
        action: ClashAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = &mut self.rows[index];
        row.action = action;
        if action == ClashAction::Rename && row.field.is_none() {
            let name = row.new_name.clone();
            let state = cx.new(|cx| InputState::new(window, cx).default_value(name));
            let changes = cx.subscribe(&state, move |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.rows[index].new_name = state.read(cx).value();
                    cx.notify();
                }
            });
            row.field = Some((state, changes));
        }
        cx.notify();
    }

    fn segments(&self, cx: &App) -> Vec<Segment> {
        self.actions
            .iter()
            .map(|action| Segment::new(self.word(action.label(), cx)))
            .collect()
    }

    fn row(
        &self,
        index: usize,
        colours: &ControlColours,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let row = &self.rows[index];
        let current = self.actions.iter().position(|a| *a == row.action);
        let allow_commas = self.allow_commas;
        let this = cx.entity().downgrade();
        let actions = SegmentedButtons::new(
            ("clashAction", index),
            self.segments(cx),
            current.unwrap_or(usize::MAX),
        )
        .aria_label(self.word_for("main-window-action-for", &row.clash.name, cx))
        .on_activate(move |action, window, cx| {
            this.update(cx, |view, cx| {
                let action = view.actions[action];
                view.set_action(index, action, window, cx);
            })
            .ok();
        });
        let field = row
            .field
            .as_ref()
            .filter(|_| row.action == ClashAction::Rename)
            .map(|(state, _)| {
                div().flex_1().min_w(px(NEW_NAME_WIDTH)).child(
                    TextField::new(("clashName", index), state)
                        .aria_label(self.word_for("main-window-new-name-for", &row.clash.name, cx))
                        .filter(move |text| {
                            if !allow_commas && text.contains(',') {
                                FieldInput::Invalid
                            } else {
                                FieldInput::Acceptable
                            }
                        }),
                )
            });
        div()
            .flex_none()
            .h(px(ROW_HEIGHT))
            .px(px(GAP))
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .items_center()
            .gap(px(GAP))
            .when(index > 0, |line| {
                line.border_t_1().border_color(rgba(colours.line))
            })
            .child(
                div()
                    .w(px(NAME_WIDTH))
                    .flex_none()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(row.clash.name.clone()),
            )
            .child(
                div()
                    .w(px(DIFFERENCE_WIDTH))
                    .flex_none()
                    .truncate()
                    .text_color(rgba(colours.muted))
                    .child(row.clash.difference.clone()),
            )
            .child(div().flex_none().child(actions))
            .children(field)
            .when(self.taken(index, cx), |line| {
                line.child(
                    div()
                        .flex_none()
                        .text_color(rgba(colours.warning))
                        .child(self.word("main-window-already-exists", cx)),
                )
            })
    }
}

impl DialogContent for ClashReview {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cancel = self.word("main-window-cancel", cx);
        let accept = match &self.accept_text {
            Some(text) => text(self.written()),
            None => self.word("main-window-apply", cx),
        };
        vec![
            Button::new("clashReviewApply", accept)
                .primary()
                .disabled(!self.complete(cx))
                .track_focus(&self.apply_focus)
                .on_click(cx.listener(|view, _, _, cx| view.apply(cx)))
                .into_any_element(),
            Button::new("clashReviewCancel", cancel)
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(handle) = view.handle.clone() {
                        handle.reject(cx);
                    }
                }))
                .into_any_element(),
        ]
    }
}

impl Render for ClashReview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dir = self.i18n.read(cx).direction();
        let shared = self
            .rows
            .first()
            .map(|row| row.action)
            .filter(|first| self.rows.iter().all(|row| row.action == *first));
        let every = self.actions.iter().position(|a| Some(*a) == shared);
        let this = cx.entity().downgrade();
        let all = SegmentedButtons::new(
            "clashReviewAll",
            self.segments(cx),
            every.unwrap_or(usize::MAX),
        )
        .aria_label(self.word("main-window-action-for-every-row", cx))
        .on_activate(move |action, window, cx| {
            this.update(cx, |view, cx| {
                let action = view.actions[action];
                for index in 0..view.rows.len() {
                    view.set_action(index, action, window, cx);
                }
            })
            .ok();
        });
        let heading = |text: &Option<SharedString>, key: &str| {
            let text = text.clone().unwrap_or_else(|| self.word(key, cx));
            div().flex_none().truncate().child(text)
        };
        let header = div()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .pl(px(10.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(10.0))
            .bg(rgba(c.raised))
            .border_b_1()
            .border_color(rgba(c.line))
            .text_color(rgba(c.muted))
            .child(heading(&self.name_heading, "main-window-name").w(px(NAME_WIDTH)))
            .child(
                heading(&self.difference_heading, "main-window-difference").w(px(DIFFERENCE_WIDTH)),
            )
            .child(heading(&None, "main-window-action"));
        let table = ROW_HEIGHT * self.rows.len() as f32 + HEADER_HEIGHT + 2.0;
        let overflows = self.scroll.max_offset().y > px(0.5);
        let rows: Vec<_> = (0..self.rows.len())
            .map(|index| self.row(index, &c, cx).into_any_element())
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_grow_1()
            .min_h_0()
            .w(px(self.natural_width(window, cx)))
            .min_w_full()
            .max_w_full()
            .gap(px(12.0))
            .child(
                div()
                    .mt(px(6.0))
                    .type_role(TypeRole::DIALOG_TITLE, cx)
                    .text_align_for(dir)
                    .child(self.text.clone()),
            )
            .when(!self.detail.is_empty(), |body| {
                body.child(
                    div()
                        .mt(px(-6.0))
                        .text_color(rgba(c.muted))
                        .text_align_for(dir)
                        .child(self.detail.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(10.0))
                    .child(self.word("main-window-all", cx))
                    .child(all),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_grow_1()
                    .h(px(table.min(320.0)))
                    .min_h(px(table.min(120.0)))
                    .bg(rgba(c.field))
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(header)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("clashReviewRows")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .flex()
                                    .flex_col()
                                    .children(rows),
                            )
                            .when(overflows, |list| {
                                list.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .child(ScrollBar::vertical("clashReviewBar", &self.scroll)),
                                )
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::TestAppContext;

    use super::*;
    use crate::DialogHost;
    use crate::theme_bridge::ensure_theme_initialized;

    #[gpui::test]
    fn the_window_has_room_for_a_new_name_and_answers_once_it_closed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ensure_theme_initialized(cx);
            gpui_component::init(cx);
        });
        let i18n = cx.new(|_| I18nEntity::bundled());
        let host_i18n = i18n.clone();
        let (host, cx) = cx.add_window_view(|_, _| DialogHost::new(host_i18n));
        let answers = Rc::new(RefCell::new(Vec::new()));
        let mut widths = Vec::new();
        for button in [Some("apply"), None] {
            let (i18n, answers) = (i18n.clone(), answers.clone());
            cx.update(|window, cx| {
                let row = ClashRow {
                    name: "Glow".into(),
                    suggestion: "Glow (2)".into(),
                    ..ClashRow::default()
                };
                let mut spec = ClashReviewSpec::new("clashes", "Copy", "Taken", vec![row]);
                spec.can_rename = button.is_some();
                if spec.can_rename {
                    spec.action = ClashAction::Rename;
                }
                assert!(open_clash_review(
                    spec,
                    i18n,
                    window,
                    cx,
                    move |answer, _, _| {
                        answers.borrow_mut().push(answer);
                    }
                ));
            });
            cx.run_until_parked();
            let card = host.read_with(cx, |host, _| host.last_card_bounds().unwrap());
            widths.push(card.size.width);
            host.update(cx, |host, cx| host.choose(button, cx));
            cx.run_until_parked();
        }
        assert!(widths[0] > widths[1], "{widths:?}");
        let answers = answers.borrow();
        let renamed = answers[0].as_ref().unwrap();
        assert_eq!(renamed[0].action, ClashAction::Rename);
        assert_eq!(renamed[0].new_name, "Glow (2)");
        assert_eq!(answers[1], None);
    }
}
