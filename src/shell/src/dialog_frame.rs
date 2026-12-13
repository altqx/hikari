use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Render, Window, div,
    prelude::*, px,
};
use hikari_settings::{SettingValue, WindowId as SettingsWindowId, ids};

use crate::adapters::{I18nEntity, SettingsEntity};
use crate::theme_bridge::{active_theme, colour_to_rgba};
use crate::window_frame::{Desktop, FrameVisibility, WindowFrameController, WindowFrameHints};

/// Vertical drop below the opener's centre when a dialog opens for the first time.
pub const DIALOG_DROP_PX: i32 = 20;
/// Margin kept around a newly centred or non-resizable dialog inside the screen work area.
pub const DIALOG_MARGIN_PX: i32 = 20;
/// Minimum horizontal pixels of a remembered dialog's top edge that must remain on a screen.
pub const DIALOG_GRIP_PX: i32 = 64;
/// Maximum unconstrained window dimension matching Qt's `QWINDOWSIZE_MAX`.
pub const DIALOG_UNBOUNDED_PX: i32 = 16_777_215;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntPoint {
    pub x: i32,
    pub y: i32,
}

impl IntPoint {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntSize {
    pub width: i32,
    pub height: i32,
}

impl IntSize {
    pub const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }

    pub const fn bounded_to(self, other: Self) -> Self {
        Self {
            width: if self.width < other.width {
                self.width
            } else {
                other.width
            },
            height: if self.height < other.height {
                self.height
            } else {
                other.height
            },
        }
    }

    pub const fn expanded_to(self, other: Self) -> Self {
        Self {
            width: if self.width > other.width {
                self.width
            } else {
                other.width
            },
            height: if self.height > other.height {
                self.height
            } else {
                other.height
            },
        }
    }

    pub const fn shrunk_by(self, margins: IntMargins) -> Self {
        Self {
            width: self.width - margins.left - margins.right,
            height: self.height - margins.top - margins.bottom,
        }
    }

    pub const fn grown_by(self, margins: IntMargins) -> Self {
        Self {
            width: self.width + margins.left + margins.right,
            height: self.height + margins.top + margins.bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntMargins {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl IntMargins {
    pub const ZERO: Self = Self {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn uniform(v: i32) -> Self {
        Self::new(v, v, v, v)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl IntRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_point_size(origin: IntPoint, size: IntSize) -> Self {
        Self {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        }
    }

    pub const fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0
    }

    pub const fn origin(self) -> IntPoint {
        IntPoint::new(self.x, self.y)
    }

    pub const fn size(self) -> IntSize {
        IntSize::new(self.width, self.height)
    }

    pub const fn right_exclusive(self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom_exclusive(self) -> i32 {
        self.y + self.height
    }

    pub const fn margins_removed(self, margins: IntMargins) -> Self {
        Self {
            x: self.x + margins.left,
            y: self.y + margins.top,
            width: self.width - margins.left - margins.right,
            height: self.height - margins.top - margins.bottom,
        }
    }

    pub const fn margins_added(self, margins: IntMargins) -> Self {
        Self {
            x: self.x - margins.left,
            y: self.y - margins.top,
            width: self.width + margins.left + margins.right,
            height: self.height + margins.top + margins.bottom,
        }
    }

    pub const fn contains_rect(self, inner: Self) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.right_exclusive() <= self.right_exclusive()
            && inner.bottom_exclusive() <= self.bottom_exclusive()
    }

    fn qt_center(self) -> IntPoint {
        let right = self.x + self.width - 1;
        let bottom = self.y + self.height - 1;
        IntPoint::new(
            (i64::from(self.x) + i64::from(right)).div_euclid(2) as i32,
            (i64::from(self.y) + i64::from(bottom)).div_euclid(2) as i32,
        )
    }

    fn moved_center(size: IntSize, center: IntPoint) -> Self {
        let x = center.x - (size.width - 1) / 2;
        let y = center.y - (size.height - 1) / 2;
        Self::new(x, y, size.width, size.height)
    }
}

fn clamp_inside(outer: IntRect, area: IntRect) -> IntPoint {
    let max_x = area.x.max(area.right_exclusive() - outer.width);
    let max_y = area.y.max(area.bottom_exclusive() - outer.height);
    IntPoint::new(outer.x.clamp(area.x, max_x), outer.y.clamp(area.y, max_y))
}

/// Computes the initial client rect of a dialog centred on `opener` inside `available`.
pub fn centred_dialog_rect(
    opener: IntRect,
    size: IntSize,
    available: IntRect,
    margins: IntMargins,
) -> IntRect {
    let area = available.margins_removed(IntMargins::uniform(DIALOG_MARGIN_PX));
    let clamped_size = size
        .bounded_to(area.size().shrunk_by(margins))
        .expanded_to(IntSize::new(1, 1));
    let outer_size = clamped_size.grown_by(margins);
    let center = opener.qt_center();
    let target_center = IntPoint::new(center.x, center.y + DIALOG_DROP_PX);
    let outer = IntRect::moved_center(outer_size, target_center);
    let clamped_outer = clamp_inside(outer, area);
    IntRect::from_point_size(
        IntPoint::new(
            clamped_outer.x + margins.left,
            clamped_outer.y + margins.top,
        ),
        clamped_size,
    )
}

/// Validates and clamps a remembered dialog `saved` rect against available `screens`.
pub fn restored_dialog_rect(
    saved: IntRect,
    size: IntSize,
    minimum: IntSize,
    resizable: bool,
    screens: &[IntRect],
    margins: IntMargins,
) -> Option<IntRect> {
    if !saved.is_valid() {
        return None;
    }
    let edge_x = saved.x - margins.left;
    let edge_y = saved.y - margins.top;
    let edge_w = saved.width + margins.left + margins.right;
    if edge_w <= 0 {
        return None;
    }
    let mut best_screen: Option<IntRect> = None;
    let mut best_overlap = 0;
    for &screen in screens {
        if edge_y < screen.y || edge_y >= screen.bottom_exclusive() {
            continue;
        }
        let left = edge_x.max(screen.x);
        let right = (edge_x + edge_w).min(screen.right_exclusive());
        let overlap = (right - left).max(0);
        if overlap > best_overlap {
            best_overlap = overlap;
            best_screen = Some(screen);
        }
    }
    let screen = best_screen?;
    if best_overlap < DIALOG_GRIP_PX.min(edge_w) {
        return None;
    }
    let room = if resizable { 0 } else { DIALOG_MARGIN_PX };
    let desired = if resizable {
        saved.size().expanded_to(minimum)
    } else {
        size
    };
    let max_inner = screen
        .size()
        .shrunk_by(IntMargins::uniform(room))
        .shrunk_by(margins);
    let clamped_size = desired
        .bounded_to(max_inner)
        .expanded_to(IntSize::new(1, 1));
    let outer = IntRect::from_point_size(
        IntPoint::new(saved.x - margins.left, saved.y - margins.top),
        clamped_size.grown_by(margins),
    );
    let clamped_outer = clamp_inside(outer, screen);
    Some(IntRect::from_point_size(
        IntPoint::new(
            clamped_outer.x + margins.left,
            clamped_outer.y + margins.top,
        ),
        clamped_size,
    ))
}

/// Finds a remembered dialog rect in `workspace.dialogGeometry` rows (`"<id>\t<x>,<y>,<w>,<h>"`).
pub fn find_dialog_geometry(rows: &[String], id: &str) -> Option<IntRect> {
    for row in rows {
        let Some((row_id, coords)) = row.split_once('\t') else {
            continue;
        };
        if row_id != id {
            continue;
        }
        let mut parts = coords.split(',');
        let x: i32 = parts.next()?.parse().ok()?;
        let y: i32 = parts.next()?.parse().ok()?;
        let width: i32 = parts.next()?.parse().ok()?;
        let height: i32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let rect = IntRect::new(x, y, width, height);
        return rect.is_valid().then_some(rect);
    }
    None
}

/// Replaces or appends `id`'s geometry entry in `workspace.dialogGeometry` rows.
pub fn replace_dialog_geometry(mut rows: Vec<String>, id: &str, geometry: IntRect) -> Vec<String> {
    let encoded = format!(
        "{id}\t{},{},{},{}",
        geometry.x, geometry.y, geometry.width, geometry.height
    );
    let prefix = format!("{id}\t");
    for existing in &mut rows {
        if existing.starts_with(&prefix) {
            *existing = encoded;
            return rows;
        }
    }
    rows.push(encoded);
    rows
}

/// Modality mode of a [`DialogFrameHost`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogModality {
    #[default]
    NonModal,
    WindowModal,
}

/// Focused control inside a dialog used for Enter/Escape key dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogFocusedControl {
    DefaultButton,
    CancelButton,
    NamedButton(String),
    SingleLineField,
    MultiLineField,
}

/// Wrapped text measurement callback used during two-pass dialog layout settling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrappedTextLayout {
    pub preferred_width: i32,
    pub text_advance_px: i32,
    pub line_height_px: i32,
    pub chrome_padding_x: i32,
    pub chrome_padding_y: i32,
}

impl WrappedTextLayout {
    /// Computes the settled `(dialog_natural_size, wrapped_width, line_count)` for `room_width`.
    pub fn settle(self, room_width: i32) -> (IntSize, i32, usize) {
        let max_dialog_width = room_width.max(self.chrome_padding_x + 1);
        let dialog_width = self.preferred_width.min(max_dialog_width);
        let wrapped_width = (dialog_width - self.chrome_padding_x).max(1);
        let line_count =
            ((self.text_advance_px + wrapped_width - 1) / wrapped_width).max(1) as usize;
        let height = (line_count as i32) * self.line_height_px + self.chrome_padding_y;
        (
            IntSize::new(dialog_width, height),
            wrapped_width,
            line_count,
        )
    }
}

/// Events emitted by [`DialogFrameHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogFrameEvent {
    Opened { quiet: bool },
    Raised,
    Accepted,
    Rejected,
    ButtonActivated(String),
    Closed,
}

/// Managed dialog window state implementing placement, persistence, focus handback, and key rules.
pub struct DialogFrameHost {
    dialog_id: String,
    settings: Option<Entity<SettingsEntity>>,
    i18n: Option<Entity<I18nEntity>>,
    frame: Entity<WindowFrameController>,
    opener_id: Option<u64>,
    opener_rect: IntRect,
    opener_focus_target: Option<String>,
    active_window_id: Option<u64>,
    window_id: u64,
    screens: Vec<IntRect>,
    frame_margins: IntMargins,
    is_wayland: bool,
    modal: bool,
    resizable: bool,
    natural_size: IntSize,
    wrapped_text: Option<WrappedTextLayout>,
    last_wrapped_width: i32,
    last_wrapped_lines: usize,
    geometry: IntRect,
    minimum_size: IntSize,
    maximum_size: IntSize,
    room: IntSize,
    visibility: FrameVisibility,
    last_shown_visibility: FrameVisibility,
    show_without_activating: bool,
    focused_control: DialogFocusedControl,
    visual_focus_on_default: bool,
    multiline_line_count: usize,
    focus_handle: Option<FocusHandle>,
}

impl EventEmitter<DialogFrameEvent> for DialogFrameHost {}

impl Focusable for DialogFrameHost {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.focus_handle
            .clone()
            .unwrap_or_else(|| cx.focus_handle())
    }
}

impl DialogFrameHost {
    pub fn new(
        dialog_id: impl Into<String>,
        window_id: u64,
        desktop: Desktop,
        settings: Option<Entity<SettingsEntity>>,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let frame = cx.new(|_| WindowFrameController::new_dialog(desktop));
        let focus_handle = Some(cx.focus_handle());
        Self {
            dialog_id: dialog_id.into(),
            settings,
            i18n,
            frame,
            opener_id: None,
            opener_rect: IntRect::new(100, 100, 800, 600),
            opener_focus_target: None,
            active_window_id: None,
            window_id,
            screens: vec![IntRect::new(0, 0, 1920, 1040)],
            frame_margins: IntMargins::ZERO,
            is_wayland: false,
            modal: false,
            resizable: false,
            natural_size: IntSize::new(360, 220),
            wrapped_text: None,
            last_wrapped_width: 0,
            last_wrapped_lines: 1,
            geometry: IntRect::new(0, 0, 360, 220),
            minimum_size: IntSize::new(360, 220),
            maximum_size: IntSize::new(360, 220),
            room: IntSize::new(DIALOG_UNBOUNDED_PX, DIALOG_UNBOUNDED_PX),
            visibility: FrameVisibility::Hidden,
            last_shown_visibility: FrameVisibility::Windowed,
            show_without_activating: false,
            focused_control: DialogFocusedControl::DefaultButton,
            visual_focus_on_default: false,
            multiline_line_count: 1,
            focus_handle,
        }
    }

    pub fn set_opener(
        &mut self,
        opener_id: u64,
        opener_rect: IntRect,
        opener_focus_target: Option<String>,
    ) {
        self.opener_id = Some(opener_id);
        self.opener_rect = opener_rect;
        self.opener_focus_target = opener_focus_target;
        self.active_window_id = Some(opener_id);
    }

    pub fn set_active_window(&mut self, window_id: u64) {
        self.active_window_id = Some(window_id);
    }

    pub const fn active_window_id(&self) -> Option<u64> {
        self.active_window_id
    }

    pub const fn window_id(&self) -> u64 {
        self.window_id
    }

    pub const fn opener_id(&self) -> Option<u64> {
        self.opener_id
    }

    pub fn opener_focus_target(&self) -> Option<&str> {
        self.opener_focus_target.as_deref()
    }

    pub fn set_screens(&mut self, screens: Vec<IntRect>) {
        if !screens.is_empty() {
            self.screens = screens;
        }
    }

    pub fn set_frame_margins(&mut self, margins: IntMargins) {
        self.frame_margins = margins;
    }

    pub fn set_wayland(&mut self, wayland: bool) {
        self.is_wayland = wayland;
    }

    pub fn set_natural_size(&mut self, size: IntSize) {
        self.natural_size = size;
    }

    pub fn set_wrapped_text(&mut self, layout: Option<WrappedTextLayout>) {
        self.wrapped_text = layout;
    }

    pub fn set_resizable(&mut self, resizable: bool, cx: &mut Context<Self>) {
        self.resizable = resizable;
        self.frame
            .update(cx, |f, cx| f.set_resizable(resizable, cx));
    }

    pub fn set_custom_frame(&mut self, custom: bool, cx: &mut Context<Self>) {
        self.frame.update(cx, |f, cx| f.set_custom(custom, cx));
        if self.is_visible() {
            self.refit(cx);
        }
    }

    pub fn set_modal(&mut self, modal: bool) {
        self.modal = modal;
    }

    pub const fn modality(&self) -> DialogModality {
        if self.modal {
            DialogModality::WindowModal
        } else {
            DialogModality::NonModal
        }
    }

    pub fn hints(&self, cx: &gpui::App) -> WindowFrameHints {
        self.frame.read(cx).hints()
    }

    pub fn frame_controller(&self) -> &Entity<WindowFrameController> {
        &self.frame
    }

    pub const fn is_visible(&self) -> bool {
        !matches!(self.visibility, FrameVisibility::Hidden)
    }

    pub const fn visibility(&self) -> FrameVisibility {
        self.visibility
    }

    pub const fn geometry(&self) -> IntRect {
        self.geometry
    }

    pub const fn frame_geometry(&self) -> IntRect {
        self.geometry.margins_added(self.frame_margins)
    }

    pub const fn natural_size(&self) -> IntSize {
        self.natural_size
    }

    pub const fn minimum_size(&self) -> IntSize {
        self.minimum_size
    }

    pub const fn maximum_size(&self) -> IntSize {
        self.maximum_size
    }

    pub const fn room(&self) -> IntSize {
        self.room
    }

    pub const fn show_without_activating(&self) -> bool {
        self.show_without_activating
    }

    pub const fn last_wrapped_width(&self) -> i32 {
        self.last_wrapped_width
    }

    pub const fn last_wrapped_lines(&self) -> usize {
        self.last_wrapped_lines
    }

    pub fn focused_control(&self) -> &DialogFocusedControl {
        &self.focused_control
    }

    pub const fn visual_focus_on_default(&self) -> bool {
        self.visual_focus_on_default
    }

    pub const fn multiline_line_count(&self) -> usize {
        self.multiline_line_count
    }

    pub fn set_focused_control(&mut self, control: DialogFocusedControl) {
        self.visual_focus_on_default = matches!(control, DialogFocusedControl::DefaultButton);
        self.focused_control = control;
    }

    pub fn set_position(&mut self, origin: IntPoint) {
        self.geometry.x = origin.x;
        self.geometry.y = origin.y;
    }

    pub fn resize(&mut self, size: IntSize) {
        self.geometry.width = size
            .width
            .clamp(self.minimum_size.width, self.maximum_size.width);
        self.geometry.height = size
            .height
            .clamp(self.minimum_size.height, self.maximum_size.height);
    }

    pub fn minimize(&mut self, cx: &mut Context<Self>) {
        if self.is_visible() {
            self.visibility = FrameVisibility::Minimized;
            self.last_shown_visibility = FrameVisibility::Minimized;
            cx.notify();
        }
    }

    pub fn maximize(&mut self, cx: &mut Context<Self>) {
        if self.is_visible() && self.resizable {
            self.visibility = FrameVisibility::Maximized;
            self.last_shown_visibility = FrameVisibility::Maximized;
            if let Some(&screen) = self.screens.first() {
                self.geometry = screen;
            }
            cx.notify();
        }
    }

    /// Opens the dialog normally (or raises/unminimizes it if already shown).
    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.open_with_mode(false, cx);
    }

    /// Opens an automatic notice without stealing keyboard activation from another active window.
    pub fn open_quietly(&mut self, cx: &mut Context<Self>) {
        self.open_with_mode(true, cx);
    }

    fn open_with_mode(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.visibility == FrameVisibility::Minimized {
            self.visibility = FrameVisibility::Windowed;
            self.last_shown_visibility = FrameVisibility::Windowed;
            if !quiet {
                self.active_window_id = Some(self.window_id);
            }
            cx.emit(DialogFrameEvent::Raised);
            cx.notify();
            return;
        }
        if self.is_visible() {
            if !quiet {
                self.active_window_id = Some(self.window_id);
            }
            cx.emit(DialogFrameEvent::Raised);
            cx.notify();
            return;
        }

        self.show_without_activating = quiet;
        self.place(cx);
        self.visibility = FrameVisibility::Windowed;
        self.last_shown_visibility = FrameVisibility::Windowed;
        self.focused_control = DialogFocusedControl::DefaultButton;
        self.visual_focus_on_default = !quiet;
        if !quiet {
            self.active_window_id = Some(self.window_id);
        }
        cx.emit(DialogFrameEvent::Opened { quiet });
        cx.notify();
    }

    /// Re-clamps an already shown dialog inside the current screens after frame or DPI changes.
    pub fn refit(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible() {
            return;
        }
        let screen = self.primary_screen();
        self.fit_room(screen);
        let size = if self.resizable {
            self.geometry.size()
        } else {
            self.natural_size
        };
        if self.is_wayland {
            let max_inner = screen.size().shrunk_by(self.frame_margins);
            let bounded = size.bounded_to(max_inner).expanded_to(IntSize::new(1, 1));
            self.geometry.width = bounded.width;
            self.geometry.height = bounded.height;
        } else if let Some(rect) = restored_dialog_rect(
            self.geometry,
            size,
            self.natural_size,
            self.resizable,
            &self.screens,
            self.frame_margins,
        ) {
            self.geometry = rect;
        }
        self.update_size_limits();
        cx.notify();
    }

    /// Closes the dialog (remembers non-maximized geometry and restores opener focus if active).
    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_visible() {
            return false;
        }
        self.remember(cx);
        let was_active = self.active_window_id == Some(self.window_id);
        self.visibility = FrameVisibility::Hidden;
        if was_active && let Some(opener) = self.opener_id {
            self.active_window_id = Some(opener);
        }
        cx.emit(DialogFrameEvent::Closed);
        cx.notify();
        true
    }

    /// Closes the dialog via window close button or Escape, emitting `Rejected`.
    pub fn reject(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.close(cx) {
            return false;
        }
        cx.emit(DialogFrameEvent::Rejected);
        true
    }

    /// Accepts the dialog, emitting `Accepted` and closing it.
    pub fn accept(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.close(cx) {
            return false;
        }
        cx.emit(DialogFrameEvent::Accepted);
        true
    }

    /// Handles Escape by rejecting and restoring keyboard focus to the opener.
    pub fn press_escape(&mut self, cx: &mut Context<Self>) -> bool {
        self.reject(cx)
    }

    /// Handles Enter/Return: multi-line editors insert a newline, cancel button rejects,
    /// named button activates, otherwise accepts via default button.
    pub fn press_enter(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_visible() {
            return false;
        }
        match self.focused_control.clone() {
            DialogFocusedControl::MultiLineField => {
                self.multiline_line_count += 1;
                cx.notify();
                false
            }
            DialogFocusedControl::CancelButton => self.reject(cx),
            DialogFocusedControl::NamedButton(id) => {
                self.close(cx);
                cx.emit(DialogFrameEvent::ButtonActivated(id));
                true
            }
            DialogFocusedControl::DefaultButton | DialogFocusedControl::SingleLineField => {
                self.accept(cx)
            }
        }
    }

    /// Closes this dialog automatically when its opener window hides or closes.
    pub fn on_opener_closed(&mut self, cx: &mut Context<Self>) {
        if self.is_visible() {
            self.close(cx);
        }
    }

    fn primary_screen(&self) -> IntRect {
        let opener_center = self.opener_rect.qt_center();
        for &screen in &self.screens {
            if opener_center.x >= screen.x
                && opener_center.x < screen.right_exclusive()
                && opener_center.y >= screen.y
                && opener_center.y < screen.bottom_exclusive()
            {
                return screen;
            }
        }
        self.screens
            .first()
            .copied()
            .unwrap_or(IntRect::new(0, 0, 1920, 1040))
    }

    fn fit_room(&mut self, screen: IntRect) {
        let max_inner = screen
            .size()
            .shrunk_by(IntMargins::uniform(DIALOG_MARGIN_PX))
            .shrunk_by(self.frame_margins)
            .expanded_to(IntSize::new(1, 1));
        self.room = max_inner;
    }

    fn settle_content(&mut self) {
        if let Some(wrapped) = self.wrapped_text {
            let (first, _, _) = wrapped.settle(self.room.width);
            let (second, width, lines) = wrapped.settle(self.room.width.min(first.width));
            self.natural_size = second;
            self.last_wrapped_width = width;
            self.last_wrapped_lines = lines;
        }
    }

    fn update_size_limits(&mut self) {
        let clamped_natural = self
            .natural_size
            .bounded_to(self.room)
            .expanded_to(IntSize::new(1, 1));
        self.minimum_size = clamped_natural;
        self.maximum_size = if self.resizable {
            IntSize::new(DIALOG_UNBOUNDED_PX, DIALOG_UNBOUNDED_PX)
        } else {
            clamped_natural
        };
    }

    fn place(&mut self, cx: &mut Context<Self>) {
        let screen = self.primary_screen();
        self.fit_room(screen);
        self.settle_content();

        let saved = self.settings.as_ref().and_then(|settings| {
            let rows = settings
                .read(cx)
                .list(ids::WORKSPACE_DIALOG_GEOMETRY, SettingsWindowId(0));
            find_dialog_geometry(&rows, &self.dialog_id)
        });

        let centred = centred_dialog_rect(
            self.opener_rect,
            self.natural_size,
            screen,
            self.frame_margins,
        );
        self.geometry = if let Some(saved_rect) = saved {
            if self.is_wayland {
                let desired = if self.resizable {
                    saved_rect
                        .size()
                        .expanded_to(self.natural_size)
                        .bounded_to(screen.size().shrunk_by(self.frame_margins))
                } else {
                    centred.size()
                };
                IntRect::from_point_size(centred.origin(), desired.expanded_to(IntSize::new(1, 1)))
            } else {
                restored_dialog_rect(
                    saved_rect,
                    self.natural_size,
                    self.natural_size,
                    self.resizable,
                    &self.screens,
                    self.frame_margins,
                )
                .unwrap_or(centred)
            }
        } else {
            centred
        };
        self.update_size_limits();
    }

    fn remember(&self, cx: &mut Context<Self>) {
        if self.dialog_id.is_empty()
            || matches!(
                self.last_shown_visibility,
                FrameVisibility::Maximized | FrameVisibility::FullScreen
            )
        {
            return;
        }
        let Some(settings) = &self.settings else {
            return;
        };
        let rows = settings
            .read(cx)
            .list(ids::WORKSPACE_DIALOG_GEOMETRY, SettingsWindowId(0));
        let next = replace_dialog_geometry(rows.clone(), &self.dialog_id, self.geometry);
        if next != rows {
            settings.update(cx, |store, cx| {
                let _ = store.set(ids::WORKSPACE_DIALOG_GEOMETRY, SettingValue::List(next), cx);
            });
        }
    }
}

impl Render for DialogFrameHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_visible() {
            return div().id("hikari-dialog-frame");
        }
        let theme = active_theme(cx);
        let bg = colour_to_rgba(theme.roles.panel());
        let border = colour_to_rgba(theme.roles.line());
        let text = colour_to_rgba(theme.roles.text());
        let ok_label = self
            .i18n
            .as_ref()
            .map(|i| i.read(cx).runtime().get("main-window-ok").into_owned())
            .unwrap_or_default();
        let focus = self.focus_handle(cx);

        div()
            .id("hikari-dialog-frame")
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                if event.keystroke.key == "escape" {
                    this.press_escape(cx);
                } else if event.keystroke.key == "enter" {
                    this.press_enter(cx);
                }
            }))
            .w(px(self.geometry.width as f32))
            .h(px(self.geometry.height as f32))
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_color(text)
            .child(ok_label)
    }
}
