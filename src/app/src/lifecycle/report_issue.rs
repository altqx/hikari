use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Div, ElementId, Entity,
    FocusHandle, Focusable as _, FontWeight, Image, ImageFormat, IntoElement, KeyDownEvent,
    ObjectFit, ParentElement, Render, RenderImage, SharedString, Stateful, Styled,
    StyledImage as _, Subscription, Task, Window, div, img, prelude::*, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{
    InputEvent, InputState, OutdentInline, TabSize, Textarea, TextareaState,
};
use hikari_shell::controls::{
    BODY_TEXT, Button, ControlColours, FieldLook, TextField, field_frame, rgba, tab_focused,
};
use hikari_shell::{I18nHandle, LocaleChanged, WorkspaceHandle, active_theme};
use hikari_theme::ThemeMetrics;
use image::{Frame, RgbaImage};

use super::crash_window::{attachments_folder, has_reports, peek, set_current_file, with_reports};
use super::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, close_window, dialog_chrome, field_box, icon,
    icon_text_button, main_window, open_dialog, palette, plain_button, primary_button, tr, tr_args,
};

pub(super) fn check_box(
    id: &'static str,
    checked: bool,
    cx: &App,
    on_click: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .size(px(14.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(2.0))
        .border_1()
        .border_color(if checked { p.accent } else { p.muted })
        .when(checked, |s| {
            s.bg(p.accent)
                .text_color(p.on_accent)
                .text_size(px(10.0))
                .child("✓")
        })
        .cursor_pointer()
        .on_click(move |_: &ClickEvent, _, cx| on_click(cx))
}

const SCREENSHOT_NAME: &str = "hikarisub-window.png";
const THUMBNAIL_SIZE: (f32, f32) = (98.0, 62.0);
const SCREENSHOT_ROW: f32 = 8.0 + THUMBNAIL_SIZE.1;
const SUBTITLE_ROW: f32 = 8.0 + 20.0;

struct Screenshot {
    path: PathBuf,
    png: Vec<u8>,
    thumbnail: Arc<RenderImage>,
}

fn private_folder(folder: &Path) -> bool {
    std::fs::create_dir_all(folder).is_ok() && hikari_os_hooks::keep_for_user_alone(folder)
}

pub(super) fn text_area_state(
    placeholder: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        let mut state = TextareaState::new(window, cx).placeholder(placeholder);
        state.set_tab_size(
            TabSize {
                tab_size: 8,
                hard_tabs: true,
            },
            cx,
        );
        state
    })
}

pub(super) fn text_area(
    id: impl Into<ElementId>,
    state: &Entity<TextareaState>,
    height: f32,
    label: SharedString,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let colours = ControlColours::active(cx);
    let focus = state.read(cx).focus_handle(cx);
    let editing = focus.is_focused(window);
    let look = FieldLook {
        editing,
        keyboard_focus: editing && tab_focused(&focus, window, cx),
        ..FieldLook::default()
    };
    field_frame(look, &colours)
        .id(id)
        .h(px(height))
        .items_start()
        .py(px(4.0))
        .child(
            Textarea::new(state)
                .small()
                .appearance(false)
                .aria_label(label)
                .p(px(0.0))
                .size_full()
                .text_size(px(BODY_TEXT))
                .text_color(rgba(colours.text)),
        )
}

fn store_screenshot(image: RgbaImage, folder: &Path) -> Option<Screenshot> {
    if !private_folder(folder) {
        return None;
    }
    let path = folder.join(SCREENSHOT_NAME);
    let _ = std::fs::remove_file(&path);
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    std::fs::write(&path, &png).ok()?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let thumb_width = (THUMBNAIL_SIZE.0 as u32 * 2).min(width);
    let thumb_height =
        (u64::from(height) * u64::from(thumb_width) / u64::from(width)).max(1) as u32;
    let mut thumbnail = image::imageops::thumbnail(&image, thumb_width, thumb_height);
    for pixel in thumbnail.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Screenshot {
        path,
        png,
        thumbnail: Arc::new(RenderImage::new(vec![Frame::new(thumbnail)])),
    })
}

const NEW_ISSUE_URL: &str = "https://github.com/altqx/hikari/issues/new/choose";
const KINDS: [&str; 3] = ["bug", "feature", "question"];
const KIND_NAMES: [&str; 3] = ["reports-bug", "reports-feature-request", "reports-question"];
const ISSUE_SIZE: (f32, f32) = (620.0, 434.0);
const ROW_SPACING: f32 = 10.0;
const KIND_HEIGHT: f32 = 24.0;
const TITLE_HEIGHT: f32 = 24.0;
const FIELD_HEIGHT: f32 = 56.0;
const QUESTION_HEIGHT: f32 = 108.0;
const EXPECTED_HEIGHT: f32 = 36.0;
const PREVIEW_HEIGHT: f32 = 150.0;
const CAPTURE_WAIT: Duration = Duration::from_millis(500);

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
    title: Entity<InputState>,
    fields: [Entity<TextareaState>; 3],
    with_log: bool,
    with_subtitle: bool,
    subtitle_name: String,
    subtitle_zip: Option<PathBuf>,
    screenshot: Option<Screenshot>,
    with_screenshot: bool,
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
        let Some(main) = main_window(cx) else {
            Self::open_with(None, cx);
            return;
        };
        let pending = Rc::new(Cell::new(true));
        let captured = Rc::clone(&pending);
        cx.defer(move |cx| {
            let scheduled = main.update(cx, move |_, window, _| {
                window.refresh();
                // MUST KILL: next-frame callbacks run before that frame draws, so the second one sees the menu closed.
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        if captured.replace(false) {
                            let capture = window.capture_frame(cx);
                            cx.defer(move |cx| Self::open_with(Some(capture), cx));
                        }
                    });
                });
            });
            if scheduled.is_err() {
                pending.set(false);
                Self::open_with(None, cx);
                return;
            }
            cx.spawn(async move |cx| {
                cx.background_executor().timer(CAPTURE_WAIT).await;
                if pending.replace(false) {
                    cx.update(|cx| Self::open_with(None, cx));
                }
            })
            .detach();
        });
    }

    fn open_with(capture: Option<Task<gpui::Result<RgbaImage>>>, cx: &mut App) {
        set_current_file(active_subtitle_file(cx), cx);
        let folder = attachments_folder(cx);
        let subtitle_name = with_reports(cx, |reports, _| {
            reports.discard_attachments();
            reports.begin_issue();
            reports.subtitle_file_name()
        })
        .unwrap_or_default();
        let spec = DialogSpec {
            id: "reportIssue",
            title: tr(cx, "reports-report-an-issue"),
            width: ISSUE_SIZE.0,
            height: ISSUE_SIZE.1,
            resizable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx| {
            let title = cx.new(|cx| InputState::new(window, cx));
            let fields = [(); 3].map(|_| text_area_state(SharedString::default(), window, cx));
            let mut subscriptions = vec![cx.subscribe_in(
                &title,
                window,
                |this: &mut ReportIssueWindow, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.open_on_github(window, cx),
                    _ => {}
                },
            )];
            for input in &fields {
                subscriptions.push(cx.subscribe(
                    input,
                    |_: &mut Self, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    },
                ));
            }
            if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
                subscriptions.push(cx.subscribe_in(
                    &i18n,
                    window,
                    |this, _, _: &LocaleChanged, window, cx| {
                        window.set_window_title(&tr(cx, "reports-report-an-issue"));
                        this.apply_placeholders(window, cx);
                        cx.notify();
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
                screenshot: None,
                with_screenshot: false,
                system_open: false,
                log_open: false,
                _subscriptions: subscriptions,
            };
            this.apply_placeholders(window, cx);
            if let (Some(capture), Some(folder)) = (capture, folder) {
                cx.spawn(async move |this, cx| {
                    let Ok(image) = capture.await else {
                        return;
                    };
                    let stored = cx
                        .background_executor()
                        .spawn(async move { store_screenshot(image, &folder) })
                        .await;
                    let Some(shot) = stored else {
                        return;
                    };
                    let path = shot.path.clone();
                    let attached = this.update(cx, |this, cx| {
                        this.screenshot = Some(shot);
                        this.with_screenshot = true;
                        cx.notify();
                    });
                    if attached.is_err() {
                        let _ = std::fs::remove_file(path);
                    }
                })
                .detach();
            }
            this
        });
    }

    fn visible_inputs(&self, cx: &App) -> Vec<FocusHandle> {
        let shown = match KINDS[self.kind] {
            "bug" => 3,
            "feature" => 2,
            _ => 1,
        };
        std::iter::once(self.title.read(cx).focus_handle(cx))
            .chain(
                self.fields
                    .iter()
                    .take(shown)
                    .map(|input| input.read(cx).focus_handle(cx)),
            )
            .collect()
    }

    fn move_focus(&self, index: usize, reverse: bool, window: &mut Window, cx: &mut App) {
        let inputs = self.visible_inputs(cx);
        let n = inputs.len();
        let next = if reverse {
            (index + n - 1) % n
        } else {
            (index + 1) % n
        };
        window.focus(&inputs[next], cx);
    }

    fn apply_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let summary = tr(cx, "reports-a-short-summary");
        self.title
            .update(cx, |input, cx| input.set_placeholder(summary, window, cx));
        self.fields[0].update(cx, |input, cx| input.set_placeholder(first, window, cx));
        self.fields[1].update(cx, |input, cx| input.set_placeholder(second, window, cx));
    }

    fn text(input: &Entity<TextareaState>, cx: &App) -> String {
        input.read(cx).value().to_string()
    }

    fn ready(&self, cx: &App) -> bool {
        !self.title.read(cx).value().trim().is_empty()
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
            self.title.read(cx).value().to_string(),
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

    fn set_kind(&mut self, kind: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        self.apply_placeholders(window, cx);
        cx.notify();
    }

    fn field_heights(&self) -> [f32; 3] {
        match KINDS[self.kind] {
            "bug" => [FIELD_HEIGHT, FIELD_HEIGHT, EXPECTED_HEIGHT],
            "feature" => [FIELD_HEIGHT, FIELD_HEIGHT, 0.0],
            _ => [QUESTION_HEIGHT, 0.0, 0.0],
        }
    }

    fn field_keys(&self, index: usize, cx: &Context<Self>) -> Div {
        div()
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" {
                    this.move_focus(index, event.keystroke.modifiers.shift, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(move |this, _: &OutdentInline, window, cx| {
                this.move_focus(index, true, window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    close_window(window);
                    cx.stop_propagation();
                }
            }))
    }

    fn title_field(&self, cx: &Context<Self>) -> AnyElement {
        self.field_keys(0, cx)
            .child(
                TextField::new("report-issue-title", &self.title)
                    .aria_label(tr(cx, "reports-title")),
            )
            .into_any_element()
    }

    fn text_field(
        &self,
        index: usize,
        height: f32,
        label: SharedString,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.field_keys(index + 1, cx)
            .child(text_area(
                ("report-issue-field", index),
                &self.fields[index],
                height,
                label,
                window,
                cx,
            ))
            .into_any_element()
    }

    fn kind_picker(&self, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let select = active_theme(cx).roles.select().to_hsla();
        let hover = p.raised.opacity(0.6);
        let mut segments = div()
            .flex()
            .w(px(360.0))
            .h(px(KIND_HEIGHT))
            .border_1()
            .border_color(p.control)
            .rounded(px(ThemeMetrics::RADIUS))
            .overflow_hidden();
        for (index, name) in KIND_NAMES.iter().enumerate() {
            let on = index == self.kind;
            let weak = cx.entity().downgrade();
            segments = segments.child(
                div()
                    .id(("report-issue-kind", index))
                    .relative()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(index > 0, |s| s.border_l_1().border_color(p.control))
                    .when(on, |s| {
                        s.bg(select).font_weight(FontWeight::SEMIBOLD).child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.0))
                                .bg(p.accent),
                        )
                    })
                    .when(!on, |s| s.hover(move |s| s.bg(hover)))
                    .child(tr(cx, name))
                    .on_click(move |_, window, cx| {
                        if let Some(this) = weak.upgrade() {
                            this.update(cx, |this, cx| this.set_kind(index, window, cx));
                        }
                    }),
            );
        }
        segments.into_any_element()
    }

    fn check_box(
        &self,
        id: &'static str,
        checked: bool,
        cx: &Context<Self>,
        toggle: impl Fn(&mut Self) + 'static,
    ) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        check_box(id, checked, cx, move |cx| {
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
            .gap(px(4.0))
            .min_h(px(20.0))
            .min_w_0()
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                if let Some(this) = weak.upgrade() {
                    this.update(cx, |this, cx| {
                        toggle(this);
                        cx.notify();
                    });
                }
            });
        if let Some(glyph) = icon(chevron, 16.0, p.raw_text, p.raw_text, window, cx) {
            head = head.child(div().flex_none().child(glyph));
        }
        head = head
            .child(div().flex_none().font_weight(FontWeight::BOLD).child(title))
            .child(
                div()
                    .ml(px(4.0))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.muted)
                    .child(summary),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .flex_1()
            .min_w_0()
            .child(head)
            .when(open, |s| {
                s.child(
                    field_box(cx)
                        .id(SharedString::from(format!("{id}-preview")))
                        .h(px(PREVIEW_HEIGHT))
                        .overflow_y_scroll()
                        .px(px(8.0))
                        .py(px(6.0))
                        .font_family("monospace")
                        .text_size(px(BODY_TEXT_PX))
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
        let heights = self.field_heights();
        let mut rows: Vec<(SharedString, bool, f32, AnyElement)> = vec![
            (
                tr(cx, "reports-kind"),
                false,
                KIND_HEIGHT,
                self.kind_picker(cx),
            ),
            (
                tr(cx, "reports-title"),
                false,
                TITLE_HEIGHT,
                self.title_field(cx),
            ),
            (
                tr(cx, first_label),
                true,
                heights[0],
                self.text_field(0, heights[0], tr(cx, first_label), window, cx),
            ),
        ];
        if kind != "question" {
            let label = if kind == "bug" {
                "reports-steps-to-reproduce"
            } else {
                "reports-what-it-would-help-with"
            };
            rows.push((
                tr(cx, label),
                true,
                heights[1],
                self.text_field(1, heights[1], tr(cx, label), window, cx),
            ));
        }
        if kind == "bug" {
            rows.push((
                tr(cx, "reports-what-you-expected"),
                true,
                heights[2],
                self.text_field(
                    2,
                    heights[2],
                    tr(cx, "reports-what-you-expected"),
                    window,
                    cx,
                ),
            ));
        }
        let mut labels = div().flex().flex_col().gap(px(ROW_SPACING)).flex_none();
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(ROW_SPACING))
            .flex_1()
            .min_w_0();
        for (label, top, height, field) in rows {
            labels = labels.child(
                div()
                    .h(px(height))
                    .flex()
                    .when(top, |s| s.pt(px(6.0)))
                    .when(!top, |s| s.items_center())
                    .child(label),
            );
            fields = fields.child(div().h(px(height)).child(field));
        }
        let grid = div().flex().gap(px(16.0)).child(labels).child(fields);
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
            if let Some(shot) = &self.screenshot {
                let weak = cx.entity().downgrade();
                let toggle = move |cx: &mut App| {
                    if let Some(this) = weak.upgrade() {
                        this.update(cx, |this, cx| {
                            this.with_screenshot = !this.with_screenshot;
                            cx.notify();
                        });
                    }
                };
                attached = attached.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(check_box(
                            "report-issue-with-screenshot",
                            self.with_screenshot,
                            cx,
                            toggle.clone(),
                        ))
                        .child(
                            div()
                                .id("report-issue-with-screenshot-label")
                                .flex_1()
                                .cursor_pointer()
                                .child(tr(cx, "reports-screenshot-of-the-window"))
                                .on_click(move |_, _, cx| toggle(cx)),
                        )
                        .child(
                            img(Arc::clone(&shot.thumbnail))
                                .w(px(THUMBNAIL_SIZE.0))
                                .h(px(THUMBNAIL_SIZE.1))
                                .object_fit(ObjectFit::Contain),
                        ),
                );
            }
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
        vec![
            div()
                .flex()
                .flex_col()
                .gap(px(ROW_SPACING))
                .w(px(572.0))
                .child(grid)
                .child(attached)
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
            && self.with_screenshot
            && let Some(shot) = &self.screenshot
        {
            let png = shot.png.clone();
            let path = shot.path.clone();
            steps.push(Self::step(
                "screenshot",
                false,
                tr(cx, "reports-add-the-screenshot"),
                tr(cx, "reports-drag-it-into-the-description"),
                vec![
                    icon_text_button(
                        "report-issue-copy-image",
                        "edit-copy",
                        tr(cx, "reports-copy-image"),
                        true,
                        window,
                        cx,
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                                ImageFormat::Png,
                                png.clone(),
                            )))
                        },
                    )
                    .into_any_element(),
                    icon_text_button(
                        "report-issue-show-screenshot",
                        "show-in-folder",
                        tr(cx, "reports-show-file"),
                        true,
                        window,
                        cx,
                        move |_, _, cx| cx.reveal_path(&path),
                    )
                    .into_any_element(),
                ],
                window,
                cx,
            ));
        }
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
        if self.page == Page::Form {
            let open_previews = [self.system_open, self.bug() && self.log_open]
                .iter()
                .filter(|open| **open)
                .count() as f32;
            let screenshot_row = if self.bug() && self.screenshot.is_some() {
                SCREENSHOT_ROW
            } else {
                0.0
            };
            let subtitle_row = if self.bug() && !self.subtitle_name.is_empty() {
                SUBTITLE_ROW
            } else {
                0.0
            };
            let needed = px(ISSUE_SIZE.1
                + open_previews * (8.0 + PREVIEW_HEIGHT)
                + screenshot_row
                + subtitle_row);
            if window.bounds().size.height < needed {
                window.resize(gpui::size(window.bounds().size.width, needed));
            }
        }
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
                        Button::new("report-issue-open", tr(cx, "reports-open-on-github"))
                            .primary()
                            .disabled(!self.ready(cx))
                            .on_click(move |_, window, cx| {
                                if let Some(this) = open.upgrade() {
                                    this.update(cx, |this, cx| this.open_on_github(window, cx));
                                }
                            })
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
