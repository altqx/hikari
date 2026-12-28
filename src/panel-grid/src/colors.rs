use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Hsla, Rgba};
use hikari_grid_core::{
    ComparisonKind, MarkColour, Rgb, RowMark, RowMarkKind as ShownMark, SpellMarksFn,
};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_seams::{
    MarkColour as SeamMarkColour, ProblemMarkersSnapshot, ProblemSeverity, RowMarkKind,
    RowMarksSnapshot, SpellChecker, SpellMark,
};
use hikari_subtitle::{LineId, SubtitleFormat};
use hikari_theme::{Colour, ResolvedTheme, Roles, SyntaxRole};

#[inline]
pub fn rgb_to_colour(rgb: Rgb) -> Colour {
    Colour::from_rgba(rgb.r, rgb.g, rgb.b, 255)
}

#[inline]
pub fn colour_to_rgb(c: Colour) -> Rgb {
    Rgb::new(c.r(), c.g(), c.b())
}

#[inline]
pub fn rgb_to_hsla(rgb: Rgb) -> Hsla {
    rgb_to_colour(rgb).to_hsla()
}

#[inline]
pub fn colour_to_hsla(c: Colour) -> Hsla {
    c.to_hsla()
}

#[inline]
pub fn colour_to_rgba(c: Colour) -> Rgba {
    c.to_gpui_rgba()
}

/// Resolved GPUI colors for painting every Grid element role across Light, Dark, and High Contrast themes.
#[derive(Debug, Clone, Copy)]
pub struct GridPalette {
    pub is_dark: bool,
    pub is_high_contrast: bool,
    pub background: Colour,
    pub panel: Colour,
    pub field: Colour,
    pub alternate: Colour,
    pub raised: Colour,
    pub line: Colour,
    pub text: Colour,
    pub muted: Colour,
    pub comment_bg: Colour,
    pub comment_ink: Colour,
    pub select_bg: Colour,
    pub accent: Colour,
    pub focus: Colour,
    pub warning: Colour,
    pub grid_warning: Colour,
    pub danger: Colour,
    pub success: Colour,
    pub tag_ink: Colour,
    pub spell_wave: Colour,
    pub current_spell_fill: Colour,
    pub playing_tint: Colour,
    pub group_header_bg: Colour,
    pub group_header_hover_bg: Colour,
    pub group_accent: Colour,
    pub group_rail: Colour,
    pub group_pill_bg: Colour,
    pub group_pill_border: Colour,
    pub group_pill_ink: Colour,
    pub labels: [Rgb; 4],
    pub comparison: [Rgb; 5],
    pub comparison_selection: Colour,
}

impl GridPalette {
    pub fn from_theme(theme: &ResolvedTheme) -> Self {
        let roles = theme.roles;
        let grid = theme.content.grid;
        let is_dark = theme.theme_type.is_dark();
        let is_high_contrast = theme.theme_type.is_high_contrast();
        let tag_ink = theme
            .content
            .syntax_colour(SyntaxRole::CurlyBraces)
            .unwrap_or_else(|| roles.accent());
        let playing_tint = if is_high_contrast {
            roles.panel()
        } else {
            theme
                .tint_fill(roles.accent(), 0.14)
                .composite(roles.field())
        };
        let comment_ink = if is_high_contrast {
            roles.text()
        } else {
            roles.muted()
        };
        let comparison_selection = grid
            .comparison_selection
            .unwrap_or_else(|| roles.select().with_alpha(96));
        let group_header_bg = if is_high_contrast {
            roles.raised()
        } else {
            theme
                .tint_fill(roles.accent(), if is_dark { 0.11 } else { 0.08 })
                .composite(roles.raised())
        };
        let group_header_hover_bg = if is_high_contrast {
            roles.raised()
        } else {
            theme
                .tint_fill(roles.accent(), if is_dark { 0.17 } else { 0.13 })
                .composite(roles.raised())
        };
        let group_accent = if is_high_contrast {
            roles.accent()
        } else {
            theme
                .tint_fill(roles.accent(), if is_dark { 0.85 } else { 0.80 })
                .composite(group_header_bg)
        };
        let group_rail = if is_high_contrast {
            roles.line()
        } else {
            theme
                .tint_fill(roles.accent(), if is_dark { 0.36 } else { 0.30 })
                .composite(roles.panel())
        };
        let group_pill_bg = if is_high_contrast {
            roles.panel()
        } else {
            theme
                .tint_fill(roles.accent(), if is_dark { 0.22 } else { 0.15 })
                .composite(group_header_bg)
        };
        let group_pill_border = if is_high_contrast {
            roles.text()
        } else {
            theme
                .tint_fill(roles.accent(), if is_dark { 0.42 } else { 0.35 })
                .composite(group_header_bg)
        };
        let group_pill_ink = if is_high_contrast {
            roles.text()
        } else if roles.accent().contrast_ratio(group_pill_bg) >= 4.5 {
            roles.accent()
        } else {
            roles.text()
        };

        Self {
            is_dark,
            is_high_contrast,
            background: roles.background(),
            panel: roles.panel(),
            field: roles.field(),
            alternate: grid.alternate,
            raised: roles.raised(),
            line: roles.line(),
            text: roles.text(),
            muted: roles.muted(),
            comment_bg: grid.comment,
            comment_ink,
            select_bg: roles.select(),
            accent: roles.accent(),
            focus: roles.focus(),
            warning: roles.warning(),
            grid_warning: grid.warning,
            danger: roles.danger(),
            success: roles.success(),
            tag_ink,
            spell_wave: theme.content.spellcheck,
            current_spell_fill: theme.danger_fill(),
            playing_tint,
            group_header_bg,
            group_header_hover_bg,
            group_accent,
            group_rail,
            group_pill_bg,
            group_pill_border,
            group_pill_ink,
            labels: [
                colour_to_rgb(grid.labels[0]),
                colour_to_rgb(grid.labels[1]),
                colour_to_rgb(grid.labels[2]),
                colour_to_rgb(grid.labels[3]),
            ],
            comparison: [
                colour_to_rgb(grid.comparison[0]),
                colour_to_rgb(grid.comparison[1]),
                colour_to_rgb(grid.comparison[2]),
                colour_to_rgb(grid.comparison[3]),
                colour_to_rgb(grid.comparison[4]),
            ],
            comparison_selection,
        }
    }

    pub fn mark_colour(&self, mark: MarkColour) -> Colour {
        match mark {
            MarkColour::Accent => self.accent,
            MarkColour::Muted => self.muted,
            MarkColour::Success => self.success,
            MarkColour::Warning => self.warning,
            MarkColour::Danger => self.danger,
        }
    }
}

/// Computes row background colour for comparison mode (`LineGridTest::comparisonBackgrounds`).
pub fn comparison_background(
    kind: ComparisonKind,
    comment: bool,
    selected: bool,
    colours: &[Rgb; 5],
    selection_overlay: Colour,
) -> Option<Colour> {
    let base = match (kind, comment) {
        (ComparisonKind::None, _) => return None,
        (ComparisonKind::Mismatch, false) => rgb_to_colour(colours[1]),
        (ComparisonKind::Match, false) => rgb_to_colour(colours[2]),
        (ComparisonKind::Mismatch, true) => rgb_to_colour(colours[3]),
        (ComparisonKind::Match, true) => rgb_to_colour(colours[4]),
    };
    if selected {
        Some(selection_overlay.composite(base))
    } else {
        Some(base)
    }
}

/// Chooses the higher-contrast ink (`roles.field()` vs `roles.text()`) over a number-gutter label colour
/// so digits always satisfy WCAG ≥ 4.5:1 (`LineGridTest::numberDigitsReadOnTheirLabel`).
pub fn number_label_ink(label_bg: Rgb, roles: &Roles) -> Colour {
    let bg = rgb_to_colour(label_bg);
    if roles.field().contrast_ratio(bg) > roles.text().contrast_ratio(bg) {
        roles.field()
    } else {
        roles.text()
    }
}

const PROBLEM_SEVERITIES: [(ProblemSeverity, MarkColour, &str); 4] = [
    (ProblemSeverity::Error, MarkColour::Danger, "grid-error-s"),
    (
        ProblemSeverity::Warning,
        MarkColour::Warning,
        "grid-warning-s",
    ),
    (ProblemSeverity::Info, MarkColour::Accent, "grid-info"),
    (ProblemSeverity::Hint, MarkColour::Muted, "grid-hint-s"),
];

/// Converts a `hikari-seams` [`ProblemMarkersSnapshot`] + [`RowMarksSnapshot`] into Grid gutter marks
/// matching `ProblemsUiTests::gridRowsMarkTheirWorstProblem`.
pub fn collect_gutter_row_marks(
    problems: &ProblemMarkersSnapshot,
    external_marks: &RowMarksSnapshot,
    line_ids: impl IntoIterator<Item = LineId>,
    i18n: &I18n,
) -> HashMap<LineId, Vec<RowMark>> {
    let mut out: HashMap<LineId, Vec<RowMark>> = HashMap::new();

    let mut counts: HashMap<LineId, [usize; PROBLEM_SEVERITIES.len()]> = HashMap::new();
    for marker in problems.all() {
        let severity = PROBLEM_SEVERITIES
            .iter()
            .position(|&(severity, ..)| severity == marker.severity)
            .unwrap_or(PROBLEM_SEVERITIES.len() - 1);
        counts.entry(marker.line).or_default()[severity] += 1;
    }

    let counted = |id: &str, count: usize, list: &str| {
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(count as i64));
        args.set("arg1", FluentValue::from(list));
        i18n.format(id, &args)
    };
    for (line_id, counts) in counts {
        let found = || {
            PROBLEM_SEVERITIES
                .iter()
                .zip(counts)
                .filter(|&(_, count)| count > 0)
        };
        let Some((&(_, colour, _), _)) = found().next() else {
            continue;
        };
        let parts: Vec<String> = found()
            .map(|(&(.., id), count)| counted(id, count, ""))
            .collect();
        let total = counts.iter().sum();
        let note = counted("grid-problem-s-cd0372f4", total, &parts.join(", "));
        out.entry(line_id).or_default().push(RowMark {
            kind: ShownMark::Noted,
            colour,
            note,
        });
    }

    if !external_marks.is_empty() {
        for line_id in line_ids {
            for row_mark in external_marks.for_line(line_id) {
                let (kind, colour) = match &row_mark.kind {
                    RowMarkKind::Added => (ShownMark::Changed, MarkColour::Success),
                    RowMarkKind::Changed => (ShownMark::Changed, MarkColour::Accent),
                    RowMarkKind::RemovedAbove => (ShownMark::RemovedAbove, MarkColour::Danger),
                    RowMarkKind::RemovedBelow => (ShownMark::RemovedBelow, MarkColour::Danger),
                    RowMarkKind::ReviewThread { .. } => (ShownMark::Noted, MarkColour::Accent),
                    RowMarkKind::Noted { colour } => (ShownMark::Noted, noted_colour(*colour)),
                };
                out.entry(line_id).or_default().push(RowMark {
                    kind,
                    colour,
                    note: row_mark.note.clone(),
                });
            }
        }
    }

    out
}

const fn noted_colour(colour: SeamMarkColour) -> MarkColour {
    match colour {
        SeamMarkColour::Accent => MarkColour::Accent,
        SeamMarkColour::Warning => MarkColour::Warning,
        SeamMarkColour::Danger => MarkColour::Danger,
        SeamMarkColour::Success => MarkColour::Success,
        SeamMarkColour::Muted => MarkColour::Muted,
    }
}

/// Bridges `hikari-seams` [`SpellChecker`] into [`hikari_grid_core::LineTableModel::set_spelling`].
pub fn spell_marks_adapter(checker: Arc<dyn SpellChecker>) -> SpellMarksFn {
    Box::new(
        move |text: &str, format: SubtitleFormat, _caret_u16: Option<usize>| {
            let mut marks: Vec<SpellMark> = Vec::new();
            let _ = checker.check_text_into(text, format, true, false, &mut marks);
            marks
                .into_iter()
                .filter_map(|m| {
                    if m.range.is_empty() || m.range.end > text.len() {
                        return None;
                    }
                    let start_u16 = text[..m.range.start].encode_utf16().count();
                    let end_u16 = text[..m.range.end].encode_utf16().count();
                    (end_u16 > start_u16).then_some((start_u16, end_u16 - 1))
                })
                .collect()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

    #[test]
    fn group_header_and_pill_keep_wcag_aa_contrast_across_builtin_themes() {
        for builtin in BuiltinTheme::ALL {
            let theme = builtin_resolved(builtin, &ThemePicks::default());
            let palette = GridPalette::from_theme(&theme);
            assert!(
                palette.text.contrast_ratio(palette.group_header_bg) >= 4.5,
                "group header text contrast in {builtin:?}"
            );
            assert!(
                palette.group_pill_ink.contrast_ratio(palette.group_pill_bg) >= 4.5,
                "group pill contrast in {builtin:?}"
            );
        }
    }
}
