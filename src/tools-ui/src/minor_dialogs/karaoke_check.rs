use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit::Role, div, px,
};
use hikari_ass::{KaraokeProblem, KaraokeProblemKind};
use hikari_audio_core::karaoke_check_controller::{
    KaraokeCheckRow, check_session_karaoke, show_karaoke_line,
};
use hikari_i18n::FluentValue;
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, pressed_button_colour};
use hikari_shell::{DialogContent, LocaleDirectionExt as _, colour_to_rgba, program_direction};

use super::active_session;
use super::kit::{
    self, DialogBody, Palette, button, list_bar, list_frame, mirrored_row, tr, tr_args,
};

const DIALOG_ID: &str = "karaokeCheck";
const LIST_HEADERS: usize = 1;

pub(super) fn open(shell: WindowId, cx: &mut App) {
    if kit::raise_if_open(DIALOG_ID, shell, cx) {
        return;
    }
    kit::open_dialog(DIALOG_ID, false, shell, cx, move |_, cx| {
        let mut this = KaraokeCheckDialog {
            shell,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            rows: Vec::new(),
            unlisted: 0,
            current: None,
        };
        this.recheck(cx);
        this
    });
}

struct Row {
    source: KaraokeCheckRow,
    check: SharedString,
    detail: SharedString,
}

struct KaraokeCheckDialog {
    shell: WindowId,
    focus: FocusHandle,
    scroll: ScrollHandle,
    rows: Vec<Row>,
    unlisted: usize,
    current: Option<usize>,
}

fn seconds(ms: i64) -> String {
    let s = ms as f64 / 1000.0;
    if ms % 10 != 0 {
        format!("{s:.3}")
    } else {
        format!("{s:.2}")
    }
}

fn syllables(problem: &KaraokeProblem, cx: &App) -> String {
    let mut list: Vec<String> = problem.syllables.iter().map(usize::to_string).collect();
    if problem.syllable_count > problem.syllables.len() {
        list.push("\u{2026}".into());
    }
    let id = if problem.syllable_count == 1 {
        "karaoke-syllable"
    } else {
        "karaoke-syllables"
    };
    tr_args(cx, id, &[("arg1", FluentValue::from(list.join(", ")))])
}

fn describe(problem: &KaraokeProblem, cx: &App) -> (SharedString, SharedString) {
    match problem.kind {
        KaraokeProblemKind::Unclosed => (
            tr(cx, "karaoke-unclosed-syllable"),
            tr(cx, "karaoke-a-karaoke-tag-has-no"),
        ),
        KaraokeProblemKind::NotForAudioEditor => (
            tr(cx, "karaoke-not-read-by-the-audio"),
            tr(cx, "karaoke-no-karaoke-tag-s-duration"),
        ),
        KaraokeProblemKind::EditorOnly => (
            tr(cx, "karaoke-other-syllables-in-the-audio"),
            tr(cx, "karaoke-the-audio-editor-splits-at"),
        ),
        KaraokeProblemKind::TotalNotDuration => (
            tr(cx, "karaoke-syllables-don-t-match-the"),
            tr_args(
                cx,
                "karaoke-the-syllables-last-s-the",
                &[
                    ("arg1", FluentValue::from(seconds(problem.total_ms))),
                    ("arg2", FluentValue::from(seconds(problem.duration_ms))),
                ],
            )
            .into(),
        ),
        KaraokeProblemKind::ZeroLength => (
            tr(cx, "karaoke-zero-length-syllable"),
            syllables(problem, cx).into(),
        ),
        KaraokeProblemKind::OutsideLine => (
            tr(cx, "karaoke-syllable-outside-the-line"),
            syllables(problem, cx).into(),
        ),
    }
}

impl KaraokeCheckDialog {
    fn recheck(&mut self, cx: &mut Context<Self>) {
        let report = active_session(self.shell, cx)
            .map(|(id, entity)| check_session_karaoke(id.0, entity.read(cx).session()))
            .unwrap_or_default();
        self.rows = report
            .rows
            .into_iter()
            .map(|source| {
                let (check, detail) = describe(&source.problem, cx);
                Row {
                    source,
                    check,
                    detail,
                }
            })
            .collect();
        self.unlisted = report.unlisted;
        self.current = None;
        cx.notify();
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        self.current = Some(index);
        self.scroll.scroll_to_item(index + LIST_HEADERS);
        let (document, line) = (row.source.document_id, row.source.line_id);
        let shown = active_session(self.shell, cx).is_some_and(|(id, entity)| {
            entity.update(cx, |s, cx| {
                s.update_session(cx, |session| {
                    show_karaoke_line(id.0, session, document, line)
                })
            })
        });
        if !shown {
            self.recheck(cx);
        }
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let next = match (ev.keystroke.key.as_str(), self.current) {
            ("down", None) | ("up", None) | ("home", _) => 0,
            ("down", Some(i)) => (i + 1).min(last),
            ("up", Some(i)) => i.saturating_sub(1),
            ("end", _) => last,
            _ => return,
        };
        cx.stop_propagation();
        self.choose(next, cx);
    }
}

impl Focusable for KaraokeCheckDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for KaraokeCheckDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "karaoke-check-karaoke")
    }

    fn natural_width(&self) -> f32 {
        688.0
    }

    fn resizable(&self) -> bool {
        true
    }

    fn initial_focus(&self, _cx: &App) -> Option<FocusHandle> {
        Some(self.focus.clone())
    }

    fn plain_initial_focus(&self) -> bool {
        true
    }

    fn press_enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.current {
            self.choose(i, cx);
        }
    }
}

impl DialogContent for KaraokeCheckDialog {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new("karaokeRecheck", tr(cx, "karaoke-re-check"))
                .icon("refresh")
                .on_click(cx.listener(|this, _, _, cx| this.recheck(cx)))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        vec![
            button(
                "karaokeClose",
                tr(cx, "main-window-close"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

impl Render for KaraokeCheckDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let dir = program_direction(cx);
        let header = (!self.rows.is_empty()).then(|| {
            mirrored_row(cx)
                .gap(px(12.0))
                .px(px(12.0))
                .py(px(4.0))
                .text_color(p.muted)
                .child(
                    div()
                        .w(px(48.0))
                        .flex_none()
                        .child(tr(cx, "karaoke-line-0fc660c8")),
                )
                .child(
                    div()
                        .w(px(190.0))
                        .flex_none()
                        .child(tr(cx, "karaoke-check")),
                )
                .child(div().flex_1().child(tr(cx, "karaoke-detail")))
        });
        let accent = colour_to_rgba(p.roles.accent());
        let pressed = colour_to_rgba(pressed_button_colour(p.roles.raised()));
        let rows = self.rows.iter().enumerate().map(|(i, row)| {
            let current = self.current == Some(i);
            let name = tr_args(
                cx,
                "karaoke-line-f27821f9",
                &[
                    ("arg1", FluentValue::from(row.source.number.to_string())),
                    ("arg2", FluentValue::from(row.check.as_ref())),
                    ("arg3", FluentValue::from(row.detail.as_ref())),
                ],
            );
            div()
                .id(("karaokeProblem", i))
                .role(Role::ListItem)
                .aria_label(name)
                .aria_selected(current)
                .relative()
                .flex()
                .flex_row_for(dir)
                .gap(px(12.0))
                .h(px(30.0))
                .items_center()
                .px(px(12.0))
                .cursor_pointer()
                .when(current, |d| {
                    d.bg(p.select).child(
                        div()
                            .absolute()
                            .end_for(dir.flipped(), px(0.0))
                            .top_0()
                            .bottom_0()
                            .w(px(3.0))
                            .bg(accent),
                    )
                })
                .when(!current, |d| d.hover(|s| s.bg(p.raised)))
                .active(move |s| s.bg(pressed))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.choose(i, cx);
                }))
                .child(
                    div()
                        .w(px(48.0))
                        .flex_none()
                        .whitespace_nowrap()
                        .child(row.source.number.to_string()),
                )
                .child(
                    div()
                        .w(px(190.0))
                        .flex_none()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(row.check.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(row.detail.clone()),
                )
        });
        let frame = list_frame(cx)
            .flex_1()
            .min_h(px(320.0))
            .relative()
            .child(
                div()
                    .id("karaokeProblems")
                    .role(Role::List)
                    .aria_label(tr(cx, "karaoke-karaoke-problems"))
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.key(ev, cx)))
                    .absolute()
                    .inset_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .children(header)
                    .children(rows),
            )
            .child(list_bar("karaokeProblemsBar", &self.scroll, cx))
            .when(self.rows.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(p.muted)
                        .child(tr(cx, "karaoke-no-karaoke-problems-found")),
                )
            });
        let unlisted = (self.unlisted > 0).then(|| {
            let text = if self.unlisted == 1 {
                tr(cx, "karaoke-1-more-problem-not-listed").to_string()
            } else {
                tr_args(
                    cx,
                    "karaoke-more-problems-not-listed-fix",
                    &[("count", FluentValue::from(self.unlisted))],
                )
            };
            div()
                .text_color(p.muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(text)
        });
        div()
            .w(px(self.body_width()))
            .min_w_full()
            .h_full()
            .flex()
            .flex_col()
            .child(
                kit::body_column(cx)
                    .flex_1()
                    .min_h_0()
                    .child(frame)
                    .children(unlisted),
            )
    }
}
