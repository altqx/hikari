use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, Div, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseDownEvent, ParentElement as _, PathBuilder, Pixels, Rgba, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas, deferred,
    div, point, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Input, InputState};
use gpui_component::{Sizable as _, Size};
use hikari_fonts::{PickerResolution, PickerResolutionKind};
use hikari_shell::controls::{CONTROL_HEIGHT, ControlColours, icon_element, over, rgba};
use hikari_shell::style_preview::{StyleSample, style_preview};
use hikari_shell::{LocaleDirectionExt as _, measured, program_direction};
use hikari_subtitle::{StyleValues, decode_style};

use crate::catalogs::FontCatalogsEntity;
use crate::collector_view::{BODY_TEXT_PX, tr, tr_args};

pub(crate) const SMALL_TEXT_PX: f32 = 11.0;
pub(crate) const NOTE_TEXT_PX: f32 = 12.0;
pub(crate) const MENU_ROW_HEIGHT: f32 = 27.0;

pub(crate) type PickHandler = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>;

pub(crate) fn tr_arg(cx: &App, id: &str, arg: &str) -> String {
    tr_args(cx, id, &[("arg1", arg.to_owned())])
}

pub(crate) fn small_label(text: impl Into<SharedString>, colour: Rgba) -> Div {
    div()
        .text_size(px(SMALL_TEXT_PX))
        .text_color(colour)
        .child(text.into())
}

pub(crate) fn chip(
    id: &'static str,
    icon: &str,
    text: String,
    on: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    let base = if on { c.select } else { c.raised };
    let hover = over(c.hover, Some(base));
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(CONTROL_HEIGHT))
        .pl(px(8.0))
        .pr(px(6.0))
        .rounded_full()
        .border_1()
        .border_color(rgba(if on { c.accent } else { c.control }))
        .bg(rgba(base))
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(hover)))
        .text_color(rgba(c.text))
        .when_some(
            icon_element(icon, 14.0, c.text, false, window, cx),
            |el, i| el.child(i),
        )
        .child(
            div()
                .max_w(px(200.0))
                .truncate()
                .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                .child(text),
        )
        .when_some(
            icon_element("chevron-down", 14.0, c.text, false, window, cx),
            |el, i| el.child(i),
        )
}

pub(crate) fn popup_frame(id: &'static str, cx: &App) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    div()
        .id(id)
        .occlude()
        .child(hikari_shell::covers_web_views())
        .flex()
        .flex_col()
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(rgba(c.line))
        .bg(rgba(c.raised))
        .text_color(rgba(c.text))
        .shadow_md()
}

pub(crate) fn menu_row(id: impl Into<ElementId>, enabled: bool, cx: &App) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    div()
        .id(id)
        .h(px(MENU_ROW_HEIGHT))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .whitespace_nowrap()
        .text_color(rgba(if enabled { c.text } else { c.disabled }))
        .when(enabled, |el| {
            el.cursor_pointer().hover(move |s| s.bg(rgba(c.select)))
        })
}

pub(crate) fn menu_separator(cx: &App) -> Div {
    div()
        .my(px(4.0))
        .h(px(1.0))
        .bg(rgba(ControlColours::active(cx).line))
}

pub(crate) fn menu_icon_row(
    id: &'static str,
    icon: &str,
    label: &str,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let ink = ControlColours::active(cx).text;
    menu_row(id, true, cx)
        .pl(px(26.0))
        .children(icon_element(icon, 16.0, ink, false, window, cx))
        .child(tr(cx, label))
}

pub(crate) fn add_to_catalogue_menu<V: 'static>(
    [menu_id, none_id, row_id]: [&'static str; 3],
    catalogs: &Entity<FontCatalogsEntity>,
    family: &str,
    close: fn(&mut V, &mut Context<V>),
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let names = catalogs.read(cx).catalog_names();
    let ink = rgba(ControlColours::active(cx).text);
    let mut menu = popup_frame(menu_id, cx).min_w(px(200.0));
    if names.is_empty() {
        menu = menu.child(
            menu_row(none_id, false, cx)
                .pl(px(32.0))
                .child(tr(cx, "fonts-no-catalogues-yet")),
        );
    }
    for (index, name) in names.into_iter().enumerate() {
        let checked = catalogs.read(cx).is_font_in_catalog(&name, family);
        let catalogs = catalogs.clone();
        let family = family.to_owned();
        let catalog = name.clone();
        menu = menu.child(
            menu_row((row_id, index), true, cx)
                .child(
                    div()
                        .w(px(14.0))
                        .when(checked, |el| el.child(check_glyph(ink))),
                )
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    catalogs.update(cx, |catalogs, cx| {
                        if checked {
                            catalogs.remove_font_from_catalog(&catalog, &family, cx);
                        } else {
                            catalogs.add_font_to_catalog(&catalog, &family, cx);
                        }
                    });
                })),
        );
    }
    menu.child(menu_separator(cx))
}

pub(crate) fn radio_mark(checked: bool, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    div()
        .size(px(14.0))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(rgba(c.text))
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |el| {
            el.child(div().size(px(8.0)).rounded_full().bg(rgba(c.text)))
        })
}

pub(crate) fn below(anchor: AnyElement, popup: Option<AnyElement>) -> Div {
    div()
        .relative()
        .child(anchor)
        .when_some(popup, |el, popup| {
            el.child(deferred(anchored().snap_to_window().child(popup)).with_priority(1))
        })
}

pub(crate) fn popup_below(
    anchor: AnyElement,
    popup: Option<Stateful<Div>>,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let anchor_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
    let pressed_bounds = anchor_bounds.clone();
    let popup = popup.map(|popup| {
        popup
            .on_mouse_down_out(move |event, window, cx| {
                if !pressed_bounds.get().contains(&event.position) {
                    on_dismiss(event, window, cx);
                }
            })
            .into_any_element()
    });
    measured(&anchor_bounds, below(anchor, popup))
}

pub(crate) fn tr_pair(cx: &App, id: &str, resolution: &PickerResolution) -> String {
    tr_args(
        cx,
        id,
        &[
            ("arg1", resolution.family.clone()),
            ("arg2", resolution.file.clone()),
        ],
    )
}

pub(crate) fn body_input(state: &Entity<InputState>, cx: &App) -> Input {
    let c = ControlColours::active(cx);
    Input::new(state)
        .appearance(false)
        .selection_colors(rgba(c.accent), rgba(c.on_accent))
        .with_size(Size::Size(px(BODY_TEXT_PX / 0.875)))
        .h(px(22.0))
}

pub(crate) fn check_glyph(colour: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.6));
            let o = bounds.origin;
            path.move_to(point(o.x + px(2.0), o.y + px(6.5)));
            path.line_to(point(o.x + px(5.0), o.y + px(9.5)));
            path.line_to(point(o.x + px(10.5), o.y + px(3.0)));
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .size(px(12.0))
    .flex_shrink_0()
}

pub(crate) fn resolution_note(
    resolution: Option<&PickerResolution>,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let resolution = resolution?;
    let c = ControlColours::active(cx);
    let (text, warning) = match resolution.kind {
        PickerResolutionKind::Requested => (
            tr_pair(cx, "fonts-drawn-by-the-subtitle-renderer", resolution),
            false,
        ),
        PickerResolutionKind::Substituted => (
            tr_pair(cx, "fonts-not-installed-under-this-name", resolution),
            true,
        ),
        PickerResolutionKind::Fallback => (
            tr_pair(cx, "fonts-not-installed-the-subtitle-renderer", resolution),
            true,
        ),
        PickerResolutionKind::Missing => (tr(cx, "fonts-no-font-answers-this-name"), true),
    };
    Some(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .when(warning, |el| {
                el.when_some(
                    icon_element("notice-warning", 14.0, c.warning, false, window, cx),
                    |el, i| el.child(i),
                )
            })
            .child(
                div()
                    .flex_1()
                    .text_color(rgba(if warning { c.warning } else { c.muted }))
                    .child(text),
            )
            .into_any_element(),
    )
}

/// A row of joined toggle segments; `on_pick` gets the chosen index.
pub(crate) fn segmented(
    id: &'static str,
    labels: &[(String, bool)],
    current: usize,
    segment_width: Option<f32>,
    on_pick: PickHandler,
    cx: &App,
) -> Div {
    let c = ControlColours::active(cx);
    let dir = program_direction(cx);
    let last = labels.len().saturating_sub(1);
    let hover = over(c.hover, Some(c.raised));
    let mut row = div()
        .flex()
        .flex_row_for(dir)
        .h(px(CONTROL_HEIGHT))
        .rounded(px(4.0))
        .border_1()
        .border_color(rgba(c.control))
        .overflow_hidden();
    for (index, (label, enabled)) in labels.iter().enumerate() {
        let on = index == current;
        let enabled = *enabled;
        let on_pick = on_pick.clone();
        row = row.child(
            div()
                .id((id, index))
                .flex()
                .items_center()
                .justify_center()
                .px(px(12.0))
                .when_some(segment_width, |el, w| el.w(px(w)))
                .when(index < last && !dir.is_rtl(), |el| {
                    el.border_r_1().border_color(rgba(c.control))
                })
                .when(index < last && dir.is_rtl(), |el| {
                    el.border_l_1().border_color(rgba(c.control))
                })
                .bg(rgba(if on { c.select } else { c.raised }))
                .text_color(rgba(if !enabled { c.disabled } else { c.text }))
                .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                .when(enabled && !on, |el| {
                    el.cursor_pointer()
                        .hover(move |s| s.bg(rgba(hover)))
                        .on_click(move |_, window, cx| on_pick(index, window, cx))
                })
                .child(div().min_w_0().truncate().child(label.clone())),
        );
    }
    row
}

const FONT_PREVIEW_STYLE: &[u8] = b"Style: FontPreview,Arial,80,&H00FFFFFF,&HFF0000FF,&H00301946,\
    &H7A301946,-1,0,0,0,100,100,1.13208,0,1,3.5,0,2,120,120,40,1";

/// The style qt-final draws font samples in: white with a dark border, bold, 80 px.
pub(crate) fn font_preview_style() -> StyleValues {
    decode_style(FONT_PREVIEW_STYLE, false)
}

/// `sample` as the subtitle renderer draws it, in a framed box.
pub(crate) fn font_sample_preview(
    id: &'static str,
    sample: StyleSample,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    div()
        .id(id)
        .relative()
        .h(px(height))
        .flex_shrink_0()
        .overflow_hidden()
        .border_1()
        .border_color(rgba(c.line))
        .bg(rgba(c.field))
        .child(style_preview((id, 0usize), sample, window, cx))
}

/// `text`, which may have ASS line breaks but no tags, in `family`.
pub(crate) fn font_sample(family: &str, text: &str, mut style: StyleValues) -> StyleSample {
    let mut text = escaped_sample_text(text);
    if family.contains(',') {
        text = format!("{{\\fn{family}}}{text}");
    } else {
        style.fontname = family.as_bytes().to_vec();
    }
    StyleSample {
        style,
        text,
        fit_margin: None,
    }
}

/// One line of ASS text that shows `plain` as it is, with its ASS line breaks as spaces.
fn escaped_sample_text(plain: &str) -> String {
    const WORD_JOINER: char = '\u{2060}';
    let mut out = String::with_capacity(plain.len());
    let mut chars = plain.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek().copied()) {
            ('\\', Some('N' | 'n')) => {
                chars.next();
                out.push(' ');
            }
            ('\\', Some('h')) => {
                chars.next();
                out.push('\u{a0}');
            }
            ('\\', Some('{' | '}')) => {}
            ('\\', _) => out.extend(['\\', WORD_JOINER]),
            ('{' | '}', _) => out.extend(['\\', c]),
            ('\n' | '\r', _) => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_shows_its_text_and_font_as_they_are() {
        let sample = |family: &str, text: &str| font_sample(family, text, font_preview_style());
        assert_eq!(
            sample("Arial", " a\\Nb\\hc\\{d} \\x\n").text,
            "a b\u{a0}c\\{d\\} \\\u{2060}x"
        );
        assert_eq!(sample("Noto Sans", "a").style.fontname, b"Noto Sans");
        assert_eq!(sample("One, Two", "a").text, "{\\fnOne, Two}a");
    }
}
