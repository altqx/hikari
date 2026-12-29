use hikari_i18n::{FluentArgs, I18n};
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
