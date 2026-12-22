use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    AlignItems, AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Size, Style, Window, point, px, size,
};

use super::model::{ControlRowSpec, is_growing_kind};

pub const ROW_SPACING: f32 = 6.0;
pub const COLUMN_SPACING: f32 = 8.0;

/// Where a control sits, and whether it takes the room its cells have left over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub columns: Range<usize>,
    pub rows: Range<usize>,
    pub fill_width: bool,
    pub fill_height: bool,
}

/// The columns that widen with the window: those with a growing control of their own, or every
/// column of a wide growing control that has none.
fn growing_columns(specs: &[&ControlRowSpec]) -> BTreeSet<i32> {
    let growing = || specs.iter().filter(|spec| is_growing_kind(&spec.kind));
    let mut columns: BTreeSet<i32> = growing()
        .filter(|spec| spec.width == 1)
        .map(|spec| spec.x)
        .collect();
    for spec in growing() {
        let mut span = spec.x..spec.x + spec.width;
        if !span.clone().any(|x| columns.contains(&x)) {
            columns.extend(&mut span);
        }
    }
    columns
}

pub fn placements(specs: &[&ControlRowSpec]) -> Vec<Placement> {
    let growing = growing_columns(specs);
    let cells = |from: i32, count: i32| from as usize..(from + count) as usize;
    specs
        .iter()
        .map(|spec| Placement {
            columns: cells(spec.x, spec.width),
            rows: cells(spec.y, spec.height),
            fill_width: is_growing_kind(&spec.kind)
                && (spec.x..spec.x + spec.width).any(|x| growing.contains(&x)),
            fill_height: spec.kind == "textbox",
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Track {
    used: bool,
    fixed: bool,
    grows: bool,
    size: f32,
}

struct Item {
    span: Range<usize>,
    size: f32,
    fill: bool,
}

/// One axis of Qt's `GridLayout`: unused tracks take no room and no spacing.
#[derive(Debug, Clone, PartialEq)]
struct Axis {
    tracks: Vec<Track>,
    spacing: f32,
}

impl Axis {
    fn new(items: &[Item], spacing: f32) -> Self {
        let count = items.iter().map(|item| item.span.end).max().unwrap_or(0);
        let mut tracks = vec![Track::default(); count];
        for item in items {
            for track in &mut tracks[item.span.clone()] {
                track.used = true;
            }
            if item.span.len() == 1 {
                let track = &mut tracks[item.span.start];
                track.size = track.size.max(item.size);
                track.grows |= item.fill;
                track.fixed |= !item.fill;
            }
        }
        let mut axis = Self { tracks, spacing };
        let mut wide: Vec<&Item> = items.iter().filter(|item| item.span.len() > 1).collect();
        wide.sort_by_key(|item| (item.span.start, item.span.len()));
        let single = axis.clone();
        for item in wide {
            for (index, size) in item.span.clone().zip(single.grown(&item.span, item.size)) {
                let track = &mut axis.tracks[index];
                track.size = track.size.max(size);
            }
        }
        axis
    }

    fn whole(&self) -> Range<usize> {
        0..self.tracks.len()
    }

    fn gaps(&self, span: &Range<usize>) -> f32 {
        let used = self.tracks[span.clone()].iter().filter(|t| t.used).count();
        used.saturating_sub(1) as f32 * self.spacing
    }

    fn natural(&self) -> f32 {
        self.tracks.iter().map(|t| t.size).sum::<f32>() + self.gaps(&self.whole())
    }

    /// The sizes of `span` once stretched to `target`: extra room goes to the tracks that can
    /// grow, in proportion to their size, in whole pixels.
    fn grown(&self, span: &Range<usize>, target: f32) -> Vec<f32> {
        let tracks = &self.tracks[span.clone()];
        let sizes: Vec<f32> = tracks.iter().map(|t| t.size).collect();
        let extra = target - self.gaps(span) - sizes.iter().sum::<f32>();
        if extra <= 0.0 {
            return sizes;
        }
        let stretches = |t: &Track| t.used && (t.grows || !t.fixed);
        let any = tracks.iter().any(stretches);
        let shares: Vec<f32> = tracks
            .iter()
            .map(
                |t| match (if any { stretches(t) } else { t.used }, t.size) {
                    (false, _) => 0.0,
                    (true, 0.0) => 1.0,
                    (true, size) => size,
                },
            )
            .collect();
        let total: f32 = shares.iter().sum();
        let mut given = 0.0;
        let mut seen = 0.0;
        sizes
            .iter()
            .zip(&shares)
            .map(|(size, share)| {
                seen += share;
                let upto = (extra * seen / total).round();
                let more = upto - given;
                given = upto;
                size + more
            })
            .collect()
    }

    /// Start and size of every track at `target`.
    fn laid_out(&self, target: f32) -> Vec<(f32, f32)> {
        let mut at = 0.0;
        self.grown(&self.whole(), target)
            .into_iter()
            .zip(&self.tracks)
            .map(|(size, track)| {
                let start = at;
                if track.used {
                    at += size + self.spacing;
                }
                (start, size)
            })
            .collect()
    }
}

fn extent(tracks: &[(f32, f32)], span: &Range<usize>) -> (f32, f32) {
    let first = tracks[span.start].0;
    let (last, size) = tracks[span.end - 1];
    (first, last + size - first)
}

/// Rectangles of the cells from the grid's corner, in the order they were added.
pub type CellRects = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// Qt's `GridLayout` as qt-final's script dialogs used it.
pub struct FormGrid {
    cells: Vec<(Placement, AnyElement)>,
    rects: CellRects,
    mirrored: bool,
}

impl FormGrid {
    pub fn new(cells: Vec<(Placement, AnyElement)>, rects: CellRects, mirrored: bool) -> Self {
        Self {
            cells,
            rects,
            mirrored,
        }
    }
}

pub struct Measured {
    sizes: Vec<Size<f32>>,
    columns: Axis,
    rows: Axis,
}

impl IntoElement for FormGrid {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for FormGrid {
    type RequestLayoutState = Measured;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Measured) {
        let natural = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let sizes: Vec<Size<f32>> = self
            .cells
            .iter_mut()
            .map(|(_, cell)| {
                cell.layout_as_root(natural, window, cx)
                    .map(|v| f32::from(v).ceil())
            })
            .collect();
        let placed = || self.cells.iter().map(|(place, _)| place).zip(&sizes);
        let columns: Vec<Item> = placed()
            .map(|(place, size)| Item {
                span: place.columns.clone(),
                size: size.width,
                fill: place.fill_width,
            })
            .collect();
        let rows: Vec<Item> = placed()
            .map(|(place, size)| Item {
                span: place.rows.clone(),
                size: size.height,
                fill: place.fill_height,
            })
            .collect();
        let columns = Axis::new(&columns, COLUMN_SPACING);
        let rows = Axis::new(&rows, ROW_SPACING);
        let mut style = Style::default();
        style.min_size.width = px(columns.natural()).into();
        style.min_size.height = px(rows.natural()).into();
        style.flex_grow = 1.0;
        style.flex_shrink = 0.0;
        style.align_self = Some(if self.cells.iter().any(|(place, _)| place.fill_height) {
            AlignItems::Stretch
        } else {
            AlignItems::FlexStart
        });
        (
            window.request_layout(style, None, cx),
            Measured {
                sizes,
                columns,
                rows,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        measured: &mut Measured,
        window: &mut Window,
        cx: &mut App,
    ) {
        let width = f32::from(bounds.size.width);
        let columns = measured.columns.laid_out(width);
        let rows = measured.rows.laid_out(f32::from(bounds.size.height));
        let mut rects = Vec::with_capacity(self.cells.len());
        for ((place, cell), natural) in self.cells.iter_mut().zip(&measured.sizes) {
            let (x, across) = extent(&columns, &place.columns);
            let (y, down) = extent(&rows, &place.rows);
            let w = if place.fill_width {
                across
            } else {
                natural.width
            };
            let h = if place.fill_height {
                down
            } else {
                natural.height
            };
            let x = if self.mirrored { width - x - w } else { x };
            let y = y + ((down - h) / 2.0).floor().max(0.0);
            let rect = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
            cell.layout_as_root(rect.size.map(AvailableSpace::Definite), window, cx);
            cell.prepaint_at(bounds.origin + rect.origin, window, cx);
            rects.push(rect);
        }
        *self.rects.borrow_mut() = rects;
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Measured,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for (_, cell) in &mut self.cells {
            cell.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(span: Range<usize>, size: f32, fill: bool) -> Item {
        Item { span, size, fill }
    }

    #[test]
    fn extra_width_goes_to_growing_columns_by_size() {
        let axis = Axis::new(
            &[
                item(0..1, 40.0, false),
                item(1..2, 100.0, true),
                item(2..3, 50.0, true),
                item(5..6, 24.0, false),
            ],
            8.0,
        );
        assert_eq!(axis.natural(), 40.0 + 100.0 + 50.0 + 24.0 + 3.0 * 8.0);
        assert_eq!(
            axis.laid_out(axis.natural() + 30.0),
            vec![
                (0.0, 40.0),
                (48.0, 120.0),
                (176.0, 60.0),
                (244.0, 0.0),
                (244.0, 0.0),
                (244.0, 24.0),
            ]
        );
    }

    #[test]
    fn a_wide_control_widens_only_columns_that_can_grow() {
        let axis = Axis::new(
            &[
                item(0..1, 40.0, false),
                item(1..2, 100.0, true),
                item(0..2, 248.0, true),
            ],
            8.0,
        );
        assert_eq!(
            axis.laid_out(axis.natural()),
            vec![(0.0, 40.0), (48.0, 200.0)]
        );
    }

    #[test]
    fn a_wide_growing_control_without_columns_of_its_own_grows_them_all() {
        let spec = |kind: &str, x: i32, width: i32| ControlRowSpec {
            kind: kind.into(),
            x,
            width,
            height: 1,
            ..Default::default()
        };
        let (label, narrow, wide) = (spec("label", 0, 1), spec("edit", 1, 1), spec("edit", 0, 3));
        assert_eq!(growing_columns(&[&label, &narrow, &wide]), [1].into());
        assert_eq!(growing_columns(&[&label, &wide]), [0, 1, 2].into());
    }
}
