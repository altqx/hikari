/// Standard angle-delta units per mechanical mouse wheel notch.
pub const WHEEL_DELTAS_PER_STEP: f64 = 120.0;

/// Origin of a wheel scroll event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WheelSource {
    #[default]
    MouseWheel,
    Touchpad,
}

/// Normalized wheel input evaluated by [`wheel_scroll_pixels`] and [`WheelScrollRouter`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WheelInput {
    pub pixel_delta_x: f64,
    pub pixel_delta_y: f64,
    pub angle_delta_x: f64,
    pub angle_delta_y: f64,
    pub source: WheelSource,
    pub shift_held: bool,
}

impl WheelInput {
    pub const fn mouse_notch(angle_x: f64, angle_y: f64) -> Self {
        Self {
            pixel_delta_x: 0.0,
            pixel_delta_y: 0.0,
            angle_delta_x: angle_x,
            angle_delta_y: angle_y,
            source: WheelSource::MouseWheel,
            shift_held: false,
        }
    }

    pub const fn touchpad(pixel_x: f64, pixel_y: f64, angle_x: f64, angle_y: f64) -> Self {
        Self {
            pixel_delta_x: pixel_x,
            pixel_delta_y: pixel_y,
            angle_delta_x: angle_x,
            angle_delta_y: angle_y,
            source: WheelSource::Touchpad,
            shift_held: false,
        }
    }

    pub const fn with_pixel_delta(mut self, pixel_x: f64, pixel_y: f64) -> Self {
        self.pixel_delta_x = pixel_x;
        self.pixel_delta_y = pixel_y;
        self
    }

    pub const fn with_shift(mut self, shift_held: bool) -> Self {
        self.shift_held = shift_held;
        self
    }

    pub fn is_zero(&self) -> bool {
        self.angle_delta_x == 0.0
            && self.angle_delta_y == 0.0
            && self.pixel_delta_x == 0.0
            && self.pixel_delta_y == 0.0
    }
}

/// Available scroll axes for a target viewport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScrollRoom {
    pub horizontal: bool,
    pub vertical: bool,
}

impl ScrollRoom {
    pub const fn only_vertical(self) -> bool {
        self.vertical && !self.horizontal
    }
}

/// Computes pixel scroll distances for `input` given `line_height`, `wheel_scroll_lines`, and `room`.
///
/// Wayland mouse wheels also report a synthetic `pixel_delta`, so only [`WheelSource::Touchpad`]
/// uses `pixel_delta`; mouse wheels always convert `angle_delta` into `wheel_scroll_lines * line_height`.
/// When only vertical room is available and `shift_held` is true, a sideways delta scrolls vertically.
pub fn wheel_scroll_pixels(
    input: WheelInput,
    line_height: f64,
    wheel_scroll_lines: f64,
    room: ScrollRoom,
) -> (f64, f64) {
    let has_pixel = input.pixel_delta_x != 0.0 || input.pixel_delta_y != 0.0;
    let touchpad = has_pixel && input.source == WheelSource::Touchpad;
    let (mut x, mut y) = if touchpad {
        (input.pixel_delta_x, input.pixel_delta_y)
    } else {
        let scale = (wheel_scroll_lines * line_height) / WHEEL_DELTAS_PER_STEP;
        (input.angle_delta_x * scale, input.angle_delta_y * scale)
    };
    if room.only_vertical() && y == 0.0 && input.shift_held {
        y = x;
        x = 0.0;
    }
    (x, y)
}

/// One scroll axis of a [`ScrollTarget`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScrollAxis {
    pub origin: f64,
    pub content_size: f64,
    pub viewport_size: f64,
    pub leading_margin: f64,
    pub trailing_margin: f64,
    pub position: f64,
}

impl ScrollAxis {
    pub fn first(&self) -> f64 {
        self.origin - self.leading_margin
    }

    pub fn last(&self) -> f64 {
        let end = self.origin + self.content_size + self.trailing_margin - self.viewport_size;
        end.max(self.first())
    }

    pub fn has_room(&self) -> bool {
        self.last() > self.first()
    }

    pub fn at_end(&self) -> bool {
        self.position >= self.last() - 1e-6
    }

    fn clamped_after(&self, rest: f64, delta_pixels: f64) -> (f64, f64) {
        let at = self.position + rest;
        let next = (at - delta_pixels).clamp(self.first(), self.last());
        (at, next)
    }
}

/// Scrollable viewport participating in [`WheelScrollRouter`] dispatch.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollTarget {
    pub id: u64,
    pub interactive: bool,
    pub allows_horizontal: bool,
    pub allows_vertical: bool,
    pub pixel_aligned: bool,
    pub horizontal: ScrollAxis,
    pub vertical: ScrollAxis,
    pub movement_started_count: usize,
    pub movement_ended_count: usize,
}

impl ScrollTarget {
    pub fn vertical(
        id: u64,
        viewport_height: f64,
        content_height: f64,
        pixel_aligned: bool,
    ) -> Self {
        Self {
            id,
            interactive: true,
            allows_horizontal: false,
            allows_vertical: true,
            pixel_aligned,
            horizontal: ScrollAxis::default(),
            vertical: ScrollAxis {
                origin: 0.0,
                content_size: content_height,
                viewport_size: viewport_height,
                leading_margin: 0.0,
                trailing_margin: 0.0,
                position: 0.0,
            },
            movement_started_count: 0,
            movement_ended_count: 0,
        }
    }

    pub fn set_position(&mut self, x: f64, y: f64) {
        if self.pixel_aligned {
            self.horizontal.position = x.round();
            self.vertical.position = y.round();
        } else {
            self.horizontal.position = x;
            self.vertical.position = y;
        }
    }
}

/// Routes wheel events through nested scrollable targets while carrying sub-pixel remainders.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WheelScrollRouter {
    last_target_id: Option<u64>,
    rest_x: f64,
    rest_y: f64,
}

impl WheelScrollRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.last_target_id = None;
        self.rest_x = 0.0;
        self.rest_y = 0.0;
    }

    /// Attempts to scroll a single `target`; returns `true` when the target consumed the event.
    pub fn scroll_target(
        &mut self,
        target: &mut ScrollTarget,
        input: WheelInput,
        line_height: f64,
        wheel_scroll_lines: f64,
    ) -> bool {
        if !target.interactive || input.is_zero() {
            return false;
        }
        let (rest_x, rest_y) = if self.last_target_id == Some(target.id) {
            (self.rest_x, self.rest_y)
        } else {
            (0.0, 0.0)
        };
        let room = ScrollRoom {
            horizontal: target.allows_horizontal && target.horizontal.has_room(),
            vertical: target.allows_vertical && target.vertical.has_room(),
        };
        let (px_x, px_y) = wheel_scroll_pixels(input, line_height, wheel_scroll_lines, room);
        let (at_x, next_x) = if room.horizontal {
            target.horizontal.clamped_after(rest_x, px_x)
        } else {
            let at = target.horizontal.position + rest_x;
            (at, at)
        };
        let (at_y, next_y) = if room.vertical {
            target.vertical.clamped_after(rest_y, px_y)
        } else {
            let at = target.vertical.position + rest_y;
            (at, at)
        };
        if next_x == at_x && next_y == at_y {
            return false;
        }

        target.movement_started_count += 1;
        let final_x = if next_x != at_x {
            next_x
        } else {
            target.horizontal.position
        };
        let final_y = if next_y != at_y {
            next_y
        } else {
            target.vertical.position
        };
        target.set_position(final_x, final_y);
        self.last_target_id = Some(target.id);
        self.rest_x = next_x - target.horizontal.position;
        self.rest_y = next_y - target.vertical.position;
        target.movement_ended_count += 1;
        true
    }

    /// Dispatches `input` across `targets` ordered innermost-first, returning the consuming target id.
    pub fn dispatch_chain(
        &mut self,
        targets: &mut [ScrollTarget],
        input: WheelInput,
        line_height: f64,
        wheel_scroll_lines: f64,
    ) -> Option<u64> {
        for target in targets {
            if self.scroll_target(target, input, line_height, wheel_scroll_lines) {
                return Some(target.id);
            }
        }
        None
    }
}
