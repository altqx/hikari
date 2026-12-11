use gpui::{
    Context, Entity, EventEmitter, MouseButton, Render, SharedString, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{
    ColourPickerState, MAX_RECENT_COLOURS, ScreenSamplerRoute, TagColour, ass_colour_text,
    colour_to_html, html_to_colour, parse_ass_colour,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{I18nEntity, SettingsEntity, active_theme, colour_to_rgba};

/// Events emitted by [`ColourPopover`] during live preview, accept, cancel, or eyedropper triggers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColourPopoverEvent {
    Preview(TagColour),
    Accept(TagColour),
    Cancel,
    StartScreenSample,
}

/// Live-preview ASS colour picker popover with RGB/HSV/HSL, recent swatches, and screen eyedropper hook.
pub struct ColourPopover {
    i18n: Entity<I18nEntity>,
    settings: Entity<SettingsEntity>,
    window_id: WindowId,
    picker: ColourPickerState,
    colour: TagColour,
    switch_clicks: bool,
    open: bool,
    colour_slot: i32,
    ass_text: String,
    html_text: String,
    route: ScreenSamplerRoute,
}

impl EventEmitter<ColourPopoverEvent> for ColourPopover {}

impl ColourPopover {
    pub fn new(
        i18n: Entity<I18nEntity>,
        settings: Entity<SettingsEntity>,
        window_id: WindowId,
        route: ScreenSamplerRoute,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut picker = ColourPickerState::new();
        let recent = settings
            .read(cx)
            .text(ids::COLOUR_PICKER_RECENT_COLOURS, window_id);
        picker.load_from_string(&recent);
        let switch_clicks = settings
            .read(cx)
            .boolean(ids::COLOUR_PICKER_SWITCH_CLICKS, window_id);
        let initial = TagColour::default();
        Self {
            i18n,
            settings,
            window_id,
            picker,
            colour: initial,
            switch_clicks,
            open: false,
            colour_slot: 1,
            ass_text: ass_colour_text(initial, false, false),
            html_text: colour_to_html(initial.r, initial.g, initial.b),
            route,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn colour(&self) -> TagColour {
        self.colour
    }

    pub fn colour_slot(&self) -> i32 {
        self.colour_slot
    }

    pub fn recent_colours(&self) -> &[TagColour] {
        self.picker.recent()
    }

    pub fn switch_clicks(&self) -> bool {
        self.switch_clicks
    }

    pub fn sampler_route(&self) -> ScreenSamplerRoute {
        self.route
    }

    pub fn open_for(&mut self, slot: i32, initial: TagColour, cx: &mut Context<Self>) {
        self.colour_slot = slot;
        let recent = self
            .settings
            .read(cx)
            .text(ids::COLOUR_PICKER_RECENT_COLOURS, self.window_id);
        self.picker.load_from_string(&recent);
        self.switch_clicks = self
            .settings
            .read(cx)
            .boolean(ids::COLOUR_PICKER_SWITCH_CLICKS, self.window_id);
        self.colour = initial;
        self.sync_texts();
        self.open = true;
        cx.notify();
    }

    pub fn set_colour(&mut self, colour: TagColour, cx: &mut Context<Self>) {
        self.colour = colour;
        self.sync_texts();
        cx.emit(ColourPopoverEvent::Preview(colour));
        cx.notify();
    }

    pub fn set_html_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.html_text = text.to_owned();
        let ch = html_to_colour(text);
        let next = TagColour::rgba_ass(ch.a, ch.b, ch.c, self.colour.a);
        self.colour = next;
        self.ass_text = ass_colour_text(next, false, false);
        cx.emit(ColourPopoverEvent::Preview(next));
        cx.notify();
    }

    pub fn set_ass_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.ass_text = text.to_owned();
        let next = parse_ass_colour(text);
        self.colour = next;
        self.html_text = colour_to_html(next.r, next.g, next.b);
        cx.emit(ColourPopoverEvent::Preview(next));
        cx.notify();
    }

    pub fn set_switch_clicks(&mut self, switch_clicks: bool, cx: &mut Context<Self>) {
        self.switch_clicks = switch_clicks;
        let _ = self.settings.update(cx, |s, cx| {
            s.set(ids::COLOUR_PICKER_SWITCH_CLICKS, switch_clicks, cx)
        });
        cx.notify();
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let colour = self.colour;
        let mut recent: Vec<TagColour> = self.picker.recent().to_vec();
        recent.retain(|&c| c != colour);
        recent.insert(0, colour);
        recent.truncate(MAX_RECENT_COLOURS);
        let serialized: String = recent
            .iter()
            .map(|&c| ass_colour_text(c, true, true))
            .collect::<Vec<_>>()
            .join("|");
        self.picker.load_from_string(&serialized);
        let _ = self.settings.update(cx, |s, cx| {
            s.set(
                ids::COLOUR_PICKER_RECENT_COLOURS,
                self.picker.store_to_string(),
                cx,
            )
        });
        self.open = false;
        cx.emit(ColourPopoverEvent::Accept(colour));
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        cx.emit(ColourPopoverEvent::Cancel);
        cx.notify();
    }

    fn sync_texts(&mut self) {
        self.ass_text = ass_colour_text(self.colour, false, false);
        self.html_text = colour_to_html(self.colour.r, self.colour.g, self.colour.b);
    }
}

impl Render for ColourPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().id("colour-popover-closed");
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let c = self.colour;
        let preview_rgba = gpui::rgba(
            ((u32::from(c.r)) << 24)
                | ((u32::from(c.g)) << 16)
                | ((u32::from(c.b)) << 8)
                | u32::from(255u8.saturating_sub(c.a)),
        );

        let mut recent_row = div().flex().flex_wrap().gap_1();
        for (idx, &swatch) in self.picker.recent().iter().enumerate() {
            let rgba = gpui::rgba(
                ((u32::from(swatch.r)) << 24)
                    | ((u32::from(swatch.g)) << 16)
                    | ((u32::from(swatch.b)) << 8)
                    | 0xff,
            );
            let label = SharedString::from(colour_to_html(swatch.r, swatch.g, swatch.b));
            recent_row = recent_row.child(
                div()
                    .id(("colour-recent", idx))
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded(px(3.0))
                    .bg(rgba)
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .a11y_button(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_colour(swatch, cx);
                        }),
                    ),
            );
        }

        div()
            .id("colour-popover")
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded(px(6.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(36.0))
                            .h(px(24.0))
                            .rounded(px(4.0))
                            .bg(preview_rgba)
                            .border_1()
                            .border_color(colour_to_rgba(roles.line())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child(SharedString::from(self.ass_text.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child(SharedString::from(self.html_text.clone())),
                    ),
            )
            .child(recent_row)
            .child({
                let (eyedropper_label, ok_label, cancel_label) = {
                    let i18n = self.i18n.read(cx);
                    (
                        SharedString::from(i18n.get("colours-pick-a-colour-from-the").into_owned()),
                        SharedString::from(i18n.get("main-window-ok").into_owned()),
                        SharedString::from(i18n.get("editor-cancel").into_owned()),
                    )
                };
                div()
                    .flex()
                    .gap_2()
                    .when(self.route.is_available(), |el| {
                        el.child(
                            div()
                                .id("colour-eyedropper")
                                .px_2()
                                .py_1()
                                .rounded(px(4.0))
                                .bg(colour_to_rgba(roles.control()))
                                .a11y_button(eyedropper_label.clone())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_, _, _, cx| {
                                        cx.emit(ColourPopoverEvent::StartScreenSample);
                                    }),
                                )
                                .child(eyedropper_label),
                        )
                    })
                    .child(
                        div()
                            .id("colour-accept")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(colour_to_rgba(roles.accent()))
                            .a11y_button(ok_label.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.accept(cx);
                                }),
                            )
                            .child(ok_label),
                    )
                    .child(
                        div()
                            .id("colour-cancel")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(colour_to_rgba(roles.control()))
                            .a11y_button(cancel_label.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.cancel(cx);
                                }),
                            )
                            .child(cancel_label),
                    )
            })
    }
}
