use std::path::Path;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    Window, accesskit, div, px,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, colour_to_rgba,
};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_workspace::{
    AssociationAnswer, AssociationLoad, AssociationOffer, MediaAssociations, MediaKind,
    TabMediaPaths, association_load, association_offer,
};

pub const MIN_ASSOCIATION_TEXT_WIDTH: f32 = 220.0;
pub const VISUAL_TOOL_RAIL_WIDTH: f32 = 36.0;

const PADDING: f32 = 8.0;
const GAP: f32 = 6.0;
const BUTTON_HEIGHT: f32 = 28.0;
const TEXT_LINE_HEIGHT: f32 = 18.0;

/// Pixel rectangle inside the video panel for responsive geometry checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ControlRect {
    pub fn left(&self) -> f32 {
        self.x
    }

    pub fn top(&self) -> f32 {
        self.y
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains(&self, other: &Self) -> bool {
        other.left() >= self.left()
            && other.top() >= self.top()
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.left() < other.right()
            && self.right() > other.left()
            && self.top() < other.bottom()
            && self.bottom() > other.top()
    }
}

/// Computed layout for the association offer banner inside a video panel.
#[derive(Clone, Debug, PartialEq)]
pub struct AssociationOfferLayout {
    pub panel_bounds: ControlRect,
    pub rail_rect: ControlRect,
    pub offer_rect: ControlRect,
    pub stacked: bool,
    pub minimum_text_width: f32,
    pub text_rect: ControlRect,
    pub apply_to_all_rect: ControlRect,
    pub load_associated_rect: ControlRect,
    pub load_from_directory_rect: ControlRect,
    pub dismiss_rect: ControlRect,
}

impl AssociationOfferLayout {
    /// Computes the responsive layout for a video panel of `(panel_width, panel_height)` with optional
    /// left `rail_width`. Buttons stack below the text only when inline placement leaves less than
    /// [`MIN_ASSOCIATION_TEXT_WIDTH`] for the text.
    pub fn compute(
        panel_width: f32,
        panel_height: f32,
        rail_width: f32,
        text_lines: usize,
        has_associated: bool,
        has_directory: bool,
    ) -> Self {
        let panel_bounds = ControlRect {
            x: 0.0,
            y: 0.0,
            width: panel_width,
            height: panel_height,
        };
        let rail_rect = ControlRect {
            x: 0.0,
            y: 0.0,
            width: rail_width,
            height: panel_height,
        };
        let offer_x = rail_width;
        let offer_width = (panel_width - rail_width).max(1.0);
        let inner_width = (offer_width - PADDING * 2.0).max(1.0);

        let checkbox_w = 96.0_f32.min(inner_width * 0.35);
        let assoc_w = if has_associated { 112.0 } else { 0.0 };
        let dir_w = if has_directory { 132.0 } else { 0.0 };
        let dismiss_w = 64.0;
        let mut actions_row_w = checkbox_w + dismiss_w + GAP;
        if has_associated {
            actions_row_w += assoc_w + GAP;
        }
        if has_directory {
            actions_row_w += dir_w + GAP;
        }

        let stacked = inner_width - actions_row_w - GAP < MIN_ASSOCIATION_TEXT_WIDTH;
        let text_height = (text_lines.max(1) as f32) * TEXT_LINE_HEIGHT;

        let (
            text_rect,
            apply_to_all_rect,
            load_associated_rect,
            load_from_directory_rect,
            dismiss_rect,
            offer_height,
        ) = if !stacked {
            let text_w = (inner_width - actions_row_w - GAP).max(MIN_ASSOCIATION_TEXT_WIDTH);
            let text_rect = ControlRect {
                x: offer_x + PADDING,
                y: PADDING,
                width: text_w,
                height: text_height.max(BUTTON_HEIGHT),
            };
            let mut cursor_x = text_rect.right() + GAP;
            let btn_y = PADDING;
            let apply_to_all_rect = ControlRect {
                x: cursor_x,
                y: btn_y,
                width: checkbox_w,
                height: BUTTON_HEIGHT,
            };
            cursor_x = apply_to_all_rect.right() + GAP;
            let load_associated_rect = ControlRect {
                x: cursor_x,
                y: btn_y,
                width: if has_associated { assoc_w } else { 1.0 },
                height: BUTTON_HEIGHT,
            };
            if has_associated {
                cursor_x = load_associated_rect.right() + GAP;
            }
            let load_from_directory_rect = ControlRect {
                x: cursor_x,
                y: btn_y,
                width: if has_directory { dir_w } else { 1.0 },
                height: BUTTON_HEIGHT,
            };
            if has_directory {
                cursor_x = load_from_directory_rect.right() + GAP;
            }
            let dismiss_rect = ControlRect {
                x: cursor_x,
                y: btn_y,
                width: (offer_x + offer_width - PADDING - cursor_x).clamp(1.0, dismiss_w),
                height: BUTTON_HEIGHT,
            };
            let height = text_rect.height.max(BUTTON_HEIGHT) + PADDING * 2.0;
            (
                text_rect,
                apply_to_all_rect,
                load_associated_rect,
                load_from_directory_rect,
                dismiss_rect,
                height,
            )
        } else {
            let text_rect = ControlRect {
                x: offer_x + PADDING,
                y: PADDING,
                width: inner_width,
                height: text_height,
            };
            let mut row_y = text_rect.bottom() + GAP;
            let mut cursor_x = offer_x + PADDING;
            let right_limit = offer_x + offer_width - PADDING;

            let place_item = |cx: &mut f32, cy: &mut f32, wanted_w: f32| -> ControlRect {
                let w = wanted_w.min(inner_width).max(1.0);
                if *cx > offer_x + PADDING && *cx + w > right_limit {
                    *cx = offer_x + PADDING;
                    *cy += BUTTON_HEIGHT + GAP;
                }
                let rect = ControlRect {
                    x: *cx,
                    y: *cy,
                    width: w,
                    height: BUTTON_HEIGHT,
                };
                *cx = rect.right() + GAP;
                rect
            };

            let apply_to_all_rect = place_item(&mut cursor_x, &mut row_y, checkbox_w);
            let load_associated_rect = place_item(
                &mut cursor_x,
                &mut row_y,
                if has_associated { assoc_w } else { 1.0 },
            );
            let load_from_directory_rect = place_item(
                &mut cursor_x,
                &mut row_y,
                if has_directory { dir_w } else { 1.0 },
            );
            let dismiss_rect = place_item(&mut cursor_x, &mut row_y, dismiss_w);
            let height = dismiss_rect.bottom() + PADDING;
            (
                text_rect,
                apply_to_all_rect,
                load_associated_rect,
                load_from_directory_rect,
                dismiss_rect,
                height,
            )
        };

        let offer_rect = ControlRect {
            x: offer_x,
            y: 0.0,
            width: offer_width,
            height: offer_height.min(panel_height),
        };

        Self {
            panel_bounds,
            rail_rect,
            offer_rect,
            stacked,
            minimum_text_width: MIN_ASSOCIATION_TEXT_WIDTH,
            text_rect,
            apply_to_all_rect,
            load_associated_rect,
            load_from_directory_rect,
            dismiss_rect,
        }
    }
}

fn native_display_path(raw: &str) -> String {
    #[cfg(windows)]
    {
        raw.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        raw.replace('\\', "/")
    }
}

/// Controller for the video panel's associated-media offer bar, delegating resolution and
/// load decisions to L0 `hikari-workspace`.
pub struct AssociationOfferBarController {
    i18n: I18n,
    offer: AssociationOffer,
    offering: bool,
    apply_to_all: bool,
    remembered_answer: Option<AssociationAnswer>,
    load_associated_count: usize,
    load_directory_count: usize,
}

impl AssociationOfferBarController {
    pub fn new(i18n: I18n) -> Self {
        Self {
            i18n,
            offer: AssociationOffer::default(),
            offering: false,
            apply_to_all: false,
            remembered_answer: None,
            load_associated_count: 0,
            load_directory_count: 0,
        }
    }

    pub fn i18n(&self) -> &I18n {
        &self.i18n
    }

    pub fn offering(&self) -> bool {
        self.offering
    }

    pub fn current_offer(&self) -> &AssociationOffer {
        &self.offer
    }

    pub fn apply_to_all(&self) -> bool {
        self.apply_to_all
    }

    pub fn set_apply_to_all(&mut self, value: bool) {
        self.apply_to_all = value;
    }

    pub fn clear_batch_answer(&mut self) {
        self.apply_to_all = false;
        self.remembered_answer = None;
    }

    pub fn load_associated_count(&self) -> usize {
        self.load_associated_count
    }

    pub fn load_directory_count(&self) -> usize {
        self.load_directory_count
    }

    /// Evaluates `associations` and `directory_video` against `tab` using L0 [`association_offer`].
    /// Returns an immediate [`AssociationLoad`] if a batch `apply_to_all` answer already applies.
    pub fn present(
        &mut self,
        associations: &MediaAssociations,
        directory_video: &str,
        tab: &TabMediaPaths,
    ) -> Option<AssociationLoad> {
        let offer = association_offer(associations, directory_video, tab);
        if !offer.asks() {
            self.offer = AssociationOffer::default();
            self.offering = false;
            return None;
        }
        if let Some(answer) = self.remembered_answer {
            self.offer = AssociationOffer::default();
            self.offering = false;
            let load = association_load(&offer, answer);
            return load.loads_anything().then_some(load);
        }
        self.offer = offer;
        self.offering = true;
        None
    }

    /// Presents a pre-built [`AssociationOffer`] directly (useful for isolated layout/view tests).
    pub fn set_offer(&mut self, offer: AssociationOffer) {
        self.offering = offer.asks();
        self.offer = offer;
    }

    /// Formats the localized multi-line offer summary text.
    pub fn offer_text(&self) -> String {
        if !self.offering {
            return String::new();
        }
        let mut sections = Vec::new();
        if self.offer.associated() {
            let mut lines = vec![self.i18n.get("documents-associated-files").into_owned()];
            if !self.offer.video.is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", native_display_path(&self.offer.video));
                lines.push(self.i18n.format("documents-video", &args));
            }
            if !self.offer.audio.is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", native_display_path(&self.offer.audio));
                lines.push(self.i18n.format("documents-audio", &args));
            }
            if !self.offer.keyframes.is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", native_display_path(&self.offer.keyframes));
                lines.push(self.i18n.format("documents-keyframes", &args));
            }
            if !self.offer.timecodes.is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", native_display_path(&self.offer.timecodes));
                lines.push(self.i18n.format("documents-timecodes", &args));
            }
            sections.push(lines.join("\n"));
        }
        if !self.offer.directory_video.is_empty() {
            let file_name = Path::new(&self.offer.directory_video)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.offer.directory_video.clone());
            let mut args = FluentArgs::new();
            args.set("arg1", file_name);
            sections.push(self.i18n.format("documents-video-from-directory", &args));
        }
        if !self.offer.missing.is_empty() {
            let mut lines = vec![
                self.i18n
                    .get("documents-linked-files-not-found")
                    .into_owned(),
            ];
            for item in &self.offer.missing {
                let mut args = FluentArgs::new();
                args.set("arg1", item.path.as_str());
                let key = match item.kind {
                    MediaKind::Video => "documents-video",
                    MediaKind::Audio => "documents-audio",
                    MediaKind::Keyframes => "documents-keyframes",
                    MediaKind::Timecodes => "documents-timecodes",
                };
                lines.push(self.i18n.format(key, &args));
            }
            sections.push(lines.join("\n"));
        }
        sections.join("\n\n")
    }

    pub fn load_associated_visible(&self) -> bool {
        self.offering && self.offer.associated()
    }

    pub fn load_from_directory_visible(&self) -> bool {
        self.offering && !self.offer.directory_video.is_empty()
    }

    pub fn apply_to_all_visible(&self) -> bool {
        self.offering && self.offer.loads()
    }

    pub fn offer_associated_label(&self) -> String {
        if !self.offer.associated() {
            return String::new();
        }
        if !self.offer.directory_video.is_empty() {
            self.i18n.get("documents-load-associated").into_owned()
        } else {
            self.i18n.get("documents-yes").into_owned()
        }
    }

    pub fn offer_directory_label(&self) -> String {
        if self.offer.directory_video.is_empty() {
            return String::new();
        }
        if self.offer.associated() {
            self.i18n.get("documents-load-from-directory").into_owned()
        } else {
            self.i18n.get("documents-yes").into_owned()
        }
    }

    pub fn dismiss_label(&self) -> String {
        if self.offer.loads() {
            self.i18n.get("documents-no").into_owned()
        } else {
            self.i18n.get("documents-ok").into_owned()
        }
    }

    pub fn load_associated(&mut self) -> AssociationLoad {
        if !self.offering {
            return AssociationLoad::default();
        }
        self.load_associated_count += 1;
        if self.apply_to_all {
            self.remembered_answer = Some(AssociationAnswer::LoadAssociated);
        }
        let load = association_load(&self.offer, AssociationAnswer::LoadAssociated);
        self.offering = false;
        self.offer = AssociationOffer::default();
        load
    }

    pub fn load_from_directory(&mut self) -> AssociationLoad {
        if !self.offering {
            return AssociationLoad::default();
        }
        self.load_directory_count += 1;
        if self.apply_to_all {
            self.remembered_answer = Some(AssociationAnswer::LoadFromDirectory);
        }
        let load = association_load(&self.offer, AssociationAnswer::LoadFromDirectory);
        self.offering = false;
        self.offer = AssociationOffer::default();
        load
    }

    pub fn dismiss(&mut self) {
        if self.apply_to_all {
            self.remembered_answer = Some(AssociationAnswer::No);
        }
        self.offering = false;
        self.offer = AssociationOffer::default();
    }

    pub fn handle_escape(&mut self) -> bool {
        if !self.offering {
            return false;
        }
        self.dismiss();
        true
    }

    pub fn layout(
        &self,
        panel_width: f32,
        panel_height: f32,
        rail_width: f32,
    ) -> AssociationOfferLayout {
        let lines = self.offer_text().lines().count().max(1);
        AssociationOfferLayout::compute(
            panel_width,
            panel_height,
            rail_width,
            lines,
            self.load_associated_visible(),
            self.load_from_directory_visible(),
        )
    }

    /// Background RGBA of the offer banner (always opaque window background color).
    pub fn background_rgba(theme: BuiltinTheme) -> [u8; 4] {
        let bg = builtin_resolved(theme, &ThemePicks::default())
            .roles
            .background();
        [bg.r(), bg.g(), bg.b(), 255]
    }
}

/// GPUI L3 overlay view rendering [`AssociationOfferBarController`] beside the video tool rail.
pub struct AssociationOfferView {
    controller: AssociationOfferBarController,
    focus_handle: FocusHandle,
    theme: BuiltinTheme,
    panel_width: f32,
    panel_height: f32,
    rail_width: f32,
    _i18n_sub: Option<Subscription>,
}

impl AssociationOfferView {
    pub fn new(
        controller: AssociationOfferBarController,
        theme: BuiltinTheme,
        panel_width: f32,
        panel_height: f32,
        rail_width: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        Self {
            controller,
            focus_handle: cx.focus_handle(),
            theme,
            panel_width,
            panel_height,
            rail_width,
            _i18n_sub,
        }
    }

    pub fn controller(&self) -> &AssociationOfferBarController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut AssociationOfferBarController {
        &mut self.controller
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.controller.handle_escape() {
            cx.notify();
        }
    }
}

impl Focusable for AssociationOfferView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AssociationOfferView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let roles = builtin_resolved(self.theme, &ThemePicks::default()).roles;
        let bg = colour_to_rgba(roles.background());
        let fg = colour_to_rgba(roles.text());
        let border = colour_to_rgba(roles.line());
        let hover = colour_to_rgba(roles.hover());
        let pressed = colour_to_rgba(roles.pressed());

        let mut root = div()
            .id("association-offer-host")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .w(px(self.panel_width))
            .h(px(self.panel_height))
            .flex()
            .flex_row_for(dir);

        if self.rail_width > 0.0 {
            root = root.child(
                div()
                    .id("visual-tool-rail")
                    .w(px(self.rail_width))
                    .h_full()
                    .when(dir.is_rtl(), |d| d.border_l_1())
                    .when(!dir.is_rtl(), |d| d.border_r_1())
                    .border_color(border),
            );
        }

        if self.controller.offering() {
            let layout =
                self.controller
                    .layout(self.panel_width, self.panel_height, self.rail_width);
            let mut banner = div()
                .id("association-offer")
                .w(px(layout.offer_rect.width))
                .bg(bg)
                .text_color(fg)
                .border_b_1()
                .border_color(border)
                .p_2()
                .flex();
            banner = if layout.stacked {
                banner.flex_col().gap_2()
            } else {
                banner
                    .flex_row_for(dir)
                    .items_center()
                    .justify_between()
                    .gap_2()
            };
            banner = banner.child(
                div()
                    .when(!layout.stacked, |d| {
                        d.flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                    })
                    .min_w_0()
                    .child(SharedString::from(self.controller.offer_text())),
            );

            let mut buttons = div().flex_none().flex().flex_row_for(dir).gap_2();
            if self.controller.load_associated_visible() {
                let label = SharedString::from(self.controller.offer_associated_label());
                buttons = buttons.child(
                    div()
                        .id("load-associated")
                        .role(accesskit::Role::Button)
                        .aria_label(label.clone())
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(border)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(pressed))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _w, cx| {
                                let _ = this.controller.load_associated();
                                cx.notify();
                            }),
                        )
                        .child(label),
                );
            }
            if self.controller.load_from_directory_visible() {
                let label = SharedString::from(self.controller.offer_directory_label());
                buttons = buttons.child(
                    div()
                        .id("load-from-directory")
                        .role(accesskit::Role::Button)
                        .aria_label(label.clone())
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(border)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(pressed))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _w, cx| {
                                let _ = this.controller.load_from_directory();
                                cx.notify();
                            }),
                        )
                        .child(label),
                );
            }
            let dismiss_label = SharedString::from(self.controller.dismiss_label());
            buttons = buttons.child(
                div()
                    .id("dismiss-association")
                    .role(accesskit::Role::Button)
                    .aria_label(dismiss_label.clone())
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(pressed))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _w, cx| {
                            this.controller.dismiss();
                            cx.notify();
                        }),
                    )
                    .child(dismiss_label),
            );
            banner = banner.child(buttons);
            root = root.child(banner);
        }

        root
    }
}
