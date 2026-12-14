use std::sync::Arc;

use gpui::RenderImage;
use hikari_video::overlay::{RenderSnapshot, composite_overlay_plain};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

const SKY: [(f32, [u8; 3]); 3] = [
    (0.0, [0x41, 0x56, 0x6B]),
    (0.55, [0x7A, 0x8C, 0x78]),
    (1.0, [0xC7, 0xA2, 0x7A]),
];

fn sky(t: f32) -> [u8; 3] {
    let upper = SKY
        .iter()
        .position(|(stop, _)| *stop >= t)
        .unwrap_or(SKY.len() - 1)
        .max(1);
    let (a, ca) = SKY[upper - 1];
    let (b, cb) = SKY[upper];
    let f = ((t - a) / (b - a)).clamp(0.0, 1.0);
    std::array::from_fn(|i| (ca[i] as f32 + (cb[i] as f32 - ca[i] as f32) * f).round() as u8)
}

fn script(text: &str, width: u32, height: u32) -> String {
    format!(
        "[Script Info]\r\nPlayResX: {width}\r\nPlayResY: {height}\r\nScaledBorderAndShadow: Yes\r\nScriptType: v4.00+\r\n\
         WrapStyle: 0\r\n[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
         Style: Default,Arial,{size},&H00FFFFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,2,1,2,\
         10,10,{margin},1\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, \
         Effect, Text\r\nDialogue: 0,0:00:00.00,1:00:00.00,Default,,0000,0000,0000,,{text}\r\n",
        size = height / 6,
        margin = height / 9,
    )
}

/// Qt's `Application::sampleFrame`: `text` drawn by libass over a sky gradient, for Getting started › Video and audio.
pub fn libass_sample_frame(text: &str, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let (w, h) = (width as usize, height as usize);
    let mut bgra = vec![0u8; w * h * 4];
    let length = (w * w + h * h) as f32;
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = sky((x * w + y * h) as f32 / length);
            let i = (y * w + x) * 4;
            bgra[i..i + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    if let Some(mut renderer) = hikari_libass::try_new_renderer() {
        let snapshot = RenderSnapshot {
            script: script(text, width, height).into_bytes(),
            fonts: Vec::new(),
            default_family: String::new(),
            system_fonts: true,
        };
        if renderer.prepare(snapshot).is_ok()
            && let Ok(frame) = renderer.render(1_000_000, width as i32, height as i32)
        {
            composite_overlay_plain(&frame, &mut bgra, w, h, w * 4);
        }
    }
    let image = RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(image)])))
}
