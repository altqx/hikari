use hikari_seams::{
    SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderStatus, SubtitleRenderer,
    SubtitleSurface,
};
use hikari_vsfiltermod::{LIBRARY_ENV, VsFilterModRendererFactory};
use std::path::PathBuf;

const W: u32 = 640;
const H: u32 = 360;

const BOX_SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H000000FF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.29,0:00:02.00,Default,,0,0,0,,{\\pos(100,100)\\p1}m 0 0 l 128 0 128 128 0 128\n";

fn renderer() -> Box<dyn SubtitleRenderer> {
    let path = std::env::var_os(LIBRARY_ENV)
        .map(PathBuf::from)
        .expect("fork-library tests need HIKARI_VSFILTERMOD set to the fork's CSRI library");
    let factory = VsFilterModRendererFactory::load(&path).expect("load the fork library");
    let mut r = hikari_seams::SubtitleRendererFactory::create(&factory).expect("renderer");
    r.configure(&SubtitleRenderConfig {
        frame_width: W,
        frame_height: H,
        storage_width: W,
        storage_height: H,
        ..SubtitleRenderConfig::default()
    })
    .expect("configure");
    r.set_script(BOX_SCRIPT.as_bytes()).expect("script");
    r
}

fn pixel(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

fn contains(outer: SubtitleDirtyRect, x: u32, y: u32, w: u32, h: u32) -> bool {
    outer.x <= x
        && outer.y <= y
        && outer.x + outer.width >= x + w
        && outer.y + outer.height >= y + h
}

#[test]
fn box_renders_stays_unchanged_and_clears_through_the_dirty_rect() {
    let mut r = renderer();
    let mut buf = vec![0u8; (W * H * 4) as usize];
    let mut surface = SubtitleSurface {
        width: W,
        height: H,
        stride_bytes: (W * 4) as usize,
        rgba8_premul: &mut buf,
    };

    let first = r
        .render_into(290, None, &mut surface)
        .expect("render at start");
    let SubtitleRenderStatus::Rendered {
        drawn_bounds,
        upload_rect,
        ..
    } = first
    else {
        panic!("the event starting at 290 ms is not drawn at 290 ms: {first:?}");
    };
    assert!(
        contains(drawn_bounds, 100, 100, 128, 128),
        "{drawn_bounds:?}"
    );
    assert!(
        contains(
            SubtitleDirtyRect {
                x: 96,
                y: 96,
                width: 136,
                height: 136
            },
            drawn_bounds.x,
            drawn_bounds.y,
            drawn_bounds.width,
            drawn_bounds.height
        ),
        "{drawn_bounds:?}"
    );
    assert_eq!(pixel(surface.rgba8_premul, W, 150, 150), [255, 0, 0, 255]);
    assert_eq!(pixel(surface.rgba8_premul, W, 20, 20), [0, 0, 0, 0]);

    let again = r
        .render_into(1000, Some(upload_rect), &mut surface)
        .expect("render again");
    assert_eq!(again, SubtitleRenderStatus::Unchanged);

    let after = r
        .render_into(2500, Some(upload_rect), &mut surface)
        .expect("render after");
    assert_eq!(
        after,
        SubtitleRenderStatus::Empty {
            cleared_rect: Some(upload_rect)
        }
    );
    assert!(
        surface.rgba8_premul.iter().all(|&b| b == 0),
        "the box was not cleared"
    );

    let back = r
        .render_into(1000, None, &mut surface)
        .expect("render back");
    assert!(
        matches!(back, SubtitleRenderStatus::Rendered { .. }),
        "{back:?}"
    );
    assert_eq!(pixel(surface.rgba8_premul, W, 150, 150), [255, 0, 0, 255]);
}

#[test]
fn window_offsets_the_drawing_into_a_smaller_surface() {
    let mut r = renderer();
    r.configure(&SubtitleRenderConfig {
        frame_width: W,
        frame_height: H,
        storage_width: W,
        storage_height: H,
        window: Some(SubtitleDirtyRect {
            x: 200,
            y: 120,
            width: 100,
            height: 80,
        }),
        ..SubtitleRenderConfig::default()
    })
    .expect("configure window");
    let mut buf = vec![0u8; 100 * 80 * 4];
    let mut surface = SubtitleSurface {
        width: 100,
        height: 80,
        stride_bytes: 400,
        rgba8_premul: &mut buf,
    };
    let status = r
        .render_into(1000, None, &mut surface)
        .expect("render window");
    let SubtitleRenderStatus::Rendered { drawn_bounds, .. } = status else {
        panic!("nothing drawn in the window: {status:?}");
    };
    assert_eq!((drawn_bounds.x, drawn_bounds.y), (0, 0));
    assert_eq!(pixel(surface.rgba8_premul, 100, 20, 50), [255, 0, 0, 255]);
    assert_eq!(pixel(surface.rgba8_premul, 100, 60, 50), [0, 0, 0, 0]);
}
