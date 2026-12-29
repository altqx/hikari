use std::collections::HashMap;
use std::sync::LazyLock;

use gpui::{App, SharedString};
use hikari_i18n::FluentArgs;
use hikari_shell::I18nHandle;
use hikari_visual_tools::{
    Family, GradientRefusal, LineWarning, ToolNotice, ToolOption, rail_order,
};

pub const fn family_short_ftl(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "visual-tools-pointer",
        Family::Position => "visual-tools-position",
        Family::Move => "visual-tools-move",
        Family::Scale => "visual-tools-scale",
        Family::RotationZ => "visual-tools-rotate",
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

fn translate_texts(cx: &App, ftl_id: &'static str, texts: &[(&'static str, &str)]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return ftl_id.to_owned();
    };
    let mut args = FluentArgs::new();
    for &(name, text) in texts {
        args.set(name, text);
    }
    i18n.0.read(cx).format(ftl_id, &args)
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
        "visual-hydra-variant-set" => Some("visual-tools-where-the-tag-goes-in"),
        "visual-hydra-variant-multiply" => Some("visual-tools-how-each-line-s-number"),
        "visual-hydra-variant-gradient" => Some("visual-tools-what-the-gradient-runs-across"),
        _ => None,
    };
    match ftl_id {
        Some(id) => translate(cx, id).to_string(),
        None => tool_text(tooltip_key, cx),
    }
}

fn tool_text(english: &str, cx: &App) -> String {
    static IDS: LazyLock<HashMap<String, String>> =
        LazyLock::new(|| hikari_i18n::ids_by_english("visual-tools.ftl"));
    let translated = IDS.get(english).and_then(|id| {
        let i18n = cx.try_global::<I18nHandle>()?;
        Some(i18n.0.read(cx).try_get(id)?.into_owned())
    });
    translated.unwrap_or_else(|| english.to_owned())
}

pub fn group_label_text(group: &str, cx: &App) -> String {
    tool_text(group, cx)
}

/// Translates a visual tool choice entry, keeping entries without a catalog message as given.
pub fn entry_text(text: &str, cx: &App) -> String {
    if let Some(place) = text.strip_prefix("position-align-") {
        let ftl_id = format!("visual-tools-{place}");
        return match cx.try_global::<I18nHandle>() {
            Some(i18n) => i18n.0.read(cx).get(&ftl_id).into_owned(),
            None => ftl_id,
        };
    }
    tool_text(text, cx)
}

/// The active tool's one-line hint, as qt-final `VisualToolTexts.hint` words it for the current options.
pub fn family_hint(family: Family, options: &[ToolOption], cx: &App) -> String {
    let on = |name: &str| options.iter().any(|o| o.name == name && o.checked);
    let chosen = |name: &str| options.iter().any(|o| o.name == name && o.index > 0);
    let special = match family {
        Family::Position if on("byRectangle") => Some("visual-tools-drag-a-box-to-place"),
        Family::Move if on("twoPoints") => Some("visual-tools-click-a-point-the-line"),
        Family::Scale if on("byRectangle") && on("customRectangle") => {
            Some("visual-tools-drag-a-box-the-text-80de2e86")
        }
        Family::Scale if on("byRectangle") => Some("visual-tools-drag-a-box-the-text-8a917056"),
        Family::RotationZ if on("twoPoints") => Some("visual-tools-click-two-points-along-an"),
        Family::Drawing if chosen("shape") => Some("visual-tools-drag-a-box-to-draw"),
        _ => None,
    };
    if let Some(id) = special {
        return translate(cx, id).to_string();
    }
    let base = translate(cx, family_hint_ftl(family)).to_string();
    if matches!(family, Family::VectorClip | Family::Drawing) {
        format!(
            "{base} {}",
            translate(cx, "visual-tools-freehand-hold-and-draw")
        )
    } else {
        base
    }
}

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
            translate(cx, "visual-tools-cannot-read-clip-rectangle-values").to_string()
        }
        ToolNotice::CannotMeasureText(text) => translate_texts(
            cx,
            "visual-tools-cannot-measure-text",
            &[("text", text.as_str())],
        ),
        ToolNotice::CannotAssignStyleTag { tag, value } => translate_texts(
            cx,
            "visual-tools-cannot-assign-style-to-tag",
            &[("tag", tag.as_str()), ("value", value.as_str())],
        ),
        ToolNotice::GradientProblem(p) => {
            translate(cx, hikari_visual_tools::gradient_problem_id(*p)).to_string()
        }
        ToolNotice::GradientRefused(refusal) => {
            let id = match refusal {
                GradientRefusal::AnotherTool => "visual-tools-line-has-another-tools-lines",
                GradientRefusal::NotOwnLine => "visual-tools-line-cant-have-a-gradient",
                GradientRefusal::NotEditable => "visual-tools-gradient-was-not-saved",
            };
            translate(cx, id).to_string()
        }
        ToolNotice::TextOnPathProblem(p) => {
            translate(cx, hikari_visual_tools::text_on_path_problem_id(*p)).to_string()
        }
    }
}

/// Computed docked rail geometry deciding which tools appear inline and which fold under "More tools".
#[derive(Clone, Debug, PartialEq)]
pub struct VisualToolRailLayout {
    pub more_visible: bool,
    pub visible_families: Vec<Family>,
    pub folded_families: Vec<Family>,
}

impl VisualToolRailLayout {
    pub const RAIL_WIDTH: f32 = 32.0;
    pub const BUTTON_SIZE: f32 = 28.0;
    pub const SPACING: f32 = 1.0;
    pub const PADDING: f32 = 2.0;

    /// Computes rail visibility for `available_height` while keeping `active` visible when folded.
    pub fn compute(available_height: f32, active: Family) -> Self {
        let order = rail_order();
        let inner = (available_height - 2.0 * Self::PADDING).max(0.0);
        let step = Self::BUTTON_SIZE + Self::SPACING;
        let full_need = order.len() as f32 * Self::BUTTON_SIZE
            + order.len().saturating_sub(1) as f32 * Self::SPACING;

        if inner + 0.5 >= full_need {
            return Self {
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
            more_visible: true,
            visible_families: visible,
            folded_families: folded,
        }
    }
}
