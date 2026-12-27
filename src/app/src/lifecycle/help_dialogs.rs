use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, FocusHandle, FontWeight, Image,
    ImageFormat, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, ScrollHandle,
    SharedString, Styled, Window, div, img, prelude::*, px,
};
use hikari_shell::controls::{ControlColours, ScrollBar, ToolButton, rgba};
use hikari_shell::{DialogContent, DialogWindowSpec, dialog_text_size};
use hikari_theme::UiFont;

use super::dialog_window::{
    accept, body_text, default_button, field_box, link_button, open_hosted, palette, row,
    scroll_list, section_label, tr, tr_args,
};

const APP_ICON_PNG: &[u8] =
    include_bytes!("../../../../packaging/linux/icons/hicolor/128x128/apps/hikarisub.png");

pub(crate) const SITE_URL: &str = "https://hikarisub.org";

pub(crate) struct AboutDialog {
    default: FocusHandle,
    version_label: SharedString,
    icon: Arc<Image>,
    on_report_issue: Arc<dyn Fn(&mut App)>,
}

impl AboutDialog {
    pub(crate) fn open(
        version_label: String,
        on_report_issue: Arc<dyn Fn(&mut App)>,
        cx: &mut App,
    ) {
        open_hosted("about", cx, move |_, cx| {
            let view = cx.new(|cx| Self {
                default: cx.focus_handle().tab_stop(true),
                version_label: version_label.into(),
                icon: Arc::new(Image::from_bytes(ImageFormat::Png, APP_ICON_PNG.to_vec())),
                on_report_issue,
            });
            let default = view.read(cx).default.clone();
            let mut spec = DialogWindowSpec::titled("about", "main-window-about-hikarisub");
            spec.default_button = Some(default);
            spec.on_enter = Some(Rc::new(|_, cx| accept("about", cx)));
            (view, spec)
        });
    }
}

impl Render for AboutDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let version = self.version_label.clone();
        let copy = ToolButton::new(
            "aboutCopyVersion",
            "edit-copy",
            tr(cx, "main-window-copy-version"),
        )
        .icon_size(14.0)
        .side(22.0)
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(version.to_string()));
        });
        let header = row(cx)
            .gap(px(16.0))
            .w(px(412.0))
            .child(img(Arc::clone(&self.icon)).size(px(64.0)).flex_shrink_0())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .child(
                        div()
                            .text_size(dialog_text_size(18.0, cx))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("HikariSub"),
                    )
                    .child(
                        row(cx)
                            .items_center()
                            .gap(px(4.0))
                            .child(div().text_color(p.muted).child(tr_args(
                                cx,
                                "main-window-version",
                                &[("arg1", self.version_label.to_string())],
                            )))
                            .child(copy),
                    )
                    .child(
                        div()
                            .pt(px(4.0))
                            .child(tr(cx, "main-window-subtitle-editor-by-altqx")),
                    ),
            );
        let licence = div()
            .w(px(412.0))
            .pt(px(4.0))
            .text_color(p.muted)
            .line_height(UiFont::label_height(cx) * 1.1)
            .child(tr(cx, "main-window-hikarisub-is-free-software-under"));
        let report = Arc::clone(&self.on_report_issue);
        let links = row(cx)
            .gap(px(24.0))
            .child(link_button(
                "aboutWebsite",
                "open-link",
                tr(cx, "main-window-hikarisub-website"),
                window,
                cx,
                |_, _, cx| cx.open_url(SITE_URL),
            ))
            .child(link_button(
                "aboutReportIssue",
                "report-issue",
                tr(cx, "main-window-report-an-issue-9ef896df"),
                window,
                cx,
                move |_, _, cx| report(cx),
            ));
        body_text(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(header)
                .child(licence)
                .child(links),
        )
    }
}

impl DialogContent for AboutDialog {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            default_button(
                "aboutOk",
                tr(cx, "main-window-ok"),
                &self.default,
                |_, _, cx| accept("about", cx),
            )
            .into_any_element(),
        ]
    }
}

const COMPONENTS: &[(&str, &str, &str)] = &[
    (
        "GPUI",
        "Zed Industries, Inc. and contributors",
        "Apache 2.0",
    ),
    (
        "gpui-component",
        "Longbridge and contributors",
        "Apache 2.0",
    ),
    ("FFmpeg", "The FFmpeg developers", "LGPL 2.1 or later"),
    ("dav1d", "VideoLAN and dav1d authors", "BSD 2-Clause"),
    ("FFMS2", "Fredrik Mellbin and contributors", "MIT"),
    ("libass", "libass contributors", "ISC"),
    (
        "FreeType",
        "David Turner, Robert Wilhelm, Werner Lemberg and others",
        "FreeType License",
    ),
    ("FriBidi", "FriBidi contributors", "LGPL 2.1 or later"),
    ("HarfBuzz", "HarfBuzz contributors", "MIT"),
    ("LuaJIT", "Mike Pall", "MIT"),
    (
        "Hunspell",
        "László Németh and others",
        "MPL 1.1, GPL 2 or LGPL 2.1",
    ),
    ("SoundTouch", "Olli Parviainen", "LGPL 2.1 or later"),
    ("curl", "Daniel Stenberg and contributors", "curl License"),
    (
        "PCRE2",
        "University of Cambridge and others",
        "BSD 3-Clause",
    ),
    (
        "MeCab",
        "Taku Kudo and Nippon Telegraph and Telephone Corporation",
        "BSD 3-Clause",
    ),
    ("Harper", "Automattic and Harper contributors", "Apache 2.0"),
    ("YTSubConverter", "arcusmaximus", "MIT"),
    ("BezierToText", "an eer? and Bakura", ""),
    ("Clipper2", "Angus Johnson", "Boost Software License 1.0"),
    ("ILL clipper2 wrapper", "Alen and Ruan Dias", "MIT"),
    (
        "en_US Hunspell dictionary",
        "Kevin Atkinson, Geoff Kuenning and others",
        "LGPL and BSD",
    ),
    (
        "sjp.pl Polish dictionary",
        "sjp.pl contributors",
        "GPL 2, LGPL 2.1, MPL 1.1, Apache 2.0 or CC BY 4.0",
    ),
    (
        "th_TH Hunspell dictionary",
        "NECTEC (LEXiTRON) and libthai contributors",
        "LGPL",
    ),
    (
        "hunspell-dict-ko",
        "Changwoo Ryu, hunspell-dict-ko contributors and the National Institute of Korean Language",
        "GPL 3 or later",
    ),
    (
        "ThamiZha! Solthiruthi",
        "Ve. Elanjelian and the ThamiZha! team",
        "MPL 1.1",
    ),
    (
        "ru_RU Hunspell dictionary",
        "Alexander I. Lebedev",
        "BSD-style",
    ),
    ("hunspell-id", "hunspell-id Authors", "LGPL 3"),
    (
        "hunspell-vi",
        "Ivan Garcia, Nguyễn Xuân Minh and Hồ Ngọc Đức",
        "GPL 3",
    ),
    (
        "VERO pt_BR dictionary",
        "Raimundo Santos Moura and contributors",
        "LGPL 3 or MPL",
    ),
    (
        "pt_PT Hunspell dictionary",
        "José João de Almeida, Rui Vilela and Alberto Simões (Universidade do Minho)",
        "GPL 2 or later, LGPL 2.1, MPL 1.1 or BSD",
    ),
    (
        "Sprite Fright",
        "Blender Foundation | studio.blender.org",
        "CC BY 4.0",
    ),
];

const SOURCES: &[(&str, &str, &str)] = &[
    ("Aegisub", "Aegisub contributors", "BSD 3-Clause and ISC"),
    (
        "Aegisub, arch1t3cht's fork",
        "arch1t3cht and Aegisub contributors",
        "BSD 3-Clause and ISC",
    ),
    (
        "Align to video, from arch1t3cht's fork",
        "2019 Charlie Jiang",
        "BSD 3-Clause",
    ),
    ("arch1t3cht's Aegisub scripts", "arch1t3cht", "MIT"),
    ("karaOK", "logarithm", "BSD 3-Clause"),
    ("ln.kara, from karaOK", "logarithm and petzku", ""),
];

const CSRI: (&str, &str, &str) = ("CSRI", "David Lamparter", "BSD");
const VSFILTER: (&str, &str, &str) = ("VSFilter", "Gabest and contributors", "GPL 2 or later");

fn renderer_credits() -> &'static [(&'static str, &'static str, &'static str)] {
    static SHIPS_VSFILTER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let shipped = *SHIPS_VSFILTER.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
            .is_some_and(|dir| {
                dir.join(hikari_vsfiltermod::CSRI_DIR)
                    .join(hikari_vsfiltermod::LIBRARY_FILENAME)
                    .is_file()
            })
    });
    if shipped { &[CSRI, VSFILTER] } else { &[] }
}

pub(crate) struct CreditsDialog {
    default: FocusHandle,
    list: FocusHandle,
    scroll: ScrollHandle,
    current: usize,
}

impl CreditsDialog {
    pub(crate) fn open(cx: &mut App) {
        open_hosted("credits", cx, move |_, cx| {
            let view = cx.new(|cx| Self {
                default: cx.focus_handle().tab_stop(true),
                list: cx.focus_handle().tab_stop(true),
                scroll: ScrollHandle::new(),
                current: 0,
            });
            let default = view.read(cx).default.clone();
            let mut spec = DialogWindowSpec::titled("credits", "main-window-credits-8487f941");
            spec.default_button = Some(default);
            spec.on_enter = Some(Rc::new(|_, cx| accept("credits", cx)));
            (view, spec)
        });
    }
}

fn credit_row(
    index: usize,
    (name, holder, licence): (&str, &str, &str),
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let licence: SharedString = if licence.is_empty() {
        tr(cx, "main-window-no-licence-stated")
    } else {
        SharedString::from(licence.to_owned())
    };
    row(cx)
        .id(("credit", index))
        .items_center()
        .gap(px(10.0))
        .pl(px(10.0))
        .pr(px(14.0))
        .child(
            div()
                .w(px(104.0))
                .flex_shrink_0()
                .self_start()
                .pt(px(2.0))
                .pb(px(4.0))
                .child(SharedString::from(name.to_owned())),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .text_color(p.muted)
                .child(
                    div()
                        .pt(px(2.0))
                        .child(SharedString::from(format!("© {holder}"))),
                )
                .child(
                    div()
                        .pb(px(4.0))
                        .text_size(dialog_text_size(11.0, cx))
                        .child(licence),
                ),
        )
}

fn person(name: &'static str, role: SharedString, cx: &App) -> impl IntoElement {
    row(cx)
        .gap(px(12.0))
        .child(
            div()
                .w(px(110.0))
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(div().flex_1().text_color(palette(cx).muted).child(role))
}

impl Render for CreditsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let components: Vec<_> = COMPONENTS
            .iter()
            .chain(renderer_credits())
            .enumerate()
            .map(|(i, entry)| credit_row(i, *entry, cx).into_any_element())
            .collect();
        let last = components.len().saturating_sub(1);
        let mut list_box = field_box(cx).h(px(250.0)).flex_shrink_0();
        if self.list.is_focused(window) {
            list_box = list_box.border_color(rgba(ControlColours::active(cx).focus));
        }
        let list_box = list_box
            .track_focus(&self.list)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                this.current = match event.keystroke.key.as_str() {
                    "down" => (this.current + 1).min(last),
                    "up" => this.current.saturating_sub(1),
                    _ => return,
                };
                this.scroll.scroll_to_item(this.current);
                cx.stop_propagation();
                cx.notify();
            }));
        let mut sources = div()
            .id("creditsSources")
            .mx(px(-1.0))
            .py(px(6.0))
            .flex()
            .flex_col();
        for (i, entry) in SOURCES.iter().enumerate() {
            sources = sources.child(credit_row(COMPONENTS.len() + 2 + i, *entry, cx));
        }
        body_text(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .w(px(492.0))
                .child(section_label(tr(cx, "main-window-development"), cx).mt(px(6.0)))
                .child(person(
                    "altqx",
                    tr(cx, "main-window-design-and-development"),
                    cx,
                ))
                .child(person(
                    "Jibrill",
                    tr(cx, "main-window-thai-support-for-automation-scripts"),
                    cx,
                ))
                .child(section_label(tr(cx, "main-window-translation"), cx).mt(px(12.0)))
                .child(person(
                    "altqx",
                    tr(cx, "main-window-korean-polish-tamil-and-thai"),
                    cx,
                ))
                .child(section_label(tr(cx, "main-window-built-with"), cx).mt(px(12.0)))
                .child(scroll_list(
                    list_box,
                    "creditsComponents",
                    &self.scroll,
                    ScrollBar::vertical("creditsComponents-scroll-bar", &self.scroll).always_on(),
                    6.0,
                    components,
                ))
                .child(
                    section_label(tr(cx, "main-window-file-formats-and-ideas-from"), cx)
                        .mt(px(12.0)),
                )
                .child(field_box(cx).child(sources)),
        )
    }
}

impl DialogContent for CreditsDialog {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            default_button(
                "creditsOk",
                tr(cx, "main-window-ok"),
                &self.default,
                |_, _, cx| accept("credits", cx),
            )
            .into_any_element(),
        ]
    }
}
