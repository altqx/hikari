use hikari_i18n::{FluentArgs, I18n};
use hikari_theme::Colour;

/// Timing breakdown recorded for one presented video frame in the Render Cost HUD.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderCostSample {
    pub frame: i64,
    pub decode_ms: f64,
    pub subtitle_ms: f64,
    pub composite_ms: f64,
    pub total_ms: f64,
    pub dropped: bool,
}

/// State of the toggleable per-frame Render Cost overlay (`GLOBAL_VIDEO_RENDER_COST`).
#[derive(Clone, Debug, Default)]
pub struct RenderCostOverlayState {
    visible: bool,
    latest: Option<RenderCostSample>,
    frames_recorded: u64,
}

impl RenderCostOverlayState {
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub fn toggle(&mut self) -> bool {
        self.visible = !self.visible;
        self.visible
    }

    pub fn record(&mut self, sample: RenderCostSample) {
        self.latest = Some(sample);
        self.frames_recorded = self.frames_recorded.saturating_add(1);
    }

    pub fn latest(&self) -> Option<RenderCostSample> {
        self.latest
    }

    pub fn frames_recorded(&self) -> u64 {
        self.frames_recorded
    }

    /// Formats the HUD readout text using the localized `video-render-cost` title and frame ms.
    pub fn formatted_text(&self, i18n: &I18n) -> String {
        let heading = i18n.get("video-render-cost");
        match self.latest {
            Some(s) => {
                let mut args = FluentArgs::new();
                args.set("arg1", heading.into_owned());
                args.set("arg2", s.frame.to_string());
                args.set("arg3", format!("{:.2}", s.total_ms));
                args.set("arg4", format!("{:.2}", s.decode_ms));
                args.set("arg5", format!("{:.2}", s.subtitle_ms));
                args.set("arg6", format!("{:.2}", s.composite_ms));
                i18n.format("video-render-cost-readout", &args)
            }
            None => heading.into_owned(),
        }
    }
}

/// Inline Jump-To time/frame input state in the video transport row (`GLOBAL_JUMP_TO`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpToFieldState {
    visible: bool,
    focused: bool,
    text: String,
    selected_text: String,
    error: Option<String>,
}

impl JumpToFieldState {
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn has_focus(&self) -> bool {
        self.focused
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selected_text(&self) -> &str {
        &self.selected_text
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Opens the inline Jump-To field prefilled and selected with `current_timecode`.
    pub fn open(&mut self, current_timecode: &str) {
        self.visible = true;
        self.focused = true;
        self.text = current_timecode.to_owned();
        self.selected_text = current_timecode.to_owned();
        self.error = None;
    }

    /// Replaces any selected text with `input` (or appends when nothing is selected).
    pub fn type_text(&mut self, input: &str) {
        if !self.selected_text.is_empty() {
            self.text.clear();
            self.selected_text.clear();
        }
        self.text.push_str(input);
    }

    pub fn backspace(&mut self) {
        if self.selected_text.is_empty() {
            self.text.pop();
        } else {
            self.text.clear();
            self.selected_text.clear();
        }
        self.error = None;
    }

    pub fn cancel(&mut self) {
        self.visible = false;
        self.focused = false;
        self.selected_text.clear();
        self.error = None;
    }

    /// Parses the typed frame/offset/timecode and closes on success, or records the localized
    /// `video-not-a-time-or-frame` error while keeping the field open.
    pub fn submit(
        &mut self,
        current_frame: i64,
        frame_count: i64,
        fps: f64,
        current_timecode: &str,
        i18n: &I18n,
    ) -> Result<i64, String> {
        let max_frame = frame_count.saturating_sub(1).max(0);
        match parse_jump_target(&self.text, current_frame, fps) {
            Some(target) => {
                let clamped = target.clamp(0, max_frame);
                self.visible = false;
                self.focused = false;
                self.selected_text.clear();
                self.error = None;
                Ok(clamped)
            }
            None => {
                let mut args = FluentArgs::new();
                args.set("arg1", self.text.trim().to_owned());
                args.set("arg2", current_timecode.to_owned());
                let mut msg = String::new();
                if !i18n.format_into("video-not-a-time-or-frame", &args, &mut msg) {
                    msg = format!(
                        "Not a time or frame: {}. Try {} or a frame number.",
                        self.text.trim(),
                        current_timecode
                    );
                }
                self.error = Some(msg.clone());
                Err(msg)
            }
        }
    }
}

/// Parses a Jump-To target (`+3f`, `-2f`, `0`, `120`, `0:01:23.45`, `1:23`) into a frame index.
pub fn parse_jump_target(raw: &str, current_frame: i64, fps: f64) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(delta_str) = trimmed
        .strip_suffix('f')
        .or_else(|| trimmed.strip_suffix('F'))
    {
        if delta_str.starts_with('+') || delta_str.starts_with('-') {
            let delta: i64 = delta_str.parse().ok()?;
            return Some(current_frame.saturating_add(delta));
        }
        return delta_str.parse::<i64>().ok().filter(|&v| v >= 0);
    }
    if let Ok(frame) = trimmed.parse::<i64>() {
        return (frame >= 0).then_some(frame);
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let (h, m, s_part) = if parts.len() == 3 {
        (
            parts[0].parse::<i64>().ok()?,
            parts[1].parse::<i64>().ok()?,
            parts[2],
        )
    } else {
        (0, parts[0].parse::<i64>().ok()?, parts[1])
    };
    if h < 0 || !(0..60).contains(&m) {
        return None;
    }
    let (secs, ms_frac) = if let Some((s, frac)) = s_part.split_once('.') {
        let sv: i64 = s.parse().ok()?;
        if frac.is_empty() || frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let fv = match frac.len() {
            1 => frac.parse::<i64>().ok()? * 100,
            2 => frac.parse::<i64>().ok()? * 10,
            3 => frac.parse::<i64>().ok()?,
            _ => return None,
        };
        (sv, fv)
    } else {
        (s_part.parse::<i64>().ok()?, 0)
    };
    if !(0..60).contains(&secs) {
        return None;
    }
    let total_ms = h
        .checked_mul(3_600_000)?
        .checked_add(m.checked_mul(60_000)?)?
        .checked_add(secs.checked_mul(1_000)?)?
        .checked_add(ms_frac)?;
    let rate = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        24_000.0 / 1_001.0
    };
    Some(((total_ms as f64) * rate / 1_000.0).round() as i64)
}

/// Formats a millisecond position as `H:MM:SS.cc` for the Video transport timecode button.
pub fn format_video_timecode(ms: i64) -> String {
    let clamped = ms.max(0);
    let cs = (clamped / 10) % 100;
    let secs = (clamped / 1_000) % 60;
    let mins = (clamped / 60_000) % 60;
    let hours = clamped / 3_600_000;
    format!("{hours}:{mins:02}:{secs:02}.{cs:02}")
}

/// Live theme-tinted descriptor for a single transport button icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportIconDescriptor {
    pub id: &'static str,
    pub role: &'static str,
    pub accessible_name: String,
    pub tint: Colour,
}

/// Resolves the 5 transport button icons tinted with the current theme foreground `tint`.
pub fn build_transport_icons(
    playing: bool,
    tint: Colour,
    i18n: &I18n,
) -> [TransportIconDescriptor; 5] {
    [
        TransportIconDescriptor {
            id: "playPause",
            role: if playing { "media-pause" } else { "media-play" },
            accessible_name: i18n
                .get(if playing { "video-pause" } else { "video-play" })
                .into_owned(),
            tint,
        },
        TransportIconDescriptor {
            id: "playActualLine",
            role: "play-line",
            accessible_name: i18n.get("video-play-the-current-line").into_owned(),
            tint,
        },
        TransportIconDescriptor {
            id: "stopVideo",
            role: "media-stop",
            accessible_name: i18n.get("video-stop").into_owned(),
            tint,
        },
        TransportIconDescriptor {
            id: "previousFrame",
            role: "frame-previous",
            accessible_name: i18n.get("video-previous-frame").into_owned(),
            tint,
        },
        TransportIconDescriptor {
            id: "nextFrame",
            role: "frame-next",
            accessible_name: i18n.get("video-next-frame").into_owned(),
            tint,
        },
    ]
}
