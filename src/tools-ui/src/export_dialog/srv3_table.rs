use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, SharedString, Styled as _,
    Subscription, Window, accesskit, canvas, div, point, prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_document::{LineId, SubtitleDocument};
use hikari_editor_core::TagColour;
use hikari_export::{
    SRV3_BEVEL, SRV3_GLOW, SRV3_HARD_SHADOW, SRV3_SOFT_SHADOW, is_srv3_built_in_style,
    srv3_default_options, srv3_style_options,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, ToolButton, drawn_button_with_focus, focus_as_tab,
    focus_outline, with_tooltip,
};
use hikari_shell::{
    ColourPickerOptions, ColourPopover, ColourPopoverEvent, I18nHandle, LayoutDirection,
    LocaleDirectionExt as _, TypeRole, UiFontStyled as _, colour_to_rgba, program_direction,
    record_bounds,
};
use hikari_subtitle::decode_styles;

use super::before_export::text as t;
use super::{ExportDialogView, Srv3ColourSlot, Srv3StyleRowState, Srv3StyleUse, format_hex_rgb};
use crate::qt_controls::{CONTROL_HEIGHT, POPUP_RADIUS, RADIUS, icon, role_px};
use crate::shift_parts::BoundsCell;

const SHADOW_WIDTH: f32 = 220.0;
const KARAOKE_WIDTH: f32 = 62.0;
const COLOURS_WIDTH: f32 = 102.0;
const SWATCH_WIDTH: f32 = 30.0;

const SHADOWS: [(u8, &str, &str); 4] = [
    (SRV3_GLOW, "export-glow", "export-glow-shadow-for"),
    (SRV3_SOFT_SHADOW, "export-soft", "export-soft-shadow-for"),
    (SRV3_HARD_SHADOW, "export-hard", "export-hard-shadow-for"),
    (SRV3_BEVEL, "export-bevel", "export-bevel-shadow-for"),
];

struct ColourColumn {
    slot: Srv3ColourSlot,
    icon: &'static str,
    tip: &'static str,
    name: &'static str,
}

const COLOURS: [ColourColumn; 3] = [
    ColourColumn {
        slot: Srv3ColourSlot::Text,
        icon: "colour-primary",
        tip: "export-current-word-text",
        name: "export-current-word-text-colour-for",
    },
    ColourColumn {
        slot: Srv3ColourSlot::Outline,
        icon: "colour-outline",
        tip: "export-current-word-outline",
        name: "export-current-word-outline-colour-for",
    },
    ColourColumn {
        slot: Srv3ColourSlot::Shadow,
        icon: "colour-shadow",
        tip: "export-current-word-shadow",
        name: "export-current-word-shadow-colour-for",
    },
];

const KARAOKE: usize = SHADOWS.len();
const FIRST_COLOUR: usize = KARAOKE + 1;
const RESET: usize = FIRST_COLOUR + COLOURS.len();

pub(super) struct Srv3RowFocus {
    controls: [FocusHandle; RESET + 1],
    swatches: [BoundsCell; COLOURS.len()],
}

impl Srv3RowFocus {
    pub(super) fn new(row: &Srv3StyleRowState, cx: &mut App) -> Self {
        let tab_stop = if row.has_shadow { 0 } else { KARAOKE };
        Self {
            controls: std::array::from_fn(|i| cx.focus_handle().tab_stop(i == tab_stop)),
            swatches: std::array::from_fn(|_| BoundsCell::default()),
        }
    }
}

#[derive(Clone, Copy)]
struct PickedSwatch {
    index: usize,
    column: usize,
    before: Option<u32>,
}

#[derive(Default)]
pub(super) struct Srv3Colours {
    picker: Option<(Entity<ColourPopover>, Subscription)>,
    picked: Option<PickedSwatch>,
}

impl Srv3Colours {
    pub(super) fn picking(&self, cx: &App) -> bool {
        (self.picker.as_ref()).is_some_and(|(picker, _)| picker.read(cx).is_open())
    }
}

fn rgb_of(colour: TagColour) -> u32 {
    u32::from_be_bytes([0, colour.r, colour.g, colour.b])
}

fn control_enabled(row: &Srv3StyleRowState, control: usize) -> bool {
    match control {
        KARAOKE => true,
        RESET => row.is_custom(),
        i if i < KARAOKE => row.has_shadow,
        _ => row.options.karaoke,
    }
}

pub(super) fn rows_of(
    doc: &SubtitleDocument,
    selected: &BTreeSet<LineId>,
    shown: Option<&BTreeSet<LineId>>,
) -> Vec<Srv3StyleRowState> {
    let mut in_all = BTreeSet::new();
    let mut in_selected = BTreeSet::new();
    let mut in_shown = BTreeSet::new();
    for line in doc.lines().filter(|l| !l.comment && !l.unparsed) {
        in_all.insert(line.style.clone());
        if selected.contains(&line.id) {
            in_selected.insert(line.style.clone());
        }
        if shown.is_none_or(|lines| lines.contains(&line.id)) {
            in_shown.insert(line.style.clone());
        }
    }
    let saved = srv3_style_options(doc);
    let mut names = BTreeSet::new();
    decode_styles(doc)
        .into_iter()
        .filter(|style| names.insert(style.name.clone()))
        .map(|style| {
            let defaults = srv3_default_options(&style.name);
            Srv3StyleRowState {
                style_name: String::from_utf8_lossy(&style.name).into_owned(),
                used: Srv3StyleUse {
                    all: in_all.contains(style.name.as_slice()),
                    selected: in_selected.contains(style.name.as_slice()),
                    shown: in_shown.contains(style.name.as_slice()),
                },
                built_in: is_srv3_built_in_style(&style.name),
                has_shadow: std::str::from_utf8(&style.shadow)
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .is_some_and(|v| v > 0.0),
                options: saved
                    .iter()
                    .find(|o| o.style == style.name)
                    .unwrap_or(&defaults)
                    .clone(),
                defaults,
            }
        })
        .collect()
}

fn t_for(key: &str, value: impl Into<FluentValue<'static>>, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", value.into());
    crate::with_app_i18n(cx, |i| i.format(key, &args)).into()
}

impl ExportDialogView {
    pub(super) fn follow_styles(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.target_session(cx) else {
            return;
        };
        let mut rows = {
            let session = session.read(cx);
            let selected = &session.selection().selected;
            rows_of(session.document(), selected, self.shown_lines.as_ref())
        };
        for row in &mut rows {
            let mut before = self.srv3_rows.iter();
            let before = before.find(|before| before.style_name == row.style_name);
            if let Some(before) = before {
                row.options.clone_from(&before.options);
            }
        }
        let is_same_list = rows.len() == self.srv3_rows.len()
            && rows.iter().zip(&self.srv3_rows).all(|(now, before)| {
                now.style_name == before.style_name && now.has_shadow == before.has_shadow
            });
        if !is_same_list {
            self.srv3_colours = Srv3Colours::default();
            self.srv3_focus = rows.iter().map(|row| Srv3RowFocus::new(row, cx)).collect();
        }
        self.srv3_rows = rows;
        self.styles_changed = false;
    }

    pub(super) fn srv3_table(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let c = ControlColours::active(cx);
        let rows: Vec<_> = (0..self.srv3_rows.len())
            .filter(|index| self.srv3_row_visible(*index))
            .map(|index| self.srv3_row(index, window, cx))
            .collect();
        div()
            .id("exportSrv3Styles")
            .debug_selector(|| "exportSrv3Styles".into())
            .role(accesskit::Role::Table)
            .aria_label(t("export-srv3-style-options", cx))
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(POPUP_RADIUS))
            .border_1()
            .border_color(colour_to_rgba(c.line))
            .child(srv3_header(&c, cx))
            .children(rows)
            .children(
                (self.srv3_colours.picker.as_ref())
                    .map(|(picker, _)| div().absolute().child(picker.clone())),
            )
            .child(
                div()
                    .relative()
                    .p(px(8.0))
                    .ps_for(dir, px(12.0))
                    .text_size(role_px(TypeRole::SMALL, cx))
                    .text_color(colour_to_rgba(c.muted))
                    .child(rule(&c).top(px(-1.0)))
                    .child(t("export-shadow-is-how-youtube-draws", cx)),
            )
            .into_any_element()
    }

    pub(super) fn srv3_show_all_box(&self, cx: &mut Context<Self>) -> CheckBox {
        let weak = cx.entity().downgrade();
        let label = t_for("export-show-all-styles", self.srv3_rows.len() as i64, cx);
        CheckBox::new("exportSrv3All", label)
            .checked(self.srv3_show_all)
            .disabled(self.reported)
            .on_toggle(move |on, _, cx| {
                let _ = weak.update(cx, |this, cx| this.set_srv3_show_all(on, cx));
            })
    }

    fn srv3_row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let c = ControlColours::active(cx);
        let row = &self.srv3_rows[index];
        let focus = &self.srv3_focus[index].controls;
        let has_focus = focus.iter().any(|f| f.is_focused(window));
        let name = SharedString::from(row.style_name.clone());

        let shadows = SHADOWS
            .iter()
            .zip(focus)
            .enumerate()
            .map(|(i, ((bit, text, aria), focus))| {
                let bit = *bit;
                let mut button = Button::new(("exportSrv3Shadow", index * 8 + i), t(text, cx))
                    .aria_label(t_for(aria, row.style_name.clone(), cx))
                    .min_width(52.0)
                    .checked(row.options.shadows & bit != 0)
                    .disabled(self.reported || !row.has_shadow)
                    .track_focus(focus)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_srv3_shadow(index, bit, cx)),
                    );
                if !row.has_shadow {
                    button = button.tooltip(t_for(
                        "export-has-no-shadow-its-shadow",
                        row.style_name.clone(),
                        cx,
                    ));
                }
                div().w(px(52.0)).flex().flex_col().child(button)
            })
            .collect::<Vec<_>>();

        let weak = cx.entity().downgrade();
        let karaoke = CheckBox::new(("exportSrv3Karaoke", index), "")
            .aria_label(t_for("export-karaoke-for", row.style_name.clone(), cx))
            .checked(row.options.karaoke)
            .disabled(self.reported)
            .track_focus(&focus[KARAOKE])
            .on_toggle(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| this.toggle_srv3_karaoke(index, cx));
            });

        let reset = row.is_custom().then(|| {
            ToolButton::new(
                ("exportSrv3Reset", index),
                "restore-default",
                t_for("export-reset", row.style_name.clone(), cx),
            )
            .disabled(self.reported)
            .track_focus(&focus[RESET])
            .on_click(cx.listener(move |this, _, _, cx| this.reset_srv3_row(index, cx)))
        });

        let swatches: Vec<_> = (0..COLOURS.len())
            .map(|column| self.srv3_swatch(index, column, window, cx))
            .collect();

        let style = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_none()
                    .size(px(6.0))
                    .rounded(px(3.0))
                    .when(row.is_custom(), |d| d.bg(colour_to_rgba(c.accent))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .map(|names| match dir {
                        LayoutDirection::Ltr => names.items_start(),
                        LayoutDirection::Rtl => names.items_end(),
                    })
                    .child(one_line().child(name))
                    .when(row.built_in, |d| {
                        d.child(
                            one_line()
                                .px(px(6.0))
                                .rounded_full()
                                .border_1()
                                .border_color(colour_to_rgba(c.line))
                                .type_role(TypeRole::CAPTION, cx)
                                .text_color(colour_to_rgba(c.muted))
                                .child("YTSubConverter"),
                        )
                    }),
            );

        div()
            .id(("exportSrv3Row", index))
            .role(accesskit::Role::Row)
            .relative()
            .min_h(px(CONTROL_HEIGHT + 8.0))
            .ps_for(dir, px(12.0))
            .pe_for(dir, px(4.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(12.0))
            .when(has_focus, |d| d.bg(colour_to_rgba(c.select)))
            .child(rule(&c).top_0())
            .child(style)
            .child(
                div()
                    .w(px(SHADOW_WIDTH))
                    .flex_none()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(3.0))
                    .text_size(role_px(TypeRole::SMALL, cx))
                    .children(shadows),
            )
            .child(div().w(px(KARAOKE_WIDTH)).flex_none().child(karaoke))
            .child(
                div()
                    .w(px(COLOURS_WIDTH))
                    .flex_none()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(6.0))
                    .children(swatches),
            )
            .child(div().size(px(CONTROL_HEIGHT)).flex_none().children(reset))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" => -1,
                    "right" => 1,
                    _ => return,
                };
                this.step_srv3_focus(index, delta, window, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn srv3_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ColourPopover>> {
        if let Some((picker, _)) = &self.srv3_colours.picker {
            return Some(picker.clone());
        }
        let i18n = cx.try_global::<I18nHandle>()?.0.clone();
        let settings = self.settings.clone();
        let picker = cx.new(|cx| ColourPopover::installed(i18n, settings, WindowId(0), cx));
        let events = cx.subscribe_in(&picker, window, Self::on_srv3_colour);
        self.srv3_colours.picker = Some((picker.clone(), events));
        Some(picker)
    }

    fn pick_srv3_colour(
        &mut self,
        index: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.srv3_picker(window, cx) else {
            return;
        };
        if let Some(colour) = picker.update(cx, |picker, cx| picker.accept_for_reopen(cx)) {
            self.set_picked_colour(Some(rgb_of(colour)), cx);
        }
        let row = &self.srv3_rows[index];
        let ColourColumn { slot, tip, .. } = COLOURS[column];
        let before = row.colour(slot);
        let options = ColourPickerOptions {
            title: format!("{} · {}", t(tip, cx), row.style_name).into(),
            has_alpha: false,
            can_clear: true,
            anchor: self.srv3_focus[index].swatches[column].get(),
            ..ColourPickerOptions::default()
        };
        self.srv3_colours.picked = Some(PickedSwatch {
            index,
            column,
            before,
        });
        let [_, r, g, b] = before.unwrap_or(0xFF_FF_FF).to_be_bytes();
        picker.update(cx, |picker, cx| {
            picker.open_with(TagColour::rgb(r, g, b), options, cx);
        });
        cx.notify();
    }

    fn set_picked_colour(&mut self, colour: Option<u32>, cx: &mut Context<Self>) {
        if let Some(PickedSwatch { index, column, .. }) = self.srv3_colours.picked
            && let Some(row) = self.srv3_rows.get_mut(index)
        {
            row.set_colour(COLOURS[column].slot, colour);
            cx.notify();
        }
    }

    fn on_srv3_colour(
        &mut self,
        picker: &Entity<ColourPopover>,
        event: &ColourPopoverEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(PickedSwatch {
            index,
            column,
            before,
        }) = self.srv3_colours.picked
        else {
            return;
        };
        match event {
            ColourPopoverEvent::Preview(colour) => {
                self.set_picked_colour(Some(rgb_of(*colour)), cx);
            }
            ColourPopoverEvent::Clear => self.set_picked_colour(None, cx),
            ColourPopoverEvent::Cancel => self.set_picked_colour(before, cx),
            ColourPopoverEvent::Accept(_) | ColourPopoverEvent::StartScreenSample => {}
        }
        if !picker.read(cx).is_open()
            && let Some(row) = self.srv3_focus.get(index)
        {
            window.focus(&row.controls[FIRST_COLOUR + column], cx);
        }
    }

    fn srv3_swatch(
        &self,
        index: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let row = &self.srv3_rows[index];
        let ColourColumn {
            slot, tip, name, ..
        } = COLOURS[column];
        let colour = row.colour(slot);
        let enabled = !self.reported && row.options.karaoke;
        let focus = &self.srv3_focus[index].controls[FIRST_COLOUR + column];
        let (shown, tip) = match colour {
            Some(_) => {
                let hex = format_hex_rgb(colour);
                let tip = format!("{} {hex}", t(tip, cx));
                (hex, tip)
            }
            None => {
                let none = t("export-no-colour", cx).to_string();
                let tip = format!("{}: {none}", t(tip, cx));
                (none, tip)
            }
        };
        let danger = colour_to_rgba(c.danger);
        let id = ("exportSrv3Colour", index * COLOURS.len() + column);
        let name = format!("{}, {shown}", t_for(name, row.style_name.clone(), cx));
        let (button, outlined) = if enabled {
            let pick = cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick_srv3_colour(index, column, window, cx);
            });
            drawn_button_with_focus(id, focus, name, pick, window, cx)
        } else {
            (div().id(id).a11y_button(name), false)
        };
        let swatch = button
            .w(px(SWATCH_WIDTH))
            .h(px(CONTROL_HEIGHT))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(colour_to_rgba(if enabled { c.control } else { c.disabled }))
            .bg(colour.map_or_else(|| colour_to_rgba(c.field), gpui::rgb))
            .relative()
            .child(record_bounds(&self.srv3_focus[index].swatches[column]))
            .when(outlined, |d| d.child(focus_outline(RADIUS, 1.0, &c)))
            .when(colour.is_none(), |d| {
                d.child(
                    div().absolute().inset_0().overflow_hidden().child(
                        canvas(
                            |_, _, _| {},
                            move |area, _, window, _| {
                                let half = area.size.width * 0.6;
                                let (sin, cos) = 35f32.to_radians().sin_cos();
                                let centre = area.center();
                                let mut path = PathBuilder::stroke(px(1.0));
                                path.move_to(point(centre.x - half * cos, centre.y + half * sin));
                                path.line_to(point(centre.x + half * cos, centre.y - half * sin));
                                if let Ok(path) = path.build() {
                                    window.paint_path(path, danger);
                                }
                            },
                        )
                        .size_full(),
                    ),
                )
            });
        with_tooltip(swatch, Some(tip.into())).into_any_element()
    }

    fn step_srv3_focus(
        &self,
        index: usize,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(row), Some(focus)) = (self.srv3_rows.get(index), self.srv3_focus.get(index))
        else {
            return;
        };
        let usable: Vec<_> = focus
            .controls
            .iter()
            .enumerate()
            .filter(|(control, _)| control_enabled(row, *control))
            .map(|(_, focus)| focus)
            .collect();
        let next = usable
            .iter()
            .position(|focus| focus.is_focused(window))
            .and_then(|at| at.checked_add_signed(delta))
            .and_then(|at| usable.get(at));
        if let Some(next) = next {
            focus_as_tab(next, window, cx);
            cx.notify();
        }
    }
}

fn rule(c: &ControlColours) -> gpui::Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .h(px(1.0))
        .bg(colour_to_rgba(c.line))
}

fn one_line() -> gpui::Div {
    div()
        .max_w_full()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
}

fn srv3_header(c: &ControlColours, cx: &App) -> gpui::Div {
    let dir = program_direction(cx);
    div()
        .h(px(CONTROL_HEIGHT))
        .ps_for(dir, px(12.0))
        .pe_for(dir, px(4.0))
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(12.0))
        .text_size(role_px(TypeRole::CAPTION, cx))
        .font_weight(FontWeight::MEDIUM)
        .text_color(colour_to_rgba(c.muted))
        .child(div().flex_1().child(t("export-style", cx)))
        .child(
            div()
                .w(px(SHADOW_WIDTH))
                .flex_none()
                .child(t("export-shadow", cx)),
        )
        .child(
            div()
                .w(px(KARAOKE_WIDTH))
                .flex_none()
                .child(t("export-karaoke", cx)),
        )
        .child(
            div()
                .w(px(COLOURS_WIDTH))
                .flex_none()
                .flex()
                .flex_row_for(dir)
                .gap(px(6.0))
                .children(COLOURS.iter().enumerate().map(|(i, column)| {
                    let cell = div()
                        .id(("exportSrv3Header", i))
                        .w(px(SWATCH_WIDTH))
                        .h(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(column.icon, 14.0, c.text));
                    with_tooltip(cell, Some(t(column.tip, cx)))
                })),
        )
        .child(div().w(px(CONTROL_HEIGHT)).flex_none())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;

    use super::rows_of;
    use crate::export_dialog::Srv3StyleUse;

    const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\n\n\
        [V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Main,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
        Style: Main,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\
        Style: Flat,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\
        Style: Note,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Main,,0,0,0,,One\n\
        Dialogue: 0,0:00:03.00,0:00:04.00,Flat,,0,0,0,,Two\n\
        Comment: 0,0:00:05.00,0:00:06.00,Note,,0,0,0,,Three\n";

    #[test]
    fn one_row_per_style_name_with_its_use_in_each_lines_choice() {
        let doc = SubtitleDocument::new(load_ass(SCRIPT.as_bytes()).document);
        let ids: Vec<_> = doc.lines().map(|line| line.id).collect();
        let (selected, shown) = (BTreeSet::from([ids[1]]), BTreeSet::from([ids[0]]));
        let rows: Vec<_> = rows_of(&doc, &selected, Some(&shown))
            .into_iter()
            .map(|r| (r.style_name, r.has_shadow, r.used))
            .collect();
        let used = |all, selected, shown| Srv3StyleUse {
            all,
            selected,
            shown,
        };
        assert_eq!(
            rows,
            [
                ("Main".to_owned(), true, used(true, false, true)),
                ("Flat".to_owned(), false, used(true, true, false)),
                ("Note".to_owned(), true, used(false, false, false)),
            ]
        );
    }
}
