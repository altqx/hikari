use std::cell::Cell;
use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::{
    App, Bounds, Context, Entity, EventEmitter, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, ScrollDelta, ScrollEvent, ScrollHandle, SharedString, Window, canvas, div,
    point, prelude::*, px,
};
use hikari_editor_core::{
    TAG_ENTRIES, TAG_LIST_MAX_VISIBLE, TagListController, TagListOptions, TagListRow,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{ScrollBar, ToolButton};
use hikari_shell::{I18nEntity, active_theme, colour_to_rgba};

const ROW_PADDING: f32 = 6.0;
const TEXT_INSET: f32 = 3.0;
const MINIMUM_GUTTER: f32 = 20.0;
const TAG_EXTRA_WIDTH: f32 = 18.0;
const DETAIL_GAP: f32 = 24.0;
const MAXIMUM_WIDTH: f32 = 800.0;
const REOPENED_MINIMUM_WIDTH: f32 = 100.0;
const OPTIONS_ICON: f32 = 14.0;
const LINES_PER_NOTCH: f32 = 3.0;

pub(crate) fn wheel_notches(delta: ScrollDelta, rest: &mut f32) -> i32 {
    *rest += match delta {
        ScrollDelta::Lines(lines) => lines.y / LINES_PER_NOTCH * 120.0,
        ScrollDelta::Pixels(pixels) => f32::from(pixels.y) * 3.0,
    };
    let notches = (*rest / 120.0).trunc();
    *rest -= notches * 120.0;
    notches as i32
}

/// Pointer events of [`TagListPopup`]; rows are counted from the first visible one.
#[derive(Debug, Clone, PartialEq)]
pub enum TagListPopupEvent {
    Point(usize),
    Take(usize),
    Wheel(isize),
    ScrollTo(isize),
    OptionsBelow(Bounds<Pixels>),
    OptionsAt { row: usize, position: Point<Pixels> },
}

pub fn tag_description(i18n: &I18nEntity, tag: &str) -> String {
    match tag {
        "1a" => i18n
            .get("tag-list-transparency-of-primary-colour")
            .into_owned(),
        "2a" => i18n
            .get("tag-list-transparency-of-secondary-colour")
            .into_owned(),
        "3a" => i18n
            .get("tag-list-transparency-of-border-colour")
            .into_owned(),
        "4a" => i18n
            .get("tag-list-transparency-of-shadow-colour")
            .into_owned(),
        "1c" => i18n.get("tag-list-primary-colour").into_owned(),
        "2c" => i18n.get("tag-list-secondary-colour").into_owned(),
        "3c" => i18n.get("tag-list-border-colour").into_owned(),
        "4c" => i18n.get("tag-list-shadow-colour").into_owned(),
        "1img" => i18n.get("tag-list-png-mask-of-primary-colour").into_owned(),
        "2img" => i18n
            .get("tag-list-png-mask-of-secondary-colour")
            .into_owned(),
        "3img" => i18n.get("tag-list-png-mask-of-border-colour").into_owned(),
        "4img" => i18n.get("tag-list-png-mask-of-shadow-colour").into_owned(),
        "1va" => i18n
            .get("tag-list-transparency-gradient-of-primary-colour")
            .into_owned(),
        "2va" => i18n
            .get("tag-list-transparency-gradient-of-secondary-colou")
            .into_owned(),
        "3va" => i18n
            .get("tag-list-transparency-gradient-of-border-colour")
            .into_owned(),
        "4va" => i18n
            .get("tag-list-transparency-gradient-of-shadow-colour")
            .into_owned(),
        "1vc" => i18n.get("tag-list-gradient-of-primary-colour").into_owned(),
        "2vc" => i18n
            .get("tag-list-gradient-of-secondary-colour")
            .into_owned(),
        "3vc" => i18n.get("tag-list-gradient-of-border-colour").into_owned(),
        "4vc" => i18n.get("tag-list-gradient-of-shadow-colour").into_owned(),
        "a" => i18n.get("tag-list-text-alignment-ssa").into_owned(),
        "alpha" => i18n.get("tag-list-transparency").into_owned(),
        "an" => i18n.get("tag-list-text-position").into_owned(),
        "b" => i18n.get("tag-list-bold-text").into_owned(),
        "be" => i18n.get("tag-list-edge-blur").into_owned(),
        "blur" => i18n.get("tag-list-blur-of-border-shadow-or").into_owned(),
        "bord" => i18n.get("tag-list-thickness-of-border").into_owned(),
        "clip" => i18n.get("tag-list-vector-clip-rectangle-clip").into_owned(),
        "distort" => i18n.get("tag-list-font-distortion").into_owned(),
        "fad" => i18n
            .get("tag-list-fading-in-fading-out-of-14c49c1d")
            .into_owned(),
        "fade" => i18n
            .get("tag-list-fading-in-fading-out-of-5136f3b9")
            .into_owned(),
        "fax" => i18n.get("tag-list-skew-on-x-axis").into_owned(),
        "fay" => i18n.get("tag-list-skew-on-y-axis").into_owned(),
        "fe" => i18n.get("tag-list-text-encoding").into_owned(),
        "fn" => i18n.get("tag-list-font-name").into_owned(),
        "fr" | "frz" => i18n.get("tag-list-rotation-on-z-axis").into_owned(),
        "frs" => i18n.get("tag-list-text-rounding").into_owned(),
        "frx" => i18n.get("tag-list-rotation-on-x-axis").into_owned(),
        "fry" => i18n.get("tag-list-rotation-on-y-axis").into_owned(),
        "fs" => i18n.get("tag-list-font-size").into_owned(),
        "fsc" => i18n.get("tag-list-scale-on-x-and-y").into_owned(),
        "fscx" => i18n.get("tag-list-scale-on-x-axis").into_owned(),
        "fscy" => i18n.get("tag-list-scale-on-y-axis").into_owned(),
        "fsp" => i18n.get("tag-list-font-spacing").into_owned(),
        "fsvp" => i18n.get("tag-list-vertical-font-spacing").into_owned(),
        "i" => i18n.get("tag-list-italic-text").into_owned(),
        "iclip" => i18n
            .get("tag-list-reverse-vector-clip-or-rectangle")
            .into_owned(),
        "jitter" => i18n.get("tag-list-text-jitter").into_owned(),
        "k" => i18n.get("tag-list-karaoke-timing").into_owned(),
        "kf" => i18n
            .get("tag-list-karaoke-timing-smooth-transition")
            .into_owned(),
        "ko" => i18n.get("tag-list-karaoke-timing-border").into_owned(),
        "kt" => i18n
            .get("tag-list-karaoke-timing-not-supported")
            .into_owned(),
        "move" => i18n.get("tag-list-text-movement").into_owned(),
        "mover" => i18n
            .get("tag-list-text-movement-along-a-circle")
            .into_owned(),
        "moves3" => i18n
            .get("tag-list-text-movement-along-a-curve-e2c1e667")
            .into_owned(),
        "moves4" => i18n
            .get("tag-list-text-movement-along-a-curve-ad5a09d3")
            .into_owned(),
        "movevc" => i18n.get("tag-list-vector-drawing-movement").into_owned(),
        "org" => i18n.get("tag-list-anchor-for-rotation").into_owned(),
        "p" => i18n.get("tag-list-drawing-and-its-scale").into_owned(),
        "pbo" => i18n.get("tag-list-offset-of-y-vector-points").into_owned(),
        "pos" => i18n.get("tag-list-text-position").into_owned(),
        "q" => i18n.get("tag-list-text-wrap-method").into_owned(),
        "r" => i18n.get("tag-list-reset-tags").into_owned(),
        "rnd" => i18n.get("tag-list-font-point-randomness").into_owned(),
        "rnds" => i18n.get("tag-list-font-point-randomness-seed").into_owned(),
        "rndx" => i18n.get("tag-list-font-point-randomness-on-x").into_owned(),
        "rndy" => i18n.get("tag-list-font-point-randomness-on-y").into_owned(),
        "rndz" => i18n.get("tag-list-font-point-randomness-on-z").into_owned(),
        "s" => i18n.get("tag-list-text-strikethrough").into_owned(),
        "shad" => i18n.get("tag-list-text-shadow").into_owned(),
        "t" => i18n.get("tag-list-text-animation").into_owned(),
        "u" => i18n.get("tag-list-text-underline").into_owned(),
        "xbord" => i18n.get("tag-list-border-on-x-axis").into_owned(),
        "ybord" => i18n.get("tag-list-border-on-y-axis").into_owned(),
        "xshad" => i18n.get("tag-list-shadow-on-x-axis").into_owned(),
        "yshad" => i18n.get("tag-list-shadow-on-y-axis").into_owned(),
        "z" => i18n.get("tag-list-z-coordinate-for-tags-frx").into_owned(),
        _ => String::new(),
    }
}

/// What a screen reader says for the selected row, such as `\be, Edge blur, 2 of 20`.
pub fn selected_announcement(list: &TagListController, i18n: &I18nEntity) -> String {
    let rows = list.rows();
    let Some(selected) = usize::try_from(list.selection()).ok() else {
        return String::new();
    };
    let (name, detail) = match rows.get(selected) {
        Some(TagListRow::CoreTag { tag, .. }) => (format!("\\{tag}"), tag_description(i18n, tag)),
        Some(TagListRow::Provider { label, .. }) => (
            label.clone(),
            list.provider_details()
                .get(selected - list.tag_rows())
                .cloned()
                .unwrap_or_default(),
        ),
        None => return String::new(),
    };
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    args.set("arg2", detail);
    args.set("arg3", (selected + 1) as i64);
    args.set("arg4", rows.len() as i64);
    i18n.format("tag-list-of", &args)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TagListView {
    /// Each row's text and, for a plugin's row, its detail.
    pub rows: Vec<(SharedString, Option<SharedString>)>,
    pub selected: Option<usize>,
    pub scroll: usize,
    pub show_description: bool,
    // MUST KILL: qt-final widens the list to 100 px only from its second pop-up on
    pub reopened: bool,
}

fn tag_text(i18n: &I18nEntity, tag: &str, show_description: bool) -> String {
    if show_description {
        format!("{tag} - {}", tag_description(i18n, tag))
    } else {
        tag.to_owned()
    }
}

impl TagListView {
    pub fn new(list: &TagListController, i18n: &I18nEntity) -> Self {
        let show_description = list.options().contains(TagListOptions::SHOW_DESCRIPTION);
        let mut details = list.provider_details().into_iter();
        Self {
            rows: list
                .rows()
                .into_iter()
                .map(|row| match row {
                    TagListRow::CoreTag { tag, .. } => {
                        (tag_text(i18n, tag, show_description).into(), None)
                    }
                    TagListRow::Provider { label, .. } => {
                        (label.into(), details.next().map(SharedString::from))
                    }
                })
                .collect(),
            selected: usize::try_from(list.selection()).ok(),
            scroll: list.scroll_position().max(0) as usize,
            show_description,
            reopened: list
                .completion()
                .list()
                .is_some_and(|list| list.popup_calls() > 1),
        }
    }
}

struct TagColumn {
    font_size: Pixels,
    show_description: bool,
    width: f32,
}

pub struct TagListPopup {
    i18n: Entity<I18nEntity>,
    view: TagListView,
    scroll: ScrollHandle,
    placed_at: Option<Pixels>,
    button_bounds: Rc<Cell<Bounds<Pixels>>>,
    tag_column: Option<TagColumn>,
    wheel_rest: f32,
}

impl EventEmitter<TagListPopupEvent> for TagListPopup {}

impl TagListPopup {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            view: TagListView::default(),
            scroll: ScrollHandle::new(),
            placed_at: None,
            button_bounds: Rc::default(),
            tag_column: None,
            wheel_rest: 0.0,
        }
    }

    pub fn show(&mut self, view: TagListView, cx: &mut Context<Self>) {
        self.view = view;
        cx.notify();
    }

    pub fn options_button(&self) -> Bounds<Pixels> {
        self.button_bounds.get()
    }

    fn width(&mut self, window: &mut Window, cx: &App) -> f32 {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let show_description = self.view.show_description;
        let measure = |text: SharedString| {
            let run = style.to_run(text.len());
            let line = window
                .text_system()
                .shape_line(text, font_size, &[run], None);
            f32::from(line.width())
        };
        let tag_width = match &self.tag_column {
            Some(column)
                if column.font_size == font_size && column.show_description == show_description =>
            {
                column.width
            }
            _ => {
                let i18n = self.i18n.read(cx);
                TAG_ENTRIES
                    .iter()
                    .map(|entry| measure(tag_text(i18n, entry.tag, show_description).into()))
                    .fold(0.0, f32::max)
            }
        };
        let detail_width = self
            .view
            .rows
            .iter()
            .filter_map(|(text, detail)| {
                Some(measure(text.clone()) + DETAIL_GAP + measure(detail.clone()?))
            })
            .fold(0.0, f32::max);
        self.tag_column = Some(TagColumn {
            font_size,
            show_description,
            width: tag_width,
        });
        let width = (tag_width + TAG_EXTRA_WIDTH)
            .max(detail_width)
            .min(MAXIMUM_WIDTH);
        if self.view.reopened {
            width.max(REOPENED_MINIMUM_WIDTH)
        } else {
            width
        }
    }
}

impl Render for TagListPopup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let row_height = f32::from(window.line_height()) + ROW_PADDING;
        let gutter = row_height.max(MINIMUM_GUTTER);
        let width = self.width(window, cx).ceil() + gutter;
        let visible = self.view.rows.len().min(TAG_LIST_MAX_VISIBLE);
        let height = (row_height * visible as f32).max(gutter);

        let bar_moved_to = self.scroll.offset().y;
        if self.placed_at.is_some_and(|placed| placed != bar_moved_to) {
            let row = (-f32::from(bar_moved_to) / row_height).round() as isize;
            cx.emit(TagListPopupEvent::ScrollTo(row));
        }
        let place = px(-(self.view.scroll as f32) * row_height);
        self.scroll.set_offset(point(px(0.0), place));
        self.placed_at = Some(place);

        let i18n = self.i18n.read(cx);
        let list_name = SharedString::from(i18n.get("tag-list-tag-list").into_owned());
        let more = SharedString::from(i18n.get("workspace-more-options").into_owned());

        let row_at = {
            let scroll = self.scroll.clone();
            move |position: Point<Pixels>| {
                let y = f32::from(position.y - scroll.bounds().top());
                (y / row_height).max(0.0) as usize
            }
        };
        let (row_moved, row_taken, row_menu) = (row_at.clone(), row_at.clone(), row_at);
        let rows = self
            .view
            .rows
            .iter()
            .enumerate()
            .map(|(index, (text, detail))| {
                let selected = self.view.selected == Some(index);
                let name = match detail {
                    Some(detail) => SharedString::from(format!("{text}, {detail}")),
                    None => text.clone(),
                };
                div()
                    .id(("lineTextTagListRow", index))
                    .role(Role::ListBoxOption)
                    .aria_label(name)
                    .aria_selected(selected)
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(row_height))
                    .px(px(TEXT_INSET))
                    .whitespace_nowrap()
                    .when(selected, |row| {
                        row.child(
                            div()
                                .absolute()
                                .inset(px(1.0))
                                .bg(colour_to_rgba(roles.select()))
                                .border_1()
                                .border_color(colour_to_rgba(roles.accent())),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .truncate()
                            .child(text.clone()),
                    )
                    .children(detail.clone().map(|detail| {
                        div()
                            .relative()
                            .flex_none()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(detail)
                    }))
            })
            .collect::<Vec<_>>();
        let list = div()
            .id("lineTextTagListRows")
            .role(Role::ListBox)
            .aria_label(list_name)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .track_scroll(&self.scroll)
            .children(rows)
            .on_mouse_move(cx.listener(move |_, event: &MouseMoveEvent, _, cx| {
                cx.emit(TagListPopupEvent::Point(row_moved(event.position)));
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |_, event: &MouseUpEvent, _, cx| {
                    cx.emit(TagListPopupEvent::Take(row_taken(event.position)));
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseUpEvent, _, cx| {
                    cx.emit(TagListPopupEvent::OptionsAt {
                        row: row_menu(event.position),
                        position: event.position,
                    });
                }),
            )
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                this.wheel_rest += match event.delta {
                    ScrollDelta::Lines(delta) => delta.y / LINES_PER_NOTCH,
                    ScrollDelta::Pixels(delta) => f32::from(delta.y) / (3.0 * row_height),
                };
                let notches = this.wheel_rest.trunc();
                this.wheel_rest -= notches;
                if notches != 0.0 {
                    cx.emit(TagListPopupEvent::Wheel(notches as isize));
                }
                cx.stop_propagation();
            }));

        let popup = cx.entity().downgrade();
        let button_bounds = self.button_bounds.clone();
        let options = div()
            .relative()
            .flex_none()
            .size(px(gutter))
            .flex()
            .items_center()
            .justify_center()
            .child(
                canvas(
                    {
                        let button_bounds = button_bounds.clone();
                        move |bounds, _, _| button_bounds.set(bounds)
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                ToolButton::new("lineTextTagListOptionsButton", "panel-menu", more)
                    .icon_size(OPTIONS_ICON)
                    .no_focus()
                    .on_click(move |_, _, cx| {
                        let bounds = button_bounds.get();
                        let _ = popup.update(cx, |_, cx| {
                            cx.emit(TagListPopupEvent::OptionsBelow(bounds));
                        });
                    }),
            );
        div()
            .id("lineTextTagList")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .flex()
            .w(px(width))
            .h(px(height + 2.0))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(list)
            .child(
                div()
                    .flex_none()
                    .w(px(gutter))
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(options)
                    .when(self.view.rows.len() > TAG_LIST_MAX_VISIBLE, |column| {
                        column.child(div().flex_1().min_h_0().child(ScrollBar::vertical(
                            "lineTextTagListScrollBar",
                            &self.scroll,
                        )))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_wheel_notch_is_one_step() {
        let mut rest = 0.0;
        let mut turn = |lines: f32| wheel_notches(ScrollDelta::Lines(point(0.0, lines)), &mut rest);
        assert_eq!([turn(3.0), turn(-3.0), turn(6.0)], [1, -1, 2]);
        assert_eq!([turn(1.5), turn(1.5)], [0, 1]);
    }
}
