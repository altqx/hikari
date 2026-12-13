use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use crate::colour::Colour;
use crate::icons::IconColours;
use crate::parse::{builtin_file, builtin_resolved, resolve};
use crate::tokens::{BuiltinTheme, ResolvedTheme, ThemeMetrics, ThemePicks, ThemeRole};

/// Maximum source file size inspected by icon/glyph audits.
pub const MAX_SOURCE_SCAN_BYTES: usize = 2 * 1024 * 1024;

/// Kinds of interactive controls whose outline colour is governed by the active theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlKind {
    Button,
    ToolButton,
    TextField,
    TextArea,
    SpinBox,
    ComboBox,
    CheckBox,
    RadioButton,
    GroupBox,
    Frame,
    Menu,
    TabButton,
    TabBarRule,
    SliderTrack,
    SliderHandle,
    DisabledButton,
    DisabledField,
}

impl ControlKind {
    pub const ALL: [Self; 17] = [
        Self::Button,
        Self::ToolButton,
        Self::TextField,
        Self::TextArea,
        Self::SpinBox,
        Self::ComboBox,
        Self::CheckBox,
        Self::RadioButton,
        Self::GroupBox,
        Self::Frame,
        Self::Menu,
        Self::TabButton,
        Self::TabBarRule,
        Self::SliderTrack,
        Self::SliderHandle,
        Self::DisabledButton,
        Self::DisabledField,
    ];
}

/// Resolved outline/border colour for a control kind in a [`ResolvedTheme`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlOutlineSpec {
    pub kind: ControlKind,
    pub outline: Colour,
    pub surface: Colour,
}

impl ControlOutlineSpec {
    /// Computes the theme boundary outline colour for `kind`.
    pub const fn for_theme(kind: ControlKind, resolved: &ResolvedTheme) -> Self {
        let r = &resolved.roles;
        let (outline, surface) = match kind {
            ControlKind::Button | ControlKind::ToolButton => (r.control(), r.raised()),
            ControlKind::TextField | ControlKind::TextArea | ControlKind::SpinBox => {
                (r.control(), r.field())
            }
            ControlKind::ComboBox | ControlKind::CheckBox | ControlKind::RadioButton => {
                (r.control(), r.panel())
            }
            ControlKind::GroupBox | ControlKind::Frame | ControlKind::Menu => {
                (r.control(), r.panel())
            }
            ControlKind::TabButton | ControlKind::TabBarRule => (r.control(), r.background()),
            ControlKind::SliderTrack | ControlKind::SliderHandle => (r.control(), r.panel()),
            ControlKind::DisabledButton => (r.disabled(), r.raised()),
            ControlKind::DisabledField => (r.disabled(), r.field()),
        };
        Self {
            kind,
            outline,
            surface,
        }
    }
}

/// Shared height, corner radius, and chip outline metrics for action buttons, chips, and segments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActionControlMetrics {
    pub button_height: f32,
    pub primary_height: f32,
    pub danger_height: f32,
    pub chip_height: f32,
    pub segments_height: f32,
    pub button_radius: f32,
    pub primary_radius: f32,
    pub danger_radius: f32,
    pub segments_radius: f32,
    pub chip_rest_border: Colour,
    pub chip_active_border: Colour,
}

impl ActionControlMetrics {
    pub const fn for_theme(resolved: &ResolvedTheme) -> Self {
        let h = ThemeMetrics::CONTROL_HEIGHT;
        let r = ThemeMetrics::RADIUS;
        Self {
            button_height: h,
            primary_height: h,
            danger_height: h,
            chip_height: h,
            segments_height: h,
            button_radius: r,
            primary_radius: r,
            danger_radius: r,
            segments_radius: r,
            chip_rest_border: resolved.roles.control(),
            chip_active_border: resolved.roles.accent(),
        }
    }
}

/// Vertical sizing and alignment of checkboxes, radio buttons, and combo boxes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlRowMetrics {
    pub height: f32,
    pub indicator_center_offset: f32,
    pub label_center_offset: f32,
    pub content_height: f32,
}

impl ControlRowMetrics {
    /// Computes control height and vertical alignment for a label of `font_px` logical pixels.
    pub fn compute(font_px: f32) -> Self {
        let content_height = (font_px * 1.25).ceil().max(0.0);
        let height = if font_px <= 16.0 {
            ThemeMetrics::CONTROL_HEIGHT
        } else {
            ThemeMetrics::CONTROL_HEIGHT.max(content_height + 6.0)
        };
        let indicator_h = 16.0_f32.min(height);
        let indicator_y = (height - indicator_h) / 2.0;
        let label_y = (height - content_height) / 2.0;
        Self {
            height,
            indicator_center_offset: (indicator_y + indicator_h / 2.0) - height / 2.0,
            label_center_offset: (label_y + content_height / 2.0) - height / 2.0,
            content_height,
        }
    }
}

/// Geometry and colour specification for a joined primary button + split arrow pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JoinedPrimaryPair {
    pub left_x: f32,
    pub left_width: f32,
    pub right_x: f32,
    pub right_width: f32,
    pub height: f32,
    pub left_outer_radius: f32,
    pub left_inner_radius: f32,
    pub right_inner_radius: f32,
    pub right_outer_radius: f32,
    pub has_divider: bool,
    pub fill: Colour,
    pub divider: Colour,
}

impl JoinedPrimaryPair {
    pub fn for_theme(left_width: f32, right_width: f32, resolved: &ResolvedTheme) -> Self {
        let accent = resolved.roles.accent();
        let divider = resolved
            .roles
            .on_accent()
            .with_alpha(0x40)
            .composite(accent);
        Self {
            left_x: 0.0,
            left_width,
            right_x: left_width,
            right_width,
            height: ThemeMetrics::CONTROL_HEIGHT,
            left_outer_radius: ThemeMetrics::RADIUS,
            left_inner_radius: 0.0,
            right_inner_radius: 0.0,
            right_outer_radius: ThemeMetrics::RADIUS,
            has_divider: true,
            fill: accent,
            divider,
        }
    }

    /// Projection share of `sample` along `background -> fill` (`1.0` equals exact `fill`).
    pub fn accent_share(sample: Colour, background: Colour, fill: Colour) -> f64 {
        let dr = f64::from(fill.r()) - f64::from(background.r());
        let dg = f64::from(fill.g()) - f64::from(background.g());
        let db = f64::from(fill.b()) - f64::from(background.b());
        let denom = dr * dr + dg * dg + db * db;
        if denom <= f64::EPSILON {
            return 1.0;
        }
        ((f64::from(sample.r()) - f64::from(background.r())) * dr
            + (f64::from(sample.g()) - f64::from(background.g())) * dg
            + (f64::from(sample.b()) - f64::from(background.b())) * db)
            / denom
    }
}

/// Accessible name propagation between a `ComboBox` and its inner `EditableText` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComboBoxAccessibility {
    name: String,
    editable: bool,
}

impl ComboBoxAccessibility {
    pub fn new(name: impl Into<String>, editable: bool) -> Self {
        Self {
            name: name.into(),
            editable,
        }
    }

    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    pub fn combo_name(&self) -> &str {
        &self.name
    }

    pub fn field_name(&self) -> &str {
        &self.name
    }

    pub const fn combo_role(&self) -> &'static str {
        "ComboBox"
    }

    pub const fn field_role(&self) -> &'static str {
        "EditableText"
    }

    pub const fn is_editable(&self) -> bool {
        self.editable
    }
}

/// Controls that display a keyboard focus ring in `roles.focus()` (`roles.text()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusableControl {
    Button,
    ToolButton,
    ComboBox,
    CheckBox,
    RadioButton,
    TextField,
    TextArea,
    SpinBox,
    TabButton,
    Slider,
}

impl FocusableControl {
    pub const ALL: [Self; 10] = [
        Self::Button,
        Self::ToolButton,
        Self::ComboBox,
        Self::CheckBox,
        Self::RadioButton,
        Self::TextField,
        Self::TextArea,
        Self::SpinBox,
        Self::TabButton,
        Self::Slider,
    ];
}

/// Keyboard focus ring appearance for a focusable control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusRingSpec {
    pub control: FocusableControl,
    pub visible: bool,
    pub colour: Colour,
    pub surface: Colour,
}

impl FocusRingSpec {
    pub const fn compute(
        control: FocusableControl,
        keyboard_focused: bool,
        resolved: &ResolvedTheme,
    ) -> Self {
        let surface = match control {
            FocusableControl::TextField
            | FocusableControl::TextArea
            | FocusableControl::SpinBox => resolved.roles.field(),
            FocusableControl::TabButton => resolved.roles.background(),
            _ => resolved.roles.panel(),
        };
        Self {
            control,
            visible: keyboard_focused,
            colour: resolved.roles.focus(),
            surface,
        }
    }
}

/// One cell of the accent swatch contrast report (mode × surface × accent).
#[derive(Debug, Clone, PartialEq)]
pub struct AccentSwatchEntry {
    pub dark: bool,
    pub surface_name: &'static str,
    pub surface: Colour,
    pub accent_id: String,
    pub accent_title: String,
    pub accent: Colour,
    pub on_accent: Colour,
    pub select: Colour,
    pub accent_on_surface: f64,
    pub on_accent_contrast: f64,
    pub text_on_select: f64,
}

/// Builds the full Light + Dark × 4 surfaces × 7 accents swatch contrast table.
pub fn build_accent_swatch_report() -> Vec<AccentSwatchEntry> {
    let mut entries = Vec::new();
    for (dark, builtin) in [(false, BuiltinTheme::Light), (true, BuiltinTheme::Dark)] {
        let file = builtin_file(builtin);
        let base = builtin_resolved(builtin, &ThemePicks::default());
        let surfaces = [
            ("bg", base.roles.background()),
            ("panel", base.roles.panel()),
            ("raised", base.roles.raised()),
            ("field", base.roles.field()),
        ];
        for (surface_name, surface) in surfaces {
            for choice in &file.accents {
                let picks = ThemePicks {
                    accent: choice.id.clone(),
                    ..ThemePicks::default()
                };
                let resolved = resolve(&file, &picks);
                let accent = resolved.roles.accent();
                let on_accent = resolved.roles.on_accent();
                let select = resolved.roles.select();
                entries.push(AccentSwatchEntry {
                    dark,
                    surface_name,
                    surface,
                    accent_id: choice.id.clone(),
                    accent_title: choice.title.clone(),
                    accent,
                    on_accent,
                    select,
                    accent_on_surface: accent.contrast_ratio(surface),
                    on_accent_contrast: on_accent.contrast_ratio(accent),
                    text_on_select: resolved.roles.text().contrast_ratio(select),
                });
            }
        }
    }
    entries
}

/// Deterministic single-line vs wrap estimate for settings-row labels at 13 px UI font.
pub fn settings_label_line_count(text: &str, row_width: f32) -> usize {
    let implicit_w = estimated_label_width(text, 13.0);
    let label_column_w = (row_width * 0.42).max(160.0);
    if implicit_w <= label_column_w {
        1
    } else {
        (implicit_w / label_column_w).ceil().max(1.0) as usize
    }
}

/// Deterministic truncation check when a label's max width is `ceil(implicit_width)`.
pub fn capped_label_truncated(text: &str, font_px: f32) -> bool {
    let implicit_w = estimated_label_width(text, font_px);
    let capped_w = implicit_w.ceil();
    capped_w + f32::EPSILON < implicit_w
}

/// Checks whether a segmented button choice label fits inside its allocated segment width.
pub fn segmented_label_fits(label: &str, segment_width: f32, horizontal_padding: f32) -> bool {
    let text_w = estimated_label_width(label, 12.5);
    text_w + horizontal_padding * 2.0 <= segment_width
}

fn estimated_label_width(text: &str, font_px: f32) -> f32 {
    let mut units = 0.0_f32;
    for ch in text.chars() {
        units += match ch {
            ' ' | 'i' | 'l' | 'I' | 't' | 'f' | 'r' | '.' | ':' | ',' | '·' => 0.36,
            'm' | 'w' | 'M' | 'W' => 0.82,
            c if c.is_ascii_uppercase() => 0.64,
            _ => 0.56,
        };
    }
    units * font_px
}

/// Contrast specification for the Lua script trust banner and its details popover.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LuaTrustBarContrastSpec {
    pub bar_bg: Colour,
    pub bar_text: Colour,
    pub details_bg: Colour,
    pub details_text: Colour,
    pub bar_ratio: f64,
    pub details_ratio: f64,
}

impl LuaTrustBarContrastSpec {
    pub fn for_theme(resolved: &ResolvedTheme) -> Self {
        let bar_bg = resolved.roles.panel();
        let bar_text = resolved.roles.text();
        let details_bg = resolved.roles.raised();
        let details_text = resolved.roles.text();
        Self {
            bar_bg,
            bar_text,
            details_bg,
            details_text,
            bar_ratio: bar_text.contrast_ratio(bar_bg),
            details_ratio: details_text.contrast_ratio(details_bg),
        }
    }
}

/// Contrast specification for a progress run-line (fill and track over the panel surface).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunLineContrastSpec {
    pub panel: Colour,
    pub fill: Colour,
    pub track: Colour,
    pub fill_on_panel: f64,
    pub fill_on_track: f64,
    pub track_on_panel: f64,
}

impl RunLineContrastSpec {
    pub fn for_theme(resolved: &ResolvedTheme) -> Self {
        let panel = resolved.roles.panel();
        let fill = resolved.roles.accent();
        let track = if resolved.theme_type.is_high_contrast() {
            resolved.roles.background()
        } else {
            resolved.roles.line()
        };
        Self {
            panel,
            fill,
            track,
            fill_on_panel: fill.contrast_ratio(panel),
            fill_on_track: fill.contrast_ratio(track),
            track_on_panel: track.contrast_ratio(panel),
        }
    }
}

/// Computes the number of rows in an icon contact sheet page matching `IconTests::contactSheetsFitTheScreen`.
pub fn contact_sheet_rows(fit_to_screen: bool, available_height: i32, cell_height: i32) -> i32 {
    if !fit_to_screen {
        return i32::MAX / 8;
    }
    if cell_height <= 0 || available_height <= 0 {
        return 1;
    }
    let usable = available_height - 112;
    (usable / cell_height).max(1)
}

/// Computes page count for `total_roles` laid out in `columns` × `rows_per_page` cells.
pub fn contact_sheet_pages(total_roles: usize, columns: usize, rows_per_page: usize) -> usize {
    let per_page = columns.saturating_mul(rows_per_page).max(1);
    total_roles.div_ceil(per_page)
}

/// Hover/press button state verifying that panel shading leaves icon foreground and accent intact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconButtonVisualState {
    pub panel_rest: Colour,
    pub panel_hovered: Colour,
    pub panel_pressed: Colour,
    pub icon_rest: IconColours,
    pub icon_hovered: IconColours,
    pub icon_pressed: IconColours,
}

impl IconButtonVisualState {
    pub fn for_theme(resolved: &ResolvedTheme) -> Self {
        let base = resolved.roles.raised();
        let panel_hovered = if resolved.theme_type.is_high_contrast() {
            resolved.roles.select()
        } else {
            resolved.roles.hover().composite(base)
        };
        let panel_pressed = if resolved.theme_type.is_high_contrast() {
            resolved.roles.focus()
        } else {
            resolved.roles.pressed().composite(base)
        };
        let icon = IconColours::from_theme(resolved);
        Self {
            panel_rest: base,
            panel_hovered,
            panel_pressed,
            icon_rest: icon,
            icon_hovered: icon,
            icon_pressed: icon,
        }
    }
}

/// High-contrast colour picker metadata exposed for a built-in theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighContrastPickMeta {
    pub role: ThemeRole,
    pub name: &'static str,
    pub default_colour: Colour,
}

/// Returns the 3 user-editable colour pickers for a high-contrast theme (`accent`, `text`, `line`).
pub fn high_contrast_picks(builtin: BuiltinTheme) -> Vec<HighContrastPickMeta> {
    let file = builtin_file(builtin);
    if file.user_colours.is_empty() {
        return Vec::new();
    }
    let resolved = builtin_resolved(builtin, &ThemePicks::default());
    file.user_colours
        .iter()
        .map(|&role| {
            let name = match role {
                ThemeRole::Accent => "Accent",
                ThemeRole::Text => "Text and icons",
                ThemeRole::Line => "Borders",
                _ => role.name(),
            };
            HighContrastPickMeta {
                role,
                name,
                default_colour: resolved.roles.get(role),
            }
        })
        .collect()
}

/// Detects button declarations whose label uses a raw glyph (`+`, `-`, `↑`, `↓`, `…`, `×`) instead
/// of a real icon role.
pub fn detect_glyph_standin_buttons(source: &str) -> Vec<String> {
    const STANDIN_GLYPHS: &[char] = &['+', '-', '↑', '↓', '…', '×'];
    const BUTTON_KINDS: &[&str] = &[
        "Button",
        "ToolButton",
        "IconTextButton",
        "ShellMenuItem",
        "IconButton",
    ];
    let mut hits = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        let has_button = BUTTON_KINDS.iter().any(|kind| trimmed.contains(kind));
        if !has_button {
            continue;
        }
        let Some(text_pos) = trimmed.find("text:") else {
            continue;
        };
        let rest = &trimmed[text_pos + 5..];
        let Some(first_quote) = rest.find('"') else {
            continue;
        };
        let after = &rest[first_quote + 1..];
        let Some(end_quote) = after.find('"') else {
            continue;
        };
        let literal = &after[..end_quote];
        let first_char = literal.chars().next();
        let starts_with_glyph = first_char.is_some_and(|ch| STANDIN_GLYPHS.contains(&ch));
        if starts_with_glyph {
            hits.push(format!("line {}: {}", idx + 1, trimmed));
        }
    }
    hits
}

/// Reads a regular non-symlink source file bounded to [`MAX_SOURCE_SCAN_BYTES`].
pub fn read_bounded_source_file(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take((MAX_SOURCE_SCAN_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_SOURCE_SCAN_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}
