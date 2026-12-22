use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Size, Task,
    Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, accesskit, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::{
    I18nHandle, LayoutDirection, LocaleDirectionExt as _, active_theme, close_on_focus_loss,
    colour_to_rgba,
};
use hikari_theme::{ThemeMetrics, UiFontRoot, open_hikari_window};

const POPOVER_WIDTH: f32 = 240.0;
const POPOVER_HEIGHT_RGB: f32 = 176.0;
const POPOVER_HEIGHT_RGBA: f32 = 212.0;
const SCREEN_MARGIN: f32 = 8.0;

/// Script dialog colour in RGB + opacity (`a = 255` opaque, `a = 0` fully transparent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptColour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for ScriptColour {
    fn default() -> Self {
        Self::rgb(0, 0, 0)
    }
}

impl ScriptColour {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn ass_transparency(self) -> u8 {
        255 - self.a
    }

    pub const fn from_rgb_ass_transparency(r: u8, g: u8, b: u8, transparency: u8) -> Self {
        Self {
            r,
            g,
            b,
            a: 255 - transparency,
        }
    }

    pub fn to_gpui_rgba(self) -> gpui::Rgba {
        gpui::rgba(
            (u32::from(self.r) << 24)
                | (u32::from(self.g) << 16)
                | (u32::from(self.b) << 8)
                | u32::from(self.a),
        )
    }
}

/// Parses Aegisub legacy `#RRGGBB` or `#TTRRGGBB` (where `TT` is ASS transparency `255 - alpha`).
pub fn parse_legacy_colour(legacy: &str) -> ScriptColour {
    let hex = legacy.strip_prefix('#').unwrap_or(legacy);
    if hex.len() == 8
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let tt = ((v >> 24) & 0xff) as u8;
        let r = ((v >> 16) & 0xff) as u8;
        let g = ((v >> 8) & 0xff) as u8;
        let b = (v & 0xff) as u8;
        return ScriptColour::from_rgb_ass_transparency(r, g, b, tt);
    }
    if hex.len() == 6
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let r = ((v >> 16) & 0xff) as u8;
        let g = ((v >> 8) & 0xff) as u8;
        let b = (v & 0xff) as u8;
        return ScriptColour::rgb(r, g, b);
    }
    ScriptColour::default()
}

/// Formats as Aegisub legacy `#RRGGBB`, or `#TTRRGGBB` when `with_alpha` and transparent.
pub fn format_legacy_colour(c: ScriptColour, with_alpha: bool) -> String {
    let tt = c.ass_transparency();
    if with_alpha && tt != 0 {
        format!("#{tt:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    }
}

/// Formats for the script dialog text field (`#RRGGBB` for `color`, `#RRGGBBTT` for `coloralpha`).
pub fn format_colour_field(c: ScriptColour, with_alpha: bool) -> String {
    if with_alpha {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            c.r,
            c.g,
            c.b,
            c.ass_transparency()
        )
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    }
}

/// Parses HTML (`#RRGGBB`, `RRGGBB`, `#RRGGBBTT`, `RRGGBBTT`) or ASS (`&HBBGGRR&`, `&HTTBGGRR&`) input.
pub fn parse_colour_input(
    input: &str,
    with_alpha: bool,
    fallback_alpha: u8,
) -> Option<ScriptColour> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
    {
        let hex = rest.strip_suffix('&').unwrap_or(rest);
        if hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(v) = u32::from_str_radix(hex, 16)
        {
            let b = ((v >> 16) & 0xff) as u8;
            let g = ((v >> 8) & 0xff) as u8;
            let r = (v & 0xff) as u8;
            return Some(ScriptColour::rgba(
                r,
                g,
                b,
                if with_alpha { fallback_alpha } else { 255 },
            ));
        }
        if with_alpha
            && hex.len() == 8
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(v) = u32::from_str_radix(hex, 16)
        {
            let tt = ((v >> 24) & 0xff) as u8;
            let b = ((v >> 16) & 0xff) as u8;
            let g = ((v >> 8) & 0xff) as u8;
            let r = (v & 0xff) as u8;
            return Some(ScriptColour::from_rgb_ass_transparency(r, g, b, tt));
        }
        return None;
    }

    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if hex.len() == 6
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let r = ((v >> 16) & 0xff) as u8;
        let g = ((v >> 8) & 0xff) as u8;
        let b = (v & 0xff) as u8;
        return Some(ScriptColour::rgba(
            r,
            g,
            b,
            if with_alpha { fallback_alpha } else { 255 },
        ));
    }
    if with_alpha
        && hex.len() == 8
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let r = ((v >> 24) & 0xff) as u8;
        let g = ((v >> 16) & 0xff) as u8;
        let b = ((v >> 8) & 0xff) as u8;
        let tt = (v & 0xff) as u8;
        return Some(ScriptColour::from_rgb_ass_transparency(r, g, b, tt));
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourPopoverOutcome {
    Committed(ScriptColour),
    Reverted(ScriptColour),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourPopoverEvent {
    Preview(ScriptColour),
    Finished(ColourPopoverOutcome),
}

pub fn place_colour_popover(
    anchor_screen: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    with_alpha: bool,
) -> Bounds<Pixels> {
    let w = POPOVER_WIDTH;
    let h = if with_alpha {
        POPOVER_HEIGHT_RGBA
    } else {
        POPOVER_HEIGHT_RGB
    };
    let sx = f32::from(screen.origin.x);
    let sy = f32::from(screen.origin.y);
    let sw = f32::from(screen.size.width).max(w + 2.0 * SCREEN_MARGIN);
    let sh = f32::from(screen.size.height).max(h + 2.0 * SCREEN_MARGIN);
    let anchor_bottom = f32::from(anchor_screen.origin.y) + f32::from(anchor_screen.size.height);
    let below_y = anchor_bottom + 4.0;
    let above_y = f32::from(anchor_screen.origin.y) - h - 4.0;
    let y = if below_y + h <= sy + sh - SCREEN_MARGIN {
        below_y
    } else if above_y >= sy + SCREEN_MARGIN {
        above_y
    } else {
        below_y.clamp(
            sy + SCREEN_MARGIN,
            (sy + sh - SCREEN_MARGIN - h).max(sy + SCREEN_MARGIN),
        )
    };
    let x = f32::from(anchor_screen.origin.x).clamp(
        sx + SCREEN_MARGIN,
        (sx + sw - SCREEN_MARGIN - w).max(sx + SCREEN_MARGIN),
    );
    Bounds {
        origin: Point::new(px(x), px(y)),
        size: Size::new(px(w), px(h)),
    }
}

pub struct ColourPopoverHandle {
    pub window: WindowHandle<UiFontRoot>,
    pub view: Entity<ScriptColourPopover>,
    pub bounds: Bounds<Pixels>,
}

type PreviewCallback = Box<dyn Fn(ScriptColour, &mut App) + 'static>;
type FinishCallback = Box<dyn FnOnce(ColourPopoverOutcome, &mut App) + 'static>;

pub struct ScriptColourPopover {
    initial: ScriptColour,
    current: ScriptColour,
    with_alpha: bool,
    aria_label: SharedString,
    focus_handle: FocusHandle,
    on_preview: Option<PreviewCallback>,
    on_finish: Option<FinishCallback>,
    finished: bool,
}

impl EventEmitter<ColourPopoverEvent> for ScriptColourPopover {}

impl Focusable for ScriptColourPopover {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ScriptColourPopover {
    pub fn colour(&self) -> ScriptColour {
        self.current
    }

    pub fn initial(&self) -> ScriptColour {
        self.initial
    }

    pub fn shows_alpha(&self) -> bool {
        self.with_alpha
    }

    pub fn is_open(&self) -> bool {
        !self.finished
    }

    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8, cx: &mut Context<Self>) {
        self.current = ScriptColour::rgba(r, g, b, self.current.a);
        self.emit_preview(cx);
    }

    pub fn set_ass_transparency(&mut self, tt: u8, cx: &mut Context<Self>) {
        if !self.with_alpha {
            return;
        }
        self.current = ScriptColour::from_rgb_ass_transparency(
            self.current.r,
            self.current.g,
            self.current.b,
            tt,
        );
        self.emit_preview(cx);
    }

    fn emit_preview(&mut self, cx: &mut Context<Self>) {
        let colour = self.current;
        cx.emit(ColourPopoverEvent::Preview(colour));
        if let Some(cb) = &self.on_preview {
            cb(colour, cx);
        }
        cx.notify();
    }

    pub fn commit(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.finish(ColourPopoverOutcome::Committed(self.current), window, cx);
    }

    pub fn revert(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.current = self.initial;
        self.emit_preview(cx);
        self.finish(ColourPopoverOutcome::Reverted(self.initial), window, cx);
    }

    pub fn handle_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" => {
                self.revert(Some(window), cx);
                true
            }
            "enter" => {
                self.commit(Some(window), cx);
                true
            }
            _ => false,
        }
    }

    fn finish(
        &mut self,
        outcome: ColourPopoverOutcome,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        cx.emit(ColourPopoverEvent::Finished(outcome));
        if let Some(cb) = self.on_finish.take() {
            cx.defer(move |cx| cb(outcome, cx));
        }
        if let Some(win) = window {
            win.remove_window();
        }
        cx.notify();
    }
}

impl Render for ScriptColourPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let field_text = SharedString::from(format_colour_field(self.current, self.with_alpha));
        let swatch = self.current.to_gpui_rgba();

        let mut root = div()
            .id("hikari-script-colour-popover")
            .track_focus(&self.focus_handle)
            .role(accesskit::Role::Dialog)
            .aria_label(self.aria_label.clone())
            .size_full()
            .p(px(ThemeMetrics::SPACING[2]))
            .bg(raised)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.handle_key(event.keystroke.key.as_str(), window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("hikari-script-colour-preview")
                    .h(px(40.0))
                    .w_full()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(border)
                    .bg(swatch),
            )
            .child(
                div()
                    .id("hikari-script-colour-hex")
                    .text_color(text)
                    .child(field_text),
            );

        if self.with_alpha {
            let alpha_text = SharedString::from(format!("{:02X}", self.current.ass_transparency()));
            root = root.child(
                div()
                    .id("hikari-script-colour-alpha")
                    .a11y_text_field(self.aria_label.clone(), alpha_text.clone(), false)
                    .text_color(text)
                    .child(alpha_text),
            );
        }

        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let mut swatches = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(ThemeMetrics::SPACING[0]));
        for (idx, preset) in [
            ScriptColour::rgb(255, 0, 0),
            ScriptColour::rgb(0, 255, 0),
            ScriptColour::rgb(0, 0, 255),
            ScriptColour::rgb(255, 255, 255),
            ScriptColour::rgb(0, 0, 0),
        ]
        .into_iter()
        .enumerate()
        {
            swatches = swatches.child(
                div()
                    .id(("hikari-script-colour-swatch", idx))
                    .size(px(24.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(border)
                    .bg(preset.to_gpui_rgba())
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.set_rgb(preset.r, preset.g, preset.b, cx);
                        }),
                    ),
            );
        }

        root.child(swatches)
    }
}

pub struct ColourPopoverSpec {
    pub initial: ScriptColour,
    pub with_alpha: bool,
    pub anchor_screen: Bounds<Pixels>,
    pub screen: Bounds<Pixels>,
    pub aria_label: SharedString,
}

/// Opens a floating `WindowKind::PopUp` colour popover beside `spec.anchor_screen`.
pub fn open_colour_popover(
    spec: ColourPopoverSpec,
    on_preview: impl Fn(ScriptColour, &mut App) + 'static,
    on_finish: impl FnOnce(ColourPopoverOutcome, &mut App) + 'static,
    cx: &mut App,
) -> Task<Result<ColourPopoverHandle, Arc<str>>> {
    let ColourPopoverSpec {
        initial,
        with_alpha,
        anchor_screen,
        screen,
        aria_label,
    } = spec;
    let bounds = place_colour_popover(anchor_screen, screen, with_alpha);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        ..Default::default()
    };

    let preview_cb: PreviewCallback = Box::new(on_preview);
    let finish_cb: FinishCallback = Box::new(on_finish);
    let view_slot: Arc<Mutex<Option<Entity<ScriptColourPopover>>>> = Arc::new(Mutex::new(None));
    let view_slot_init = Arc::clone(&view_slot);

    let opening = open_hikari_window(cx, options, move |window, cx| {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let entity = cx.new(move |cx| {
            close_on_focus_loss(window, cx, |this: &mut ScriptColourPopover, window, cx| {
                this.commit(Some(window), cx);
            });
            let weak = cx.weak_entity();
            window.on_window_should_close(cx, move |_window, cx| {
                let _ = weak.update(cx, |this: &mut ScriptColourPopover, cx| {
                    this.commit(None, cx);
                });
                true
            });
            ScriptColourPopover {
                initial,
                current: initial,
                with_alpha,
                aria_label,
                focus_handle,
                on_preview: Some(preview_cb),
                on_finish: Some(finish_cb),
                finished: false,
            }
        });
        *view_slot_init.lock().unwrap_or_else(|e| e.into_inner()) = Some(entity.clone());
        entity
    });

    cx.spawn(async move |_cx| {
        let window = opening
            .await
            .map_err(|err| Arc::<str>::from(format!("{err:#}")))?;
        let view = view_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or_else(|| Arc::<str>::from("colour popover view missing"))?;
        Ok(ColourPopoverHandle {
            window,
            view,
            bounds,
        })
    })
}
