use std::collections::BTreeMap;
use std::path::PathBuf;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EntityInputHandler as _,
    FocusHandle, Focusable as _, FontWeight, IntoElement, ParentElement, Render, SharedString,
    Styled, Subscription, Window, div, prelude::*, px,
};
use hikari_editor::{AssTextInput, AssTextInputEvent};
use hikari_shell::WorkspaceHandle;

use super::crash_window::{has_reports, peek, set_current_file, with_reports};
use super::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, close_window, dialog_chrome, field_box, icon,
    icon_text_button, open_dialog, palette, plain_button, primary_button, tr, tr_args,
};

const NEW_ISSUE_URL: &str = "https://github.com/altqx/hikari/issues/new/choose";
const KINDS: [&str; 3] = ["bug", "feature", "question"];
const KIND_NAMES: [&str; 3] = ["reports-bug", "reports-feature-request", "reports-question"];

struct Section {
    id: &'static str,
    title: SharedString,
    summary: SharedString,
    open: bool,
    preview: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Form,
    Finish,
}

pub(crate) struct ReportIssueWindow {
    focus: FocusHandle,
    kind: usize,
    page: Page,
    complete: bool,
    title: Entity<AssTextInput>,
    fields: [Entity<AssTextInput>; 3],
    with_log: bool,
    with_subtitle: bool,
    subtitle_name: String,
    subtitle_zip: Option<PathBuf>,
    system_open: bool,
    log_open: bool,
    _subscriptions: Vec<Subscription>,
}

fn active_subtitle_file(cx: &App) -> Option<PathBuf> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    ws.destination(ws.active_document()?).map(PathBuf::from)
}

fn copy_issue(window: &Entity<ReportIssueWindow>, cx: &mut App) {
    let (kind, title, fields, log) = window.read(cx).issue_args(cx);
    with_reports(cx, |reports, telemetry| {
        reports.copy_issue(telemetry, kind, &title, &fields, log)
    });
}

impl ReportIssueWindow {
    pub(crate) fn open(cx: &mut App) {
        if !has_reports(cx) {
            cx.open_url(NEW_ISSUE_URL);
            return;
        }
        set_current_file(active_subtitle_file(cx), cx);
        let subtitle_name = with_reports(cx, |reports, _| {
            reports.discard_attachments();
            reports.begin_issue();
            reports.subtitle_file_name()
        })
        .unwrap_or_default();
        let spec = DialogSpec {
            id: "reportIssue",
            title: tr(cx, "reports-report-an-issue"),
            width: 620.0,
            height: 560.0,
            resizable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx| {
            let title = cx.new(|cx| AssTextInput::new(tr(cx, "reports-title"), "", cx));
            let fields = [(); 3].map(|_| cx.new(|cx| AssTextInput::new("", "", cx)));
            let mut subscriptions = Vec::new();
            for (index, input) in std::iter::once(&title).chain(fields.iter()).enumerate() {
                subscriptions.push(cx.subscribe_in(
                    input,
                    window,
                    move |this: &mut ReportIssueWindow, input, event, window, cx| {
                        this.on_input(index, input, event, window, cx)
                    },
                ));
            }
            window.on_window_should_close(cx, |_, cx| {
                with_reports(cx, |reports, _| reports.discard_attachments());
                true
            });
            let focus = cx.focus_handle();
            let handle = title.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            let mut this = Self {
                focus,
                kind: 0,
                page: Page::Form,
                complete: true,
                title,
                fields,
                with_log: true,
                with_subtitle: false,
                subtitle_name,
                subtitle_zip: None,
                system_open: false,
                log_open: false,
                _subscriptions: subscriptions,
            };
            this.apply_placeholders(cx);
            this
        });
    }

    fn on_input(
        &mut self,
        index: usize,
        input: &Entity<AssTextInput>,
        event: &AssTextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AssTextInputEvent::Changed { .. } => cx.notify(),
            AssTextInputEvent::Commit { .. } | AssTextInputEvent::InsertLineBreak { .. }
                if index > 0 =>
            {
                input.update(cx, |input, cx| {
                    input.replace_text_in_range(None, "\n", window, cx)
                });
            }
            AssTextInputEvent::Commit { .. } => self.open_on_github(window, cx),
            AssTextInputEvent::TabStop { reverse } => self.move_focus(index, *reverse, window, cx),
            AssTextInputEvent::Escape => close_window(window),
            _ => {}
        }
    }

    fn visible_inputs(&self) -> Vec<Entity<AssTextInput>> {
        let shown = match KINDS[self.kind] {
            "bug" => 3,
            "feature" => 2,
            _ => 1,
        };
        std::iter::once(self.title.clone())
            .chain(self.fields.iter().take(shown).cloned())
            .collect()
    }

    fn move_focus(&self, index: usize, reverse: bool, window: &mut Window, cx: &mut App) {
        let inputs = self.visible_inputs();
        let n = inputs.len();
        let next = if reverse {
            (index + n - 1) % n
        } else {
            (index + 1) % n
        };
        let handle = inputs[next].read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    fn apply_placeholders(&mut self, cx: &mut Context<Self>) {
        let (first, second) = match KINDS[self.kind] {
            "bug" => (String::new(), String::new()),
            "feature" => (
                tr(cx, "reports-describe-the-feature").to_string(),
                tr(cx, "reports-what-are-you-trying-to").to_string(),
            ),
            _ => (
                tr(cx, "reports-ask-away-name-the-panel").to_string(),
                String::new(),
            ),
        };
        let summary = tr(cx, "reports-a-short-summary").to_string();
        self.title
            .update(cx, |input, cx| input.set_placeholder(summary, cx));
        self.fields[0].update(cx, |input, cx| input.set_placeholder(first, cx));
        self.fields[1].update(cx, |input, cx| input.set_placeholder(second, cx));
    }

    fn text(input: &Entity<AssTextInput>, cx: &App) -> String {
        input.read(cx).content().to_owned()
    }

    fn ready(&self, cx: &App) -> bool {
        !Self::text(&self.title, cx).trim().is_empty()
            && !Self::text(&self.fields[0], cx).trim().is_empty()
    }

    fn bug(&self) -> bool {
        self.kind == 0
    }

    fn issue_fields(&self, cx: &App) -> BTreeMap<String, String> {
        let ids: &[&str] = match KINDS[self.kind] {
            "bug" => &["what-happened", "steps", "expected"],
            "feature" => &["wanted", "why"],
            _ => &["question"],
        };
        ids.iter()
            .zip(&self.fields)
            .map(|(id, input)| ((*id).to_owned(), Self::text(input, cx)))
            .collect()
    }

    fn issue_args(&self, cx: &App) -> (&'static str, String, BTreeMap<String, String>, bool) {
        (
            KINDS[self.kind],
            Self::text(&self.title, cx),
            self.issue_fields(cx),
            self.bug() && self.with_log,
        )
    }

    fn open_on_github(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Form || !self.ready(cx) {
            return;
        }
        if self.bug() && self.with_subtitle && self.subtitle_zip.is_none() {
            self.subtitle_zip =
                with_reports(cx, |reports, _| reports.zip_subtitle_file()).flatten();
        }
        let (kind, title, fields, log) = self.issue_args(cx);
        let Some(result) = with_reports(cx, |reports, telemetry| {
            reports.open_issue(telemetry, kind, &title, &fields, log)
        }) else {
            return;
        };
        if !result.opened {
            return;
        }
        self.complete = result.complete;
        self.page = Page::Finish;
        cx.notify();
    }

    fn set_kind(&mut self, kind: usize, cx: &mut Context<Self>) {
        self.kind = kind;
        self.apply_placeholders(cx);
        cx.notify();
    }

    fn label(text: SharedString, top: bool) -> impl IntoElement {
        div()
            .w(px(140.0))
            .flex_none()
            .when(top, |s| s.mt(px(6.0)))
            .child(text)
    }

    fn field_row(label: SharedString, input: &Entity<AssTextInput>, height: f32) -> AnyElement {
        div()
            .flex()
            .gap(px(16.0))
            .child(Self::label(label, true))
            .child(div().flex_1().h(px(height)).child(input.clone()))
            .into_any_element()
    }

    fn kind_picker(&self, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let hover = p.hover;
        let mut segments = div()
            .flex()
            .w(px(360.0))
            .border_1()
            .border_color(p.line)
            .rounded(px(4.0))
            .overflow_hidden();
        for (index, name) in KIND_NAMES.iter().enumerate() {
            let on = index == self.kind;
            let weak = cx.entity().downgrade();
            segments = segments.child(
                div()
                    .id(("report-issue-kind", index))
                    .flex_1()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(index > 0, |s| s.border_l_1().border_color(p.line))
                    .when(on, |s| s.bg(p.accent).text_color(p.on_accent))
                    .when(!on, |s| s.hover(move |s| s.bg(hover)))
                    .child(tr(cx, name))
                    .on_click(move |_, _, cx| {
                        if let Some(this) = weak.upgrade() {
                            this.update(cx, |this, cx| this.set_kind(index, cx));
                        }
                    }),
            );
        }
        div()
            .flex()
            .gap(px(16.0))
            .items_center()
            .child(Self::label(tr(cx, "reports-kind"), false))
            .child(segments)
            .into_any_element()
    }

    fn check_box(
        &self,
        id: &'static str,
        checked: bool,
        cx: &Context<Self>,
        toggle: impl Fn(&mut Self) + 'static,
    ) -> impl IntoElement {
        let p = palette(cx);
        let weak = cx.entity().downgrade();
        div()
            .id(id)
            .size(px(16.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .border_1()
            .border_color(if checked { p.accent } else { p.line })
            .when(checked, |s| {
                s.bg(p.accent)
                    .text_color(p.on_accent)
                    .text_size(px(11.0))
                    .child("✓")
            })
            .cursor_pointer()
            .on_click(move |_: &ClickEvent, _, cx| {
                if let Some(this) = weak.upgrade() {
                    this.update(cx, |this, cx| {
                        toggle(this);
                        cx.notify();
                    });
                }
            })
    }

    fn section(
        &self,
        section: Section,
        window: &Window,
        cx: &Context<Self>,
        toggle: impl Fn(&mut Self) + 'static,
    ) -> impl IntoElement {
        let Section {
            id,
            title,
            summary,
            open,
            preview,
        } = section;
        let p = palette(cx);
        let weak = cx.entity().downgrade();
        let chevron = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let mut head = div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                if let Some(this) = weak.upgrade() {
                    this.update(cx, |this, cx| {
                        toggle(this);
                        cx.notify();
                    });
                }
            });
        if let Some(glyph) = icon(chevron, 14.0, p.raw_text, p.raw_accent, window, cx) {
            head = head.child(glyph);
        }
        head = head
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                div()
                    .text_color(p.muted)
                    .text_size(px(BODY_TEXT_PX * 12.0 / 13.0))
                    .child(summary),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .flex_1()
            .min_w_0()
            .child(head)
            .when(open, |s| {
                s.child(
                    field_box(cx)
                        .id(SharedString::from(format!("{id}-preview")))
                        .h(px(150.0))
                        .overflow_y_scroll()
                        .p(px(6.0))
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .child(preview),
                )
            })
    }

    fn form(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        let kind = KINDS[self.kind];
        let first_label = match kind {
            "bug" => "reports-what-happened",
            "feature" => "reports-what-you-d-like",
            _ => "reports-your-question",
        };
        let mut rows = vec![
            self.kind_picker(cx),
            Self::field_row(tr(cx, "reports-title"), &self.title, 30.0),
            Self::field_row(
                tr(cx, first_label),
                &self.fields[0],
                if kind == "question" { 108.0 } else { 64.0 },
            ),
        ];
        if kind != "question" {
            let label = if kind == "bug" {
                "reports-steps-to-reproduce"
            } else {
                "reports-what-it-would-help-with"
            };
            rows.push(Self::field_row(tr(cx, label), &self.fields[1], 64.0));
        }
        if kind == "bug" {
            rows.push(Self::field_row(
                tr(cx, "reports-what-you-expected"),
                &self.fields[2],
                64.0,
            ));
        }
        let summary = peek(cx, |r, _| r.system_summary()).unwrap_or_default();
        let system_text = if self.system_open {
            peek(cx, |r, t| r.issue_system_text(t)).unwrap_or_default()
        } else {
            String::new()
        };
        let log_text = if self.log_open {
            peek(cx, |r, _| r.issue_log_text().to_owned()).unwrap_or_default()
        } else {
            String::new()
        };
        let mut attached = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .mt(px(6.0))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(tr(cx, "reports-attached")),
            )
            .child(div().h(px(1.0)).bg(p.line))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(self.section(
                        Section {
                            id: "report-issue-system",
                            title: tr(cx, "reports-system-and-settings"),
                            summary: summary.into(),
                            open: self.system_open,
                            preview: system_text,
                        },
                        window,
                        cx,
                        |this| this.system_open = !this.system_open,
                    ))
                    .child(
                        div()
                            .mt(px(2.0))
                            .text_color(p.muted)
                            .child(tr(cx, "reports-always-included")),
                    ),
            );
        if self.bug() {
            attached = attached.child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(div().mt(px(2.0)).child(self.check_box(
                        "report-issue-with-log",
                        self.with_log,
                        cx,
                        |this| this.with_log = !this.with_log,
                    )))
                    .child(self.section(
                        Section {
                            id: "report-issue-log",
                            title: tr(cx, "reports-log-excerpt"),
                            summary: tr(cx, "reports-last-200-lines-file-names"),
                            open: self.log_open,
                            preview: log_text,
                        },
                        window,
                        cx,
                        |this| this.log_open = !this.log_open,
                    )),
            );
            if !self.subtitle_name.is_empty() {
                attached = attached.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(self.check_box(
                            "report-issue-with-subtitle",
                            self.with_subtitle,
                            cx,
                            |this| this.with_subtitle = !this.with_subtitle,
                        ))
                        .child(tr(cx, "reports-subtitle-file"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.muted)
                                .child(tr_args(
                                    cx,
                                    "reports-as-a-zip-to-drag",
                                    &[("arg1", self.subtitle_name.clone())],
                                )),
                        ),
                );
            }
        }
        rows.push(attached.into_any_element());
        vec![
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .w(px(572.0))
                .children(rows)
                .into_any_element(),
        ]
    }

    fn step(
        role: &str,
        warning: bool,
        heading: SharedString,
        detail: SharedString,
        actions: Vec<AnyElement>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let p = palette(cx);
        let colour = if warning { p.raw_warning } else { p.raw_text };
        let accent = if warning { p.raw_warning } else { p.raw_accent };
        let mut row = div().flex().gap(px(12.0));
        if let Some(glyph) = icon(role, 20.0, colour, accent, window, cx) {
            row = row.child(div().flex_none().child(glyph));
        }
        let mut text = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .flex_1()
            .child(div().font_weight(FontWeight::BOLD).child(heading))
            .child(div().text_color(p.muted).child(detail));
        if !actions.is_empty() {
            text = text.child(div().flex().gap(px(8.0)).mt(px(4.0)).children(actions));
        }
        row.child(text).into_any_element()
    }

    fn finish(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let kind_name = tr(cx, KIND_NAMES[self.kind]).to_string();
        let weak = cx.entity().downgrade();
        let opened = if self.complete {
            Self::step(
                "report-issue",
                false,
                tr_args(
                    cx,
                    "reports-the-form-opened-in-your",
                    &[("arg1", kind_name)],
                ),
                tr(cx, "reports-check-it-there-and-press"),
                Vec::new(),
                window,
                cx,
            )
        } else {
            Self::step(
                "notice-warning",
                true,
                tr(cx, "reports-the-report-is-too-long-d0943502"),
                tr_args(
                    cx,
                    "reports-github-opened-an-empty-form",
                    &[("arg1", kind_name)],
                ),
                vec![
                    icon_text_button(
                        "report-issue-copy-again",
                        "edit-copy",
                        tr(cx, "reports-copy-again"),
                        true,
                        window,
                        cx,
                        move |_, _, cx| {
                            if let Some(this) = weak.upgrade() {
                                copy_issue(&this, cx);
                            }
                        },
                    )
                    .into_any_element(),
                ],
                window,
                cx,
            )
        };
        let mut steps = vec![
            div()
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr(cx, "reports-finish-on-github"))
                .into_any_element(),
            opened,
        ];
        if self.bug()
            && self.with_subtitle
            && let Some(zip) = self.subtitle_zip.clone()
        {
            steps.push(Self::step(
                "open-subtitles",
                false,
                tr(cx, "reports-add-the-subtitle-file"),
                tr(cx, "reports-drag-the-zip-into-the"),
                vec![
                    icon_text_button(
                        "report-issue-show-zip",
                        "show-in-folder",
                        tr(cx, "reports-show-file"),
                        true,
                        window,
                        cx,
                        move |_, _, cx| cx.reveal_path(&zip),
                    )
                    .into_any_element(),
                ],
                window,
                cx,
            ));
        }
        vec![
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .w(px(472.0))
                .children(steps)
                .into_any_element(),
        ]
    }
}

impl Render for ReportIssueWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let on_enter = weak.clone();
        let (body, leading, buttons) = match self.page {
            Page::Form => {
                let copy = weak.clone();
                let open = weak.clone();
                (
                    self.form(window, cx),
                    vec![
                        icon_text_button(
                            "report-issue-copy",
                            "edit-copy",
                            tr(cx, "reports-copy"),
                            true,
                            window,
                            cx,
                            move |_, _, cx| {
                                if let Some(this) = copy.upgrade() {
                                    copy_issue(&this, cx);
                                }
                            },
                        )
                        .into_any_element(),
                    ],
                    vec![
                        primary_button(
                            "report-issue-open",
                            tr(cx, "reports-open-on-github"),
                            self.ready(cx),
                            cx,
                            move |_, window, cx| {
                                if let Some(this) = open.upgrade() {
                                    this.update(cx, |this, cx| this.open_on_github(window, cx));
                                }
                            },
                        )
                        .into_any_element(),
                        plain_button(
                            "report-issue-cancel",
                            tr(cx, "reports-cancel"),
                            true,
                            cx,
                            |_, window, _| close_window(window),
                        )
                        .into_any_element(),
                    ],
                )
            }
            Page::Finish => {
                let again = weak.clone();
                (
                    self.finish(window, cx),
                    vec![
                        icon_text_button(
                            "report-issue-again",
                            "open-link",
                            tr(cx, "reports-open-the-form-again"),
                            true,
                            window,
                            cx,
                            move |_, _, cx| {
                                let Some(this) = again.upgrade() else {
                                    return;
                                };
                                let (kind, title, fields, log) = this.read(cx).issue_args(cx);
                                with_reports(cx, |reports, telemetry| {
                                    reports.open_issue(telemetry, kind, &title, &fields, log)
                                });
                            },
                        )
                        .into_any_element(),
                    ],
                    vec![
                        primary_button(
                            "report-issue-done",
                            tr(cx, "reports-done"),
                            true,
                            cx,
                            |_, window, _| close_window(window),
                        )
                        .into_any_element(),
                    ],
                )
            }
        };
        dialog_chrome(
            DialogChrome {
                body,
                leading,
                buttons,
                flush: false,
            },
            &self.focus,
            cx,
            |window, _| close_window(window),
            move |window, cx| {
                if let Some(this) = on_enter.upgrade() {
                    this.update(cx, |this, cx| match this.page {
                        Page::Form => this.open_on_github(window, cx),
                        Page::Finish => close_window(window),
                    });
                }
            },
        )
    }
}
