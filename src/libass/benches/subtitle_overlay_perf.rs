use hikari_libass::renderer::LibassRenderer;
use hikari_perf::bench::{BenchSpec, BenchUnit, BenchmarkResult, run, write_report};
use hikari_perf::host;
use hikari_video::subtitle_render::{SubtitleRenderConfig, SubtitleRenderStatus, SubtitleSurface};
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

fn bench_subtitles(results: &mut Vec<BenchmarkResult>) {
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
    renderer.add_memory_font("Titillium Web", &font_bytes);
    for (name, w, h, vw, vh) in [
        ("video_1080p", 1920u32, 1080u32, 1920u32, 1080u32),
        ("screen_1080p.video_720p", 1920, 1080, 1280, 720),
        ("screen_4k.video_1080p", 3840, 2160, 1920, 1080),
    ] {
        renderer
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
        renderer.set_script(script.as_bytes()).expect("set_script");
        let stride_bytes = w as usize * 4;
        let blank = || (vec![0u8; stride_bytes * h as usize], None);
        let mut pool = [blank(), blank()];
        let mut us = 0i64;
        let spec = BenchSpec::standard(format!("subtitles.heavy.{name}"), BenchUnit::Ms);
        let res = run(&spec, || {
            us = (us + 41_708) % 60_000_000;
            pool.swap(0, 1);
            let (pixels, drawn) = &mut pool[0];
            let mut surface = SubtitleSurface {
                width: w,
                height: h,
                stride_bytes,
                rgba8_premul: pixels,
            };
            let status = renderer
                .render_into(us / 1000, *drawn, &mut surface)
                .expect("render_into");
            match status {
                SubtitleRenderStatus::Rendered { drawn_bounds, .. } => *drawn = Some(drawn_bounds),
                SubtitleRenderStatus::Unchanged => {}
                SubtitleRenderStatus::Empty { .. } => panic!("the heavy script draws nothing"),
            }
            black_box(pixels.len())
        })
        .expect("bench");
        print_result(&res);
        results.push(res);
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

    let mut results = Vec::new();
    bench_subtitles(&mut results);

    if let Some(path) = report_path {
        let host = host::current();
        write_report(&path, &host, true, results).expect("write perf report");
        println!("wrote report: {}", path.display());
    }
}
