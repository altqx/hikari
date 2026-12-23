use hikari_libass::blend::{composite_overlay, premultiply_straight_alpha};
use hikari_perf::bench::{BenchSpec, BenchUnit, BenchmarkResult, run_with_setup, write_report};
use hikari_perf::host;
use hikari_video::overlay::{OverlayFrame, OverlayPixels};
use std::cell::RefCell;
use std::env;
use std::path::PathBuf;

struct Mt19937 {
    mt: [u32; 624],
    index: usize,
}

impl Mt19937 {
    fn new(seed: u32) -> Self {
        let mut mt = [0u32; 624];
        mt[0] = seed;
        for i in 1..624 {
            let prev = mt[i - 1];
            mt[i] = 1_812_433_253u32
                .wrapping_mul(prev ^ (prev >> 30))
                .wrapping_add(i as u32);
        }
        Self { mt, index: 624 }
    }

    fn twist(&mut self) {
        for i in 0..624 {
            let y = (self.mt[i] & 0x8000_0000) | (self.mt[(i + 1) % 624] & 0x7fff_ffff);
            self.mt[i] = self.mt[(i + 397) % 624] ^ (y >> 1);
            if y & 1 != 0 {
                self.mt[i] ^= 0x9908_b0df;
            }
        }
        self.index = 0;
    }

    fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            self.twist();
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }
}

fn straight_overlay(width: usize, height: usize, cover: f64) -> Vec<u8> {
    let mut out = vec![0u8; width * height * 4];
    let mut rng = Mt19937::new(1682);
    for y in 0..height {
        if ((y * 7919) % height) as f64 >= cover * height as f64 {
            continue;
        }
        for x in (width / 8)..(width - width / 8) {
            let off = (y * width + x) * 4;
            out[off] = rng.next_u32() as u8;
            out[off + 1] = rng.next_u32() as u8;
            out[off + 2] = rng.next_u32() as u8;
            out[off + 3] = if x.is_multiple_of(3) {
                255
            } else {
                rng.next_u32() as u8
            };
        }
    }
    out
}

fn print_result(r: &BenchmarkResult) {
    println!(
        "{}: p95={:.2} {} (p50={:.2} {}, spread={:.1}%)",
        r.name,
        r.p95,
        r.unit.as_str(),
        r.p50,
        r.unit.as_str(),
        r.p95_spread_percent
    );
}

#[cfg(feature = "vcpkg")]
fn bench_subtitles(results: &mut Vec<BenchmarkResult>) {
    use hikari_libass::renderer::LibassRenderer;
    use hikari_perf::bench::run;
    use hikari_video::overlay::{FontLease, RenderSnapshot};
    use hikari_video::subtitle_render::{SubtitleRenderConfig, SubtitleRendererPort};
    use std::fs;
    use std::hint::black_box;
    use std::path::Path;
    use std::sync::Arc;

    let mut script = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, \
         Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Sign,Titillium Web,64,&H00F0F0F0,&H000000FF,&H00202020,&H80000000,1,0,0,0,100,100,0,0,1,\
         4,3,5,40,40,40,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..24 {
        let x = 160 + (i % 6) * 320;
        let y = 140 + (i / 6) * 260;
        script.push_str(&format!(
            "Dialogue: 0,0:00:00.00,0:01:00.00,Sign,,0,0,0,,{{\\move({x},{y},{},{})\\blur{}\\frz{}\\fad(300,300)\\clip(m {} {} l {} {} {} {} {} {})}}Sign {i} the heavy one\n\
             Dialogue: 1,0:00:00.00,0:01:00.00,Sign,,0,0,0,,{{\\pos({x},{})\\blur2\\bord2\\p1}}m 0 0 b 40 -30 120 -30 160 0 b 120 30 40 30 0 0{{\\p0}}\n",
            x + 40,
            y + 20,
            2 + i % 4,
            (i * 7) % 30 - 15,
            x - 200,
            y - 120,
            x + 200,
            y - 100,
            x + 180,
            y + 120,
            x - 180,
            y + 100,
            y + 60
        ));
    }

    let font_path = env::var_os("HIKARI_TEST_FONT")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| {
            let sdk = PathBuf::from(
                "/home/altq/Work/hikari-sdk-6121/qt-6.12.1-linux/Examples/Qt-6.12.1/quickcontrols/wearable/WearableStyle/fonts/TitilliumWeb-Regular.ttf",
            );
            sdk.is_file().then_some(sdk)
        })
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .expect("repo root")
                .join("tests/fixtures/libass-fork/forktest-sym0020.ttf")
        });
    let font_bytes: Arc<[u8]> = fs::read(&font_path).expect("read test font").into();
    println!("subtitle_perf font: {}", font_path.display());

    let mut renderer = LibassRenderer::new();
    renderer
        .prepare(RenderSnapshot {
            script: script.as_bytes().to_vec(),
            fonts: vec![FontLease {
                family: "Titillium Web".to_owned(),
                bytes: Arc::clone(&font_bytes),
            }],
            default_family: "Titillium Web".to_owned(),
            system_fonts: false,
        })
        .expect("prepare");

    for (name, w, h, vw, vh) in [
        ("video_1080p", 1920, 1080, 1920, 1080),
        ("screen_1080p.video_720p", 1920, 1080, 1280, 720),
        ("screen_4k.video_1080p", 3840, 2160, 1920, 1080),
    ] {
        let mut us = 0i64;
        let spec = BenchSpec::standard(format!("subtitles.heavy.{name}"), BenchUnit::Ms);
        let res = run(&spec, || {
            us = (us + 41_708) % 60_000_000;
            let frame = renderer
                .render_scaled(us, w, h, vw, vh)
                .expect("render_scaled");
            assert!(!frame.empty);
            black_box(frame.pixels.len())
        })
        .expect("bench");
        print_result(&res);
        results.push(res);
    }

    let mut atlas_renderer = LibassRenderer::new();
    atlas_renderer.add_memory_font("Titillium Web", &font_bytes);
    for (name, w, h, vw, vh) in [
        ("video_1080p", 1920u32, 1080u32, 1920u32, 1080u32),
        ("screen_1080p.video_720p", 1920, 1080, 1280, 720),
        ("screen_4k.video_1080p", 3840, 2160, 1920, 1080),
    ] {
        atlas_renderer
            .configure(&SubtitleRenderConfig {
                frame_width: w,
                frame_height: h,
                storage_width: vw,
                storage_height: vh,
                system_fonts: false,
                default_family: Some("Titillium Web".to_owned()),
                ..SubtitleRenderConfig::default()
            })
            .expect("configure");
        atlas_renderer
            .set_script(script.as_bytes())
            .expect("set_script");
        let mut us = 0i64;
        let spec = BenchSpec::standard(
            format!("subtitles.heavy.{name}.atlas_zerocopy"),
            BenchUnit::Ms,
        );
        let res = run(&spec, || {
            us = (us + 41_708) % 60_000_000;
            atlas_renderer
                .with_packed_atlas(us / 1000, 4096, 1, 8, |aw, ah, pages, buf, quads| {
                    black_box((aw, ah, pages, buf.len(), quads.len()));
                    quads.len()
                })
                .expect("zerocopy atlas")
        })
        .expect("atlas bench");
        print_result(&res);
    }
}

fn main() {
    let mut report_path: Option<PathBuf> = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--report" {
            report_path = args.next().map(PathBuf::from);
        }
    }

    const W: usize = 1920;
    const H: usize = 1080;
    let mut results = Vec::new();

    for (name, cover) in [("sparse", 0.15), ("dense", 0.9)] {
        let source = straight_overlay(W, H, cover);
        let pixels = RefCell::new(vec![0u8; source.len()]);
        let spec = BenchSpec::standard(
            format!("backends.overlay.premultiply_1080p_{name}"),
            BenchUnit::Us,
        );
        let res = run_with_setup(
            &spec,
            || {
                pixels.borrow_mut().copy_from_slice(&source);
            },
            |()| premultiply_straight_alpha(&mut pixels.borrow_mut(), W, H, W * 4),
        )
        .expect("bench premultiply");
        print_result(&res);
        results.push(res);
    }

    let mut premultiplied = straight_overlay(W, H, 0.3);
    premultiply_straight_alpha(&mut premultiplied, W, H, W * 4);
    let overlay = OverlayFrame {
        width: W as i32,
        height: H as i32,
        stride: W * 4,
        pixels: OverlayPixels::from_vec(premultiplied),
        empty: false,
        ..OverlayFrame::default()
    };
    let picture = vec![0x80u8; W * H * 4];
    let composited = RefCell::new(vec![0u8; picture.len()]);
    let spec = BenchSpec::standard("application.overlay.composite_1080p", BenchUnit::Us);
    let res = run_with_setup(
        &spec,
        || {
            composited.borrow_mut().copy_from_slice(&picture);
        },
        |()| {
            let mut dst = composited.borrow_mut();
            composite_overlay(&overlay, &mut dst, W, H, W * 4);
            dst[0]
        },
    )
    .expect("bench composite");
    print_result(&res);
    results.push(res);

    #[cfg(feature = "vcpkg")]
    bench_subtitles(&mut results);

    if let Some(path) = report_path {
        let host = host::current();
        write_report(&path, &host, true, results).expect("write perf report");
        println!("wrote report: {}", path.display());
    }
}
