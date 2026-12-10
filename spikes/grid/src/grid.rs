use crate::cache::{ShapeCache, ShapeKey};
use crate::model::{COLUMN_COUNT, ColumnId, GridModel, NavMove, SCROLLBAR_ROOM};
use crate::tags::{GridTagsMode, format_ass_text};
use gpui::{
    App, Bounds, ContentMask, Context, CursorStyle, Element, ElementId, Entity, FocusHandle,
    Focusable, Font, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollEvent, ShapedLine, SharedString,
    Style, TextAlign, TextRun, Window, div, fill, font, outline, point, prelude::*, px, relative,
    rgb, rgba, size,
};
use hikari_subtitle::LineId;
use std::sync::Arc;

const CELL_PAD_X: f32 = 4.0;
const SHAPE_CACHE_CAPACITY: usize = 1024;
const FONT_SIZE_PX: f32 = 13.0;

struct Palette {
    panel: Hsla,
    alternate: Hsla,
    raised: Hsla,
    line: Hsla,
    text: Hsla,
    muted: Hsla,
    comment_bg: Hsla,
    comment_ink: Hsla,
    select_bg: Hsla,
    comment_select_bg: Hsla,
    accent: Hsla,
    focus: Hsla,
    tag_ink: Hsla,
    scrollbar_track: Hsla,
    scrollbar_thumb: Hsla,
}

fn dark_palette() -> Palette {
    Palette {
        panel: rgb(0x181a1f).into(),
        alternate: rgb(0x1d2026).into(),
        raised: rgb(0x22262e).into(),
        line: rgb(0x323846).into(),
        text: rgb(0xe6eaf0).into(),
        muted: rgb(0x9aa4b4).into(),
        comment_bg: rgb(0x252236).into(),
        comment_ink: rgb(0xb4a8d8).into(),
        select_bg: rgb(0x233857).into(),
        comment_select_bg: rgb(0x302e52).into(),
        accent: rgb(0x5b9cff).into(),
        focus: rgb(0x88b8ff).into(),
        tag_ink: rgb(0x7fb4ff).into(),
        scrollbar_track: rgba(0x121418cc).into(),
        scrollbar_thumb: rgba(0x6b778ecc).into(),
    }
}

#[derive(Debug, Clone, Copy)]
struct ColumnResize {
    col: usize,
    press_x: f32,
    start_width: f32,
}

pub type FirstPaintCallback = Box<dyn FnOnce(&mut Window, &mut App)>;

pub struct SubtitleGridView {
    pub model: GridModel,
    pub cache: ShapeCache,
    focus_handle: FocusHandle,
    resizing: Option<ColumnResize>,
    dragging_rows: bool,
    pub origin: Point<Pixels>,
    pub last_painted_rows: usize,
    pub paint_count: u64,
    pub last_prepaint_ms: f64,
    pub last_paint_ms: f64,
    header_cache: Option<[Arc<ShapedLine>; COLUMN_COUNT]>,
    pub on_first_paint: Option<FirstPaintCallback>,
}

impl SubtitleGridView {
    pub fn new(model: GridModel, cx: &mut Context<Self>) -> Self {
        Self {
            model,
            cache: ShapeCache::new(SHAPE_CACHE_CAPACITY),
            focus_handle: cx.focus_handle(),
            resizing: None,
            dragging_rows: false,
            origin: point(px(0.0), px(0.0)),
            last_painted_rows: 0,
            paint_count: 0,
            last_prepaint_ms: 0.0,
            last_paint_ms: 0.0,
            header_cache: None,
            on_first_paint: None,
        }
    }

    pub fn set_document(&mut self, model: GridModel, cx: &mut Context<Self>) {
        self.model = model;
        self.cache.clear();
        cx.notify();
    }

    pub fn set_tags_mode(&mut self, mode: GridTagsMode, cx: &mut Context<Self>) {
        if self.model.tags_mode != mode {
            self.model.tags_mode = mode;
            cx.notify();
        }
    }

    pub fn clear_document(&mut self, cx: &mut Context<Self>) {
        self.model = GridModel::empty();
        self.cache.clear();
        cx.notify();
    }

    fn local_point(&self, pos: Point<Pixels>) -> (f32, f32) {
        (
            f32::from(pos.x - self.origin.x),
            f32::from(pos.y - self.origin.y),
        )
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let (x, y) = self.local_point(event.position);
        if let Some(col) = self.model.divider_at(x, y) {
            if event.click_count >= 2 {
                self.model.reset_column_width(col);
                self.resizing = None;
            } else {
                let widths = self.model.column_widths();
                self.resizing = Some(ColumnResize {
                    col,
                    press_x: x,
                    start_width: widths[col],
                });
            }
            cx.notify();
            return;
        }
        if let Some(row) = self.model.row_at(y) {
            self.model
                .click_row(row, event.modifiers.shift, event.modifiers.control);
            self.dragging_rows = !event.modifiers.shift && !event.modifiers.control;
            cx.notify();
        }
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = self.local_point(event.position);
        if let Some(resize) = self.resizing {
            if event.dragging() {
                self.model
                    .resize_column(resize.col, resize.start_width + (x - resize.press_x));
                cx.notify();
            } else {
                self.resizing = None;
            }
            return;
        }
        if self.dragging_rows {
            if event.dragging() {
                if let Some(row) = self.model.row_at(y) {
                    self.model.drag_to_row(row);
                    cx.notify();
                }
            } else {
                self.dragging_rows = false;
            }
        }
    }

    fn handle_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.resizing = None;
        self.dragging_rows = false;
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let line_height = px(self.model.row_height * 3.0);
        let delta = event.delta.pixel_delta(line_height);
        let dx = -f32::from(delta.x);
        let dy = -f32::from(delta.y);
        if dx != 0.0 || dy != 0.0 {
            self.model.scroll_by(dx, dy);
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if (ks.modifiers.control || ks.modifiers.platform)
            && !ks.modifiers.alt
            && ks.key.eq_ignore_ascii_case("a")
        {
            self.model.select_all();
            cx.notify();
            return;
        }
        let shift = ks.modifiers.shift && !ks.modifiers.control && !ks.modifiers.alt;
        let nav = match ks.key.as_str() {
            "up" => Some(NavMove::Up),
            "down" => Some(NavMove::Down),
            "pageup" => Some(NavMove::PageUp),
            "pagedown" => Some(NavMove::PageDown),
            "home" => Some(NavMove::Home),
            "end" => Some(NavMove::End),
            _ => None,
        };
        if let Some(mv) = nav {
            self.model.navigate(mv, shift);
            cx.notify();
            return;
        }
        match ks.key.as_str() {
            "left" => {
                self.model.move_column(-1);
                cx.notify();
            }
            "right" => {
                self.model.move_column(1);
                cx.notify();
            }
            "1" => self.set_tags_mode(GridTagsMode::Show, cx),
            "2" => self.set_tags_mode(GridTagsMode::ReplaceWithSymbol, cx),
            "3" => self.set_tags_mode(GridTagsMode::Hide, cx),
            _ => {}
        }
    }
}

impl Focusable for SubtitleGridView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SubtitleGridView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("subtitle-grid-root")
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context("SubtitleGrid")
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_scroll(cx.listener(Self::handle_scroll))
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(SubtitleGridElement {
                view: cx.entity().clone(),
            })
    }
}

struct ShapedRow {
    row_index: usize,
    top: f32,
    comment: bool,
    selected: bool,
    active: bool,
    cells: [Arc<ShapedLine>; COLUMN_COUNT],
}

pub struct GridPrepaint {
    divider_hitboxes: Vec<Hitbox>,
    header_cells: [Arc<ShapedLine>; COLUMN_COUNT],
    rows: Vec<ShapedRow>,
    widths: [f32; COLUMN_COUNT],
    content_x: f32,
    content_y: f32,
    content_width: f32,
    max_scroll_y: f32,
    max_scroll_x: f32,
    row_height: f32,
    header_height: f32,
    focused: bool,
}

struct SubtitleGridElement {
    view: Entity<SubtitleGridView>,
}

impl Element for SubtitleGridElement {
    type RequestLayoutState = ();
    type PrepaintState = GridPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("subtitle-grid".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let t_prepaint = std::time::Instant::now();
        let palette = dark_palette();
        let ui_font: Font = font(".SystemUIFont");
        let header_font = Font {
            weight: FontWeight::MEDIUM,
            ..ui_font.clone()
        };
        let font_size = px(FONT_SIZE_PX);
        let row_height = (FONT_SIZE_PX + 9.0).ceil();

        let view_width = f32::from(bounds.size.width).max(1.0);
        let view_height = f32::from(bounds.size.height).max(1.0);

        let focused = self.view.read(cx).focus_handle.is_focused(window);
        let (
            widths,
            content_x,
            content_y,
            content_width,
            max_scroll_y,
            max_scroll_x,
            header_height,
            rows,
            header_cells,
        ) = self.view.update(cx, |view, _| {
            view.origin = bounds.origin;
            view.model.set_row_height(row_height);
            view.model.set_viewport(view_width, view_height);

            let widths = view.model.column_widths();
            let content_x = view.model.content_x;
            let content_y = view.model.content_y;
            let content_width = view.model.content_width();
            let max_scroll_y = view.model.max_scroll_y();
            let max_scroll_x = view.model.max_scroll_x();
            let header_height = view.model.header_height;
            let active_row = view.model.active_row();
            let tags_mode = view.model.tags_mode;
            let visible = view.model.visible_row_range();

            let mut shaped_rows = Vec::with_capacity(visible.len());
            let mut scratch = String::with_capacity(64);
            let text_system = window.text_system().clone();

            for row_index in visible {
                let Some(line) = view.model.line(row_index) else {
                    continue;
                };
                let line_id: LineId = line.id;
                let comment = line.comment;
                let selected = view.model.is_row_selected(row_index);
                let active = active_row == Some(row_index);
                let base_ink = if comment {
                    palette.comment_ink
                } else {
                    palette.text
                };
                let style_bits = u8::from(comment);

                let cells: [Arc<ShapedLine>; COLUMN_COUNT] = std::array::from_fn(|col_idx| {
                    let col = ColumnId::ALL[col_idx];
                    let key = ShapeKey {
                        line_id,
                        column: col_idx as u8,
                        tags_mode: if col == ColumnId::Text {
                            tags_mode
                        } else {
                            GridTagsMode::Show
                        },
                        width_bucket: 0,
                        style_bits,
                    };
                    view.cache.get_or_shape(key, || {
                        if col == ColumnId::Text {
                            let formatted =
                                format_ass_text(&line.text, tags_mode, &view.model.tag_symbol);
                            if formatted.text.is_empty() {
                                return ShapedLine::default();
                            }
                            let runs: Vec<TextRun> = formatted
                                .spans
                                .iter()
                                .map(|span| TextRun {
                                    len: span.range.len(),
                                    font: ui_font.clone(),
                                    color: if span.is_tag {
                                        palette.tag_ink
                                    } else {
                                        base_ink
                                    },
                                    ..Default::default()
                                })
                                .collect();
                            text_system.shape_line(
                                SharedString::from(formatted.text),
                                font_size,
                                &runs,
                                None,
                            )
                        } else {
                            view.model.cell_plain_text(row_index, col, &mut scratch);
                            if scratch.is_empty() {
                                return ShapedLine::default();
                            }
                            let ink = if matches!(
                                col,
                                ColumnId::Number | ColumnId::Start | ColumnId::End
                            ) && !comment
                            {
                                palette.muted
                            } else {
                                base_ink
                            };
                            let run = TextRun {
                                len: scratch.len(),
                                font: ui_font.clone(),
                                color: ink,
                                ..Default::default()
                            };
                            text_system.shape_line(
                                SharedString::from(scratch.clone()),
                                font_size,
                                &[run],
                                None,
                            )
                        }
                    })
                });

                let top = header_height + (row_index as f32) * row_height - content_y;
                shaped_rows.push(ShapedRow {
                    row_index,
                    top,
                    comment,
                    selected,
                    active,
                    cells,
                });
            }

            let header_cells = view
                .header_cache
                .get_or_insert_with(|| {
                    std::array::from_fn(|col_idx| {
                        let title = ColumnId::ALL[col_idx].title();
                        let run = TextRun {
                            len: title.len(),
                            font: header_font.clone(),
                            color: palette.muted,
                            ..Default::default()
                        };
                        Arc::new(text_system.shape_line(
                            SharedString::from(title),
                            font_size,
                            &[run],
                            None,
                        ))
                    })
                })
                .clone();

            view.last_prepaint_ms = t_prepaint.elapsed().as_secs_f64() * 1000.0;

            (
                widths,
                content_x,
                content_y,
                content_width,
                max_scroll_y,
                max_scroll_x,
                header_height,
                shaped_rows,
                header_cells,
            )
        });

        let mut divider_hitboxes = Vec::with_capacity(COLUMN_COUNT);
        let mut x = -content_x;
        for &w in &widths {
            x += w;
            let div_bounds = Bounds::new(
                point(bounds.origin.x + px(x - 4.0), bounds.origin.y),
                size(px(8.0), px(header_height)),
            );
            divider_hitboxes.push(window.insert_hitbox(div_bounds, HitboxBehavior::Normal));
        }

        GridPrepaint {
            divider_hitboxes,
            header_cells,
            rows,
            widths,
            content_x,
            content_y,
            content_width,
            max_scroll_y,
            max_scroll_x,
            row_height,
            header_height,
            focused,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let t_paint = std::time::Instant::now();
        let palette = dark_palette();
        let ox = f32::from(bounds.origin.x);
        let oy = f32::from(bounds.origin.y);
        let vw = f32::from(bounds.size.width);
        let vh = f32::from(bounds.size.height);
        let rh = prepaint.row_height;
        let hh = prepaint.header_height;

        for hb in &prepaint.divider_hitboxes {
            window.set_cursor_style(CursorStyle::ResizeLeftRight, hb);
        }

        window.paint_quad(fill(bounds, palette.panel));

        let body_clip = Bounds::new(
            point(px(ox), px(oy + hh)),
            size(px((vw - SCROLLBAR_ROOM).max(0.0)), px((vh - hh).max(0.0))),
        );
        window.with_content_mask(Some(ContentMask { bounds: body_clip }), |window| {
            for row in &prepaint.rows {
                let row_y = oy + row.top;
                let row_bounds = Bounds::new(point(px(ox), px(row_y)), size(px(vw), px(rh)));
                let bg = if row.comment {
                    if row.selected {
                        palette.comment_select_bg
                    } else {
                        palette.comment_bg
                    }
                } else if row.selected {
                    palette.select_bg
                } else if row.row_index % 2 == 1 {
                    palette.alternate
                } else {
                    palette.panel
                };
                window.paint_quad(fill(row_bounds, bg));

                let mut col_x = ox - prepaint.content_x;
                for (col_idx, cell) in row.cells.iter().enumerate() {
                    let w = prepaint.widths[col_idx];
                    if col_x + w > ox && col_x < ox + vw {
                        let room = (w - CELL_PAD_X * 2.0).max(0.0);
                        let origin = point(px(col_x + CELL_PAD_X), px(row_y));
                        if f32::from(cell.width) > room {
                            let cell_clip = Bounds::new(origin, size(px(room), px(rh)));
                            window.with_content_mask(
                                Some(ContentMask { bounds: cell_clip }),
                                |window| {
                                    let _ = cell.paint(
                                        origin,
                                        px(rh),
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                },
                            );
                        } else {
                            let _ = cell.paint(origin, px(rh), TextAlign::Left, None, window, cx);
                        }
                    }
                    col_x += w;
                }

                if row.selected {
                    window.paint_quad(fill(
                        Bounds::new(point(px(ox), px(row_y)), size(px(3.0), px(rh))),
                        palette.accent,
                    ));
                }
                if row.active {
                    window.paint_quad(outline(
                        Bounds::new(
                            point(px(ox), px(row_y)),
                            size(px((vw - SCROLLBAR_ROOM).max(0.0)), px(rh)),
                        ),
                        if prepaint.focused {
                            palette.focus
                        } else {
                            palette.accent
                        },
                        gpui::BorderStyle::Solid,
                    ));
                }
            }
        });

        let header_bounds = Bounds::new(bounds.origin, size(bounds.size.width, px(hh)));
        window.paint_quad(fill(header_bounds, palette.raised));
        window.paint_quad(fill(
            Bounds::new(point(px(ox), px(oy + hh - 1.0)), size(px(vw), px(1.0))),
            palette.line,
        ));
        let header_clip = Bounds::new(
            bounds.origin,
            size(px((vw - SCROLLBAR_ROOM).max(0.0)), px(hh)),
        );
        window.with_content_mask(
            Some(ContentMask {
                bounds: header_clip,
            }),
            |window| {
                let mut col_x = ox - prepaint.content_x;
                for (col_idx, shaped) in prepaint.header_cells.iter().enumerate() {
                    let w = prepaint.widths[col_idx];
                    let cell_clip = Bounds::new(
                        point(px(col_x + CELL_PAD_X), px(oy)),
                        size(px((w - CELL_PAD_X * 2.0).max(0.0)), px(hh)),
                    );
                    window.with_content_mask(Some(ContentMask { bounds: cell_clip }), |window| {
                        let _ = shaped.paint(
                            point(px(col_x + CELL_PAD_X), px(oy)),
                            px(hh),
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    });
                    col_x += w;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(col_x - 1.0), px(oy + 4.0)),
                            size(px(1.0), px(hh - 8.0)),
                        ),
                        palette.line,
                    ));
                }
            },
        );

        if prepaint.max_scroll_y > 0.0 {
            let track_h = (vh - hh).max(1.0);
            let track_bounds = Bounds::new(
                point(px(ox + vw - SCROLLBAR_ROOM), px(oy + hh)),
                size(px(SCROLLBAR_ROOM), px(track_h)),
            );
            window.paint_quad(fill(track_bounds, palette.scrollbar_track));
            let total_h = prepaint.max_scroll_y + track_h;
            let thumb_h = ((track_h / total_h) * track_h).clamp(20.0, track_h);
            let thumb_y =
                oy + hh + (prepaint.content_y / prepaint.max_scroll_y) * (track_h - thumb_h);
            window.paint_quad(fill(
                Bounds::new(
                    point(px(ox + vw - SCROLLBAR_ROOM + 2.0), px(thumb_y)),
                    size(px(SCROLLBAR_ROOM - 4.0), px(thumb_h)),
                ),
                palette.scrollbar_thumb,
            ));
        }

        if prepaint.max_scroll_x > 0.0 {
            let track_w = (vw - SCROLLBAR_ROOM).max(1.0);
            let thumb_w = ((track_w / prepaint.content_width) * track_w).clamp(24.0, track_w);
            let thumb_x = ox + (prepaint.content_x / prepaint.max_scroll_x) * (track_w - thumb_w);
            window.paint_quad(fill(
                Bounds::new(
                    point(px(thumb_x), px(oy + vh - SCROLLBAR_ROOM + 2.0)),
                    size(px(thumb_w), px(SCROLLBAR_ROOM - 4.0)),
                ),
                palette.scrollbar_thumb,
            ));
        }

        let paint_ms = t_paint.elapsed().as_secs_f64() * 1000.0;
        let painted_rows = prepaint.rows.len();
        let first_cb = self.view.update(cx, |view, _| {
            view.last_painted_rows = painted_rows;
            view.last_paint_ms = paint_ms;
            view.paint_count += 1;
            view.on_first_paint.take()
        });
        if let Some(cb) = first_cb {
            window.on_next_frame(move |window, cx| cb(window, cx));
        }
    }
}
