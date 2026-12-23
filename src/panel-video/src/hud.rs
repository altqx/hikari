use hikari_i18n::{FluentArgs, I18n};
use hikari_theme::Colour;
use hikari_video::overlay::RenderCost;

/// The lines drawn over the video while "Render cost" is on.
pub fn render_cost_lines(cost: Option<&RenderCost>, i18n: &I18n) -> Vec<String> {
    let Some(cost) = cost else {
        return vec![i18n.get("video-no-subtitles-on-this-frame").into_owned()];
    };
    let line = |id: &str, values: &[String]| {
        let mut args = FluentArgs::new();
        for (name, value) in ["arg1", "arg2", "arg3"].into_iter().zip(values) {
            args.set(name, value.clone());
        }
        i18n.format(id, &args)
    };
    let ms = cost.milliseconds;
    let ms = if ms < 10.0 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    };
    let mut lines = vec![line("video-subtitles-drawn-in-ms", &[ms])];
    if cost.counted {
        lines.push(line(
            "video-event-s-bitmap-s-mpx",
            &[
                cost.events.to_string(),
                cost.images.to_string(),
                format!("{:.2}", cost.area as f64 / 1e6),
            ],
        ));
        if cost.blurred > 0 || cost.vector_clips > 0 {
            lines.push(line(
                "video-with-blur-with-a-vector",
                &[cost.blurred.to_string(), cost.vector_clips.to_string()],
            ));
        }
    }
    lines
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
