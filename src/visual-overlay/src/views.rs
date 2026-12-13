use gpui::{
    App, Context, CursorStyle, IntoElement, MouseButton, MouseDownEvent, Render, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    HotkeyWindow, I18nHandle, Keymap, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    active_theme, colour_to_rgba,
};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{
    Family, LineWarning, ToolNotice, ToolOption, ToolOptionKind, ToolValue, ValueEdit, family_info,
    rail_order,
};

use crate::controller::{VisualToolsHandle, toggle_family};

/// Returns the Fluent message ID for a visual tool family's short rail label.
pub const fn family_short_ftl(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "visual-tools-pointer",
        Family::Position => "visual-tools-position",
        Family::Move => "visual-tools-move",
        Family::Scale => "visual-tools-scale",
        Family::RotationZ => "visual-tools-rotation",
        Family::RotationXY => "visual-tools-tilt-x-y",
        Family::RectangleClip => "visual-tools-rectangle-clip",
        Family::VectorClip => "visual-tools-vector-clip",
        Family::Drawing => "visual-tools-drawing",
        Family::PositionShifter => "visual-tools-shift-positions",
        Family::Hydra => "visual-tools-all-tags",
        Family::Perspective => "visual-tools-perspective",
        Family::Gradient => "visual-tools-gradient",
        Family::TextOnPath => "visual-tools-text-on-path",
    }
}

/// Returns the Fluent message ID for a visual tool family's tooltip title.
pub const fn family_tooltip_ftl(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "hotkeys-position-pointer",
        Family::Position => "hotkeys-text-positioning",
        Family::Move => "hotkeys-text-moving",
        Family::Scale => "hotkeys-text-scaling",
        Family::RotationZ => "hotkeys-text-z-rotation",
        Family::RotationXY => "hotkeys-text-x-y-rotation",
        Family::RectangleClip => "hotkeys-rectangle-clipping",
        Family::VectorClip => "hotkeys-vector-clipping",
        Family::Drawing => "hotkeys-vector-drawing",
        Family::PositionShifter => "hotkeys-position-shifter",
        Family::Hydra => "hotkeys-hydra",
        Family::Perspective => "hotkeys-perspective",
        Family::Gradient => "hotkeys-gradient",
        Family::TextOnPath => "hotkeys-text-on-path",
    }
}

/// Returns the Fluent message ID for a visual tool family's one-line usage hint.
pub const fn family_hint_ftl(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "visual-tools-point-at-the-picture-to",
        Family::Position => "visual-tools-drag-to-place-the-line",
        Family::Move => "visual-tools-drag-the-start-or-end",
        Family::Scale => "visual-tools-drag-to-stretch-across-right",
        Family::RotationZ => "visual-tools-drag-round-the-origin-to",
        Family::RotationXY => "visual-tools-drag-sideways-to-turn-round",
        Family::RectangleClip => "visual-tools-drag-a-box-only-what",
        Family::VectorClip => "visual-tools-click-to-add-points-drag-931533f2",
        Family::Drawing => "visual-tools-click-to-add-points-drag-62de5f4a",
        Family::PositionShifter => "visual-tools-drag-to-move-the-positions",
        Family::Hydra => "visual-tools-choose-a-tag-then-drag",
        Family::Perspective => "visual-tools-drag-the-corners-to-lay",
        Family::Gradient => "visual-tools-drag-across-the-text-to",
        Family::TextOnPath => "visual-tools-click-to-add-path-points",
    }
}

/// Translates a Fluent message ID using the global [`I18nHandle`] when installed.
pub fn translate(cx: &App, ftl_id: &'static str) -> SharedString {
    if let Some(i18n) = cx.try_global::<I18nHandle>() {
        SharedString::from(i18n.0.read(cx).get(ftl_id).into_owned())
    } else {
        SharedString::from(ftl_id)
    }
}

/// Translates a Fluent message ID with a single numeric `$count` argument.
pub fn translate_count(cx: &App, ftl_id: &'static str, count: usize) -> String {
    if let Some(i18n) = cx.try_global::<I18nHandle>() {
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        i18n.0.read(cx).format(ftl_id, &args)
    } else {
        ftl_id.to_owned()
    }
}

/// Formats the rail tooltip for `family`, appending the active video-scope hotkey when bound.
pub fn family_tooltip(family: Family, keymap: &Keymap, cx: &App) -> String {
    let name = translate(cx, family_tooltip_ftl(family));
    let symbol = family_info(family).hotkey;
    match keymap.shortcut_for(symbol, Some(HotkeyWindow::Video)) {
        Some(accel) if !accel.is_empty() => format!("{name} ({accel})"),
        _ => name.to_string(),
    }
}

/// Translates a semantic option `tooltip_key` from `hikari-visual-tools` via `hikari-i18n`.
pub fn option_tooltip_text(tooltip_key: &str, cx: &App) -> String {
    let ftl_id = match tooltip_key {
        "visual-position-by-rectangle" => Some("visual-tools-set-position-by-rectangle-after"),
        "visual-position-axis-x" => Some("visual-tools-positioning-in-x-axis"),
        "visual-position-axis-y" => Some("visual-tools-positioning-in-y-axis"),
        "visual-position-alignment" => Some("visual-tools-text-alignment-works-the-same"),
        "visual-move-two-points" => Some("visual-tools-set-movement-using-2-points-0998a2d4"),
        "visual-scale-by-rectangle" => Some("visual-tools-set-scale-by-rectangle-after"),
        "visual-scale-x" => Some("visual-tools-scale-width"),
        "visual-scale-aspect" => Some("visual-tools-keep-aspect-ratio"),
        "visual-scale-y" => Some("visual-tools-scale-height"),
        "visual-scale-custom-rectangle" => Some("visual-tools-set-a-custom-rectangle-for"),
        "visual-scale-change-all" => Some("visual-tools-change-all-scale-tags"),
        "visual-scale-preserve-proportions" => {
            Some("visual-tools-preserve-proportions-so-that-vector-6da040d4")
        }
        "visual-rotation-z-two-points" => Some("visual-tools-set-angle-from-2-points-d03b7719"),
        "visual-rotation-z-change-all" => Some("visual-tools-changing-all-z-rotation-tags"),
        "visual-rotation-z-preserve-proportions" => {
            Some("visual-tools-preserve-proportions-so-that-vector-618508ad")
        }
        "visual-rotation-xy-change-all" => Some("visual-tools-changing-all-x-y-rotation"),
        "visual-shift-positions" => Some("visual-tools-move-position-points"),
        "visual-shift-move-starts" => Some("visual-tools-change-move-starting-points"),
        "visual-shift-move-ends" => Some("visual-tools-change-move-ending-points"),
        "visual-shift-clips" => Some("visual-tools-move-clips"),
        "visual-shift-drawings" => Some("visual-tools-move-drawings-use-only-when"),
        "visual-shift-origins" => Some("visual-tools-move-org-points"),
        "visual-hydra-tag-list" => Some("visual-tools-list-of-tags-the-visual"),
        "visual-hydra-change" => Some("visual-tools-tag-change-options-set-inserts"),
        "Invert clip" => Some("visual-tools-invert-clip"),
        "Freehand" => Some("visual-tools-freehand"),
        _ => None,
    };
    match ftl_id {
        Some(id) => translate(cx, id).to_string(),
        None => tooltip_key.to_owned(),
    }
}

/// Translates an inspector group name via `hikari-i18n`.
pub fn group_label_text(group: &str, cx: &App) -> String {
    let ftl_id = match group {
        "Rectangle" => Some("visual-tools-rectangle"),
        "Tags" => Some("visual-tools-tags"),
        "Points" => Some("visual-tools-points"),
        "Move" => Some("visual-tools-move"),
        "Change" => Some("visual-tools-change"),
        "Start" => Some("visual-tools-start"),
        "End" => Some("visual-tools-end"),
        "Origin" => Some("visual-tools-origin"),
        "Freehand" => Some("visual-tools-freehand"),
        "Plane" => Some("visual-tools-plane"),
        "Rotation" => Some("visual-tools-rotation"),
        "By" => Some("visual-tools-by"),
        "Per line" => Some("visual-tools-per-line"),
        "From" => Some("visual-tools-from"),
        "To" => Some("visual-tools-to-7ef9adb3"),
        "Stops" => Some("visual-tools-stops"),
        "Blend" => Some("visual-tools-blend"),
        "Steps" => Some("visual-tools-steps"),
        "Layout" => Some("visual-tools-layout"),
        "In" => Some("visual-tools-in"),
        "Out" => Some("visual-tools-out"),
        "Offset" => Some("visual-tools-offset"),
        "Frames a step" => Some("visual-tools-frames-a-step"),
        "Past the end" => Some("visual-tools-past-the-end"),
        "Lines" => Some("visual-tools-lines-b135fbdf"),
        _ => None,
    };
    match ftl_id {
        Some(id) => translate(cx, id).to_string(),
        None => group.to_owned(),
    }
}

/// Translates a [`LineWarning`] into localized user text, returning `None` for [`LineWarning::None`].
pub fn warning_text(warning: LineWarning, cx: &App) -> Option<String> {
    match warning {
        LineWarning::None => None,
        LineWarning::NotVisible => {
            Some(translate(cx, "visual-tools-line-is-not-visible-on").to_string())
        }
        LineWarning::Comment => {
            Some(translate(cx, "visual-tools-visual-editing-tools-do-not").to_string())
        }
    }
}

/// Translates a [`ToolNotice`] into localized user text.
pub fn notice_text(notice: &ToolNotice, cx: &App) -> String {
    match notice {
        ToolNotice::MoveNeedsLaterFrame => {
            translate(cx, "visual-tools-video-must-be-set-at").to_string()
        }
        ToolNotice::DoubleMBlocked => {
            translate(cx, "visual-tools-a-double-m-was-blocked").to_string()
        }
        ToolNotice::EmptyDrawingResult => {
            translate(cx, "visual-tools-nothing-would-be-left-of").to_string()
        }
        ToolNotice::CannotReadClipRectangle => {
            translate(cx, "visual-tools-clip-rectangle-with-t-animation").to_string()
        }
        ToolNotice::CannotMeasureText(_) => {
            translate(cx, "visual-tools-text-can-t-be-measured").to_string()
        }
        ToolNotice::CannotAssignStyleTag { tag, .. } => tag.clone(),
        ToolNotice::BadRange => translate(cx, "visual-tools-edit-range").to_string(),
        ToolNotice::GradientProblem(p) => {
            let id = match p {
                hikari_visual_tools::GradientProblem::NoTags => "visual-tools-choose-a-tag-for-the",
                hikari_visual_tools::GradientProblem::TooFewStops => {
                    "visual-tools-pick-two-or-more-lines"
                }
                hikari_visual_tools::GradientProblem::StopsDiffer => {
                    "visual-tools-the-picked-lines-must-have"
                }
                hikari_visual_tools::GradientProblem::NothingDiffers => {
                    "visual-tools-no-tag-differs-between-the"
                }
                hikari_visual_tools::GradientProblem::NoLength => {
                    "visual-tools-drag-from-where-the-gradient"
                }
                hikari_visual_tools::GradientProblem::NoArea => "visual-tools-the-line-has-no-text",
                hikari_visual_tools::GradientProblem::NeedsClip => {
                    "visual-tools-strips-along-the-clip-need"
                }
                hikari_visual_tools::GradientProblem::InverseClip => {
                    "visual-tools-gradients-do-not-work-on"
                }
                hikari_visual_tools::GradientProblem::NoText => {
                    "visual-tools-no-characters-on-the-line"
                }
            };
            translate(cx, id).to_string()
        }
        ToolNotice::TextOnPathProblem(p) => {
            let id = match p {
                hikari_visual_tools::TextOnPathProblem::NoPath => {
                    "visual-tools-draw-a-path-or-give"
                }
                hikari_visual_tools::TextOnPathProblem::NoText => "visual-tools-no-text-to-place",
                hikari_visual_tools::TextOnPathProblem::NoMeasure => {
                    "visual-tools-text-can-t-be-measured"
                }
                hikari_visual_tools::TextOnPathProblem::NoFrames => {
                    "visual-tools-slide-needs-the-video-s"
                }
            };
            translate(cx, id).to_string()
        }
    }
}

/// Localized badge text describing how many lines are picked (`0` = active line).
pub fn batch_target_text(count: usize, cx: &App) -> String {
    match count {
        0 => translate(cx, "visual-tools-changes-the-active-line").to_string(),
        1 => translate(cx, "visual-tools-1-line").to_string(),
        n => translate_count(cx, "visual-tools-lines-bd39ba7f", n),
    }
}

/// Localized tooltip for the batch-pick toggle button.
pub fn batch_pick_tooltip(count: usize, cx: &App) -> String {
    match count {
        0 => translate(cx, "visual-tools-pick-selected-lines-the-tools").to_string(),
        1 => translate(cx, "visual-tools-pick-selected-lines-1-line").to_string(),
        n => translate_count(cx, "visual-tools-pick-selected-lines-lines-picked", n),
    }
}

/// Computed docked rail geometry deciding which tools appear inline and which fold under "More tools".
#[derive(Clone, Debug, PartialEq)]
pub struct VisualToolRailLayout {
    pub rail_width: f32,
    pub rail_height: f32,
    pub button_size: f32,
    pub spacing: f32,
    pub overflows: bool,
    pub more_visible: bool,
    pub visible_families: Vec<Family>,
    pub folded_families: Vec<Family>,
}

impl VisualToolRailLayout {
    pub const RAIL_WIDTH: f32 = 32.0;
    pub const BUTTON_SIZE: f32 = 26.0;
    pub const SPACING: f32 = 2.0;
    pub const PADDING: f32 = 3.0;

    /// Computes rail visibility for `available_height` while keeping `active` visible when folded.
    pub fn compute(available_height: f32, active: Family) -> Self {
        let order = rail_order();
        let inner = (available_height - 2.0 * Self::PADDING).max(0.0);
        let step = Self::BUTTON_SIZE + Self::SPACING;
        let full_need = order.len() as f32 * Self::BUTTON_SIZE
            + order.len().saturating_sub(1) as f32 * Self::SPACING;

        if inner + 0.5 >= full_need {
            return Self {
                rail_width: Self::RAIL_WIDTH,
                rail_height: available_height,
                button_size: Self::BUTTON_SIZE,
                spacing: Self::SPACING,
                overflows: false,
                more_visible: false,
                visible_families: order.to_vec(),
                folded_families: Vec::new(),
            };
        }

        let total_slots = ((inner + Self::SPACING) / step).floor().max(1.0) as usize;
        let tool_slots = total_slots.saturating_sub(1).clamp(1, order.len() - 1);
        let mut visible: Vec<Family> = order[..tool_slots].to_vec();
        if !visible.contains(&active)
            && let Some(last) = visible.last_mut()
        {
            *last = active;
        }
        let folded: Vec<Family> = order
            .iter()
            .copied()
            .filter(|f| !visible.contains(f))
            .collect();

        Self {
            rail_width: Self::RAIL_WIDTH,
            rail_height: available_height,
            button_size: Self::BUTTON_SIZE,
            spacing: Self::SPACING,
            overflows: true,
            more_visible: true,
            visible_families: visible,
            folded_families: folded,
        }
    }

    /// Returns true if every visible button and the overflow trigger fit strictly inside `rail_height`.
    pub fn all_buttons_fit(&self) -> bool {
        let count = self.visible_families.len() + usize::from(self.more_visible);
        if count == 0 {
            return true;
        }
        let used = 2.0 * Self::PADDING
            + count as f32 * self.button_size
            + (count - 1) as f32 * self.spacing;
        used <= self.rail_height + 0.5
    }
}

/// One grouped segment of options or values inside the single-line visual inspector bar.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorSegment {
    pub group: String,
    pub label: String,
    pub option_names: Vec<String>,
    pub value_names: Vec<String>,
    pub width: f32,
}

/// Single-line inspector bar layout with deterministic overflow into the "More options" popover.
#[derive(Clone, Debug, PartialEq)]
pub struct VisualInspectorLayout {
    pub line_height: f32,
    pub bar_visible: bool,
    pub pointer_readout_visible: bool,
    pub groups_room: f32,
    pub fit_count: usize,
    pub visible_segments: Vec<InspectorSegment>,
    pub folded_segments: Vec<InspectorSegment>,
    pub more_visible: bool,
    pub guide_in_row: bool,
    pub more_guide_visible: bool,
}

impl VisualInspectorLayout {
    pub const LINE_HEIGHT: f32 = 28.0;
    const MORE_WIDTH: f32 = 28.0;
    const GUIDE_WIDTH: f32 = 28.0;
    const SEGMENT_GAP: f32 = 8.0;
    const PADDING: f32 = 8.0;

    fn estimate_option_width(opt: &ToolOption) -> f32 {
        match opt.kind {
            ToolOptionKind::Toggle | ToolOptionKind::Switch => 26.0,
            ToolOptionKind::Action => 68.0,
            ToolOptionKind::Choice => {
                let text_len = opt
                    .choices
                    .get(opt.index.max(0) as usize)
                    .map(|s| s.chars().count())
                    .unwrap_or(6);
                (text_len as f32 * 7.0 + 28.0).clamp(64.0, 150.0)
            }
        }
    }

    fn estimate_value_width(val: &ToolValue) -> f32 {
        let label_w = val.label.chars().count() as f32 * 7.0;
        let text_w = (val.text.chars().count().max(4) as f32) * 7.0 + 18.0;
        label_w + text_w + 10.0
    }

    /// Builds ordered segments from a tool's options and values, then packs as many as fit on one line.
    pub fn compute(
        family: Family,
        options: &[ToolOption],
        values: &[ToolValue],
        available_width: f32,
        cx: &App,
    ) -> Self {
        if family == Family::Crosshair {
            return Self {
                line_height: Self::LINE_HEIGHT,
                bar_visible: false,
                pointer_readout_visible: true,
                groups_room: 0.0,
                fit_count: 0,
                visible_segments: Vec::new(),
                folded_segments: Vec::new(),
                more_visible: false,
                guide_in_row: false,
                more_guide_visible: false,
            };
        }

        let mut segments: Vec<InspectorSegment> = Vec::new();
        let push_option = |segments: &mut Vec<InspectorSegment>, opt: &ToolOption| {
            let w = Self::estimate_option_width(opt);
            if let Some(last) = segments.last_mut()
                && last.group == opt.group
                && last.value_names.is_empty()
            {
                last.option_names.push(opt.name.clone());
                last.width += w + 4.0;
            } else {
                let label = group_label_text(&opt.group, cx);
                let label_w = if label.is_empty() {
                    0.0
                } else {
                    label.chars().count() as f32 * 6.5 + 8.0
                };
                segments.push(InspectorSegment {
                    group: opt.group.clone(),
                    label,
                    option_names: vec![opt.name.clone()],
                    value_names: Vec::new(),
                    width: label_w + w,
                });
            }
        };

        for opt in options.iter().filter(|o| !o.after_values) {
            push_option(&mut segments, opt);
        }
        for val in values {
            let w = Self::estimate_value_width(val);
            if let Some(last) = segments.last_mut()
                && last.group == val.group
                && last.option_names.is_empty()
            {
                last.value_names.push(val.name.clone());
                last.width += w + 4.0;
            } else {
                let label = group_label_text(&val.group, cx);
                let label_w = if label.is_empty() {
                    0.0
                } else {
                    label.chars().count() as f32 * 6.5 + 8.0
                };
                segments.push(InspectorSegment {
                    group: val.group.clone(),
                    label,
                    option_names: Vec::new(),
                    value_names: vec![val.name.clone()],
                    width: label_w + w,
                });
            }
        }
        for opt in options.iter().filter(|o| o.after_values) {
            push_option(&mut segments, opt);
        }

        let inner = (available_width - 2.0 * Self::PADDING).max(0.0);
        let total_segments_w: f32 = segments.iter().map(|s| s.width).sum::<f32>()
            + segments.len().saturating_sub(1) as f32 * Self::SEGMENT_GAP;

        if total_segments_w + Self::GUIDE_WIDTH + Self::SEGMENT_GAP <= inner + 0.5 {
            let fit_count = segments.len();
            return Self {
                line_height: Self::LINE_HEIGHT,
                bar_visible: true,
                pointer_readout_visible: false,
                groups_room: (inner - Self::GUIDE_WIDTH - Self::SEGMENT_GAP).max(0.0),
                fit_count,
                visible_segments: segments,
                folded_segments: Vec::new(),
                more_visible: false,
                guide_in_row: true,
                more_guide_visible: false,
            };
        }

        let groups_room = (inner - Self::MORE_WIDTH - Self::SEGMENT_GAP).max(0.0);
        let mut used = 0.0f32;
        let mut fit_count = 0usize;
        for seg in &segments {
            let add = if fit_count == 0 {
                seg.width
            } else {
                Self::SEGMENT_GAP + seg.width
            };
            if used + add <= groups_room + 0.5 {
                used += add;
                fit_count += 1;
            } else {
                break;
            }
        }

        let folded_segments = segments.split_off(fit_count);
        Self {
            line_height: Self::LINE_HEIGHT,
            bar_visible: true,
            pointer_readout_visible: false,
            groups_room,
            fit_count,
            visible_segments: segments,
            folded_segments,
            more_visible: true,
            guide_in_row: false,
            more_guide_visible: true,
        }
    }

    /// Returns true if all visible segments fit within `groups_room` on a single horizontal line.
    pub fn fits_one_line(&self) -> bool {
        if self.visible_segments.is_empty() {
            return true;
        }
        let used: f32 = self.visible_segments.iter().map(|s| s.width).sum::<f32>()
            + self.visible_segments.len().saturating_sub(1) as f32 * Self::SEGMENT_GAP;
        used <= self.groups_room + 0.5
    }
}

/// Interactive state for editing and scrubbing values and opening searchable choice menus in the inspector bar.
#[derive(Default)]
pub struct VisualInspectorState {
    editing_value: Option<String>,
    editing_original: String,
    editing_draft: String,
    scrubbing_value: Option<String>,
    scrub_origin_x: f32,
    scrub_start_num: f64,
    scrub_step: f64,
    more_popover_open: bool,
    open_choice_menu: Option<String>,
    choice_filter: String,
}

impl VisualInspectorState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn more_popover_open(&self) -> bool {
        self.more_popover_open
    }

    pub fn set_more_popover_open(&mut self, open: bool) {
        self.more_popover_open = open;
    }

    pub fn open_choice_menu(&self) -> Option<&str> {
        self.open_choice_menu.as_deref()
    }

    pub fn set_open_choice_menu(&mut self, option_name: Option<String>) {
        self.open_choice_menu = option_name;
        self.choice_filter.clear();
    }

    pub fn set_choice_filter(&mut self, filter: impl Into<String>) {
        self.choice_filter = filter.into();
    }

    pub fn choice_filter(&self) -> &str {
        &self.choice_filter
    }

    /// Filters a choice option's entries case-insensitively using `choice_filter`, returning matching indices.
    pub fn filtered_choice_indices(&self, opt: &ToolOption) -> Vec<usize> {
        let needle = self.choice_filter.trim().to_ascii_lowercase();
        opt.choices
            .iter()
            .enumerate()
            .filter(|(_, label)| needle.is_empty() || label.to_ascii_lowercase().contains(&needle))
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn close_popovers(&mut self) -> bool {
        let was_open = self.more_popover_open || self.open_choice_menu.is_some();
        self.more_popover_open = false;
        self.open_choice_menu = None;
        self.choice_filter.clear();
        was_open
    }

    pub fn scrub_cursor() -> CursorStyle {
        CursorStyle::ResizeLeftRight
    }

    pub fn begin_value_edit(&mut self, name: &str, current_text: &str) {
        self.editing_value = Some(name.to_owned());
        self.editing_original = current_text.to_owned();
        self.editing_draft = current_text.to_owned();
    }

    pub fn set_value_draft(&mut self, text: impl Into<String>) {
        self.editing_draft = text.into();
    }

    pub fn commit_value_edit(&mut self, cx: &mut App) -> bool {
        let Some(name) = self.editing_value.take() else {
            return false;
        };
        let text = std::mem::take(&mut self.editing_draft);
        self.editing_original.clear();
        let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
            return false;
        };
        handle.0.update(cx, |ctrl, ccx| {
            ctrl.set_value(&name, &text, ValueEdit::Commit, ccx)
        })
    }

    pub fn cancel_value_edit(&mut self) -> Option<String> {
        self.editing_value.take()?;
        self.editing_draft.clear();
        Some(std::mem::take(&mut self.editing_original))
    }

    pub fn begin_scrub(&mut self, val: &ToolValue, origin_x: f32) -> bool {
        if !val.editable {
            return false;
        }
        let Ok(num) = val.text.trim().parse::<f64>() else {
            return false;
        };
        self.scrubbing_value = Some(val.name.clone());
        self.scrub_origin_x = origin_x;
        self.scrub_start_num = num;
        self.scrub_step = if val.step > 0.0 { val.step } else { 1.0 };
        true
    }

    pub fn scrub_move(&mut self, x: f32, fine: bool, cx: &mut App) -> bool {
        let Some(name) = self.scrubbing_value.clone() else {
            return false;
        };
        let delta_px = f64::from(x - self.scrub_origin_x);
        let scale = if fine { 0.1 } else { 1.0 };
        let steps = (delta_px / 2.0).round() * self.scrub_step * scale;
        let next = self.scrub_start_num + steps;
        let formatted = if (next - next.round()).abs() < 1e-6 {
            format!("{}", next.round() as i64)
        } else {
            format!("{next:.2}")
        };
        let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
            return false;
        };
        handle.0.update(cx, |ctrl, ccx| {
            ctrl.set_value(&name, &formatted, ValueEdit::Sample, ccx)
        })
    }

    pub fn end_scrub(&mut self, x: f32, fine: bool, cx: &mut App) -> bool {
        let Some(name) = self.scrubbing_value.take() else {
            return false;
        };
        let delta_px = f64::from(x - self.scrub_origin_x);
        let scale = if fine { 0.1 } else { 1.0 };
        let steps = (delta_px / 2.0).round() * self.scrub_step * scale;
        let next = self.scrub_start_num + steps;
        let formatted = if (next - next.round()).abs() < 1e-6 {
            format!("{}", next.round() as i64)
        } else {
            format!("{next:.2}")
        };
        let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
            return false;
        };
        handle.0.update(cx, |ctrl, ccx| {
            ctrl.set_value(&name, &formatted, ValueEdit::Commit, ccx)
        })
    }
}

/// Vertical or horizontal rail exposing all 14 visual tool families with Fluent labels and a11y metadata.
#[derive(Default)]
pub struct VisualToolRail {
    _i18n_sub: Option<Subscription>,
}

impl VisualToolRail {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Render for VisualToolRail {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none()
            && let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone())
        {
            self._i18n_sub = Some(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let surface = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());

        let (active, enabled) = cx
            .try_global::<VisualToolsHandle>()
            .map(|h| {
                let ctrl = h.0.read(cx);
                (ctrl.active_family(), ctrl.rail_enabled(cx))
            })
            .unwrap_or((Family::Crosshair, false));

        let mut rail = div()
            .id("visual-tool-rail")
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[0]))
            .p(px(ThemeMetrics::SPACING[0]))
            .bg(surface)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::RADIUS));

        for (idx, &family) in rail_order().iter().enumerate() {
            let checked = active == family;
            let button_enabled = enabled || family == Family::Crosshair;
            let label = translate(cx, family_short_ftl(family));
            let mut button = div()
                .id(("visual-tool-button", idx))
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .px(px(ThemeMetrics::SPACING[1]))
                .rounded(px(ThemeMetrics::RADIUS))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .text_align_for(dir)
                .bg(if checked { accent } else { surface })
                .text_color(if checked {
                    on_accent
                } else if button_enabled {
                    text
                } else {
                    muted
                })
                .a11y_checkbox(label.clone(), checked)
                .child(label);
            if button_enabled {
                button = button.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    move |_: &MouseDownEvent, _window, cx| {
                        toggle_family(family, cx);
                    },
                );
            }
            rail = rail.child(button);
        }

        rail
    }
}

/// Sub-option and live value strip rendered beside the video canvas for the active visual tool.
#[derive(Default)]
pub struct VisualSubBar {
    _i18n_sub: Option<Subscription>,
}

impl VisualSubBar {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Render for VisualSubBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none()
            && let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone())
        {
            self._i18n_sub = Some(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let surface = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());

        let (options, values): (Vec<ToolOption>, Vec<ToolValue>) =
            if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
                handle.0.update(cx, |ctrl, ctrl_cx| {
                    (ctrl.options(ctrl_cx), ctrl.values(ctrl_cx))
                })
            } else {
                (Vec::new(), Vec::new())
            };

        let mut bar = div()
            .id("visual-sub-bar")
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[1]))
            .p(px(ThemeMetrics::SPACING[0]))
            .bg(surface)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::RADIUS));

        for (idx, opt) in options.into_iter().enumerate() {
            let opt_name = opt.name.clone();
            let next_val = match opt.kind {
                ToolOptionKind::Toggle | ToolOptionKind::Switch => i32::from(!opt.checked),
                ToolOptionKind::Action => 1,
                ToolOptionKind::Choice => opt.index,
            };
            let label = SharedString::from(if opt.tooltip_key.is_empty() {
                opt.name
            } else {
                option_tooltip_text(&opt.tooltip_key, cx)
            });
            let is_on = opt.checked;
            let button = div()
                .id(("visual-option", idx))
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .px(px(ThemeMetrics::SPACING[1]))
                .rounded(px(ThemeMetrics::RADIUS))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .text_align_for(dir)
                .cursor_pointer()
                .bg(if is_on { accent } else { surface })
                .text_color(if is_on { on_accent } else { text })
                .a11y_checkbox(label.clone(), is_on)
                .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _window, cx| {
                    if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
                        handle.0.update(cx, |ctrl, ctrl_cx| {
                            ctrl.set_option(&opt_name, next_val, ctrl_cx);
                        });
                    }
                })
                .child(label);
            bar = bar.child(button);
        }

        for (idx, val) in values.into_iter().enumerate() {
            let label = SharedString::from(val.label);
            let text_val = SharedString::from(val.text);
            let pill = div()
                .id(("visual-value", idx))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(ThemeMetrics::SPACING[0]))
                .px(px(ThemeMetrics::SPACING[1]))
                .child(div().text_color(muted).child(label))
                .child(div().text_color(text).child(text_val));
            bar = bar.child(pill);
        }

        bar
    }
}
