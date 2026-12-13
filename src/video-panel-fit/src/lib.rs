#![forbid(unsafe_code)]

const WHEEL_STEP_FRACTION: f64 = 0.125;
const MIN_STEP_FACTOR: f64 = 0.125;
const MAX_STEP_FACTOR: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min_width: i32,
    pub min_height: i32,
    pub max_width: i32,
    pub max_height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapAxis {
    Both,
    Width,
    Height,
}

/// True when `stage` shows a picture of `aspect` (height / width) with no letterbox or pillarbox
/// bars under `VideoView::updateRects`'s float truncation.
pub fn has_no_bars(stage: Size, aspect: f64) -> bool {
    if stage.width <= 0 || stage.height <= 0 || !is_valid_aspect(aspect) {
        return false;
    }
    let ratio = aspect as f32;
    let ar_width = (stage.height as f32) / ratio;
    let ar_height = (stage.width as f32) * ratio;
    if !ar_width.is_finite()
        || !ar_height.is_finite()
        || ar_width >= i32::MAX as f32
        || ar_height >= i32::MAX as f32
    {
        return false;
    }
    (ar_width as i32) <= stage.width && (ar_height as i32) <= stage.height
}

/// Snaps `stage` to `aspect` (height / width) along `axis`, clamped to `bounds`.
///
/// With `SnapAxis::Both`, shrinks the excess side first so neighbouring panels do not give up
/// space unless a minimum bound forces the other side to grow; bars remain only when `bounds`
/// contains no aspect-fitting size. Returns `stage` unchanged when `stage` is empty or `aspect` is
/// not positive and finite.
pub fn snap_size(stage: Size, aspect: f64, axis: SnapAxis, bounds: Bounds) -> Size {
    if stage.width <= 0 || stage.height <= 0 || !is_valid_aspect(aspect) {
        return stage;
    }
    let bounds = normalize_bounds(bounds);
    let current = clamp_size(stage, bounds);
    if has_no_bars(current, aspect) {
        return current;
    }
    match axis {
        SnapAxis::Height => Size {
            width: current.width,
            height: snap_height_for_width(current.width, aspect)
                .clamp(bounds.min_height, bounds.max_height),
        },
        SnapAxis::Width => Size {
            width: snap_width_for_height(current.height, aspect)
                .clamp(bounds.min_width, bounds.max_width),
            height: current.height,
        },
        SnapAxis::Both => snap_both(current, aspect, bounds),
    }
}

/// Computes the snapped picture size after `notches` wheel steps (±12.5 % of `displayed` per
/// notch) along `axis`, clamped to `bounds`.
///
/// Returns `displayed` unchanged when empty, when `aspect` is not positive and finite, or when
/// `notches` is zero or non-finite.
pub fn wheel_step_size(
    displayed: Size,
    aspect: f64,
    notches: f64,
    axis: SnapAxis,
    bounds: Bounds,
) -> Size {
    if displayed.width <= 0
        || displayed.height <= 0
        || !is_valid_aspect(aspect)
        || !notches.is_finite()
        || notches == 0.0
    {
        return displayed;
    }
    let bounds = normalize_bounds(bounds);
    let factor = (1.0 + WHEEL_STEP_FRACTION * notches).clamp(MIN_STEP_FACTOR, MAX_STEP_FACTOR);
    match axis {
        SnapAxis::Width => {
            let raw_width = to_positive_i32(((displayed.width as f64) * factor).round());
            let width = raw_width.clamp(bounds.min_width, bounds.max_width);
            let height = displayed.height.clamp(bounds.min_height, bounds.max_height);
            Size { width, height }
        }
        SnapAxis::Height => {
            let raw_height = to_positive_i32(((displayed.height as f64) * factor).round());
            let width = displayed.width.clamp(bounds.min_width, bounds.max_width);
            let height = raw_height.clamp(bounds.min_height, bounds.max_height);
            Size { width, height }
        }
        SnapAxis::Both => {
            let raw_width = to_positive_i32(((displayed.width as f64) * factor).round());
            let width = match barless_width_range(aspect, bounds) {
                Some((lo_w, hi_w)) => raw_width.clamp(lo_w, hi_w),
                None => raw_width.clamp(bounds.min_width, bounds.max_width),
            };
            let height =
                snap_height_for_width(width, aspect).clamp(bounds.min_height, bounds.max_height);
            Size { width, height }
        }
    }
}

fn is_valid_aspect(aspect: f64) -> bool {
    aspect.is_finite() && aspect > 0.0 && (aspect as f32).is_finite() && (aspect as f32) > 0.0
}

fn to_positive_i32(value: f64) -> i32 {
    if !value.is_finite() || value <= 1.0 {
        return 1;
    }
    value.min(i32::MAX as f64) as i32
}

fn normalize_bounds(bounds: Bounds) -> Bounds {
    let min_width = bounds.min_width.max(1);
    let min_height = bounds.min_height.max(1);
    Bounds {
        min_width,
        min_height,
        max_width: bounds.max_width.max(min_width),
        max_height: bounds.max_height.max(min_height),
    }
}

fn clamp_size(size: Size, bounds: Bounds) -> Size {
    Size {
        width: size.width.clamp(bounds.min_width, bounds.max_width),
        height: size.height.clamp(bounds.min_height, bounds.max_height),
    }
}

fn snap_height_for_width(width: i32, aspect: f64) -> i32 {
    let exact = (width as f64) * aspect;
    let candidates = [
        to_positive_i32(exact.round()),
        to_positive_i32(exact.floor()),
        to_positive_i32(exact.ceil()),
    ];
    for height in candidates {
        if has_no_bars(Size { width, height }, aspect) {
            return height;
        }
    }
    candidates[0]
}

fn snap_width_for_height(height: i32, aspect: f64) -> i32 {
    let exact = (height as f64) / aspect;
    let candidates = [
        to_positive_i32(exact.round()),
        to_positive_i32(exact.floor()),
        to_positive_i32(exact.ceil()),
    ];
    for width in candidates {
        if has_no_bars(Size { width, height }, aspect) {
            return width;
        }
    }
    candidates[0]
}

fn snap_both(current: Size, aspect: f64, bounds: Bounds) -> Size {
    let letterboxed = (current.height as f64) > (current.width as f64) * aspect;
    if letterboxed {
        let primary = Size {
            width: current.width,
            height: snap_height_for_width(current.width, aspect)
                .clamp(bounds.min_height, bounds.max_height),
        };
        if has_no_bars(primary, aspect) {
            return primary;
        }
        Size {
            width: snap_width_for_height(primary.height, aspect)
                .clamp(bounds.min_width, bounds.max_width),
            height: primary.height,
        }
    } else {
        let primary = Size {
            width: snap_width_for_height(current.height, aspect)
                .clamp(bounds.min_width, bounds.max_width),
            height: current.height,
        };
        if has_no_bars(primary, aspect) {
            return primary;
        }
        Size {
            width: primary.width,
            height: snap_height_for_width(primary.width, aspect)
                .clamp(bounds.min_height, bounds.max_height),
        }
    }
}

fn barless_width_range(aspect: f64, bounds: Bounds) -> Option<(i32, i32)> {
    if snap_height_for_width(bounds.max_width, aspect) < bounds.min_height
        || snap_height_for_width(bounds.min_width, aspect) > bounds.max_height
    {
        return None;
    }

    let mut lo = bounds.min_width;
    let mut hi = bounds.max_width;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if snap_height_for_width(mid, aspect) >= bounds.min_height {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let min_w = lo;

    let mut upper_lo = min_w;
    let mut upper_hi = bounds.max_width;
    while upper_lo < upper_hi {
        let mid = upper_lo + ((upper_hi - upper_lo) as u32).div_ceil(2) as i32;
        if snap_height_for_width(mid, aspect) <= bounds.max_height {
            upper_lo = mid;
        } else {
            upper_hi = mid - 1;
        }
    }
    let max_w = upper_lo;

    if min_w <= max_w && snap_height_for_width(min_w, aspect) <= bounds.max_height {
        Some((min_w, max_w))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f64 = 9.0 / 16.0;
    const STANDARD: f64 = 3.0 / 4.0;
    const ANAMORPHIC_NTSC: f64 = 480.0 / 853.0;
    const PORTRAIT: f64 = 16.0 / 9.0;

    fn loose() -> Bounds {
        Bounds {
            min_width: 100,
            min_height: 80,
            max_width: 2000,
            max_height: 1500,
        }
    }

    #[test]
    fn wheel_step_scales_by_twelve_and_a_half_percent_per_notch() {
        let start = Size {
            width: 640,
            height: 360,
        };
        let grown = wheel_step_size(start, WIDE, 1.0, SnapAxis::Both, loose());
        assert_eq!(
            grown,
            Size {
                width: 720,
                height: 405
            }
        );
        assert!(has_no_bars(grown, WIDE));

        let shrunk = wheel_step_size(start, WIDE, -1.0, SnapAxis::Both, loose());
        assert_eq!(
            shrunk,
            Size {
                width: 560,
                height: 315
            }
        );
        assert!(has_no_bars(shrunk, WIDE));
    }

    #[test]
    fn wheel_step_scales_docked_single_axis_and_clamps_to_bounds() {
        let start = Size {
            width: 640,
            height: 360,
        };
        let bounds = Bounds {
            min_width: 400,
            min_height: 240,
            max_width: 800,
            max_height: 500,
        };
        let wider = wheel_step_size(start, WIDE, 1.0, SnapAxis::Width, bounds);
        assert_eq!(
            wider,
            Size {
                width: 720,
                height: 360
            }
        );
        let narrower = wheel_step_size(start, WIDE, -1.0, SnapAxis::Width, bounds);
        assert_eq!(
            narrower,
            Size {
                width: 560,
                height: 360
            }
        );
        let clamped_w = wheel_step_size(start, WIDE, 4.0, SnapAxis::Width, bounds);
        assert_eq!(
            clamped_w,
            Size {
                width: 800,
                height: 360
            }
        );
        let min_w = wheel_step_size(start, WIDE, -6.0, SnapAxis::Width, bounds);
        assert_eq!(
            min_w,
            Size {
                width: 400,
                height: 360
            }
        );

        let taller = wheel_step_size(start, WIDE, 1.0, SnapAxis::Height, bounds);
        assert_eq!(
            taller,
            Size {
                width: 640,
                height: 405
            }
        );
        let shorter = wheel_step_size(start, WIDE, -1.0, SnapAxis::Height, bounds);
        assert_eq!(
            shorter,
            Size {
                width: 640,
                height: 315
            }
        );
        let clamped_h = wheel_step_size(start, WIDE, 4.0, SnapAxis::Height, bounds);
        assert_eq!(
            clamped_h,
            Size {
                width: 640,
                height: 500
            }
        );
        let min_h = wheel_step_size(start, WIDE, -6.0, SnapAxis::Height, bounds);
        assert_eq!(
            min_h,
            Size {
                width: 640,
                height: 240
            }
        );
    }

    #[test]
    fn wheel_step_clamps_to_bounds_without_adding_bars_when_room_allows() {
        let start = Size {
            width: 640,
            height: 360,
        };
        let bounds = Bounds {
            min_width: 500,
            min_height: 300,
            max_width: 800,
            max_height: 400,
        };
        let grown = wheel_step_size(start, WIDE, 4.0, SnapAxis::Both, bounds);
        assert!(grown.width <= 800 && grown.height <= 400);
        assert_eq!(grown.height, 400);
        assert!(has_no_bars(grown, WIDE));

        let shrunk = wheel_step_size(start, WIDE, -4.0, SnapAxis::Both, bounds);
        assert!(shrunk.width >= 500 && shrunk.height >= 300);
        assert_eq!(shrunk.height, 300);
        assert!(has_no_bars(shrunk, WIDE));
    }

    #[test]
    fn snap_removes_bars_for_standard_widescreen_anamorphic_and_portrait() {
        for aspect in [WIDE, STANDARD, ANAMORPHIC_NTSC, PORTRAIT] {
            let letterboxed = Size {
                width: 640,
                height: 1200,
            };
            let snapped_l = snap_size(letterboxed, aspect, SnapAxis::Both, loose());
            assert!(
                has_no_bars(snapped_l, aspect),
                "letterbox {aspect} -> {snapped_l:?}"
            );

            let pillarboxed = Size {
                width: 1400,
                height: 400,
            };
            let snapped_p = snap_size(pillarboxed, aspect, SnapAxis::Both, loose());
            assert!(
                has_no_bars(snapped_p, aspect),
                "pillarbox {aspect} -> {snapped_p:?}"
            );

            let by_width = snap_size(
                Size {
                    width: 640,
                    height: 500,
                },
                aspect,
                SnapAxis::Height,
                loose(),
            );
            assert_eq!(by_width.width, 640);
            assert!(has_no_bars(by_width, aspect));

            let by_height = snap_size(
                Size {
                    width: 900,
                    height: 360,
                },
                aspect,
                SnapAxis::Width,
                loose(),
            );
            assert_eq!(by_height.height, 360);
            assert!(has_no_bars(by_height, aspect));
        }
    }

    #[test]
    fn snap_grows_other_side_before_giving_up_to_bars() {
        let bounds = Bounds {
            min_width: 300,
            min_height: 350,
            max_width: 800,
            max_height: 600,
        };
        let snapped = snap_size(
            Size {
                width: 500,
                height: 400,
            },
            WIDE,
            SnapAxis::Both,
            bounds,
        );
        assert_eq!(snapped.height, 350);
        assert!(snapped.width >= 622 && snapped.width <= 623);
        assert!(has_no_bars(snapped, WIDE));
    }

    #[test]
    fn snap_gives_way_to_minimum_sizes_when_no_barless_size_fits() {
        let bounds = Bounds {
            min_width: 500,
            min_height: 350,
            max_width: 500,
            max_height: 600,
        };
        let snapped = snap_size(
            Size {
                width: 500,
                height: 400,
            },
            WIDE,
            SnapAxis::Both,
            bounds,
        );
        assert_eq!(
            snapped,
            Size {
                width: 500,
                height: 350
            }
        );
        assert!(!has_no_bars(snapped, WIDE));
    }

    #[test]
    fn invalid_inputs_and_already_snapped_sizes_are_no_ops() {
        let stage = Size {
            width: 640,
            height: 360,
        };
        assert_eq!(snap_size(stage, 0.0, SnapAxis::Both, loose()), stage);
        assert_eq!(snap_size(stage, f64::NAN, SnapAxis::Both, loose()), stage);
        assert_eq!(snap_size(stage, WIDE, SnapAxis::Both, loose()), stage);
        assert_eq!(
            wheel_step_size(stage, WIDE, 0.0, SnapAxis::Both, loose()),
            stage
        );
        assert_eq!(
            wheel_step_size(stage, -1.0, 1.0, SnapAxis::Both, loose()),
            stage
        );
        assert!(!has_no_bars(
            Size {
                width: 0,
                height: 360
            },
            WIDE
        ));
    }

    #[test]
    fn every_width_snaps_without_bars() {
        let wide_bounds = Bounds {
            min_width: 1,
            min_height: 1,
            max_width: 4000,
            max_height: 4000,
        };
        for aspect in [WIDE, STANDARD, ANAMORPHIC_NTSC, PORTRAIT] {
            for width in 100..=1000 {
                let snapped = snap_size(
                    Size { width, height: 999 },
                    aspect,
                    SnapAxis::Height,
                    wide_bounds,
                );
                assert!(
                    has_no_bars(snapped, aspect),
                    "width {width} aspect {aspect} -> {snapped:?}"
                );
            }
        }
    }
}
