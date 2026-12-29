use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Entity, FontWeight, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, Window, accesskit, canvas, div, prelude::*, px,
};
use hikari_hss_session::HssBinding;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::controls::{over, with_opacity, with_tooltip};
use hikari_shell::font_checks::font_family_substitute;
use hikari_shell::status_bar::tabular_figures;
use hikari_shell::{
    DocumentSessionEntity, I18nEntity, LocaleDirectionExt as _, TypeRole, UiFont, active_theme,
    colour_to_rgba, program_direction,
};
use hikari_subtitle::{Colour as StyleColour, StyleValues};
use hikari_tools::style_manager::document_styles;

use crate::qt_controls::{icon, role_px, text_width_at, ui_font_family};
use crate::style_manager_window::text;
use crate::style_use::StyleUse;

const SAMPLE_WIDTH: f32 = 64.0;
const SAMPLE_HEIGHT: f32 = 34.0;
pub(crate) const ROW_MIN_HEIGHT: f32 = SAMPLE_HEIGHT + 16.0;
const ROW_RADIUS: f32 = 6.0;

#[derive(Clone, Copy)]
pub(crate) struct RowMarks {
    pub chosen: bool,
    pub unapplied: bool,
    pub marked: bool,
    pub focused: bool,
}

pub(crate) struct RowData {
    pub style: StyleValues,
    pub lines: Option<usize>,
    pub missing: Option<String>,
    pub missing_extra_font: Option<String>,
    pub cloud_fonts: Vec<String>,
    pub included_from: Option<String>,
}

pub(crate) fn included_file_label(rel_path: &str) -> String {
    Path::new(rel_path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| rel_path.to_owned())
}

pub(crate) fn document_rows(
    session: &Entity<DocumentSessionEntity>,
    style_use: &StyleUse,
    cx: &mut App,
) -> Option<Vec<RowData>> {
    let session = session.read(cx).session();
    let styles = document_styles(session)?;
    let mut included_files = HashMap::new();
    if let Some(binding) = HssBinding::of(session.document()) {
        for style in &styles {
            if let Some(file) = binding.included_style_file(session.document(), &style.name) {
                included_files.insert(style.name.clone(), included_file_label(file));
            }
        }
    }
    Some(
        styles
            .into_iter()
            .map(|style| RowData {
                lines: Some(style_use.lines(&style.name)),
                missing: missing_font(&style, cx),
                missing_extra_font: None,
                cloud_fonts: Vec::new(),
                included_from: included_files.get(&style.name).cloned(),
                style,
            })
            .collect(),
    )
}

pub(crate) struct StyleRowOptions<'a> {
    pub id: SharedString,
    pub row: &'a RowData,
    pub marks: RowMarks,
    pub sample: &'a str,
    pub trailing_count: bool,
    pub i18n: &'a Entity<I18nEntity>,
}

fn label_height(size: gpui::Pixels, window: &Window, cx: &App) -> gpui::Pixels {
    let font = gpui::font(ui_font_family(cx));
    let text = window.text_system();
    let font = text.resolve_font(&font);
    (text.ascent(font, size) + text.descent(font, size).abs()).ceil()
}

pub(crate) fn rgb(colour: StyleColour) -> gpui::Rgba {
    gpui::Rgba {
        r: colour.r.clamp(0, 255) as f32 / 255.0,
        g: colour.g.clamp(0, 255) as f32 / 255.0,
        b: colour.b.clamp(0, 255) as f32 / 255.0,
        a: 1.0,
    }
}

pub(crate) fn missing_font(style: &StyleValues, cx: &mut App) -> Option<String> {
    let family = text(&style.fontname);
    font_family_substitute(family.strip_prefix('@').unwrap_or(&family), cx)
}

pub(crate) fn missing_extra_font(
    style: &StyleValues,
    fonts: &[String],
    cx: &mut App,
) -> Option<String> {
    let primary = text(&style.fontname);
    let primary = primary.trim().trim_start_matches('@').trim();
    for family in fonts {
        if family.eq_ignore_ascii_case(primary) {
            continue;
        }
        if font_family_substitute(family, cx).is_some() {
            return Some(family.clone());
        }
    }
    None
}

pub(crate) fn missing_font_text(shown_in: &str, i18n: &I18nEntity) -> SharedString {
    if shown_in.is_empty() {
        return i18n.get("styles-font-not-installed").into_owned().into();
    }
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(shown_in.to_owned()));
    i18n.format("styles-font-not-installed-shown-in", &args)
        .into()
}

pub(crate) fn sample_thumbnail(
    row: &RowData,
    sample: &str,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let family = match &row.missing {
        Some(shown_in) if !shown_in.is_empty() => shown_in.clone(),
        _ => text(&row.style.fontname),
    };
    let family = SharedString::from(family);
    let weight = if row.style.bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let shown: SharedString = sample.to_owned().into();
    let natural = text_width_at(&shown, weight, px(19.0), window, cx);
    let fit = if natural > px(SAMPLE_WIDTH - 6.0) {
        (19.0 * (SAMPLE_WIDTH - 6.0) / f32::from(natural)).max(9.0)
    } else {
        19.0
    };
    let layer = |colour: gpui::Rgba, dx: f32, dy: f32| {
        let shown = shown.clone();
        let family = family.clone();
        div()
            .absolute()
            .inset_0()
            .left(px(dx))
            .top(px(dy))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                div()
                    .whitespace_nowrap()
                    .font_family(family)
                    .font_weight(weight)
                    .when(row.style.italic, |d| d.italic())
                    .text_size(px(fit))
                    .text_color(colour)
                    .child(shown),
            )
    };
    let cells = (0..32).map(|i| {
        let col = i % 8;
        let line = i / 8;
        div()
            .absolute()
            .left(px(col as f32 * 8.0))
            .top(px(line as f32 * 8.5))
            .w(px(8.0))
            .h(px(8.5))
            .bg(if (i + line) % 2 == 0 {
                gpui::rgb(0x6b6b6b)
            } else {
                gpui::rgb(0x8a8a8a)
            })
    });
    let outline = rgb(row.style.outline);
    let border = colour_to_rgba(active_theme(cx).roles.line());
    let mut thumb = div()
        .relative()
        .flex_none()
        .w(px(SAMPLE_WIDTH))
        .h(px(SAMPLE_HEIGHT))
        .rounded(px(ROW_RADIUS))
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .bg(gpui::rgb(0x6b6b6b))
        .children(cells);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        thumb = thumb.child(layer(outline, dx, dy));
    }
    thumb
        .child(layer(rgb(row.style.primary), 0.0, 0.0))
        .into_any_element()
}

pub(crate) fn style_row(
    opts: StyleRowOptions<'_>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let RowMarks {
        chosen,
        unapplied,
        marked,
        focused,
    } = opts.marks;
    let row = opts.row;
    let theme = active_theme(cx);
    let roles = theme.roles;
    let high_contrast = theme.theme_type.is_high_contrast();
    let muted = colour_to_rgba(roles.muted());
    let name = text(&row.style.name);
    let family = if row.cloud_fonts.len() > 1 {
        row.cloud_fonts.join(", ")
    } else {
        text(&row.style.fontname)
    };
    let size = text(&row.style.fontsize);
    let (lines_text, missing, current_line_label) = {
        let i18n = opts.i18n.read(cx);
        let lines_text = row.lines.map(|lines| {
            let mut args = FluentArgs::new();
            args.set("count", FluentValue::from(lines as i64));
            i18n.format("styles-line-s-664cf0ab", &args)
        });
        let missing = row
            .missing
            .as_deref()
            .map(|shown| missing_font_text(shown, i18n))
            .or_else(|| {
                row.missing_extra_font.as_ref().map(|font| {
                    let mut args = FluentArgs::new();
                    args.set("font", FluentValue::from(font.clone()));
                    i18n.format("styles-cloud-missing-extra-font", &args).into()
                })
            });
        let current_line_label =
            marked.then(|| i18n.get("styles-the-current-line-s-style").into_owned());
        (lines_text, missing, current_line_label)
    };
    let mut a11y_name = format!("{name}, {family} {size}");
    if let Some(included_from) = &row.included_from {
        a11y_name.push_str(", ");
        a11y_name.push_str(included_from);
    }
    if let Some(lines_text) = &lines_text {
        a11y_name.push_str(", ");
        a11y_name.push_str(lines_text);
    }
    if let Some(label) = &current_line_label {
        a11y_name.push_str(", ");
        a11y_name.push_str(label);
    }
    if let Some(missing) = &missing {
        a11y_name.push_str(", ");
        a11y_name.push_str(missing);
    }
    let small_px = role_px(TypeRole::SMALL, cx);
    let name_line = label_height(UiFont::current(cx).size, window, cx);
    let small_line = label_height(small_px, window, cx);
    let thumb = sample_thumbnail(row, opts.sample, window, cx);
    let dir = program_direction(cx);
    let warning = colour_to_rgba(roles.warning());
    let row_surface = if chosen {
        roles.select()
    } else {
        roles.field()
    };
    let pill_bg = (!high_contrast).then(|| {
        colour_to_rgba(over(
            with_opacity(roles.text(), if chosen { 0.10 } else { 0.06 }),
            Some(row_surface),
        ))
    });
    let size_ink = colour_to_rgba(if chosen { roles.text() } else { roles.muted() });
    let mut column = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .text_left()
        .child(
            div()
                .flex()
                // MUST KILL: qt-final keeps the style's name and font on the left in right-to-left
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .line_height(name_line)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colour_to_rgba(roles.text()))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(name),
                )
                .when(marked, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(colour_to_rgba(roles.accent())),
                    )
                })
                .when_some(row.included_from.clone(), |d, file| {
                    d.child(
                        div()
                            .min_w(px(0.0))
                            .px(px(5.0))
                            .rounded(px(4.0))
                            .when_some(pill_bg, |pill, bg| pill.bg(bg))
                            .text_size(small_px)
                            .text_color(muted)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(file),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .line_height(small_line)
                .text_size(small_px)
                .text_color(muted)
                .child(
                    div()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_align_by(&family)
                        .child(family),
                )
                .child(div().flex_none().child("·"))
                .child(
                    div()
                        .flex_none()
                        .font_features(tabular_figures())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(size_ink)
                        .whitespace_nowrap()
                        .child(size),
                )
                .when_some(
                    lines_text.filter(|_| !opts.trailing_count),
                    |meta, count_text| {
                        meta.child(div().flex_none().child("·")).child(
                            div()
                                .flex_none()
                                .font_features(tabular_figures())
                                .whitespace_nowrap()
                                .child(count_text),
                        )
                    },
                ),
        );
    if let Some(missing) = missing {
        let room_key: SharedString = format!("{}-missing-room", opts.id).into();
        let room = window
            .use_keyed_state(room_key, cx, |_, _| Rc::new(Cell::new(None)))
            .read(cx)
            .clone();
        let needed = text_width_at(&missing, FontWeight::NORMAL, small_px, window, cx);
        let is_cut = room.get().is_some_and(|room: Pixels| needed > room);
        column = column.child(
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(4.0))
                .text_size(small_px)
                .line_height(small_line)
                .text_color(warning)
                .child(icon("notice-warning", 12.0, roles.warning()))
                .child(with_tooltip(
                    div()
                        .id("missingFont")
                        .relative()
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_align_for(dir)
                        .child(missing.clone())
                        .child(
                            canvas(
                                move |bounds, _, _| room.set(Some(bounds.size.width)),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        ),
                    is_cut.then_some(missing),
                )),
        );
    }
    let unapplied_dot = unapplied.then(|| {
        let tip = opts.i18n.read(cx).get("styles-changes-not-applied");
        let hovered = div().id("styleUnapplied").absolute().inset(px(-4.0));
        div()
            .relative()
            .flex_none()
            .size(px(6.0))
            .rounded_full()
            .bg(colour_to_rgba(roles.accent()))
            .child(with_tooltip(hovered, Some(tip.into_owned().into())))
    });
    let count = row.lines.filter(|_| opts.trailing_count).map(|lines| {
        div()
            .flex_none()
            .px(px(6.0))
            .py(px(1.0))
            .rounded_full()
            .when(lines > 0, |pill| {
                pill.when_some(pill_bg, |pill, bg| pill.bg(bg))
            })
            .text_size(small_px)
            .font_features(tabular_figures())
            .text_color(colour_to_rgba(if lines > 0 {
                if chosen { roles.text() } else { roles.muted() }
            } else {
                roles.disabled()
            }))
            .child(lines.to_string())
    });
    let hover = colour_to_rgba(over(roles.hover(), Some(roles.field())));
    let chosen_border = if high_contrast {
        roles.accent()
    } else {
        with_opacity(roles.accent(), 0.45)
    };
    div()
        .w_full()
        .px(px(4.0))
        .py(px(2.0))
        .child(
            div()
                .id(opts.id)
                .role(accesskit::Role::ListItem)
                .aria_label(a11y_name)
                .aria_selected(chosen)
                .relative()
                .w_full()
                .min_h(px(ROW_MIN_HEIGHT - 4.0))
                .py(px(5.0))
                .ps_for(dir, px(8.0))
                .pe_for(dir, px(10.0))
                .rounded(px(ROW_RADIUS))
                .border_1()
                .border_color(colour_to_rgba(if chosen {
                    chosen_border
                } else {
                    with_opacity(roles.line(), 0.0)
                }))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(10.0))
                .cursor_pointer()
                .when(chosen, |d| d.bg(colour_to_rgba(roles.select())))
                .when(!chosen, |d| d.hover(move |s| s.bg(hover)))
                .child(thumb)
                .child(column)
                .children(unapplied_dot)
                .children(count)
                .when(focused, |d| {
                    d.child(
                        hikari_shell::controls::row_focus_frame(
                            &hikari_shell::controls::ControlColours::active(cx),
                        )
                        .rounded(px(ROW_RADIUS)),
                    )
                })
                .on_click(on_click),
        )
        .into_any_element()
}
