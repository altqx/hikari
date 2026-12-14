use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, Global, KeyDownEvent, MouseButton,
    Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{
    COMPACT_RECENT_COLOURS, Channels, ColourPickerState, PALETTE_COLOURS, PALETTE_SIZE,
    PointerButton, PointerButtons, PointerEventKind, PortalEvent, PortalFailure, PortalPickResult,
    SAMPLE_GRID_SIZE, ScreenPoint, ScreenRect, ScreenSamplerBackend, ScreenSamplerRoute,
    ScreenSamplerState, ScreenSamplerUnavailableReason, TagColour, ass_colour_text, colour_to_html,
    hsl_to_hsv, hsl_to_rgb, hsv_to_hsl, hsv_to_rgb, html_to_colour, parse_ass_colour,
    parse_hex_or_ass_colour, rgb_to_hsl, rgb_to_hsv, route_for,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    I18nEntity, LocaleChanged, LocaleDirectionExt as _, SettingsEntity, active_theme,
    colour_to_rgba,
};

/// App-wide factory installed by `hikari-app` (L4) to inject `NativeScreenSampler` without L3->L1 deps.
pub struct ScreenSamplerFactoryGlobal(pub Box<dyn Fn() -> Box<dyn ScreenSamplerBackend>>);

impl Global for ScreenSamplerFactoryGlobal {}

/// Fallback backend used in headless tests when no L4 factory global is installed.
pub struct FallbackScreenSamplerBackend {
    platform: String,
    wayland_session: bool,
}

impl FallbackScreenSamplerBackend {
    pub fn from_env() -> Self {
        let wayland_session = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let platform = if cfg!(target_os = "windows") {
            "windows"
        } else if wayland_session {
            "wayland"
        } else {
            "xcb"
        };
        Self {
            platform: platform.to_owned(),
            wayland_session,
        }
    }

    pub fn with_route(route: ScreenSamplerRoute) -> Self {
        match route {
            ScreenSamplerRoute::Grab => Self {
                platform: "xcb".to_owned(),
                wayland_session: false,
            },
            ScreenSamplerRoute::Portal | ScreenSamplerRoute::Unavailable(_) => Self {
                platform: "wayland".to_owned(),
                wayland_session: true,
            },
        }
    }
}

impl ScreenSamplerBackend for FallbackScreenSamplerBackend {
    fn platform_name(&self) -> &str {
        &self.platform
    }

    fn is_wayland_session(&self) -> bool {
        self.wayland_session
    }

    fn portal_offers_pick_color(&self) -> bool {
        false
    }

    fn sample_patch(
        &self,
        _global: ScreenPoint,
    ) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
        [[TagColour::rgb(0, 0, 0); SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE]
    }

    fn available_geometry_at(&self, _global: ScreenPoint) -> ScreenRect {
        ScreenRect::new(0, 0, 1920, 1080)
    }

    fn cursor_position(&self) -> ScreenPoint {
        ScreenPoint::default()
    }

    fn set_pointer_grab(&mut self, _grab: bool) -> bool {
        true
    }

    fn start_portal_pick(&mut self) -> Result<(), String> {
        Err("portal backend unavailable".to_owned())
    }
}

/// Colour space tab active in the expanded colour popover.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ColourMode {
    #[default]
    Rgb,
    Hsl,
    Hsv,
}

/// Interactive focus target inside [`ColourPopover`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColourPopoverField {
    Hex,
    Ass,
    Html,
    Red,
    Green,
    Blue,
    HslHue,
    HslSaturation,
    Lightness,
    HsvHue,
    HsvSaturation,
    HsvValue,
    Alpha,
    Spectrum,
    HueStrip,
    Palette,
    Eyedropper,
}

/// Events emitted by [`ColourPopover`] during live preview, accept, cancel, or eyedropper triggers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColourPopoverEvent {
    Preview(TagColour),
    Accept(TagColour),
    Cancel,
    StartScreenSample,
}

const PALETTE_COLUMNS: usize = 8;

fn format_unavailable_reason(i18n: &I18nEntity, reason: ScreenSamplerUnavailableReason) -> String {
    match reason {
        ScreenSamplerUnavailableReason::NoPortalInWaylandSession => {
            i18n.get("colours-picking-a-colour-from-the").into_owned()
        }
    }
}

fn format_portal_failure(i18n: &I18nEntity, failure: &PortalFailure) -> String {
    match failure {
        PortalFailure::Unavailable(reason) => format_unavailable_reason(i18n, *reason),
        PortalFailure::PortalNotInUse => i18n
            .get("colours-the-desktop-s-screenshot-portal")
            .into_owned(),
        PortalFailure::DesktopFailed => i18n.get("colours-the-desktop-could-not-pick").into_owned(),
        PortalFailure::Transport(msg) => msg.clone(),
    }
}

fn palette_label(i18n: &I18nEntity, index: usize) -> String {
    match index {
        0 => i18n.get("colours-white").into_owned(),
        1 => i18n.get("colours-light-grey").into_owned(),
        2 => i18n.get("colours-grey").into_owned(),
        3 => i18n.get("colours-dark-grey").into_owned(),
        4 => i18n.get("colours-black").into_owned(),
        5 => i18n.get("colours-red").into_owned(),
        6 => i18n.get("colours-green").into_owned(),
        7 => i18n.get("colours-blue").into_owned(),
        8 => i18n.get("colours-yellow").into_owned(),
        9 => i18n.get("colours-cyan").into_owned(),
        10 => i18n.get("colours-magenta").into_owned(),
        11 => i18n.get("colours-orange").into_owned(),
        12 => i18n.get("colours-lime").into_owned(),
        13 => i18n.get("colours-spring-green").into_owned(),
        14 => i18n.get("colours-azure").into_owned(),
        15 => i18n.get("colours-violet").into_owned(),
        _ => String::new(),
    }
}

/// Live-preview ASS colour picker popover with RGB/HSL/HSV, palette, recents, and screen eyedropper.
pub struct ColourPopover {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    settings: Entity<SettingsEntity>,
    window_id: WindowId,
    picker: ColourPickerState,
    backend: Box<dyn ScreenSamplerBackend>,
    sampler: ScreenSamplerState,
    original: TagColour,
    colour: TagColour,
    hsl: Channels,
    hsv: Channels,
    switch_clicks: bool,
    open: bool,
    expanded: bool,
    mode: ColourMode,
    colour_slot: i32,
    hex_text: String,
    ass_text: String,
    html_text: String,
    palette_current: usize,
    focused_field: Option<ColourPopoverField>,
    pending_field_text: Option<(ColourPopoverField, String)>,
    dropper_cells: Vec<TagColour>,
    dropping: bool,
    portal_asked: bool,
    portal_note: String,
    window_geometry: ScreenRect,
    _i18n_sub: Subscription,
}

impl EventEmitter<ColourPopoverEvent> for ColourPopover {}

impl Focusable for ColourPopover {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ColourPopover {
    pub fn new(
        i18n: Entity<I18nEntity>,
        settings: Entity<SettingsEntity>,
        window_id: WindowId,
        route: ScreenSamplerRoute,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut pop = Self::new_with_backend(
            i18n,
            settings,
            window_id,
            Box::new(FallbackScreenSamplerBackend::with_route(route)),
            cx,
        );
        pop.sampler.set_route(route);
        pop
    }

    pub fn new_with_backend(
        i18n: Entity<I18nEntity>,
        settings: Entity<SettingsEntity>,
        window_id: WindowId,
        backend: Box<dyn ScreenSamplerBackend>,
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
        let hsl = rgb_to_hsl(
            i32::from(initial.r),
            i32::from(initial.g),
            i32::from(initial.b),
        );
        let hsv = rgb_to_hsv(
            i32::from(initial.r),
            i32::from(initial.g),
            i32::from(initial.b),
        );
        let html = colour_to_html(initial.r, initial.g, initial.b);
        let _i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| {
            cx.notify();
        });
        Self {
            focus_handle: cx.focus_handle(),
            i18n,
            settings,
            window_id,
            picker,
            backend,
            sampler: ScreenSamplerState::new(),
            original: initial,
            colour: initial,
            hsl,
            hsv,
            switch_clicks,
            open: false,
            expanded: false,
            mode: ColourMode::Rgb,
            colour_slot: 1,
            hex_text: html.clone(),
            ass_text: ass_colour_text(initial, false, false),
            html_text: html,
            palette_current: 0,
            focused_field: None,
            pending_field_text: None,
            dropper_cells: vec![TagColour::rgb(0, 0, 0); SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE],
            dropping: false,
            portal_asked: false,
            portal_note: String::new(),
            window_geometry: ScreenRect::new(0, 0, 1024, 768),
            _i18n_sub,
        }
    }

    pub fn slot(&self) -> i32 {
        self.colour_slot
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn set_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        self.expanded = expanded;
        cx.notify();
    }

    pub fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        cx.notify();
    }

    pub fn full_picker_visible(&self) -> bool {
        self.expanded
    }

    pub fn screen_dropper_visible(&self) -> bool {
        self.expanded || self.dropping
    }

    pub fn mode(&self) -> ColourMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ColourMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    pub fn colour(&self) -> TagColour {
        self.colour
    }

    pub fn original_colour(&self) -> TagColour {
        self.original
    }

    pub fn hsl(&self) -> Channels {
        self.hsl
    }

    pub fn hsv(&self) -> Channels {
        self.hsv
    }

    pub fn hex_text(&self) -> &str {
        &self.hex_text
    }

    pub fn ass_text(&self) -> &str {
        &self.ass_text
    }

    pub fn html_text(&self) -> &str {
        &self.html_text
    }

    pub fn colour_slot(&self) -> i32 {
        self.colour_slot
    }

    pub fn palette_colours(&self) -> &'static [TagColour] {
        &PALETTE_COLOURS
    }

    pub fn palette_current(&self) -> usize {
        self.palette_current
    }

    pub fn set_palette_current(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < PALETTE_SIZE {
            self.palette_current = index;
            cx.notify();
        }
    }

    pub fn palette_accessible_name(&self, index: usize, cx: &gpui::App) -> String {
        palette_label(self.i18n.read(cx), index)
    }

    pub fn recent_colours(&self) -> &[TagColour] {
        self.picker.recent()
    }

    pub fn visible_recent_colours(&self) -> &[TagColour] {
        let all = self.picker.recent();
        let limit = if self.expanded {
            all.len()
        } else {
            COMPACT_RECENT_COLOURS.min(all.len())
        };
        &all[..limit]
    }

    pub fn recent_accessible_name(&self, index: usize) -> Option<String> {
        self.picker
            .recent()
            .get(index)
            .map(|&c| ass_colour_text(c, true, false))
    }

    pub fn recent_store_string(&self) -> String {
        self.picker.store_to_string()
    }

    pub fn load_recent_from_string(&mut self, text: &str, cx: &mut Context<Self>) {
        self.picker.load_from_string(text);
        let stored = self.picker.store_to_string();
        let _ = self.settings.update(cx, |s, cx| {
            s.set(ids::COLOUR_PICKER_RECENT_COLOURS, stored, cx)
        });
        cx.notify();
    }

    pub fn before_accessible_name(&self, cx: &gpui::App) -> String {
        let mut args = FluentArgs::new();
        args.set(
            "arg1",
            colour_to_html(self.original.r, self.original.g, self.original.b),
        );
        self.i18n.read(cx).format("colours-previous-colour", &args)
    }

    pub fn after_accessible_name(&self, cx: &gpui::App) -> String {
        let mut args = FluentArgs::new();
        args.set(
            "arg1",
            colour_to_html(self.colour.r, self.colour.g, self.colour.b),
        );
        self.i18n.read(cx).format("colours-new-colour", &args)
    }

    pub fn accessible_title(&self, cx: &gpui::App) -> String {
        let i18n = self.i18n.read(cx);
        match self.colour_slot {
            1 => i18n.get("editor-primary-colour").into_owned(),
            2 => i18n.get("editor-secondary-colour-for-karaoke").into_owned(),
            3 => i18n.get("editor-border-colour").into_owned(),
            4 => i18n.get("editor-shadow-colour").into_owned(),
            _ => String::new(),
        }
    }

    pub fn switch_clicks(&self) -> bool {
        self.switch_clicks
    }

    pub fn set_switch_clicks(&mut self, switch_clicks: bool, cx: &mut Context<Self>) {
        self.switch_clicks = switch_clicks;
        let _ = self.settings.update(cx, |s, cx| {
            s.set(ids::COLOUR_PICKER_SWITCH_CLICKS, switch_clicks, cx)
        });
        cx.notify();
    }

    pub fn set_sampler_backend(
        &mut self,
        backend: Box<dyn ScreenSamplerBackend>,
        cx: &mut Context<Self>,
    ) {
        self.stop_dropper(cx);
        self.backend = backend;
        self.sampler = ScreenSamplerState::new();
        cx.notify();
    }

    pub fn set_sampler_route(&mut self, route: ScreenSamplerRoute, cx: &mut Context<Self>) {
        self.stop_dropper(cx);
        self.sampler.set_route(route);
        cx.notify();
    }

    pub fn set_window_geometry(&mut self, rect: ScreenRect) {
        self.window_geometry = rect;
    }

    pub fn sampler_route(&mut self) -> ScreenSamplerRoute {
        self.sampler.route(self.backend.as_ref())
    }

    pub fn sampler_state(&self) -> &ScreenSamplerState {
        &self.sampler
    }

    pub fn sample_at(&mut self, global: ScreenPoint) -> Vec<TagColour> {
        self.sampler.sample(self.backend.as_ref(), global)
    }

    pub fn dropping(&self) -> bool {
        self.dropping
    }

    pub fn portal_asked(&self) -> bool {
        self.portal_asked
    }

    pub fn portal_busy(&self) -> bool {
        self.sampler.portal_busy()
    }

    pub fn dropper_cells(&self) -> &[TagColour] {
        &self.dropper_cells
    }

    pub fn eyedropper_enabled(&mut self) -> bool {
        self.sampler.available(self.backend.as_ref()) && !self.sampler.portal_busy()
    }

    pub fn unavailable_reason_text(&mut self, cx: &gpui::App) -> String {
        self.sampler
            .unavailable_reason(self.backend.as_ref())
            .map(|r| format_unavailable_reason(self.i18n.read(cx), r))
            .unwrap_or_default()
    }

    pub fn eyedropper_description(&mut self, cx: &gpui::App) -> String {
        self.unavailable_reason_text(cx)
    }

    pub fn dropper_note_text(&mut self, cx: &gpui::App) -> String {
        if self.sampler.available(self.backend.as_ref()) {
            self.portal_note.clone()
        } else {
            self.unavailable_reason_text(cx)
        }
    }

    pub fn dropper_note_visible(&mut self, cx: &gpui::App) -> bool {
        let text = self.dropper_note_text(cx);
        !text.is_empty() && (self.expanded || !self.portal_note.is_empty())
    }

    pub fn open_for(&mut self, slot: i32, initial: TagColour, cx: &mut Context<Self>) {
        self.open_for_with_dropper(slot, initial, false, cx);
    }

    pub fn open_for_with_dropper(
        &mut self,
        slot: i32,
        initial: TagColour,
        start_dropper: bool,
        cx: &mut Context<Self>,
    ) {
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
        self.original = initial;
        self.colour = initial;
        self.sync_models_from_rgb();
        self.sync_texts();
        self.focused_field = None;
        self.pending_field_text = None;
        self.portal_note.clear();
        self.portal_asked = false;
        self.open = true;
        if start_dropper {
            self.start_dropper(cx);
        }
        cx.notify();
    }

    pub fn set_colour(&mut self, colour: TagColour, cx: &mut Context<Self>) {
        self.colour = colour;
        self.sync_models_from_rgb();
        self.sync_texts();
        self.emit_preview(cx);
        cx.notify();
    }

    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8, cx: &mut Context<Self>) {
        self.colour.r = r;
        self.colour.g = g;
        self.colour.b = b;
        self.sync_models_from_rgb();
        self.sync_texts();
        self.emit_preview(cx);
        cx.notify();
    }

    pub fn set_hsl(&mut self, h: u8, s: u8, l: u8, cx: &mut Context<Self>) {
        self.hsl = Channels::new(h, s, l);
        let rgb = hsl_to_rgb(i32::from(h), i32::from(s), i32::from(l));
        self.hsv = hsl_to_hsv(i32::from(h), i32::from(s), i32::from(l));
        self.colour.r = rgb.a;
        self.colour.g = rgb.b;
        self.colour.b = rgb.c;
        self.sync_texts();
        self.emit_preview(cx);
        cx.notify();
    }

    pub fn set_hsv(&mut self, h: u8, s: u8, v: u8, cx: &mut Context<Self>) {
        self.hsv = Channels::new(h, s, v);
        let rgb = hsv_to_rgb(i32::from(h), i32::from(s), i32::from(v));
        self.hsl = hsv_to_hsl(i32::from(h), i32::from(s), i32::from(v));
        self.colour.r = rgb.a;
        self.colour.g = rgb.b;
        self.colour.b = rgb.c;
        self.sync_texts();
        self.emit_preview(cx);
        cx.notify();
    }

    pub fn set_alpha(&mut self, alpha: u8, cx: &mut Context<Self>) {
        self.colour.a = alpha;
        self.emit_preview(cx);
        cx.notify();
    }

    /// Applies RGB from a swatch or eyedropper while keeping the current alpha value.
    pub fn pick_colour(&mut self, colour: TagColour, cx: &mut Context<Self>) {
        self.set_rgb(colour.r, colour.g, colour.b, cx);
    }

    pub fn pick_palette(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(&colour) = PALETTE_COLOURS.get(index) {
            self.palette_current = index;
            self.pick_colour(colour, cx);
        }
    }

    pub fn pick_recent(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(&colour) = self.picker.recent().get(index) {
            self.pick_colour(colour, cx);
        }
    }

    pub fn pick_dropper_cell(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(&colour) = self.dropper_cells.get(index) {
            self.pick_colour(colour, cx);
        }
    }

    /// Parses `#RGB`, `#RRGGBB`, or `&H[AA]BBGGRR&`; resets `hex_text` on invalid input.
    pub fn set_hex_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if let Some(parsed) = parse_hex_or_ass_colour(text) {
            self.set_rgb(parsed.r, parsed.g, parsed.b, cx);
            true
        } else {
            self.hex_text = colour_to_html(self.colour.r, self.colour.g, self.colour.b);
            cx.notify();
            false
        }
    }

    pub fn set_html_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let ch = html_to_colour(text);
        self.set_rgb(ch.a, ch.b, ch.c, cx);
    }

    pub fn set_ass_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let parsed = parse_ass_colour(text);
        self.set_rgb(parsed.r, parsed.g, parsed.b, cx);
    }

    pub fn focus_field(&mut self, field: ColourPopoverField, cx: &mut Context<Self>) {
        self.commit_pending_field(cx);
        self.focused_field = Some(field);
        cx.notify();
    }

    pub fn focused_field(&self) -> Option<ColourPopoverField> {
        self.focused_field
    }

    pub fn set_field_text(
        &mut self,
        field: ColourPopoverField,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let value = text.into();
        self.focused_field = Some(field);
        match field {
            ColourPopoverField::Hex => self.hex_text = value.clone(),
            ColourPopoverField::Ass => self.ass_text = value.clone(),
            ColourPopoverField::Html => self.html_text = value.clone(),
            _ => {}
        }
        self.pending_field_text = Some((field, value));
        cx.notify();
    }

    pub fn commit_pending_field(&mut self, cx: &mut Context<Self>) {
        let Some((field, text)) = self.pending_field_text.take() else {
            return;
        };
        let parse_u8 = |s: &str| s.trim().parse::<i32>().ok().map(|v| v.clamp(0, 255) as u8);
        match field {
            ColourPopoverField::Hex => {
                let _ = self.set_hex_text(&text, cx);
            }
            ColourPopoverField::Ass => self.set_ass_text(&text, cx),
            ColourPopoverField::Html => self.set_html_text(&text, cx),
            ColourPopoverField::Red => {
                if let Some(v) = parse_u8(&text) {
                    self.set_rgb(v, self.colour.g, self.colour.b, cx);
                }
            }
            ColourPopoverField::Green => {
                if let Some(v) = parse_u8(&text) {
                    self.set_rgb(self.colour.r, v, self.colour.b, cx);
                }
            }
            ColourPopoverField::Blue => {
                if let Some(v) = parse_u8(&text) {
                    self.set_rgb(self.colour.r, self.colour.g, v, cx);
                }
            }
            ColourPopoverField::HslHue => {
                if let Some(v) = parse_u8(&text) {
                    self.set_hsl(v, self.hsl.b, self.hsl.c, cx);
                }
            }
            ColourPopoverField::HslSaturation => {
                if let Some(v) = parse_u8(&text) {
                    self.set_hsl(self.hsl.a, v, self.hsl.c, cx);
                }
            }
            ColourPopoverField::Lightness => {
                if let Some(v) = parse_u8(&text) {
                    self.set_hsl(self.hsl.a, self.hsl.b, v, cx);
                }
            }
            ColourPopoverField::HsvHue => {
                if let Some(v) = parse_u8(&text) {
                    self.set_hsv(v, self.hsv.b, self.hsv.c, cx);
                }
            }
            ColourPopoverField::HsvSaturation => {
                if let Some(v) = parse_u8(&text) {
                    self.set_hsv(self.hsv.a, v, self.hsv.c, cx);
                }
            }
            ColourPopoverField::HsvValue => {
                if let Some(v) = parse_u8(&text) {
                    self.set_hsv(self.hsv.a, self.hsv.b, v, cx);
                }
            }
            ColourPopoverField::Alpha => {
                if let Some(v) = parse_u8(&text) {
                    self.set_alpha(v, cx);
                }
            }
            ColourPopoverField::Spectrum
            | ColourPopoverField::HueStrip
            | ColourPopoverField::Palette
            | ColourPopoverField::Eyedropper => {}
        }
    }

    pub fn handle_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return false;
        }
        let step: i32 = if shift { 16 } else { 1 };
        match key {
            "escape" => {
                self.cancel(cx);
                true
            }
            "enter" | "return" => {
                if self.focused_field == Some(ColourPopoverField::Palette) {
                    self.pick_palette(self.palette_current, cx);
                } else {
                    self.commit_pending_field(cx);
                }
                self.accept(cx);
                true
            }
            "space" | " " => match self.focused_field {
                Some(ColourPopoverField::Palette) => {
                    self.pick_palette(self.palette_current, cx);
                    true
                }
                Some(ColourPopoverField::Eyedropper) => {
                    self.start_dropper(cx);
                    true
                }
                _ => false,
            },
            "left" => match self.focused_field {
                Some(ColourPopoverField::Spectrum) => {
                    let s = (i32::from(self.hsv.b) - step).clamp(0, 255) as u8;
                    self.set_hsv(self.hsv.a, s, self.hsv.c, cx);
                    true
                }
                Some(ColourPopoverField::Palette) => {
                    if self.palette_current > 0 {
                        self.palette_current -= 1;
                        cx.notify();
                    }
                    true
                }
                _ => false,
            },
            "right" => match self.focused_field {
                Some(ColourPopoverField::Spectrum) => {
                    let s = (i32::from(self.hsv.b) + step).clamp(0, 255) as u8;
                    self.set_hsv(self.hsv.a, s, self.hsv.c, cx);
                    true
                }
                Some(ColourPopoverField::Palette) => {
                    if self.palette_current + 1 < PALETTE_SIZE {
                        self.palette_current += 1;
                        cx.notify();
                    }
                    true
                }
                _ => false,
            },
            "up" => match self.focused_field {
                Some(ColourPopoverField::Spectrum) => {
                    let v = (i32::from(self.hsv.c) - step).clamp(0, 255) as u8;
                    self.set_hsv(self.hsv.a, self.hsv.b, v, cx);
                    true
                }
                Some(ColourPopoverField::HueStrip) => {
                    let h = (i32::from(self.hsv.a) - step).clamp(0, 255) as u8;
                    self.set_hsv(h, self.hsv.b, self.hsv.c, cx);
                    true
                }
                Some(ColourPopoverField::Palette) => {
                    if self.palette_current >= PALETTE_COLUMNS {
                        self.palette_current -= PALETTE_COLUMNS;
                        cx.notify();
                    }
                    true
                }
                _ => false,
            },
            "down" => match self.focused_field {
                Some(ColourPopoverField::Spectrum) => {
                    let v = (i32::from(self.hsv.c) + step).clamp(0, 255) as u8;
                    self.set_hsv(self.hsv.a, self.hsv.b, v, cx);
                    true
                }
                Some(ColourPopoverField::HueStrip) => {
                    let h = (i32::from(self.hsv.a) + step).clamp(0, 255) as u8;
                    self.set_hsv(h, self.hsv.b, self.hsv.c, cx);
                    true
                }
                Some(ColourPopoverField::Palette) => {
                    if self.palette_current + PALETTE_COLUMNS < PALETTE_SIZE {
                        self.palette_current += PALETTE_COLUMNS;
                        cx.notify();
                    }
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub fn start_dropper(&mut self, cx: &mut Context<Self>) {
        match self.sampler.route(self.backend.as_ref()) {
            ScreenSamplerRoute::Portal => {
                if self.sampler.portal_busy() {
                    return;
                }
                self.portal_asked = true;
                self.portal_note.clear();
                let mut events = Vec::new();
                self.sampler
                    .pick_from_portal(self.backend.as_mut(), |ev| events.push(ev));
                self.apply_portal_events(events, cx);
                cx.emit(ColourPopoverEvent::StartScreenSample);
                cx.notify();
            }
            ScreenSamplerRoute::Grab => {
                if self.dropping {
                    return;
                }
                self.dropping = true;
                self.sampler.start_tracking(
                    self.backend.as_mut(),
                    self.window_geometry,
                    true,
                    false,
                );
                cx.emit(ColourPopoverEvent::StartScreenSample);
                cx.notify();
            }
            ScreenSamplerRoute::Unavailable(_) => {
                cx.notify();
            }
        }
    }

    pub fn stop_dropper(&mut self, cx: &mut Context<Self>) {
        if !self.dropping && !self.sampler.tracking() {
            return;
        }
        self.dropping = false;
        self.sampler.stop_tracking(self.backend.as_mut());
        cx.notify();
    }

    /// Processes a pointer event while the screen dropper is active.
    pub fn handle_sampler_pointer(
        &mut self,
        kind: PointerEventKind,
        local: ScreenPoint,
        button: PointerButton,
        buttons: PointerButtons,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.dropping {
            return false;
        }
        let (Some(ev), consumed) = self.sampler.on_pointer_event(kind, local, button, buttons)
        else {
            return false;
        };
        let left = ev.button == PointerButton::Left;
        let right = ev.button == PointerButton::Right;
        let interesting = ev.kind == PointerEventKind::Move
            || (ev.kind == PointerEventKind::Press && left)
            || (ev.kind == PointerEventKind::Release && (left || right));
        if !interesting {
            return consumed;
        }
        let cells = self.sampler.sample(self.backend.as_ref(), ev.global);
        if cells.len() == SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE {
            self.dropper_cells = cells;
        }
        if ev.kind == PointerEventKind::Release && right {
            let centre_idx = (SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE) / 2;
            if let Some(&centre) = self.dropper_cells.get(centre_idx) {
                self.pick_colour(centre, cx);
            }
            self.stop_dropper(cx);
        } else if ev.kind == PointerEventKind::Press && left {
            self.stop_dropper(cx);
        } else {
            cx.notify();
        }
        consumed
    }

    pub fn answer_portal(
        &mut self,
        response: u32,
        red: f64,
        green: f64,
        blue: f64,
        cx: &mut Context<Self>,
    ) {
        let mut events = Vec::new();
        self.sampler
            .answer_portal(response, red, green, blue, |ev| events.push(ev));
        self.apply_portal_events(events, cx);
    }

    pub fn fail_portal_call(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        self.sampler.fail_portal_call(message, |ev| events.push(ev));
        self.apply_portal_events(events, cx);
    }

    /// Polls the underlying backend for an asynchronous portal colour pick completion.
    pub fn poll_portal(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(result) = self.backend.poll_portal_pick() else {
            return false;
        };
        match result {
            PortalPickResult::Response {
                code,
                red,
                green,
                blue,
            } => self.answer_portal(code, red, green, blue, cx),
            PortalPickResult::TransportError(msg) => self.fail_portal_call(msg, cx),
        }
        true
    }

    fn apply_portal_events(&mut self, events: Vec<PortalEvent>, cx: &mut Context<Self>) {
        for ev in events {
            match ev {
                PortalEvent::Picked(colour) => {
                    if self.portal_asked {
                        self.portal_asked = false;
                        if self.open {
                            self.pick_colour(colour, cx);
                        }
                    }
                }
                PortalEvent::Failed(failure) => {
                    if self.portal_asked {
                        self.portal_asked = false;
                        self.portal_note = format_portal_failure(self.i18n.read(cx), &failure);
                    }
                }
                PortalEvent::BusyChanged(false) => {
                    self.portal_asked = false;
                }
                PortalEvent::BusyChanged(true) => {}
            }
        }
        cx.notify();
    }

    /// Commits any pending inline field edit and accepts the popover (matching click-outside behaviour).
    pub fn dismiss_outside(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.commit_pending_field(cx);
        self.accept(cx);
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if let Some(colour) = self.accept_inner(cx) {
            cx.emit(ColourPopoverEvent::Accept(colour));
        }
    }

    /// Commits pending edits and records recent colour without emitting [`ColourPopoverEvent::Accept`].
    pub fn accept_for_reopen(&mut self, cx: &mut Context<Self>) {
        let _ = self.accept_inner(cx);
    }

    fn accept_inner(&mut self, cx: &mut Context<Self>) -> Option<TagColour> {
        if !self.open {
            return None;
        }
        self.commit_pending_field(cx);
        self.stop_dropper(cx);
        self.portal_asked = false;
        let colour = self.colour;
        let serialized = self.picker.record_recent(colour);
        let _ = self.settings.update(cx, |s, cx| {
            s.set(ids::COLOUR_PICKER_RECENT_COLOURS, serialized, cx)
        });
        self.open = false;
        cx.notify();
        Some(colour)
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.pending_field_text = None;
        self.stop_dropper(cx);
        self.portal_asked = false;
        self.open = false;
        cx.emit(ColourPopoverEvent::Cancel);
        cx.notify();
    }

    fn emit_preview(&self, cx: &mut Context<Self>) {
        if self.open {
            cx.emit(ColourPopoverEvent::Preview(self.colour));
        }
    }

    fn sync_models_from_rgb(&mut self) {
        self.hsl = rgb_to_hsl(
            i32::from(self.colour.r),
            i32::from(self.colour.g),
            i32::from(self.colour.b),
        );
        self.hsv = rgb_to_hsv(
            i32::from(self.colour.r),
            i32::from(self.colour.g),
            i32::from(self.colour.b),
        );
    }

    fn sync_texts(&mut self) {
        self.ass_text = ass_colour_text(self.colour, false, false);
        let html = colour_to_html(self.colour.r, self.colour.g, self.colour.b);
        self.html_text = html.clone();
        self.hex_text = html;
    }
}

pub fn default_sampler_route() -> ScreenSamplerRoute {
    let wayland_env = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let platform = if cfg!(target_os = "windows") {
        "windows"
    } else if wayland_env {
        "wayland"
    } else {
        "xcb"
    };
    route_for(platform, wayland_env, wayland_env)
}

impl Render for ColourPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().id("colour-popover-closed");
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let orig = self.original;
        let c = self.colour;
        let orig_rgba = gpui::rgba(
            ((u32::from(orig.r)) << 24)
                | ((u32::from(orig.g)) << 16)
                | ((u32::from(orig.b)) << 8)
                | 0xff,
        );
        let preview_rgba = gpui::rgba(
            ((u32::from(c.r)) << 24)
                | ((u32::from(c.g)) << 16)
                | ((u32::from(c.b)) << 8)
                | u32::from(255u8.saturating_sub(c.a)),
        );

        let before_name = SharedString::from(self.before_accessible_name(cx));
        let after_name = SharedString::from(self.after_accessible_name(cx));
        let eyedropper_enabled = self.eyedropper_enabled();
        let note_text = self.dropper_note_text(cx);
        let note_visible = self.dropper_note_visible(cx);
        let show_dropper = self.screen_dropper_visible();

        let (
            dir,
            eyedropper_label,
            more_label,
            ok_label,
            cancel_label,
            switch_label,
            rgb_label,
            hsl_label,
            hsv_label,
        ) = {
            let i18n = self.i18n.read(cx);
            (
                i18n.direction(),
                SharedString::from(i18n.get("colours-pick-a-colour-from-the").into_owned()),
                SharedString::from(
                    if self.expanded {
                        i18n.get("colours-less")
                    } else {
                        i18n.get("colours-more")
                    }
                    .into_owned(),
                ),
                SharedString::from(i18n.get("main-window-ok").into_owned()),
                SharedString::from(i18n.get("editor-cancel").into_owned()),
                SharedString::from(
                    i18n.get("colours-click-opens-the-picker-right")
                        .into_owned(),
                ),
                SharedString::from(i18n.get("colours-rgb").into_owned()),
                SharedString::from(i18n.get("colours-hsl").into_owned()),
                SharedString::from(i18n.get("colours-hsv").into_owned()),
            )
        };

        let mut palette_row = div().flex().flex_wrap().gap_1();
        for (idx, &swatch) in PALETTE_COLOURS.iter().enumerate() {
            let rgba = gpui::rgba(
                ((u32::from(swatch.r)) << 24)
                    | ((u32::from(swatch.g)) << 16)
                    | ((u32::from(swatch.b)) << 8)
                    | 0xff,
            );
            let label = SharedString::from(self.palette_accessible_name(idx, cx));
            palette_row = palette_row.child(
                div()
                    .id(("colour-palette", idx))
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
                            this.pick_palette(idx, cx);
                        }),
                    ),
            );
        }

        let visible_recent: Vec<TagColour> = self.visible_recent_colours().to_vec();
        let mut recent_row = div().flex().flex_wrap().gap_1();
        for (idx, swatch) in visible_recent.into_iter().enumerate() {
            let rgba = gpui::rgba(
                ((u32::from(swatch.r)) << 24)
                    | ((u32::from(swatch.g)) << 16)
                    | ((u32::from(swatch.b)) << 8)
                    | 0xff,
            );
            let label = SharedString::from(ass_colour_text(swatch, true, false));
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
                            this.pick_recent(idx, cx);
                        }),
                    ),
            );
        }

        div()
            .id("colour-popover")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let _ = this.handle_key(
                    event.keystroke.key.as_str(),
                    event.keystroke.modifiers.shift,
                    cx,
                );
            }))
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
                    .flex_row_for(dir)
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("colour-before")
                            .w(px(28.0))
                            .h(px(24.0))
                            .rounded(px(3.0))
                            .bg(orig_rgba)
                            .border_1()
                            .border_color(colour_to_rgba(roles.line()))
                            .aria_label(before_name),
                    )
                    .child(
                        div()
                            .id("colour-after")
                            .w(px(28.0))
                            .h(px(24.0))
                            .rounded(px(3.0))
                            .bg(preview_rgba)
                            .border_1()
                            .border_color(colour_to_rgba(roles.line()))
                            .aria_label(after_name),
                    )
                    .child(
                        div()
                            .id("colour-hex")
                            .text_xs()
                            .child(SharedString::from(self.hex_text.clone())),
                    )
                    .child(
                        div()
                            .id("colour-eyedropper")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(colour_to_rgba(if self.dropping {
                                roles.accent()
                            } else {
                                roles.control()
                            }))
                            .a11y_button(eyedropper_label.clone())
                            .when(eyedropper_enabled, |el| {
                                el.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.start_dropper(cx);
                                    }),
                                )
                            })
                            .child(eyedropper_label),
                    ),
            )
            .when(show_dropper, |el| {
                let mut grid = div()
                    .id("colour-screen-dropper")
                    .flex()
                    .flex_wrap()
                    .w(px(70.0));
                for (idx, &cell) in self.dropper_cells.iter().enumerate() {
                    let rgba = gpui::rgba(
                        ((u32::from(cell.r)) << 24)
                            | ((u32::from(cell.g)) << 16)
                            | ((u32::from(cell.b)) << 8)
                            | 0xff,
                    );
                    grid = grid.child(
                        div()
                            .id(("colour-dropper-cell", idx))
                            .w(px(10.0))
                            .h(px(10.0))
                            .bg(rgba)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.pick_dropper_cell(idx, cx);
                                }),
                            ),
                    );
                }
                el.child(grid)
            })
            .when(note_visible, |el| {
                el.child(
                    div()
                        .id("colour-dropper-note")
                        .text_xs()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(note_text)),
                )
            })
            .child(palette_row)
            .child(recent_row)
            .when(self.expanded, |el| {
                el.child(
                    div()
                        .id("colour-full")
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .id("colour-mode-rgb")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .bg(colour_to_rgba(if self.mode == ColourMode::Rgb {
                                            roles.accent()
                                        } else {
                                            roles.control()
                                        }))
                                        .a11y_button(rgb_label.clone())
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.set_mode(ColourMode::Rgb, cx);
                                            }),
                                        )
                                        .child(rgb_label),
                                )
                                .child(
                                    div()
                                        .id("colour-mode-hsl")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .bg(colour_to_rgba(if self.mode == ColourMode::Hsl {
                                            roles.accent()
                                        } else {
                                            roles.control()
                                        }))
                                        .a11y_button(hsl_label.clone())
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.set_mode(ColourMode::Hsl, cx);
                                            }),
                                        )
                                        .child(hsl_label),
                                )
                                .child(
                                    div()
                                        .id("colour-mode-hsv")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .bg(colour_to_rgba(if self.mode == ColourMode::Hsv {
                                            roles.accent()
                                        } else {
                                            roles.control()
                                        }))
                                        .a11y_button(hsv_label.clone())
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.set_mode(ColourMode::Hsv, cx);
                                            }),
                                        )
                                        .child(hsv_label),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .text_xs()
                                .child(SharedString::from(self.ass_text.clone()))
                                .child(SharedString::from(self.html_text.clone())),
                        )
                        .child(
                            div()
                                .id("colour-switch-clicks")
                                .px_2()
                                .py_1()
                                .rounded(px(4.0))
                                .bg(colour_to_rgba(if self.switch_clicks {
                                    roles.accent()
                                } else {
                                    roles.control()
                                }))
                                .a11y_checkbox(switch_label.clone(), self.switch_clicks)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.set_switch_clicks(!this.switch_clicks, cx);
                                    }),
                                )
                                .child(switch_label),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap_2()
                    .child(
                        div()
                            .id("colour-more")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(colour_to_rgba(roles.control()))
                            .a11y_button(more_label.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_expanded(cx);
                                }),
                            )
                            .child(more_label),
                    )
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
                    ),
            )
    }
}
