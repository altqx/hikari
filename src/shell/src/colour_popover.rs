use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    IntoElement, Pixels, Render, RenderOnce, SharedString, Size, Subscription, Task, WeakEntity,
    Window, div, prelude::*, px, size,
};
use hikari_editor_core::{
    COMPACT_RECENT_COLOURS, Channels, ColourPickerState, PALETTE_COLOURS, PointerButton,
    PointerButtons, PointerEventKind, PointerSample, PortalEvent, PortalFailure, PortalPickResult,
    SAMPLE_GRID_SIZE, ScreenPoint, ScreenRect, ScreenSamplerBackend, ScreenSamplerRoute,
    ScreenSamplerState, ScreenSamplerUnavailableReason, TagColour, ass_colour_text, colour_to_html,
    hsl_to_hsv, hsl_to_rgb, hsv_to_hsl, hsv_to_rgb, html_to_colour, parse_ass_colour,
    parse_hex_or_ass_colour, rgb_to_hsl, rgb_to_hsv,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId, ids};

use crate::colour_picker_content::ColourPickerContent;
use crate::colour_picker_window::ColourPickerOutside;
use crate::controls::Popover;
use crate::popup_window::hold_popups_open;
use crate::{I18nEntity, LocaleChanged, SettingsEntity};

const PREVIEW_DELAY: Duration = Duration::from_millis(50);
const SAMPLER_POLL: Duration = Duration::from_millis(16);
const POLLS_PER_REGRAB: u32 = 3;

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

/// How [`ColourPopover::open_with`] opens.
#[derive(Debug, Clone)]
pub struct ColourPickerOptions {
    /// The caller's own tag for what it is colouring, read back with [`ColourPopover::slot`].
    pub slot: i32,
    /// The popover's accessible name.
    pub title: SharedString,
    pub has_alpha: bool,
    /// Shows the "No colour" button, which reports [`ColourPopoverEvent::Clear`].
    pub can_clear: bool,
    pub start_dropper: bool,
    /// The opening control's bounds in window coordinates; `None` centres the popover.
    pub anchor: Option<Bounds<Pixels>>,
}

impl Default for ColourPickerOptions {
    fn default() -> Self {
        Self {
            slot: 0,
            title: SharedString::default(),
            has_alpha: true,
            can_clear: false,
            start_dropper: false,
            anchor: None,
        }
    }
}

/// What [`ColourPopover`] tells its caller. Every change arrives as `Preview` first, so `Accept`
/// only ends the edit and `Cancel` puts back the colour from before opening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColourPopoverEvent {
    Preview(TagColour),
    Accept(TagColour),
    /// "No colour" was pressed; follows `Accept`.
    Clear,
    Cancel,
    StartScreenSample,
}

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

struct OwnWindow {
    host: AnyWindowHandle,
    return_focus: Option<FocusHandle>,
    popup: Option<AnyWindowHandle>,
}

/// The colour being edited, its options and the screen eyedropper. Rendering it shows a popover
/// over its window, or beside it when the window is too small for the expanded picker;
/// [`ColourPickerContent`] draws the inside.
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
    options: ColourPickerOptions,
    generation: u64,
    full_size: Size<Pixels>,
    is_outside: Option<bool>,
    own_window: Option<OwnWindow>,
    preview: Option<Task<()>>,
    content: Option<WeakEntity<ColourPickerContent>>,
    hex_text: String,
    ass_text: String,
    html_text: String,
    dropper_cells: Vec<TagColour>,
    dropping: bool,
    pointer: PointerSample,
    sampler_polls: u32,
    sampler_watch: Option<Task<()>>,
    portal_asked: bool,
    portal_note: String,
    _i18n_sub: Subscription,
}

impl EventEmitter<ColourPopoverEvent> for ColourPopover {}

impl Focusable for ColourPopover {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ColourPopover {
    /// A picker using the screen sampler the app installed in [`ScreenSamplerFactoryGlobal`].
    pub fn installed(
        i18n: Entity<I18nEntity>,
        settings: Entity<SettingsEntity>,
        window_id: WindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let backend = cx
            .try_global::<ScreenSamplerFactoryGlobal>()
            .map(|factory| (factory.0)())
            .unwrap_or_else(|| Box::new(FallbackScreenSamplerBackend::from_env()));
        Self::new_with_backend(i18n, settings, window_id, backend, cx)
    }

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
            options: ColourPickerOptions::default(),
            generation: 0,
            full_size: size(px(560.0), px(540.0)),
            is_outside: None,
            own_window: None,
            preview: None,
            content: None,
            hex_text: html.clone(),
            ass_text: ass_colour_text(initial, false, false),
            html_text: html,
            dropper_cells: vec![TagColour::rgb(255, 255, 255); SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE],
            dropping: false,
            pointer: PointerSample::default(),
            sampler_polls: 0,
            sampler_watch: None,
            portal_asked: false,
            portal_note: String::new(),
            _i18n_sub,
        }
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

    pub fn slot(&self) -> i32 {
        self.options.slot
    }

    pub fn title(&self) -> &SharedString {
        &self.options.title
    }

    pub fn has_alpha(&self) -> bool {
        self.options.has_alpha
    }

    pub fn can_clear(&self) -> bool {
        self.options.can_clear
    }

    pub fn anchor(&self) -> Option<Bounds<Pixels>> {
        self.options.anchor
    }

    /// Room the expanded picker takes with its margins, as last drawn; a smaller host window
    /// shows the picker in a window of its own.
    pub fn full_size(&self) -> Size<Pixels> {
        self.full_size
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn own_window(&self) -> Option<AnyWindowHandle> {
        self.own_window.as_ref()?.popup
    }

    /// Whether the caller has to open the picker's own window now.
    pub(crate) fn start_own_window(
        &mut self,
        host: AnyWindowHandle,
        return_focus: Option<FocusHandle>,
    ) -> bool {
        let starts = self.own_window.is_none();
        if starts {
            self.own_window = Some(OwnWindow {
                host,
                return_focus,
                popup: None,
            });
        }
        starts
    }

    /// Without a `popup`, which means that it couldn't open, the picker shows in the host.
    pub(crate) fn own_window_opened(
        &mut self,
        generation: u64,
        popup: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        let is_wanted = self.generation == generation;
        match (self.own_window.as_mut().filter(|_| is_wanted), popup) {
            (Some(own), Some(popup)) => own.popup = Some(popup),
            (Some(_), None) => {
                self.own_window = None;
                self.is_outside = Some(false);
                cx.notify();
            }
            (None, Some(popup)) => close_window(popup, cx),
            (None, None) => {}
        }
    }

    /// Keeps the colour when the window closed by itself, as after a click in another app.
    pub(crate) fn own_window_closed(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self.generation == generation {
            self.accept(cx);
        }
    }

    fn close_own_window(&mut self, gives_focus_back: bool, cx: &mut Context<Self>) {
        let Some(own) = self.own_window.take() else {
            return;
        };
        if let Some(focus) = own.return_focus.filter(|_| gives_focus_back) {
            cx.defer(move |cx| {
                let _ = own
                    .host
                    .update(cx, |_, window, cx| window.focus(&focus, cx));
            });
        }
        if let Some(popup) = own.popup {
            close_window(popup, cx);
        }
    }

    pub(crate) fn i18n(&self) -> &Entity<I18nEntity> {
        &self.i18n
    }

    pub(crate) fn set_content(&mut self, content: WeakEntity<ColourPickerContent>) {
        self.content = Some(content);
    }

    /// Enter and a click outside: takes half-typed fields too, then accepts. `window` is the one
    /// showing the picker.
    pub fn keep(picker: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let content = picker
            .read(cx)
            .content
            .as_ref()
            .and_then(WeakEntity::upgrade);
        match content {
            Some(content) => content.update(cx, |content, cx| content.accept(window, cx)),
            None => picker.update(cx, |picker, cx| picker.accept(cx)),
        }
    }

    pub(crate) fn set_full_size(&mut self, full_size: Size<Pixels>) {
        self.full_size = full_size;
    }

    pub fn palette_colours(&self) -> &'static [TagColour] {
        &PALETTE_COLOURS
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

    /// Opens on `initial`. If the picker may still be open for something else, first call
    /// [`Self::accept_for_reopen`] and apply the colour it returns to that; an `Accept` sent from
    /// here would arrive after [`Self::slot`] has changed.
    pub fn open_with(
        &mut self,
        initial: TagColour,
        options: ColourPickerOptions,
        cx: &mut Context<Self>,
    ) {
        self.close_own_window(false, cx);
        let settings = self.settings.read(cx);
        let recent = settings.text(ids::COLOUR_PICKER_RECENT_COLOURS, self.window_id);
        self.switch_clicks = settings.boolean(ids::COLOUR_PICKER_SWITCH_CLICKS, self.window_id);
        self.picker.load_from_string(&recent);
        let start_dropper = options.start_dropper;
        self.original = TagColour {
            a: if options.has_alpha { initial.a } else { 0 },
            ..initial
        };
        self.colour = self.original;
        self.options = options;
        self.generation += 1;
        self.is_outside = None;
        self.preview = None;
        self.sync_models_from_rgb();
        self.sync_texts();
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
        self.queue_preview(cx);
        cx.notify();
    }

    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8, cx: &mut Context<Self>) {
        self.colour.r = r;
        self.colour.g = g;
        self.colour.b = b;
        self.sync_models_from_rgb();
        self.sync_texts();
        self.queue_preview(cx);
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
        self.queue_preview(cx);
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
        self.queue_preview(cx);
        cx.notify();
    }

    pub fn set_alpha(&mut self, alpha: u8, cx: &mut Context<Self>) {
        if !self.options.has_alpha {
            return;
        }
        self.colour.a = alpha;
        self.queue_preview(cx);
        cx.notify();
    }

    /// Applies RGB from a swatch or eyedropper while keeping the current alpha value.
    pub fn pick_colour(&mut self, colour: TagColour, cx: &mut Context<Self>) {
        self.set_rgb(colour.r, colour.g, colour.b, cx);
    }

    pub fn pick_palette(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(&colour) = PALETTE_COLOURS.get(index) {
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
                self.watch_sampler(cx);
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
                    ScreenRect::default(),
                    true,
                    false,
                );
                self.watch_sampler(cx);
                cx.emit(ColourPopoverEvent::StartScreenSample);
                cx.notify();
            }
            ScreenSamplerRoute::Unavailable(_) => {
                cx.notify();
            }
        }
    }

    fn watch_sampler(&mut self, cx: &mut Context<Self>) {
        self.pointer = self.backend.poll_pointer().pop().unwrap_or_default();
        self.sampler_polls = 0;
        let popups_open = hold_popups_open(cx);
        self.sampler_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SAMPLER_POLL).await;
                if !matches!(this.update(cx, |this, cx| this.poll_sampler(cx)), Ok(true)) {
                    break;
                }
            }
            drop(popups_open);
        }));
    }

    fn poll_sampler(&mut self, cx: &mut Context<Self>) -> bool {
        self.sampler_polls += 1;
        if self.sampler_polls.is_multiple_of(POLLS_PER_REGRAB) {
            self.sampler.on_regrab_tick(self.backend.as_mut());
        }
        if self.dropping {
            for now in self.backend.poll_pointer() {
                let before = std::mem::replace(&mut self.pointer, now);
                for (kind, button) in now.changes_since(before) {
                    self.handle_sampler_pointer(kind, now.position, button, now.buttons(), cx);
                }
            }
        }
        if self.sampler.portal_busy() {
            self.poll_portal(cx);
        }
        self.dropping || self.sampler.portal_busy()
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

    /// Keeps the colour, as Enter and a click outside do.
    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.close_own_window(true, cx);
        if let Some(colour) = self.accept_for_reopen(cx) {
            cx.emit(ColourPopoverEvent::Preview(colour));
        }
        cx.emit(ColourPopoverEvent::Accept(self.colour));
    }

    /// Keeps the colour without an event, for a caller about to open the picker again; returns a
    /// last change it has not reported as [`ColourPopoverEvent::Preview`] yet.
    #[must_use]
    pub fn accept_for_reopen(&mut self, cx: &mut Context<Self>) -> Option<TagColour> {
        if !self.open {
            return None;
        }
        self.close_own_window(false, cx);
        self.stop_dropper(cx);
        self.portal_asked = false;
        let serialized = self.picker.record_recent(self.colour);
        let _ = self.settings.update(cx, |s, cx| {
            s.set(ids::COLOUR_PICKER_RECENT_COLOURS, serialized, cx)
        });
        self.open = false;
        cx.notify();
        self.preview.take().map(|_| self.colour)
    }

    /// The "No colour" button.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.open && self.options.can_clear {
            self.accept(cx);
            cx.emit(ColourPopoverEvent::Clear);
        }
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.close_own_window(true, cx);
        self.preview = None;
        self.stop_dropper(cx);
        self.portal_asked = false;
        self.open = false;
        cx.emit(ColourPopoverEvent::Cancel);
        cx.notify();
    }

    fn queue_preview(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.preview = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.preview.take().is_some() {
                    cx.emit(ColourPopoverEvent::Preview(this.colour));
                }
            });
        }));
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

fn close_window(window: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    });
}

impl Render for ColourPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div();
        }
        let picker = cx.entity();
        let is_outside = *self.is_outside.get_or_insert_with(|| {
            let host = window.viewport_size();
            host.width < self.full_size.width || host.height < self.full_size.height
        });
        if is_outside {
            div().child(ColourPickerOutside { picker })
        } else {
            div().child(ColourPickerHost { picker })
        }
    }
}

#[derive(IntoElement)]
struct ColourPickerHost {
    picker: Entity<ColourPopover>,
}

impl RenderOnce for ColourPickerHost {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let picker = self.picker;
        let (generation, anchor, title) = {
            let state = picker.read(cx);
            (
                state.generation,
                state.options.anchor,
                state.options.title.clone(),
            )
        };
        let content = {
            let picker = picker.clone();
            window.use_keyed_state(
                ("colour-picker-content", generation),
                cx,
                move |window, cx| ColourPickerContent::new(picker, window, cx),
            )
        };
        let kept = picker.clone();
        Popover::new(("colour-popover", generation), anchor, title)
            .on_keep(move |window, cx| ColourPopover::keep(&kept, window, cx))
            .on_revert(move |_, cx| picker.update(cx, |picker, cx| picker.cancel(cx)))
            .child(content)
    }
}
