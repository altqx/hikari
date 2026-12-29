use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Styled as _, Window, canvas, div, px,
};
use hikari_ai::settings_controller::DownloadState;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, ControlColours, ICON, ProgressBar, ToolButton, icon_element, rgba,
};
use hikari_shell::{LayoutDirection, LocaleDirectionExt as _, active_theme, program_direction};

use crate::{tr_cx, tr_fmt_cx};

pub(super) const BOX_RADIUS: f32 = 2.0;
const STATUS_DOT: f32 = 8.0;
pub(super) const NOTE_INSET: f32 = 24.0;

pub(super) fn tr_arg(cx: &App, id: &str, arg: &str) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", arg.to_owned());
    tr_fmt_cx(cx, id, &args)
}

pub(super) fn tr_args(cx: &App, id: &str, texts: &[&str]) -> SharedString {
    let mut args = FluentArgs::new();
    for (index, text) in texts.iter().enumerate() {
        args.set(format!("arg{}", index + 1), (*text).to_owned());
    }
    tr_fmt_cx(cx, id, &args)
}

pub(super) fn tr_count(cx: &App, id: &str, count: usize) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    tr_fmt_cx(cx, id, &args)
}

pub(super) fn row(cx: &App) -> Div {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
        .w_full()
}

pub(super) fn indented(left: f32, cx: &App) -> Div {
    let text = div().w_full();
    match program_direction(cx) {
        LayoutDirection::Ltr => text.pl(px(left)),
        LayoutDirection::Rtl => text.pr(px(left)),
    }
}

pub(super) fn muted_text(left: f32, text: impl IntoElement, cx: &App) -> Div {
    indented(left, cx)
        .text_color(rgba(ControlColours::active(cx).muted))
        .child(text)
}

pub(super) fn check_note(text: SharedString, cx: &App) -> Div {
    muted_text(NOTE_INSET, text, cx).mt(px(-5.0))
}

pub(super) fn section(
    title: SharedString,
    ruled: bool,
    trailing: Option<AnyElement>,
    rows: Div,
    cx: &App,
) -> Div {
    let c = ControlColours::active(cx);
    let mut section = div().flex().flex_col().w_full().gap(px(10.0));
    if ruled {
        section = section.child(div().h(px(1.0)).my(px(6.0)).bg(rgba(c.line)));
    }
    section
        .child(
            row(cx)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                )
                .children(trailing),
        )
        .child(rows.flex().flex_col().w_full().gap(px(8.0)))
}

pub(super) fn edit_button(id: impl Into<ElementId>, cx: &App) -> ToolButton {
    ToolButton::new(id, "edit", tr_cx(cx, "options-edit-62ea6522"))
}

pub(super) fn delete_button(id: impl Into<ElementId>, cx: &App) -> ToolButton {
    ToolButton::new(id, "delete", tr_cx(cx, "options-delete"))
}

pub(super) fn form_box(title: SharedString, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(8.0))
        .p(px(11.0))
        .bg(rgba(c.panel))
        .border_1()
        .border_color(rgba(c.accent))
        .rounded(px(BOX_RADIUS))
        .child(div().font_weight(FontWeight::BOLD).child(title))
}

pub(super) fn form_row(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    control: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let raised = rgba(ControlColours::active(cx).raised);
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .mx(px(-8.0))
        .my(px(-4.0))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(BOX_RADIUS))
        .hover(move |row| row.bg(raised))
        .child(label)
        .child(control)
}

pub(super) fn tracked(bounds: &Rc<Cell<Bounds<Pixels>>>, child: impl IntoElement) -> Div {
    let bounds = Rc::clone(bounds);
    div()
        .relative()
        .child(
            canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(child)
}

pub(super) fn bullet_box(title_ftl: &str, item_ftls: &[&str], cx: &App) -> Div {
    let c = ControlColours::active(cx);
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(3.0))
        .px(px(12.0))
        .py(px(10.0))
        .border_1()
        .border_color(rgba(c.line))
        .rounded(px(BOX_RADIUS))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(rgba(c.muted))
                .child(tr_cx(cx, title_ftl)),
        )
        .children(
            item_ftls
                .iter()
                .map(|id| div().child(SharedString::from(format!("•  {}", tr_cx(cx, id))))),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Ok,
    Warn,
    Bad,
    Muted,
}

impl Tone {
    pub(super) fn of_state(state: &str) -> Self {
        match state {
            "ok" => Self::Ok,
            "failed" => Self::Bad,
            _ => Self::Muted,
        }
    }

    pub(super) fn colour(self, cx: &App) -> gpui::Rgba {
        let c = ControlColours::active(cx);
        rgba(match self {
            Self::Ok => active_theme(cx).roles.success(),
            Self::Warn => c.warning,
            Self::Bad => c.danger,
            Self::Muted => c.muted,
        })
    }
}

pub(super) fn status_dot(tone: Tone, cx: &App) -> Div {
    div()
        .size(px(STATUS_DOT))
        .rounded(px(STATUS_DOT / 2.0))
        .flex_shrink_0()
        .bg(tone.colour(cx))
}

pub(super) fn megabytes(bytes: u64) -> u64 {
    ((bytes as f64 / 1_000_000.0).round() as u64).max(1)
}

pub(super) fn download_notice(
    download: &DownloadState,
    title: SharedString,
    text: SharedString,
    buttons: Vec<Button>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let c = ControlColours::active(cx);
    let mut column = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(4.0))
        .child(div().font_weight(FontWeight::BOLD).child(title))
        .child(div().child(text));
    if download.active {
        let received = (download.received as f64 / 1_000_000.0).round() as u64;
        let of_size = tr_args(
            cx,
            "options-of-mb",
            &[&received.to_string(), &megabytes(download.size).to_string()],
        );
        let fraction = download.received as f32 / download.size.max(1) as f32;
        column = column.child(
            row(cx)
                .child(
                    div()
                        .w(px(180.0))
                        .child(ProgressBar::new("aiDownloadNoticeProgress", Some(fraction))),
                )
                .child(div().text_color(rgba(c.muted)).child(of_size)),
        );
    }
    if !buttons.is_empty() {
        column = column.child(row(cx).children(buttons));
    }
    let icon = icon_element("notice-info", ICON, c.text, false, window, cx);
    div()
        .relative()
        .w_full()
        .bg(rgba(c.raised))
        .border_1()
        .border_color(rgba(c.line))
        .py(px(7.0))
        .pl(px(11.0))
        .pr(px(9.0))
        .child(
            div()
                .absolute()
                .top(px(-1.0))
                .bottom(px(-1.0))
                .left(px(-1.0))
                .w(px(3.0))
                .bg(rgba(c.accent)),
        )
        .child(row(cx).items_start().children(icon).child(column))
        .into_any_element()
}

pub(super) fn sign_in_text(kind: &str, host: &str, cx: &App) -> SharedString {
    match kind {
        "denied" if host == "openrouter.ai" => tr_cx(cx, "options-openrouter-ai-refused-the-sign"),
        "denied" => tr_cx(cx, "options-auth-openai-com-refused-the"),
        "codesOff" => tr_cx(cx, "options-your-chatgpt-workspace-turns-off"),
        "codeExpired" => tr_cx(cx, "options-the-code-expired-before-it"),
        "timedOut" => tr_cx(cx, "options-sign-in-timed-out-waiting"),
        "portBusy" => tr_cx(cx, "options-browser-sign-in-isn-t"),
        "network" => tr_arg(cx, "options-couldn-t-reach-check-the", host),
        "keychain" => failure_text("keychainDenied", 0, "", cx),
        "import" => tr_cx(cx, "options-codex-has-no-chatgpt-sign"),
        "invalid" => tr_cx(cx, "options-sign-in-failed-try-again"),
        _ => failure_text(kind, 0, "", cx),
    }
}

pub(crate) fn failure_text(error: &str, http_status: i32, detail: &str, cx: &App) -> SharedString {
    let with_status = |id: &str| tr_arg(cx, id, &http_status.to_string());
    match error {
        "signIn" => sign_in_text(detail, "openrouter.ai", cx),
        "unauthorized" => with_status("options-key-rejected"),
        "rateLimited" => with_status("options-too-many-requests"),
        "rejected" => with_status("options-request-refused"),
        "server" => with_status("options-provider-error"),
        "network" => tr_cx(cx, "options-can-t-reach-the-provider"),
        "timeout" => tr_cx(cx, "options-no-answer-from-the-provider"),
        "malformed" => tr_cx(cx, "options-unexpected-answer"),
        "insecureKey" => tr_cx(cx, "options-a-key-goes-only-over"),
        "key" => tr_cx(cx, "options-enter-a-key"),
        "keychainUnavailable" => tr_cx(cx, "options-no-system-keychain-is-available"),
        "keychainDenied" => tr_cx(cx, "options-access-to-the-keychain-was"),
        "keychainNotPrivate" => tr_cx(cx, "options-nothing-was-saved-because-hikarisub"),
        "config" => tr_cx(cx, "options-can-t-save-the-provider"),
        "form" => tr_cx(cx, "options-fill-in-the-name-and"),
        "downloadManifest" | "downloadNetwork" => tr_cx(cx, "options-can-t-download-the-ai"),
        "downloadSignature" => tr_cx(cx, "options-couldn-t-check-bad-signature"),
        "downloadDamaged" => tr_cx(cx, "options-downloaded-ai-component-is-damaged"),
        "downloadDisk" => tr_cx(cx, "options-can-t-save-the-ai"),
        _ => tr_cx(cx, "options-test-failed"),
    }
}
