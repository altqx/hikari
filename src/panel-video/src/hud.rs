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
