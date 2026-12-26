#![cfg(feature = "vcpkg")]

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_fonts::reload_subtitle_fonts;
use hikari_libass::renderer::{LibassRenderer, library_version};
use hikari_libass::sys;
use hikari_subtitle::{SectionKind, encode_ass_attachment};
use hikari_video::overlay::{
    FontLease, OverlayFrame, OverlayPixels, PixelOrder, PixelRect, RenderError, RenderSnapshot,
    blend_ass_bitmap_plain, overlay_bounds,
};
use hikari_video::selection::SubtitleRendererSelection;
use hikari_video::subtitle_render::{
    FontDiagnostic, SubtitleAtlas, SubtitleAtlasStatus, SubtitleRenderConfig, SubtitleRenderStatus,
    SubtitleRendererPort, SubtitleSurface,
};
use std::ffi::{CString, c_char, c_int};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use std::{fs, ptr, thread};

static SYSTEM_FONTS: RwLock<()> = RwLock::new(());

const TEST_FONT_FAMILY: &str = "ForkTest Sym0020";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn fork_fixture(name: &str) -> Arc<[u8]> {
    let path = repo_root().join("tests/fixtures/libass-fork").join(name);
    fs::read(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
        .into()
}

fn test_font() -> Arc<[u8]> {
    fork_fixture("forktest-sym0020.ttf")
}

fn script_of(events: &str) -> Vec<u8> {
    format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 96\nPlayResY: 64\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
         Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
         MarginV, Encoding\n\
         Style: D,{TEST_FONT_FAMILY},20,&H0030A0E0,&H000000FF,&H00000000,&H00000000,0,0,0,0,\
         100,100,0,0,1,0,0,7,0,0,0,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         {events}"
    )
    .into_bytes()
}

const DRAWING_EVENT: &str =
    "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{\\pos(10,10)\\p1}m 0 0 l 50 0 40 30 0 40{\\p0}\n";

fn snapshot(events: &str) -> RenderSnapshot {
    RenderSnapshot {
        script: script_of(events),
        fonts: vec![FontLease {
            family: TEST_FONT_FAMILY.to_owned(),
            bytes: test_font(),
        }],
        default_family: TEST_FONT_FAMILY.to_owned(),
        system_fonts: false,
    }
}

fn heavy_test_script(res_x: i32, res_y: i32, primary: &str) -> String {
    let mut s = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {res_x}\nPlayResY: {res_y}\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
         Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
         MarginV, Encoding\n\
         Style: Sign,{TEST_FONT_FAMILY},36,{primary},&H000000FF,&H00101010,&H80000000,0,0,0,0,\
         100,100,0,0,1,2,1,5,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.50,0:00:09.50,Sign,,0,0,0,,{{\\move(80,80,560,280)\\frz12\\blur2}}Rotating karaoke line\n"
    );
    for i in 0..8 {
        let x = 60 + i * 70;
        let y = 50 + (i % 3) * 90;
        let start = i;
        let end = i + 3;
        s.push_str(&format!(
            "Dialogue: 1,0:00:0{start}.00,0:00:0{end}.00,Sign,,0,0,0,,{{\\pos({x},{y})\\blur1\\p1}}m 0 0 l 60 0 60 30 0 30{{\\p0}}\n"
        ));
    }
    s
}

fn legacy_reference_render(
    script: &[u8],
    font: &[u8],
    ms: i64,
    width: i32,
    height: i32,
) -> Vec<u8> {
    // SAFETY: self-contained libass lifecycle in test helper.
    unsafe {
        let lib = sys::ass_library_init();
        assert!(!lib.is_null());
        sys::hikari_libass_silence_logs(lib);
        sys::ass_set_extract_fonts(lib, 0);
        let c_fam = CString::new(TEST_FONT_FAMILY).expect("cstr");
        sys::ass_add_font(
            lib,
            c_fam.as_ptr(),
            font.as_ptr().cast::<c_char>(),
            font.len() as c_int,
        );
        let r = sys::ass_renderer_init(lib);
        assert!(!r.is_null());
        sys::ass_set_fonts(
            r,
            ptr::null(),
            c_fam.as_ptr(),
            sys::ASS_FONTPROVIDER_NONE,
            ptr::null(),
            1,
        );
        sys::ass_set_frame_size(r, width, height);
        sys::ass_set_storage_size(r, width, height);
        let mut copy = script.to_vec();
        let track = sys::ass_read_memory(
            lib,
            copy.as_mut_ptr().cast::<c_char>(),
            copy.len(),
            ptr::null(),
        );
        assert!(!track.is_null());
        let mut change = 0;
        let mut img_ptr = sys::ass_render_frame(r, track, ms, &mut change);
        let stride = width as usize * 4;
        let mut out = vec![0u8; stride * height as usize];
        while !img_ptr.is_null() {
            let img = &*img_ptr;
            img_ptr = img.next;
            if (img.color & 0xff) == 0xff || img.w <= 0 || img.h <= 0 || img.bitmap.is_null() {
                continue;
            }
            let x0 = 0.max(img.dst_x);
            let y0 = 0.max(img.dst_y);
            let x1 = width.min(img.dst_x + img.w);
            let y1 = height.min(img.dst_y + img.h);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let w = (x1 - x0) as usize;
            let h = (y1 - y0) as usize;
            let s_stride = img.stride as usize;
            let s_off = (y0 - img.dst_y) as usize * s_stride + (x0 - img.dst_x) as usize;
            let src = std::slice::from_raw_parts(img.bitmap.add(s_off), (h - 1) * s_stride + w);
            let d_off = y0 as usize * stride + x0 as usize * 4;
            blend_ass_bitmap_plain(
                &mut out[d_off..],
                stride,
                src,
                s_stride,
                w,
                h,
                img.color,
                PixelOrder::Bgra,
            );
        }
        sys::ass_free_track(track);
        sys::ass_renderer_done(r);
        sys::ass_library_done(lib);
        out
    }
}

fn decode_ass_attachment_bytes(lines: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = Vec::with_capacity(4);
    for line in lines {
        for &b in line {
            if !(33..=96).contains(&b) {
                continue;
            }
            chunk.push((b - 33) as u32);
            if chunk.len() == 4 {
                let v = (chunk[0] << 18) | (chunk[1] << 12) | (chunk[2] << 6) | chunk[3];
                out.push(((v >> 16) & 0xff) as u8);
                out.push(((v >> 8) & 0xff) as u8);
                out.push((v & 0xff) as u8);
                chunk.clear();
            }
        }
    }
    if chunk.len() == 2 {
        let v = (chunk[0] << 18) | (chunk[1] << 12);
        out.push(((v >> 16) & 0xff) as u8);
    } else if chunk.len() == 3 {
        let v = (chunk[0] << 18) | (chunk[1] << 12) | (chunk[2] << 6);
        out.push(((v >> 16) & 0xff) as u8);
        out.push(((v >> 8) & 0xff) as u8);
    }
    out
}

fn with_embedded_font(events: &str, font: &[u8], name: &str) -> String {
    let mut fonts = format!("[Fonts]\nfontname: {name}\n");
    for line in encode_ass_attachment(font) {
        fonts.push_str(std::str::from_utf8(&line).expect("ascii uuencode"));
        fonts.push('\n');
    }
    let mut script = String::from_utf8(script_of(events)).expect("utf8");
    let at = script.find("[Events]").expect("[Events]");
    script.insert_str(at, &format!("{fonts}\n"));
    script
}

#[test]
fn drawing_matches_the_cpu_reference() {
    assert!(library_version() >= 0x0170_5050);
    let mut renderer = LibassRenderer::new();
    renderer.prepare(snapshot(DRAWING_EVENT)).expect("prepare");
    let frame = renderer.render(1_000_000, 96, 64).expect("render");
    assert!(!frame.empty);
    let px = frame.pixels.as_slice();
    let sample = &px[20 * frame.stride + 30 * 4..20 * frame.stride + 30 * 4 + 4];
    assert_ne!(sample[..3], [0, 0, 0]);

    let ref_path = repo_root().join("tests/references/runner-libass-drawing.png");
    let ref_img = image::open(&ref_path)
        .unwrap_or_else(|e| panic!("cannot open {}: {e}", ref_path.display()))
        .to_rgba8();
    assert_eq!(ref_img.width(), 96);
    assert_eq!(ref_img.height(), 64);

    let mut max_diff = 0u8;
    for y in 0..64usize {
        for x in 0..96usize {
            let p = &px[y * frame.stride + x * 4..y * frame.stride + x * 4 + 4];
            let got = [p[2], p[1], p[0]];
            let want = ref_img.get_pixel(x as u32, y as u32).0;
            for c in 0..3 {
                max_diff = max_diff.max(got[c].abs_diff(want[c]));
            }
        }
    }
    assert!(
        max_diff <= 1,
        "max channel diff vs runner-libass-drawing.png was {max_diff}"
    );
}

#[test]
fn overlays_appear_and_disappear_with_their_events() {
    let mut renderer = LibassRenderer::new();
    renderer
        .prepare(snapshot(
            "Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,{\\pos(10,10)}Hi\n",
        ))
        .expect("prepare");
    let before = renderer.render(500_000, 96, 64).expect("before");
    assert!(before.empty);

    let shown = renderer.render(1_500_000, 96, 64).expect("shown");
    assert!(!shown.empty);
    assert_eq!(shown.changed.len(), 1);
    let area = shown.changed[0];
    assert!(area.width > 0);

    let again = renderer.render(1_500_000, 96, 64).expect("again");
    assert!(again.changed.is_empty());
    assert_eq!(again.pixels, shown.pixels);
    assert!(again.pixels.same_buffer(&shown.pixels));

    let after = renderer.render(2_500_000, 96, 64).expect("after");
    assert!(after.empty);
    assert_eq!(after.changed, vec![area]);
    assert!(after.pixels.as_slice().iter().all(|&b| b == 0));
}

#[test]
fn resizing_repaints_everything() {
    let mut renderer = LibassRenderer::new();
    renderer.prepare(snapshot(DRAWING_EVENT)).expect("prepare");
    renderer.render(1_000_000, 96, 64).expect("first");
    let bigger = renderer.render(1_000_000, 192, 128).expect("bigger");
    assert_eq!(bigger.width, 192);
    assert_eq!(bigger.stride, 192 * 4);
    assert_eq!(bigger.changed, vec![PixelRect::new(0, 0, 192, 128)]);
}

#[test]
fn font_leases_live_until_the_context_is_replaced() {
    let mut renderer = LibassRenderer::new();
    let font = test_font();
    let watch = Arc::downgrade(&font);
    renderer
        .prepare(RenderSnapshot {
            script: script_of(DRAWING_EVENT),
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: font,
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("first prepare");
    assert!(watch.upgrade().is_some());

    let generation = renderer
        .prepare(snapshot(DRAWING_EVENT))
        .expect("second prepare");
    assert_eq!(generation, 2);
    assert!(watch.upgrade().is_none());
    let frame = renderer.render(1_000_000, 96, 64).expect("render");
    assert_eq!(frame.generation, 2);
}

#[test]
fn explicit_errors() {
    let mut renderer = LibassRenderer::new();
    assert_eq!(
        renderer.render(0, 96, 64).unwrap_err(),
        RenderError::NoSnapshot
    );
    renderer.prepare(snapshot(DRAWING_EVENT)).expect("prepare");
    assert_eq!(
        renderer.render(0, 0, 64).unwrap_err(),
        RenderError::InvalidSize
    );
    assert_eq!(
        renderer.render(0, 96, 100_000).unwrap_err(),
        RenderError::InvalidSize
    );
}

#[test]
fn hiding_the_original_leaves_only_the_translation() {
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 96\nPlayResY: 64\nTLMode: Yes\nTLMode Style: O\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
         Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
         MarginV, Encoding\n\
         Style: D,{TEST_FONT_FAMILY},20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,0,0,2,1\n\
         Style: O,{TEST_FONT_FAMILY},20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,8,0,0,2,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Comment: 0,0:00:00.00,0:00:05.00,O,,0,0,0,,TOP\n\
         Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,BOT\n"
    );
    let doc = load_ass(script.as_bytes()).document;
    let shown_bytes = encode_ass(
        &doc,
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    );
    let hidden_bytes = encode_ass(
        &doc,
        SaveOptions {
            renderer: true,
            hide_original_on_video: true,
        },
    );

    let count_half = |bytes: Vec<u8>| -> (usize, usize) {
        let mut r = LibassRenderer::new();
        r.prepare(RenderSnapshot {
            script: bytes,
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: test_font(),
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("prepare");
        let f = r.render(1_000_000, 96, 64).expect("render");
        let px = f.pixels.as_slice();
        let mut top = 0;
        let mut bot = 0;
        for y in 0..64usize {
            for x in 0..96usize {
                if px[y * f.stride + x * 4 + 3] > 0 {
                    if y < 32 {
                        top += 1;
                    } else {
                        bot += 1;
                    }
                }
            }
        }
        (top, bot)
    };
    let (top_shown, bot_shown) = count_half(shown_bytes);
    let (top_hidden, bot_hidden) = count_half(hidden_bytes);
    assert!(
        top_shown > 0 && bot_shown > 0,
        "both lines must draw when not hidden"
    );
    assert_eq!(top_hidden, 0, "original line must be hidden");
    assert!(bot_hidden > 0, "translation line must remain visible");
}

#[test]
fn vector_clips_match_serial_rendering_across_concurrent_seeks() {
    let mut events = String::from(
        "Dialogue: 1,0:00:00.00,0:00:03.00,D,,0,0,0,,{\\pos(15,5)\\1c&HFF0000&\\clip(m 0 0 l 95 0 80 60 5 64)\\p1}m 0 0 l 60 0 60 50 0 50\n",
    );
    for i in 0..12 {
        events.push_str(&format!(
            "Dialogue: {},0:00:00.25,0:00:02.00,D,,0,0,0,,\
             {{\\move(4,4,30,20)\\frz{i}\\blur1\\bord1\\shad1\\fad(100,100)\
             \\clip(m 0 0 l 95 4 90 60 4 64)\\p1}}m 0 0 l 64 0 52 38 0 30\n",
            i % 3
        ));
    }
    let snapshot = snapshot(&events);
    let times = [249, 250, 350, 350, 351, 1999, 2000, 1100, 0, 700];
    let expected = times.map(|ms| {
        legacy_reference_render(&snapshot.script, &snapshot.fonts[0].bytes, ms, 480, 320)
    });
    assert!(expected[2].iter().any(|&p| p != 0));
    thread::scope(|scope| {
        for offset in 0..3 {
            let snapshot = snapshot.clone();
            let expected = &expected;
            scope.spawn(move || {
                let mut renderer = LibassRenderer::new();
                renderer.prepare(snapshot).expect("prepare");
                let mut held = None;
                for n in 0..times.len() {
                    let i = (offset + n) % times.len();
                    let frame = renderer.render(times[i] * 1000, 480, 320).expect("render");
                    assert!(frame.pixels.as_slice() == expected[i], "at {} ms", times[i]);
                    if n == 2 {
                        held = Some((frame, i));
                    }
                }
                let (frame, i) = held.unwrap();
                assert!(frame.pixels.as_slice() == expected[i]);
            });
        }
    });
}

#[test]
fn frames_match_legacys_composite_byte_for_byte() {
    let font = test_font();
    let script = heavy_test_script(640, 360, "&H00F0F0F0");
    for (w, h) in [(640, 360), (333, 187)] {
        let mut renderer = LibassRenderer::new();
        renderer
            .prepare(RenderSnapshot {
                script: script.as_bytes().to_vec(),
                fonts: vec![FontLease {
                    family: TEST_FONT_FAMILY.to_owned(),
                    bytes: Arc::clone(&font),
                }],
                default_family: TEST_FONT_FAMILY.to_owned(),
                system_fonts: false,
            })
            .expect("prepare");
        let mut held = Vec::new();
        let mut frames = 0;
        let mut drawn = 0;
        for ms in (0..=10_000).step_by(500) {
            frames += 1;
            let frame = renderer.render(ms * 1000, w, h).expect("render");
            let reference = legacy_reference_render(script.as_bytes(), &font, ms, w, h);
            assert_eq!(
                frame.pixels,
                OverlayPixels::from_vec(reference.clone()),
                "{w}x{h} at {ms}ms"
            );
            if !frame.empty {
                drawn += 1;
            }
            if frames % 3 == 0 {
                held.push((frame, reference));
            }
        }
        assert!(drawn > frames / 2);
        for (frame, reference) in held {
            assert_eq!(frame.pixels, OverlayPixels::from_vec(reference));
        }
    }
}

#[test]
fn qc_notes_in_script_info_draw_nothing() {
    let font = test_font();
    let plain = heavy_test_script(640, 360, "&H00F0F0F0");
    let mut notes = String::new();
    for i in 0..200 {
        notes.push_str(&format!(
            "Hikari QC Note: {i}00|TLC|0|{{\\pos(10,10)\\fs80\\c&H0000FF&}}note {i}, with a comma\\Nand a break\n"
        ));
    }
    let noted = plain.replacen("[V4+ Styles]", &format!("{notes}\n[V4+ Styles]"), 1);

    let mut without = LibassRenderer::new();
    let mut with = LibassRenderer::new();
    for (r, s) in [(&mut without, &plain), (&mut with, &noted)] {
        r.prepare(RenderSnapshot {
            script: s.as_bytes().to_vec(),
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: Arc::clone(&font),
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("prepare");
    }
    let mut drawn = 0;
    for ms in (0..=10_000).step_by(500) {
        let a = without.render(ms * 1000, 640, 360).expect("a");
        let b = with.render(ms * 1000, 640, 360).expect("b");
        assert_eq!(a.pixels, b.pixels, "at {ms} ms");
        if !a.empty {
            drawn += 1;
        }
    }
    assert!(drawn > 0);
}

#[test]
fn changed_areas_cover_every_difference_and_no_more() {
    let font = test_font();
    let mut renderer = LibassRenderer::new();
    renderer
        .prepare(RenderSnapshot {
            script: heavy_test_script(640, 360, "&H00F0F0F0").into_bytes(),
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: font,
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("prepare");
    let mut prev: Option<OverlayFrame> = None;
    for ms in (0..=10_000).step_by(250) {
        let cur = renderer.render(ms * 1000, 640, 360).expect("render");
        if let Some(ref p) = prev {
            let a = p.pixels.as_slice();
            let b = cur.pixels.as_slice();
            for y in 0..360usize {
                for x in 0..640usize {
                    let off = y * cur.stride + x * 4;
                    if a[off..off + 4] != b[off..off + 4] {
                        let covered = cur.changed.iter().any(|r| {
                            (x as i32) >= r.x
                                && (x as i32) < r.x + r.width
                                && (y as i32) >= r.y
                                && (y as i32) < r.y + r.height
                        });
                        assert!(
                            covered,
                            "diff at ({x},{y}) at {ms}ms not covered by {:?}",
                            cur.changed
                        );
                    }
                }
            }
        }
        prev = Some(cur);
    }
}

#[test]
fn an_unchanged_frame_shares_the_shown_buffer() {
    let mut renderer = LibassRenderer::new();
    renderer.prepare(snapshot(DRAWING_EVENT)).expect("prepare");
    let a = renderer.render(1_000_000, 96, 64).expect("a");
    let b = renderer.render(1_500_000, 96, 64).expect("b");
    assert!(b.changed.is_empty());
    assert!(a.pixels.same_buffer(&b.pixels));
}

#[test]
fn prepare_keeps_the_renderer_while_the_fonts_stay() {
    let _fonts_stay = SYSTEM_FONTS.read().unwrap();
    let font = test_font();
    let snap = |events: &str| RenderSnapshot {
        script: script_of(events),
        fonts: vec![FontLease {
            family: TEST_FONT_FAMILY.to_owned(),
            bytes: Arc::clone(&font),
        }],
        default_family: TEST_FONT_FAMILY.to_owned(),
        system_fonts: false,
    };
    let mut renderer = LibassRenderer::new();
    renderer.prepare(snap(DRAWING_EVENT)).expect("first");
    let id = renderer.engine_identity();
    renderer
        .prepare(snap(
            "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{\\pos(10,10)}Hi\n",
        ))
        .expect("second");
    assert_eq!(renderer.engine_identity(), id);
    assert_eq!(renderer.parsed_tracks(), 2);

    let other_font = test_font();
    renderer
        .prepare(RenderSnapshot {
            script: script_of(DRAWING_EVENT),
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: other_font,
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("new font");
    assert_ne!(renderer.engine_identity(), id);
    assert_eq!(renderer.parsed_tracks(), 1);
}

#[test]
fn edits_keep_the_renderer_while_the_fonts_stay() {
    let _fonts_stay = SYSTEM_FONTS.read().unwrap();
    let font = test_font();
    let mut renderer = LibassRenderer::new();
    let mut edit = |text: &str| {
        renderer.clear_memory_fonts();
        renderer.add_memory_font(TEST_FONT_FAMILY, &font);
        let line = format!("Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,{text}\n");
        renderer.set_script(&script_of(&line)).expect("set_script");
        renderer.engine_identity()
    };
    let first = edit("Hi");
    assert_eq!(edit("Hi there"), first);
}

#[test]
fn a_reload_of_the_system_fonts_makes_the_renderer_anew() {
    let _reloads = SYSTEM_FONTS.write().unwrap();
    let font = test_font();
    let snap = || RenderSnapshot {
        script: heavy_test_script(640, 360, "&H00F0F0F0").into_bytes(),
        fonts: vec![FontLease {
            family: TEST_FONT_FAMILY.to_owned(),
            bytes: Arc::clone(&font),
        }],
        default_family: TEST_FONT_FAMILY.to_owned(),
        system_fonts: false,
    };
    let mut renderer = LibassRenderer::new();
    renderer.prepare(snap()).expect("first");
    let engine = renderer.engine_identity();
    renderer.render(2_000_000, 640, 360).expect("render 1");
    reload_subtitle_fonts();
    assert_eq!(renderer.engine_identity(), engine);
    renderer.render(2_500_000, 640, 360).expect("render 2");
    renderer.prepare(snap()).expect("after reload");
    assert_ne!(renderer.engine_identity(), engine);
    assert_eq!(renderer.parsed_tracks(), 1);
    let frame = renderer
        .render(2_000_000, 640, 360)
        .expect("after reload render");
    assert!(!frame.changed.is_empty());

    let mut fresh = LibassRenderer::new();
    fresh.prepare(snap()).expect("fresh");
    let expected = fresh.render(2_000_000, 640, 360).expect("expected");
    assert_eq!(frame.pixels, expected.pixels);
    let engine2 = renderer.engine_identity();
    renderer.prepare(snap()).expect("same reload");
    assert_eq!(renderer.engine_identity(), engine2);
}

#[test]
fn kept_renderer_draws_edits_styles_and_resolutions_as_a_new_one() {
    let _fonts_stay = SYSTEM_FONTS.read().unwrap();
    let font = test_font();
    let snap = |script: &str| RenderSnapshot {
        script: script.as_bytes().to_vec(),
        fonts: vec![FontLease {
            family: TEST_FONT_FAMILY.to_owned(),
            bytes: Arc::clone(&font),
        }],
        default_family: TEST_FONT_FAMILY.to_owned(),
        system_fonts: false,
    };
    let base = heavy_test_script(640, 360, "&H00F0F0F0");
    let edited = base.replace("Rotating karaoke line", "Edited karaoke text!!");
    let scripts = [
        ("base", base.clone()),
        ("edited text", edited),
        ("base again", base),
        ("style colour", heavy_test_script(640, 360, "&H000000FF")),
        (
            "script resolution",
            heavy_test_script(1280, 720, "&H00F0F0F0"),
        ),
    ];
    let mut kept = LibassRenderer::new();
    let mut drawn = Vec::new();
    for (what, script) in &scripts {
        kept.prepare(snap(script)).expect(what);
        if drawn.len() == 2 {
            assert_eq!(kept.parsed_tracks(), 2, "base should hit cache");
        }
        let mut fresh = LibassRenderer::new();
        fresh.prepare(snap(script)).expect(what);
        let mut all = Vec::new();
        for ms in [1_500i64, 4_200, 6_000] {
            let a = kept.render(ms * 1000, 640, 360).expect("a");
            let b = fresh.render(ms * 1000, 640, 360).expect("b");
            assert_eq!(a.pixels, b.pixels, "{what} at {ms}ms");
            all.extend_from_slice(a.pixels.as_slice());
        }
        drawn.push(all);
    }
    assert_eq!(drawn[2], drawn[0]);
    for i in [1usize, 3, 4] {
        assert_ne!(drawn[i], drawn[0], "{} changed nothing", scripts[i].0);
    }
    assert_eq!(kept.parsed_tracks(), 3);
}

#[test]
fn overlapping_lines_stack_as_when_played_from_the_start() {
    const EVENTS: &str = "Dialogue: 0,0:00:01.00,0:00:05.00,D,,0,0,0,,{\\p1}m 0 0 l 50 0 50 9 0 9\n\
         Dialogue: 0,0:00:03.00,0:00:08.00,D,,0,0,0,,{\\p1}m 0 0 l 30 0 30 9 0 9\n\
         Dialogue: 0,0:00:06.00,0:00:09.00,D,,0,0,0,,{\\p1}m 0 0 l 10 0 10 9 0 9\n\
         Dialogue: 0,0:00:00.00,0:00:10.00,D,,0,0,0,,{\\pos(10,8)\\p1}m 0 0 l 8 0 8 8 0 8\n\
         Dialogue: 1,0:00:01.50,0:00:04.50,D,,0,0,0,,{\\an8\\p1}m 0 0 l 24 0 24 6 0 6\n\
         Dialogue: 1,0:00:03.50,0:00:07.50,D,,0,0,0,,{\\an8\\p1}m 0 0 l 16 0 16 6 0 6\n\
         Dialogue: 0,0:00:12.00,0:00:13.00,D,,0,0,0,,{\\p1}m 0 0 l 70 0 70 9 0 9\n";
    let draw = |renderer: &mut LibassRenderer, ms: i64| {
        let frame = renderer.render(ms * 1000, 96, 64).expect("frame");
        frame.pixels.as_slice().to_vec()
    };
    let new = |events: &str| {
        let mut renderer = LibassRenderer::new();
        renderer.prepare(snapshot(events)).expect("script");
        renderer
    };
    let times = [2_000, 4_000, 5_500, 7_000, 8_500, 12_500];
    let mut player = new(EVENTS);
    let played: Vec<_> = (0..325)
        .map(|frame| draw(&mut player, frame * 40))
        .collect();
    let played_at = |ms: i64| &played[usize::try_from(ms / 40).unwrap()];

    let alone = EVENTS.lines().nth(1).unwrap();
    assert_ne!(
        &draw(&mut new(alone), 5_520),
        played_at(5_520),
        "a line stays where it was when the one below it ends"
    );

    let mut seeking = new(EVENTS);
    for &ms in times
        .iter()
        .rev()
        .chain(&times)
        .chain(&[7_000, 7_000, 4_000, 5_500, 2_000, 8_500])
    {
        assert_eq!(
            &draw(&mut seeking, ms),
            played_at(ms),
            "after a seek to {ms}"
        );
        assert_eq!(
            &draw(&mut new(EVENTS), ms),
            played_at(ms),
            "reloaded at {ms}"
        );
    }

    let edited = format!(
        "{EVENTS}Dialogue: 0,0:00:20.00,0:00:21.00,D,,0,0,0,,{{\\p1}}m 0 0 l 4 0 4 4 0 4\n"
    );
    seeking.prepare(snapshot(&edited)).expect("edited");
    assert_eq!(&draw(&mut seeking, 5_500), played_at(5_500), "after edit");
    assert_eq!(
        &draw(&mut seeking, 7_000),
        played_at(7_000),
        "after edit forward"
    );

    seeking.render(4_000_000, 48, 32).expect("smaller");
    assert_eq!(
        &draw(&mut seeking, 7_000),
        played_at(7_000),
        "after a resize"
    );

    let mut inplace = new(EVENTS);
    inplace.render(7_000_000, 96, 64).expect("initial");
    assert!(inplace.edit_event_start_in_place(0, 6_500));
    inplace.notify_events_modified(0);
    let moved_events = EVENTS.replacen("0:00:01.00,0:00:05.00", "0:00:06.50,0:00:10.50", 1);
    let mut moved_player = new(&moved_events);
    for frame in 0..200 {
        moved_player.render(frame * 40_000, 96, 64).expect("moved");
    }
    assert_eq!(
        draw(&mut inplace, 7_000),
        draw(&mut moved_player, 7_000),
        "after notify_events_modified"
    );

    let mut surface_player = LibassRenderer::new();
    let cfg = SubtitleRenderConfig {
        frame_width: 96,
        frame_height: 64,
        storage_width: 96,
        storage_height: 64,
        system_fonts: false,
        ..SubtitleRenderConfig::default()
    };
    surface_player.configure(&cfg).expect("cfg");
    surface_player
        .set_script(&script_of(EVENTS))
        .expect("script");
    let mut played_rgba = vec![0u8; 96 * 64 * 4];
    let mut prev_dirty = None;
    for frame in 0..=175 {
        let mut s = SubtitleSurface {
            width: 96,
            height: 64,
            stride_bytes: 96 * 4,
            rgba8_premul: &mut played_rgba,
        };
        if let SubtitleRenderStatus::Rendered { drawn_bounds, .. } = surface_player
            .render_into(frame * 40, prev_dirty, &mut s)
            .expect("play render_into")
        {
            prev_dirty = Some(drawn_bounds);
        }
    }

    let mut surface_seeker = LibassRenderer::new();
    surface_seeker.configure(&cfg).expect("cfg");
    surface_seeker
        .set_script(&script_of(EVENTS))
        .expect("script");
    let mut seek_rgba = vec![0u8; 96 * 64 * 4];
    let mut s = SubtitleSurface {
        width: 96,
        height: 64,
        stride_bytes: 96 * 4,
        rgba8_premul: &mut seek_rgba,
    };
    surface_seeker
        .render_into(7_000, None, &mut s)
        .expect("seek render_into");
    assert_eq!(seek_rgba, played_rgba, "render_into seek matches playback");

    let mut atlas_player = LibassRenderer::new();
    atlas_player.configure(&cfg).expect("cfg");
    atlas_player.set_script(&script_of(EVENTS)).expect("script");
    let mut atlas_a = SubtitleAtlas::default();
    for frame in 0..=175 {
        atlas_player
            .render_atlas_into(frame * 40, 256, 1, 2, &mut atlas_a)
            .expect("play atlas");
    }
    let mut atlas_seeker = LibassRenderer::new();
    atlas_seeker.configure(&cfg).expect("cfg");
    atlas_seeker.set_script(&script_of(EVENTS)).expect("script");
    let mut atlas_b = SubtitleAtlas::default();
    atlas_seeker
        .render_atlas_into(7_000, 256, 1, 2, &mut atlas_b)
        .expect("seek atlas");
    let atlas_quad_pixels = |atlas: &SubtitleAtlas| -> Vec<_> {
        let stride = atlas.width as usize;
        atlas
            .quads
            .iter()
            .map(|q| {
                let mut patch = Vec::with_capacity(q.width as usize * q.height as usize);
                for row in 0..q.height as usize {
                    let start = (q.src_y as usize + row) * stride + q.src_x as usize;
                    patch.extend_from_slice(&atlas.r8_coverage[start..start + q.width as usize]);
                }
                (q.dst_x, q.dst_y, q.width, q.height, q.rgba, patch)
            })
            .collect()
    };
    assert_eq!(
        atlas_quad_pixels(&atlas_b),
        atlas_quad_pixels(&atlas_a),
        "render_atlas_into seek matches playback"
    );

    let packed_seek = atlas_seeker
        .with_packed_atlas(5_500, 256, 1, 2, |_, _, _, _, q| {
            q.iter()
                .map(|i| (i.dst_x, i.dst_y, i.w, i.h, i.color))
                .collect::<Vec<_>>()
        })
        .expect("with_packed_atlas seek");
    let packed_play = atlas_player
        .with_packed_atlas(5_500, 256, 1, 2, |_, _, _, _, q| {
            q.iter()
                .map(|i| (i.dst_x, i.dst_y, i.w, i.h, i.color))
                .collect::<Vec<_>>()
        })
        .expect("with_packed_atlas play");
    assert_eq!(
        packed_seek, packed_play,
        "with_packed_atlas seek matches playback"
    );
}

#[test]
fn overlapping_chain_past_sixteen_lines_keeps_play_order() {
    let mut events = String::new();
    let count = 24;
    for i in 0..count {
        let start_s = i * 2;
        let end_s = start_s + 3;
        let width = 12 + (i % 5) * 8;
        events.push_str(&format!(
            "Dialogue: 0,0:{:02}:{:02}.00,0:{:02}:{:02}.00,D,,0,0,0,,{{\\p1}}m 0 0 l {width} 0 {width} 9 0 9\n",
            start_s / 60,
            start_s % 60,
            end_s / 60,
            end_s % 60
        ));
    }
    let new = |ev: &str| {
        let mut renderer = LibassRenderer::new();
        renderer.prepare(snapshot(ev)).expect("script");
        renderer
    };
    let draw = |renderer: &mut LibassRenderer, ms: i64| {
        renderer
            .render(ms * 1000, 96, 64)
            .expect("frame")
            .pixels
            .as_slice()
            .to_vec()
    };

    let mut player = new(&events);
    let mut played = std::collections::HashMap::new();
    let end_ms = ((count - 1) * 2 + 3) as i64 * 1000;
    for step in 0..=(end_ms / 500) {
        let ms = step * 500;
        played.insert(ms, draw(&mut player, ms));
    }

    let tail_alone_ms = ((count - 1) * 2) as i64 * 1000 + 1_500;
    let last_line = events.lines().last().unwrap();
    assert_ne!(
        draw(&mut new(last_line), tail_alone_ms),
        played[&tail_alone_ms],
        "line 23 depends on the full 24-line chain"
    );

    let probe_times = [
        tail_alone_ms,
        ((count - 1) * 2) as i64 * 1000 + 500,
        35_500,
        19_500,
        5_500,
        1_500,
        tail_alone_ms,
    ];
    let mut seeker = new(&events);
    for &ms in &probe_times {
        assert_eq!(
            draw(&mut seeker, ms),
            played[&ms],
            "chain>16 seek at {ms}ms"
        );
        assert_eq!(
            draw(&mut new(&events), ms),
            played[&ms],
            "chain>16 fresh reload at {ms}ms"
        );
    }
}

#[test]
fn escaped_brace_pos_line_participates_in_overlap_stacking() {
    for prefix in ["\\{\\pos(100,200)}", "\\\\{\\pos(100,200)}"] {
        let events = format!(
            "Dialogue: 0,0:00:01.00,0:00:05.00,D,,0,0,0,,{prefix}{{\\p1}}m 0 0 l 50 0 50 9 0 9\n\
             Dialogue: 0,0:00:03.00,0:00:08.00,D,,0,0,0,,{{\\p1}}m 0 0 l 30 0 30 9 0 9\n"
        );
        let new = |ev: &str| {
            let mut renderer = LibassRenderer::new();
            renderer.prepare(snapshot(ev)).expect("script");
            renderer
        };
        let draw = |renderer: &mut LibassRenderer, ms: i64| {
            renderer
                .render(ms * 1000, 96, 64)
                .expect("frame")
                .pixels
                .as_slice()
                .to_vec()
        };

        let mut player = new(&events);
        let mut played = std::collections::HashMap::new();
        for step in 0..=18 {
            let ms = step * 500;
            played.insert(ms, draw(&mut player, ms));
        }

        let second_alone = events.lines().nth(1).unwrap();
        assert_ne!(
            draw(&mut new(second_alone), 5_500),
            played[&5_500],
            "escaped brace line {prefix:?} collides and lifts the overlapping line"
        );

        let mut seeker = new(&events);
        for ms in [5_500, 4_000, 2_000, 5_500, 4_000] {
            assert_eq!(
                draw(&mut seeker, ms),
                played[&ms],
                "{prefix:?} seek at {ms}ms"
            );
            assert_eq!(
                draw(&mut new(&events), ms),
                played[&ms],
                "{prefix:?} reload at {ms}ms"
            );
        }
    }
}

#[test]
fn the_track_cache_keeps_the_three_latest_scripts() {
    let _fonts_stay = SYSTEM_FONTS.read().unwrap();
    let font = test_font();
    let mut renderer = LibassRenderer::new();
    let make_snap = |n: i32| RenderSnapshot {
        script: script_of(&format!(
            "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{{\\pos(10,10)}}{n}\n"
        )),
        fonts: vec![FontLease {
            family: TEST_FONT_FAMILY.to_owned(),
            bytes: Arc::clone(&font),
        }],
        default_family: TEST_FONT_FAMILY.to_owned(),
        system_fonts: false,
    };
    for n in 0..5 {
        renderer.prepare(make_snap(n)).expect("prep");
        assert_eq!(renderer.parsed_tracks(), (n as usize + 1).min(3));
    }
    renderer.prepare(make_snap(3)).expect("cache hit");
    assert_eq!(renderer.parsed_tracks(), 3);
    renderer.prepare(make_snap(0)).expect("evicted re-add");
    assert_eq!(renderer.parsed_tracks(), 3);
    let frame = renderer.render(1_000_000, 96, 64).expect("render");
    assert!(!frame.empty);
}

#[test]
fn a_window_has_the_whole_overlays_bytes_there() {
    let font = test_font();
    let snap = || RenderSnapshot {
        script: heavy_test_script(640, 360, "&H00F0F0F0").into_bytes(),
        fonts: vec![FontLease {
            family: TEST_FONT_FAMILY.to_owned(),
            bytes: Arc::clone(&font),
        }],
        default_family: TEST_FONT_FAMILY.to_owned(),
        system_fonts: false,
    };
    let mut whole = LibassRenderer::new();
    let mut part = LibassRenderer::new();
    whole.prepare(snap()).expect("whole");
    part.prepare(snap()).expect("part");
    let cases = [
        (1280, 720, PixelRect::new(0, 0, 300, 200)),
        (2560, 1440, PixelRect::new(1000, 600, 640, 360)),
        (2560, 1440, PixelRect::new(1000, 600, 640, 360)),
        (2560, 1440, PixelRect::new(1064, 610, 640, 360)),
        (2560, 1440, PixelRect::new(2300, 1300, 260, 140)),
        (1280, 720, PixelRect::new(1, 3, 1277, 715)),
        (1279, 721, PixelRect::new(333, 111, 517, 389)),
    ];
    let mut drawn_pixels = 0usize;
    for (w, h, win) in cases {
        let full = whole
            .render_scaled(3_000_000, w, h, 640, 360)
            .expect("full");
        let drawn = part
            .render_window(3_000_000, w, h, 640, 360, win)
            .expect("win");
        assert_eq!(
            PixelRect::new(drawn.x, drawn.y, drawn.width, drawn.height),
            win
        );
        assert_eq!(drawn.whole_width, w);
        assert_eq!(drawn.whole_height, h);
        for y in 0..win.height as usize {
            let got = &drawn.pixels.as_slice()
                [y * drawn.stride..y * drawn.stride + win.width as usize * 4];
            let full_off = (y + win.y as usize) * full.stride + win.x as usize * 4;
            let want = &full.pixels.as_slice()[full_off..full_off + win.width as usize * 4];
            assert_eq!(got, want, "{w}x{h} win={win:?} row {y}");
            for x in 0..win.width as usize {
                if got[x * 4 + 3] != 0 {
                    drawn_pixels += 1;
                }
            }
        }
    }
    assert!(drawn_pixels > 0);
}

#[test]
fn draws_the_scripts_attached_fonts() {
    let path = repo_root().join("tests/fixtures/attachments/attached.ass");
    let source = fs::read(&path).expect("read attached.ass");
    let doc = load_ass(&source).document;
    let mut leases = Vec::new();
    for section in doc.sections.iter() {
        if section.kind != SectionKind::Fonts {
            continue;
        }
        let mut cur_name: Option<String> = None;
        let mut cur_lines: Vec<Vec<u8>> = Vec::new();
        for rec in section.records.iter() {
            if let hikari_subtitle::Record::Opaque(o) = rec {
                let text = &source[o.span.offset..o.span.end()];
                if let Some(rest) = text.strip_prefix(b"fontname:") {
                    if let Some(name) = cur_name.take() {
                        leases.push(FontLease {
                            family: name,
                            bytes: decode_ass_attachment_bytes(&cur_lines).into(),
                        });
                        cur_lines.clear();
                    }
                    cur_name = Some(String::from_utf8_lossy(rest).trim().to_owned());
                } else if cur_name.is_some() {
                    cur_lines.push(text.to_vec());
                }
            }
        }
        if let Some(name) = cur_name.take() {
            leases.push(FontLease {
                family: name,
                bytes: decode_ass_attachment_bytes(&cur_lines).into(),
            });
        }
    }
    assert_eq!(leases.len(), 1);
    let script = encode_ass(
        &doc,
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    );

    let draw = |fonts: Vec<FontLease>| {
        let mut r = LibassRenderer::new();
        r.prepare(RenderSnapshot {
            script: script.clone(),
            fonts,
            default_family: String::new(),
            system_fonts: true,
        })
        .expect("prepare");
        let f = r.render(1_000_000, 640, 360).expect("render");
        let px = f.pixels.as_slice();
        let (mut left, mut top, mut right, mut bottom) = (640i32, 360i32, -1i32, -1i32);
        let mut covered = 0usize;
        for y in 0..360usize {
            for x in 0..360usize {
                if px[y * f.stride + x * 4 + 3] >= 128 {
                    covered += 1;
                    left = left.min(x as i32);
                    right = right.max(x as i32);
                    top = top.min(y as i32);
                    bottom = bottom.max(y as i32);
                }
            }
        }
        let fill = if right < left {
            0.0
        } else {
            covered as f64 / ((right - left + 1) as f64 * (bottom - top + 1) as f64)
        };
        (covered, fill, left, top, right, bottom)
    };

    let (without_cov, without_fill, ..) = draw(Vec::new());
    if without_cov > 0 {
        assert!(without_fill < 0.75, "without lease fill={without_fill}");
    }
    let (_, with_fill, left, top, right, bottom) = draw(leases);
    assert!(with_fill > 0.9, "with lease fill={with_fill}");
    assert!(
        (171..200).contains(&(right - left)),
        "width={}",
        right - left
    );
    assert!(
        (61..80).contains(&(bottom - top)),
        "height={}",
        bottom - top
    );
}

#[test]
fn a_start_edited_in_place_shows_at_the_new_time_once_the_track_is_told() {
    let mut renderer = LibassRenderer::new();
    let events = format!(
        "{DRAWING_EVENT}Dialogue: 0,0:00:20.00,0:00:25.00,D,,0,0,0,,{{\\pos(50,10)\\p1}}m 0 0 l 9 0 9 9 0 9{{\\p0}}\n"
    );
    renderer.prepare(snapshot(&events)).expect("prepare");
    assert!(!renderer.render(1_000_000, 96, 64).expect("t=1s").empty);
    assert!(renderer.render(7_000_000, 96, 64).expect("t=7s").empty);

    assert!(renderer.edit_event_start_in_place(0, 6_000));
    renderer.notify_events_modified(0);

    assert!(
        renderer
            .render(1_000_000, 96, 64)
            .expect("t=1s after")
            .empty
    );
    let moved = renderer.render(7_000_000, 96, 64).expect("t=7s after");
    assert!(!moved.empty);
    let b = moved.bounds.expect("moved bounds");
    assert!((b.x - 10).abs() <= 1, "moved.x={}", b.x);
    assert!(!renderer.render(21_000_000, 96, 64).expect("t=21s").empty);
}

#[test]
fn symbol_and_legacy_arabic_cmap_fonts_draw() {
    let style =
        ",28,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,5,10,10,10,1\n";
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, \
         Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: F020,ForkTest SymF020{style}\
         Style: F120,ForkTest SymF120{style}\
         Style: S0020,ForkTest Sym0020{style}\
         Style: Arabic,ForkTest Arabic{style}\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,F020,,0,0,0,,ABC xyz 123\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,F120,,0,0,0,,ABC xyz 123\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,S0020,,0,0,0,,ABC xyz 123\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,F120,,0,0,0,,\u{F021}\u{F022}\u{F023}\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Arabic,,0,0,0,,\u{0633}\u{0644}\u{0627}\u{0645} \u{0628}\u{0627}\u{0628}\n"
    );
    let mut renderer = LibassRenderer::new();
    renderer
        .prepare(RenderSnapshot {
            script: script.into_bytes(),
            fonts: vec![
                FontLease {
                    family: "ForkTest SymF020".to_owned(),
                    bytes: fork_fixture("forktest-symf020.ttf"),
                },
                FontLease {
                    family: "ForkTest SymF120".to_owned(),
                    bytes: fork_fixture("forktest-symf120.ttf"),
                },
                FontLease {
                    family: "ForkTest Sym0020".to_owned(),
                    bytes: fork_fixture("forktest-sym0020.ttf"),
                },
                FontLease {
                    family: "ForkTest Arabic".to_owned(),
                    bytes: fork_fixture("forktest-arabic.ttf"),
                },
            ],
            default_family: String::new(),
            system_fonts: false,
        })
        .expect("prepare");
    let mut frames = Vec::new();
    for ms in [500i64, 1500, 2500, 3500, 4500] {
        let f = renderer.render(ms * 1000, 640, 360).expect("render");
        assert!(!f.empty, "nothing drawn at {ms}ms");
        frames.push(f.pixels.as_slice().to_vec());
    }
    assert_eq!(frames[1], frames[0]);
    assert_eq!(frames[2], frames[0]);
}

#[test]
fn encoding_minus_one_detects_the_text_direction() {
    let style =
        ",28,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,5,10,10,10,";
    let hebrew = "\u{05D0}\u{05D1}\u{05D2}{\\1c&H0000FF&}!";
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, \
         Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Ltr,ForkTest Hebrew{style}1\n\
         Style: Auto,ForkTest Hebrew{style}-1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Ltr,,0,0,0,,{hebrew}\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Auto,,0,0,0,,{hebrew}\n"
    );
    let mut renderer = LibassRenderer::new();
    renderer
        .prepare(RenderSnapshot {
            script: script.into_bytes(),
            fonts: vec![FontLease {
                family: "ForkTest Hebrew".to_owned(),
                bytes: fork_fixture("forktest-hebrew.ttf"),
            }],
            default_family: String::new(),
            system_fonts: false,
        })
        .expect("prepare");
    let mut bang_left = |ms: i64| -> Option<bool> {
        let f = renderer.render(ms * 1000, 320, 180).ok()?;
        if f.empty {
            return None;
        }
        let px = f.pixels.as_slice();
        let (mut red_x, mut white_x, mut red, mut white) = (0.0, 0.0, 0, 0);
        for y in 0..f.height as usize {
            for x in 0..f.width as usize {
                let p = &px[y * f.stride + x * 4..y * f.stride + x * 4 + 4];
                if p[3] < 200 {
                    continue;
                }
                if p[0] < 64 && p[2] > 192 {
                    red_x += x as f64;
                    red += 1;
                } else if p[0] > 192 {
                    white_x += x as f64;
                    white += 1;
                }
            }
        }
        (red > 0 && white > 0).then(|| (red_x / red as f64) < (white_x / white as f64))
    };
    assert_eq!(bang_left(500), Some(false));
    assert_eq!(bang_left(1500), Some(true));
}

#[test]
fn frames_carry_the_bounds_of_their_images() {
    let mut renderer = LibassRenderer::new();
    renderer.prepare(snapshot(DRAWING_EVENT)).expect("prepare");
    let frame = renderer.render(1_000_000, 96, 64).expect("render");
    assert!(!frame.empty);
    let b = frame.bounds.expect("bounds");
    let mut scanned = frame.clone();
    scanned.bounds = None;
    let visible = overlay_bounds(&scanned).expect("visible");
    assert!(visible.x >= b.x);
    assert!(visible.y >= b.y);
    assert!(visible.x + visible.width <= b.x + b.width);
    assert!(visible.y + visible.height <= b.y + b.height);
    assert_eq!(overlay_bounds(&frame), Some(b));

    let again = renderer.render(1_000_000, 96, 64).expect("again");
    assert!(again.pixels.same_buffer(&frame.pixels));
    assert_eq!(again.bounds, frame.bounds);

    let none = renderer.render(9_000_000, 96, 64).expect("none");
    assert!(none.empty);
    assert!(none.bounds.is_none());
}

#[test]
fn the_scripts_own_fonts_are_not_extracted() {
    let font = test_font();
    let script = with_embedded_font(
        "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{\\pos(10,10)}Wafer gym\n",
        &font,
        "sym0020.ttf",
    );

    // SAFETY: verifies raw libass with extract_fonts=1 DOES render the embedded font.
    unsafe {
        let lib = sys::ass_library_init();
        assert!(!lib.is_null());
        sys::hikari_libass_silence_logs(lib);
        sys::ass_set_extract_fonts(lib, 1);
        let raw = sys::ass_renderer_init(lib);
        assert!(!raw.is_null());
        sys::ass_set_fonts(
            raw,
            ptr::null(),
            ptr::null(),
            sys::ASS_FONTPROVIDER_NONE,
            ptr::null(),
            0,
        );
        sys::ass_set_frame_size(raw, 96, 64);
        sys::ass_set_storage_size(raw, 96, 64);
        let mut copy = script.clone().into_bytes();
        let track = sys::ass_read_memory(
            lib,
            copy.as_mut_ptr().cast::<c_char>(),
            copy.len(),
            ptr::null(),
        );
        assert!(!track.is_null());
        let mut change = 0;
        assert!(!sys::ass_render_frame(raw, track, 1000, &mut change).is_null());
        sys::ass_free_track(track);
        sys::ass_renderer_done(raw);
        sys::ass_library_done(lib);
    }

    let mut renderer = LibassRenderer::new();
    renderer
        .prepare(RenderSnapshot {
            script: script.into_bytes(),
            fonts: Vec::new(),
            default_family: String::new(),
            system_fonts: false,
        })
        .expect("prepare");
    let frame = renderer.render(1_000_000, 96, 64).expect("render");
    assert!(frame.empty, "adapter must not extract [Fonts]");
}

#[test]
fn parses_while_the_shown_track_renders() {
    let renderer = Arc::new(LibassRenderer::new());
    renderer
        .prepare_shared(snapshot(DRAWING_EVENT))
        .expect("prepare");
    renderer
        .render_shared(1_000_000, 96, 64)
        .expect("initial render");

    let mut events = String::with_capacity(200_000 * 64);
    for i in 0..200_000 {
        let times = if i == 0 {
            "0:00:10.00,0:00:11.00"
        } else {
            "1:00:00.00,1:00:01.00"
        };
        events.push_str(&format!(
            "Dialogue: 0,{times},D,,0,0,0,,{{\\pos(10,10)}}line {i}\n"
        ));
    }
    let large = snapshot(&events);

    let started = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let r_parse = Arc::clone(&renderer);
    let s_flag = Arc::clone(&started);
    let d_flag = Arc::clone(&done);
    let handle = thread::spawn(move || {
        s_flag.store(true, Ordering::Release);
        let t0 = Instant::now();
        let res = r_parse.prepare_shared(large);
        let elapsed = t0.elapsed();
        d_flag.store(true, Ordering::Release);
        (res, elapsed)
    });

    while !started.load(Ordering::Acquire) {
        thread::yield_now();
    }
    let mut longest = Duration::ZERO;
    let mut renders = 0usize;
    while !done.load(Ordering::Acquire) {
        let t0 = Instant::now();
        let _frame = renderer.render_shared(1_000_000, 96, 64).expect("render");
        let dt = t0.elapsed();
        longest = longest.max(dt);
        renders += 1;
    }
    let (prepared, preparing) = handle.join().expect("join");
    assert!(prepared.is_ok());
    assert!(
        longest.as_secs_f64() * 4.0 < preparing.as_secs_f64(),
        "render waited {:?} during {:?} prepare ({renders} renders)",
        longest,
        preparing
    );
    let after = renderer.render_shared(10_500_000, 96, 64).expect("after");
    assert!(!after.empty);
}

#[test]
fn frames_count_what_their_subtitles_cost() {
    let mut renderer = LibassRenderer::new();
    renderer.set_count_cost(true);
    let events = "\
        Dialogue: 0,0:00:01.00,0:00:03.00,D,,0,0,0,,{\\pos(10,10)}Hi\n\
        Dialogue: 0,0:00:01.00,0:00:03.00,D,,0,0,0,,{\\pos(10,30)\\blur2}Blur\n\
        Dialogue: 0,0:00:02.00,0:00:03.00,D,,0,0,0,,{\\clip(0,0,50,50)}RectClip\n\
        Dialogue: 0,0:00:02.00,0:00:03.00,D,,0,0,0,,{\\clip(m 0 0 l 20 0 20 20)}Vec1\n\
        Dialogue: 0,0:00:02.00,0:00:03.00,D,,0,0,0,,{\\iclip(m 0 0 l 20 0 20 20)}Vec2\n\
        Dialogue: 0,0:00:02.00,0:00:03.00,D,,0,0,0,,{\\clip(1,m 0 0 l 20 0 20 20)}Vec3\n\
        Dialogue: 0,0:00:04.00,0:00:05.00,D,,0,0,0,,{\\blur0\\be0}Plain1\n\
        Dialogue: 0,0:00:04.00,0:00:05.00,D,,0,0,0,,Plain2\n";
    renderer.prepare(snapshot(events)).expect("prepare");

    let two = renderer.render(1_500_000, 96, 64).expect("two");
    assert!(two.cost.counted);
    assert_eq!(two.cost.events, 2);
    assert_eq!(two.cost.blurred, 1);
    assert_eq!(two.cost.vector_clips, 0);
    assert!(two.cost.images > 0);
    assert!(two.cost.area > 0);

    let six = renderer.render(2_500_000, 96, 64).expect("six");
    assert_eq!(six.cost.events, 6);
    assert_eq!(six.cost.blurred, 1);
    assert_eq!(six.cost.vector_clips, 3);

    let text = renderer.render(4_500_000, 96, 64).expect("text");
    assert_eq!(text.cost.events, 2);
    assert_eq!(text.cost.blurred, 0);
    assert_eq!(text.cost.vector_clips, 0);

    let mut plain = LibassRenderer::new();
    plain.set_count_cost(true);
    plain
        .prepare(snapshot(
            "Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,{\\pos(10,10)}Hi\n",
        ))
        .expect("plain");
    let first = plain.render(1_500_000, 96, 64).expect("first");
    let again = plain.render(1_500_000, 96, 64).expect("again");
    assert!(again.changed.is_empty());
    assert_eq!(again.cost.events, 1);
    assert!(again.cost.images > 0);
    assert_eq!(again.cost.images, first.cost.images);
    assert_eq!(again.cost.area, first.cost.area);
}

#[test]
fn a_long_malformed_block_counts_in_one_pass() {
    let mut event = String::from("Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,{");
    for _ in 0..64_000 {
        event.push_str("\\clip(");
    }
    event.push_str("}Hi\n");
    let mut renderer = LibassRenderer::new();
    renderer.set_count_cost(true);
    renderer.prepare(snapshot(&event)).expect("prepare");
    let frame = renderer.render(1_500_000, 96, 64).expect("render");
    assert_eq!(frame.cost.events, 1);
    assert_eq!(frame.cost.vector_clips, 0);
    assert!(frame.cost.count_milliseconds < 250.0);
}

#[test]
fn a_screen_size_draws_the_video_sizes_layout_with_more_pixels() {
    let base = String::from_utf8(script_of(
        "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{\\pos(10,10)\\bord2\\p1}m 0 0 l 50 0 40 30 0 40{\\p0}\n",
    ))
    .expect("utf8");
    let script = base.replacen("PlayResX", "ScaledBorderAndShadow: no\nPlayResX", 1);
    let mut renderer = LibassRenderer::new();
    renderer
        .prepare(RenderSnapshot {
            script: script.into_bytes(),
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: test_font(),
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("prepare");
    let video = renderer.render(1_000_000, 96, 64).expect("video");
    assert!(video.bounds.is_some());
    let same = renderer
        .render_scaled(1_000_000, 96, 64, 96, 64)
        .expect("same");
    assert_eq!(same.pixels, video.pixels);
    let sharp = renderer
        .render_scaled(1_000_000, 192, 128, 96, 64)
        .expect("sharp");
    assert_eq!(sharp.width, 192);
    assert_eq!(sharp.height, 128);
    let visible = |mut f: OverlayFrame| {
        f.bounds = None;
        overlay_bounds(&f).unwrap_or(PixelRect::EMPTY)
    };
    let v = visible(video);
    let s = visible(sharp);
    assert!((s.x - 2 * v.x).abs() <= 2);
    assert!((s.y - 2 * v.y).abs() <= 2);
    assert!((s.width - 2 * v.width).abs() <= 3);
    assert!((s.height - 2 * v.height).abs() <= 3);
    let big = renderer.render(1_000_000, 192, 128).expect("big");
    assert!(visible(big).width <= s.width - 3);
    assert_eq!(
        renderer
            .render_scaled(1_000_000, 192, 128, 0, 64)
            .unwrap_err(),
        RenderError::InvalidSize
    );
}

#[test]
fn the_selection_draws_at_the_screen_size() {
    let mut selection = SubtitleRendererSelection::new(LibassRenderer::new());
    selection.prepare(snapshot(DRAWING_EVENT)).expect("prepare");
    let frame = selection
        .render_scaled(1_000_000, 192, 128, 96, 64)
        .expect("render_scaled");
    assert_eq!(frame.width, 192);
    assert!(frame.cost.milliseconds >= 0.0);
}

#[test]
fn the_selection_times_every_render() {
    let mut selection = SubtitleRendererSelection::new(LibassRenderer::new());
    let observed: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));
    let obs_cb = Arc::clone(&observed);
    selection.observe_cost(move |ms| obs_cb.lock().expect("lock").push(ms));
    selection
        .prepare(snapshot(
            "Dialogue: 0,0:00:01.00,0:00:03.00,D,,0,0,0,,{\\pos(10,10)\\blur3}Hi\n",
        ))
        .expect("prepare");
    let drawn = selection.render(1_500_000, 96, 64).expect("drawn");
    assert!(drawn.cost.milliseconds > 0.0);
    assert!(!drawn.cost.counted);
    assert_eq!(drawn.cost.events, 0);
    assert_eq!(drawn.cost.count_milliseconds, 0.0);

    selection.libass_mut().set_count_cost(true);
    let frame = selection.render(1_600_000, 96, 64).expect("counted");
    assert!(frame.cost.milliseconds >= 0.0);
    assert!(frame.cost.counted);
    assert_eq!(frame.cost.events, 1);
    assert_eq!(frame.cost.blurred, 1);
    assert_eq!(observed.lock().expect("lock").len(), 2);
}

#[test]
fn zero_alloc_surface_atlas_and_font_diagnostics_work() {
    use hikari_libass::renderer::LibassRendererFactory;
    use hikari_video::subtitle_render::{SubtitleRendererFactory, dirty_rect_is_empty};

    let factory = LibassRendererFactory;
    let mut renderer = factory.create().expect("factory create");
    let cfg = SubtitleRenderConfig {
        frame_width: 96,
        frame_height: 64,
        storage_width: 96,
        storage_height: 64,
        system_fonts: false,
        default_family: Some(TEST_FONT_FAMILY.to_owned()),
        count_cost: true,
        ..SubtitleRenderConfig::default()
    };
    renderer.configure(&cfg).expect("configure");
    renderer.add_memory_font(TEST_FONT_FAMILY, &test_font());
    renderer
        .set_script(&script_of(
            "Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,{\\pos(10,10)}Hi\n",
        ))
        .expect("set_script");

    let mut buf = vec![0u8; 96 * 64 * 4];
    let mut surface = SubtitleSurface {
        width: 96,
        height: 64,
        stride_bytes: 96 * 4,
        rgba8_premul: &mut buf,
    };
    let st1 = renderer
        .render_into(1500, None, &mut surface)
        .expect("render 1");
    let drawn_bounds = match st1 {
        SubtitleRenderStatus::Rendered {
            drawn_bounds,
            upload_rect,
            image_count,
            cost,
        } => {
            assert!(!dirty_rect_is_empty(drawn_bounds));
            assert_eq!(upload_rect, drawn_bounds);
            assert!(image_count > 0);
            assert_eq!(cost.expect("cost").events, 1);
            drawn_bounds
        }
        other => panic!("expected Rendered, got {other:?}"),
    };
    let st2 = renderer
        .render_into(1500, Some(drawn_bounds), &mut surface)
        .expect("unchanged");
    assert_eq!(st2, SubtitleRenderStatus::Unchanged);

    let st3 = renderer
        .render_into(2500, Some(drawn_bounds), &mut surface)
        .expect("empty");
    assert_eq!(
        st3,
        SubtitleRenderStatus::Empty {
            cleared_rect: Some(drawn_bounds)
        }
    );
    assert!(surface.rgba8_premul.iter().all(|&b| b == 0));

    let mut diags: Vec<FontDiagnostic> = Vec::new();
    renderer.font_diagnostics(&mut diags);
    assert!(!diags.is_empty(), "expected ASS_FontDiagnostics entries");
    assert!(diags.iter().any(|d| d.from_memory && d.missing_glyphs == 0));

    let mut atlas = SubtitleAtlas::default();
    let ast = renderer.render_atlas_into(1500, &mut atlas).expect("atlas");
    match ast {
        SubtitleAtlasStatus::Packed { quad_count, cost } => {
            assert!(quad_count > 0);
            assert_eq!(cost.expect("cost").events, 1);
            assert!(!atlas.r8_coverage.is_empty());
            assert_eq!(atlas.quads.len(), quad_count);
            assert!(atlas.width > 0 && atlas.height > 0);
        }
        other => panic!("expected Packed, got {other:?}"),
    }
}

#[test]
fn frame_tools_render_crop_and_ink_bounds() {
    let line_box =
        "Dialogue: 0,0:00:00.00,0:00:02.00,D,,0,0,0,,{\\pos(4,4)\\p1}m 0 0 l 12 0 12 10 0 10\n";
    let line_word = "Dialogue: 0,0:00:00.00,0:00:02.00,D,,0,0,0,,{\\pos(40,20)}A\n";

    let mut renderer = LibassRenderer::new();
    renderer.prepare(snapshot(line_box)).expect("prepare box");
    let box_ov = renderer.render(1_000_000, 96, 64).expect("render box");
    let box_bounds = overlay_bounds(&box_ov).expect("box ink");
    assert!(box_bounds.x <= 4 && box_bounds.y <= 4);
    assert!(box_bounds.x + box_bounds.width >= 14 && box_bounds.y + box_bounds.height >= 12);

    let mut frame_bgra = vec![0u8; 96 * 64 * 4];
    for y in 0..64usize {
        for x in 0..96usize {
            let off = (y * 96 + x) * 4;
            frame_bgra[off] = x as u8;
            frame_bgra[off + 2] = 25;
            frame_bgra[off + 3] = 255;
        }
    }
    hikari_libass::blend::composite_overlay(&box_ov, &mut frame_bgra, 96, 64, 96 * 4);

    let mut crop = Vec::with_capacity(20 * 12 * 4);
    for y in 3..15usize {
        crop.extend_from_slice(&frame_bgra[(y * 96 + 2) * 4..(y * 96 + 22) * 4]);
    }
    assert_eq!(crop.len(), 20 * 12 * 4);
    assert_eq!(
        &crop[0..80],
        &frame_bgra[(3 * 96 + 2) * 4..(3 * 96 + 22) * 4]
    );

    renderer.prepare(snapshot(line_word)).expect("prepare word");
    let word_ov = renderer.render(1_000_000, 96, 64).expect("render word");
    let word_bounds = overlay_bounds(&word_ov).expect("word ink");
    assert!(word_bounds.x > 30);
    assert!(overlay_bounds(&renderer.render(60_000_000, 96, 64).expect("empty")).is_none());
}

#[test]
fn render_into_per_slot_drawn_boxes_match_fresh_render_across_shrink_move_empty_and_resize() {
    use hikari_video::subtitle_render::SubtitleDirtyRect;

    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n",
        "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, ",
        "OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, ",
        "Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: S,ForkTest Sym0020,24,&H0030A0E0,&H000000FF,&H00000000,&H00000000,",
        "0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:02.00,S,,0,0,0,,{\\pos(8,8)\\p1}m 0 0 l 40 0 40 24 0 24{\\p0}\n",
        "Dialogue: 0,0:00:00.00,0:00:01.00,S,,0,0,0,,{\\pos(260,140)\\p1}m 0 0 l 44 0 44 26 0 26{\\p0}\n",
        "Dialogue: 0,0:00:01.00,0:00:03.00,S,,0,0,0,,{\\move(40,120,240,20)\\p1}m 0 0 l 20 0 20 14 0 14{\\p0}\n",
        "Dialogue: 0,0:00:04.00,0:00:05.00,S,,0,0,0,,{\\pos(140,80)\\p1}m 0 0 l 30 0 30 16 0 16{\\p0}\n",
        "Dialogue: 0,0:00:05.00,0:00:06.00,S,,0,0,0,,{\\pos(0,0)\\p1}m 0 0 l 8 0 8 8 0 8{\\p0}\n",
        "Dialogue: 0,0:00:05.00,0:00:06.00,S,,0,0,0,,{\\pos(312,172)\\p1}m 0 0 l 8 0 8 8 0 8{\\p0}\n",
    );

    let mut pooled = LibassRenderer::new();
    let mut fresh = LibassRenderer::new();
    let configure = |r: &mut LibassRenderer, w: u32, h: u32| {
        r.configure(&SubtitleRenderConfig {
            frame_width: w,
            frame_height: h,
            storage_width: w,
            storage_height: h,
            system_fonts: false,
            default_family: Some(TEST_FONT_FAMILY.to_owned()),
            ..SubtitleRenderConfig::default()
        })
        .expect("configure");
    };
    for r in [&mut pooled, &mut fresh] {
        configure(r, 320, 180);
        r.add_memory_font(TEST_FONT_FAMILY, &test_font());
        r.set_script(script.as_bytes()).expect("set_script");
    }

    let mut slots = [vec![0u8; 320 * 180 * 4], vec![0u8; 320 * 180 * 4]];
    let mut prev_dirty: [Option<SubtitleDirtyRect>; 2] = [None, None];
    let timeline = [200i64, 500, 1200, 1800, 2500, 3500, 4200, 3500, 500];
    for (step, &pts_ms) in timeline.iter().enumerate() {
        let slot = step % 2;
        let mut surface = SubtitleSurface {
            width: 320,
            height: 180,
            stride_bytes: 320 * 4,
            rgba8_premul: &mut slots[slot],
        };
        let status = pooled
            .render_into(pts_ms, prev_dirty[slot], &mut surface)
            .expect("pooled render_into");
        match status {
            SubtitleRenderStatus::Rendered { drawn_bounds, .. } => {
                prev_dirty[slot] = Some(drawn_bounds);
            }
            SubtitleRenderStatus::Empty { .. } => {
                prev_dirty[slot] = None;
                assert!(
                    slots[slot].iter().all(|&b| b == 0),
                    "empty frame at step={step} pts={pts_ms} left stale pixels"
                );
            }
            SubtitleRenderStatus::Unchanged => {}
        }

        let mut expected = vec![0u8; 320 * 180 * 4];
        let mut ref_surface = SubtitleSurface {
            width: 320,
            height: 180,
            stride_bytes: 320 * 4,
            rgba8_premul: &mut expected,
        };
        let _ = fresh
            .render_into(pts_ms, None, &mut ref_surface)
            .expect("fresh render_into");
        assert_eq!(
            slots[slot], expected,
            "per-slot DrawnBoxes mismatch at step={step} slot={slot} pts={pts_ms}"
        );
    }

    let full_dirty = SubtitleDirtyRect {
        x: 0,
        y: 0,
        width: 320,
        height: 180,
    };
    {
        let mut corner_surface = SubtitleSurface {
            width: 320,
            height: 180,
            stride_bytes: 320 * 4,
            rgba8_premul: &mut slots[0],
        };
        let corner_st = pooled
            .render_into(5200, prev_dirty[0], &mut corner_surface)
            .expect("corner full-union render");
        assert!(matches!(
            corner_st,
            SubtitleRenderStatus::Rendered { drawn_bounds, .. } if drawn_bounds == full_dirty
        ));
    }
    slots[0].fill(0x5a);
    let mut surface = SubtitleSurface {
        width: 320,
        height: 180,
        stride_bytes: 320 * 4,
        rgba8_premul: &mut slots[0],
    };
    let st = pooled
        .render_into(4500, Some(full_dirty), &mut surface)
        .expect("fallback full clear");
    assert!(matches!(st, SubtitleRenderStatus::Rendered { .. }));
    let mut expected = vec![0u8; 320 * 180 * 4];
    let mut ref_surface = SubtitleSurface {
        width: 320,
        height: 180,
        stride_bytes: 320 * 4,
        rgba8_premul: &mut expected,
    };
    let _ = fresh
        .render_into(4500, None, &mut ref_surface)
        .expect("fresh 4500");
    assert_eq!(
        slots[0], expected,
        "mismatched prev_dirty must clear full rect"
    );

    configure(&mut pooled, 192, 108);
    configure(&mut fresh, 192, 108);
    let mut resized = vec![0xffu8; 192 * 108 * 4];
    let mut resized_surface = SubtitleSurface {
        width: 192,
        height: 108,
        stride_bytes: 192 * 4,
        rgba8_premul: &mut resized,
    };
    let st = pooled
        .render_into(
            200,
            Some(SubtitleDirtyRect {
                x: 0,
                y: 0,
                width: 192,
                height: 108,
            }),
            &mut resized_surface,
        )
        .expect("resized render");
    assert!(matches!(st, SubtitleRenderStatus::Rendered { .. }));
    let mut expected_resized = vec![0u8; 192 * 108 * 4];
    let mut ref_resized = SubtitleSurface {
        width: 192,
        height: 108,
        stride_bytes: 192 * 4,
        rgba8_premul: &mut expected_resized,
    };
    let _ = fresh
        .render_into(200, None, &mut ref_resized)
        .expect("fresh resized");
    assert_eq!(resized, expected_resized, "resized render_into mismatch");
}

#[test]
fn atlas_dirty_bands_patch_incrementally_and_match_full_pack() {
    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, ",
        "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, ",
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: D,sans-serif,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,",
        "0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{\\an7\\pos(8,8)\\p1}m 0 0 l 96 0 96 48 0 48{\\p0}\n",
        "Dialogue: 0,0:00:00.00,0:00:01.00,D,,0,0,0,,{\\an7\\pos(120,8)\\p1}m 0 0 l 16 0 16 12 0 12{\\p0}\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,{\\an7\\pos(120,24)\\p1}m 0 0 l 24 0 24 14 0 14{\\p0}\n",
        "Dialogue: 0,0:00:02.00,0:00:03.00,D,,0,0,0,,{\\an7\\pos(120,44)\\p1}m 0 0 l 12 0 12 10 0 10{\\p0}\n",
    );
    let cfg = SubtitleRenderConfig {
        frame_width: 320,
        frame_height: 180,
        storage_width: 320,
        storage_height: 180,
        system_fonts: false,
        ..SubtitleRenderConfig::default()
    };

    let mut incremental = LibassRenderer::new();
    incremental.configure(&cfg).expect("cfg");
    incremental.set_script(script.as_bytes()).expect("script");

    let mut view_renderer = LibassRenderer::new();
    view_renderer.configure(&cfg).expect("cfg");
    view_renderer.set_script(script.as_bytes()).expect("script");

    let mut atlas = SubtitleAtlas::default();
    let mut gpu_shadow = Vec::<u8>::new();
    let mut gpu_dims = (0u32, 0u32, 0u32);
    let mut saw_partial_dirty_band = false;

    for &pts in &[500i64, 500, 1500, 2500] {
        let status = incremental
            .render_atlas_into(pts, 512, 1, 4, &mut atlas)
            .expect("render_atlas_into");
        let mut queried_bands = Vec::new();
        incremental.atlas_dirty_bands(&mut queried_bands);

        let full_pixels = view_renderer
            .with_packed_atlas_view(pts, 512, 1, 4, |view| {
                if !view.pixels_changed {
                    assert!(
                        view.dirty_bands.is_empty(),
                        "unchanged frame must report no dirty bands"
                    );
                } else {
                    assert!(!view.dirty_bands.is_empty());
                    if gpu_dims == (view.width, view.height, view.pages) {
                        let row_bytes = view.width as usize;
                        let page_bytes = row_bytes * view.height as usize;
                        for band in view.dirty_bands {
                            assert!(band.page < view.pages);
                            assert!(band.y + band.height <= view.height);
                            if band.y > 0 || band.height < view.height {
                                saw_partial_dirty_band = true;
                            }
                            let start =
                                band.page as usize * page_bytes + band.y as usize * row_bytes;
                            let len = band.height as usize * row_bytes;
                            gpu_shadow[start..start + len]
                                .copy_from_slice(&view.pixels[start..start + len]);
                        }
                    } else {
                        gpu_shadow.clear();
                        gpu_shadow.extend_from_slice(view.pixels);
                        gpu_dims = (view.width, view.height, view.pages);
                    }
                    assert_eq!(
                        gpu_shadow, view.pixels,
                        "dirty-band GPU shadow diverged at pts={pts}"
                    );
                }
                (view.width, view.height * view.pages, view.pixels.to_vec())
            })
            .expect("with_packed_atlas_view");

        if matches!(status, SubtitleAtlasStatus::Packed { .. }) {
            assert_eq!(atlas.width, full_pixels.0);
            assert_eq!(atlas.height, full_pixels.1);
            assert_eq!(
                atlas.r8_coverage, full_pixels.2,
                "render_atlas_into incremental patch diverged at pts={pts}"
            );
            assert!(
                queried_bands
                    .iter()
                    .all(|b| b.height > 0 && b.y + b.height <= full_pixels.1)
            );
        }
    }
    assert!(
        saw_partial_dirty_band,
        "expected at least one partial incremental dirty band when static shape stays pinned"
    );

    incremental.reset_atlas();
    let mut after_reset = Vec::new();
    incremental.atlas_dirty_bands(&mut after_reset);
    assert!(after_reset.is_empty());

    atlas.clear();
    let repacked = incremental
        .render_atlas_into(2500, 512, 1, 4, &mut atlas)
        .expect("repack after reset_atlas at same pts");
    assert!(
        matches!(repacked, SubtitleAtlasStatus::Packed { quad_count, .. } if quad_count > 0),
        "reset_atlas must force redraw at same pts, got {repacked:?}"
    );
    assert!(!atlas.r8_coverage.is_empty());
    assert!(!atlas.quads.is_empty());

    let expected_at_1500 = incremental
        .with_packed_atlas_view(1500, 512, 1, 4, |view| {
            (view.width, view.height * view.pages, view.pixels.to_vec())
        })
        .expect("with_packed_atlas_view before render_atlas_into");
    atlas.clear();
    let after_view = incremental
        .render_atlas_into(1500, 512, 1, 4, &mut atlas)
        .expect("render_atlas_into at same pts after with_packed_atlas_view");
    assert!(
        matches!(after_view, SubtitleAtlasStatus::Packed { quad_count, .. } if quad_count > 0),
        "with_packed_atlas_view must force redraw on subsequent render_atlas_into, got {after_view:?}"
    );
    assert_eq!(atlas.width, expected_at_1500.0);
    assert_eq!(atlas.height, expected_at_1500.1);
    assert_eq!(atlas.r8_coverage, expected_at_1500.2);

    let alt_script = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, ",
        "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, ",
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: D,sans-serif,20,&H0000FF00,&H000000FF,&H00000000,&H00000000,",
        "0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{\\an7\\pos(8,8)\\p1}m 0 0 l 96 0 48 48 0 48{\\p0}\n",
        "Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{\\an7\\pos(120,8)\\p1}m 0 0 l 16 0 16 12 0 12{\\p0}\n",
    );
    let mut other = LibassRenderer::new();
    other.configure(&cfg).expect("other cfg");
    other
        .set_script(alt_script.as_bytes())
        .expect("other script");

    let mut shared_scratch = SubtitleAtlas::default();
    let _ = incremental
        .render_atlas_into(500, 512, 1, 4, &mut shared_scratch)
        .expect("r1 500");
    let _ = other
        .render_atlas_into(500, 512, 1, 4, &mut shared_scratch)
        .expect("r2 500 overwrites shared scratch");
    let _ = incremental
        .render_atlas_into(2500, 512, 1, 4, &mut shared_scratch)
        .expect("r1 2500 into shared scratch");
    let mut ref_r1 = LibassRenderer::new();
    ref_r1.configure(&cfg).expect("ref cfg");
    ref_r1.set_script(script.as_bytes()).expect("ref script");
    let mut ref_atlas = SubtitleAtlas::default();
    let _ = ref_r1
        .render_atlas_into(2500, 512, 1, 4, &mut ref_atlas)
        .expect("ref 2500");
    assert_eq!(
        shared_scratch.r8_coverage.len(),
        (shared_scratch.width * shared_scratch.height) as usize
    );
    let sample_quads = |a: &SubtitleAtlas| -> Vec<_> {
        let stride = a.width as usize;
        a.quads
            .iter()
            .map(|q| {
                let mut patch = Vec::with_capacity(q.width as usize * q.height as usize);
                for row in 0..q.height as usize {
                    let start = (q.src_y as usize + row) * stride + q.src_x as usize;
                    patch.extend_from_slice(&a.r8_coverage[start..start + q.width as usize]);
                }
                (q.dst_x, q.dst_y, q.width, q.height, q.rgba, patch)
            })
            .collect()
    };
    assert_eq!(
        sample_quads(&shared_scratch),
        sample_quads(&ref_atlas),
        "shared scratch SubtitleAtlas across two renderers must never leave stale pixels or quads"
    );

    let probe = hikari_libass::probe_fork_dependency_load().expect("fork probe");
    assert!(probe.library_version >= 0x0170_5050);
    assert_eq!(probe.atlas_pages, 1);
    assert!(probe.atlas_instances >= 1);
}
