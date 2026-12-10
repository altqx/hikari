use hikari_bridge_guard::{Panicked, guard};

#[cxx::bridge(namespace = "hikari::rust::video_panel_fit")]
mod ffi {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Size {
        width: i32,
        height: i32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Bounds {
        min_width: i32,
        min_height: i32,
        max_width: i32,
        max_height: i32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum SnapAxis {
        Both,
        Width,
        Height,
    }

    extern "Rust" {
        /// hikari::application::visual::stageHasNoBars: true when stage fits aspect without bars.
        fn has_no_bars(stage: Size, aspect: f64) -> Result<bool>;
        /// hikari::application::visual::snapPanelPicture: snaps stage to aspect along axis within bounds.
        fn snap_size(stage: Size, aspect: f64, axis: SnapAxis, bounds: Bounds) -> Result<Size>;
        /// hikari::application::visual::wheelStepPanelPicture: steps displayed size by 12.5 % per notch.
        fn wheel_step_size(
            displayed: Size,
            aspect: f64,
            notches: f64,
            axis: SnapAxis,
            bounds: Bounds,
        ) -> Result<Size>;
    }
}

fn to_size(size: ffi::Size) -> hikari_video_panel_fit::Size {
    hikari_video_panel_fit::Size {
        width: size.width,
        height: size.height,
    }
}

fn from_size(size: hikari_video_panel_fit::Size) -> ffi::Size {
    ffi::Size {
        width: size.width,
        height: size.height,
    }
}

fn to_bounds(bounds: ffi::Bounds) -> hikari_video_panel_fit::Bounds {
    hikari_video_panel_fit::Bounds {
        min_width: bounds.min_width,
        min_height: bounds.min_height,
        max_width: bounds.max_width,
        max_height: bounds.max_height,
    }
}

fn to_axis(axis: ffi::SnapAxis) -> hikari_video_panel_fit::SnapAxis {
    match axis {
        ffi::SnapAxis::Width => hikari_video_panel_fit::SnapAxis::Width,
        ffi::SnapAxis::Height => hikari_video_panel_fit::SnapAxis::Height,
        _ => hikari_video_panel_fit::SnapAxis::Both,
    }
}

fn has_no_bars(stage: ffi::Size, aspect: f64) -> Result<bool, Panicked> {
    guard(|| hikari_video_panel_fit::has_no_bars(to_size(stage), aspect))
}

fn snap_size(
    stage: ffi::Size,
    aspect: f64,
    axis: ffi::SnapAxis,
    bounds: ffi::Bounds,
) -> Result<ffi::Size, Panicked> {
    guard(|| {
        from_size(hikari_video_panel_fit::snap_size(
            to_size(stage),
            aspect,
            to_axis(axis),
            to_bounds(bounds),
        ))
    })
}

fn wheel_step_size(
    displayed: ffi::Size,
    aspect: f64,
    notches: f64,
    axis: ffi::SnapAxis,
    bounds: ffi::Bounds,
) -> Result<ffi::Size, Panicked> {
    guard(|| {
        from_size(hikari_video_panel_fit::wheel_step_size(
            to_size(displayed),
            aspect,
            notches,
            to_axis(axis),
            to_bounds(bounds),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDS: ffi::Bounds = ffi::Bounds {
        min_width: 100,
        min_height: 80,
        max_width: 2000,
        max_height: 1500,
    };

    #[test]
    fn the_bridge_forwards_step_and_snap() {
        let aspect = 9.0 / 16.0;
        let start = ffi::Size {
            width: 640,
            height: 360,
        };
        assert_eq!(has_no_bars(start, aspect), Ok(true));
        assert_eq!(
            wheel_step_size(start, aspect, 1.0, ffi::SnapAxis::Both, BOUNDS),
            Ok(ffi::Size {
                width: 720,
                height: 405
            })
        );
        assert_eq!(
            snap_size(
                ffi::Size {
                    width: 640,
                    height: 500
                },
                aspect,
                ffi::SnapAxis::Height,
                BOUNDS
            ),
            Ok(start)
        );
    }
}
