#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, Modifiers, MouseButton, ParentElement as _,
    Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px,
};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{Selection, SubtitleDocument};
use hikari_panel_video::{CHROME_HEIGHT, VideoPanelView};
use hikari_perf::bench::{
    BenchUnit, BenchmarkResult, RunSummary, WARM_WARMUP, wants_workload, write_report,
};
use hikari_perf::host;
use hikari_perf::stats::distribution_of;
use hikari_seams::{
    Point2D, ServiceRegistry, TextExtents, TextMeasurePort, TextMeasureStyle, Timecodes,
    VideoMetadata, VideoViewport,
};
use hikari_settings::WindowId;
use hikari_shell::{
    I18nEntity, I18nHandle, MediaSessionChanged, MediaSessionEntity, MediaSessionHandle,
    ServiceRegistryGlobal, SharedSessionEntity, SharedSessionHandle, VideoPointerEvent,
    VideoPointerKind, WorkspaceEntity, WorkspaceHandle, document_on_video, install_shell_globals,
    register_shell_window,
};
use hikari_visual_overlay::{
    VisualToolsChanged, activate_family, register as register_visual, visual_tools,
};
use hikari_visual_tools::{Family, PointF, named_handle_at};

const LINES_50K: usize = 50_000;
const SIGN_TIME_MS: i64 = 12_500;
const ZOOM_STEPS_PER_RUN: usize = 200;
const RESIZE_STEPS_PER_RUN: usize = 300;
const RESIZE_STEP_INTERVAL: Duration = Duration::from_millis(16);
const MEASURED_RUNS: usize = 5;
const DRAG_RADIUS_PX: f64 = 150.0;

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let size = style.font_size.max(8.0);
        let chars = text.chars().count().max(1) as f64;
        Some(TextExtents {
            width: chars * size * 0.55 * (style.scale_x / 100.0).max(0.1)
                + (chars - 1.0).max(0.0) * style.spacing,
            height: size * (style.scale_y / 100.0).max(0.1),
            descent: size * 0.2,
            ext_lead: 0.0,
        })
    }
}

struct BenchRoot {
    width: f32,
    height: f32,
    panel: Entity<VideoPanelView>,
}

impl Render for BenchRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(self.width))
            .h(px(self.height))
            .flex()
            .flex_col()
            .child(self.panel.clone())
    }
}

fn overlay_50k_script() -> SubtitleDocument {
    let mut s = String::with_capacity(LINES_50K * 96 + 1024);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    );
    for name in ["Default", "Top", "Sign"] {
        s.push_str("Style: ");
        s.push_str(name);
        s.push_str(
            ",Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
        );
    }
    s.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    let styles = ["Default", "Top", "Sign"];
    let actors = ["Alice", "Bob", "Carol", ""];
    for i in 0..LINES_50K {
        let start_cs = (i as u64) * 180;
        let end_cs = start_cs + 160;
        let fmt_t = |cs: u64| {
            let h = cs / 360_000;
            let m = (cs / 6_000) % 60;
            let sec = (cs / 100) % 60;
            let c = cs % 100;
            format!("{h}:{m:02}:{sec:02}.{c:02}")
        };
        let kind = if i % 11 == 0 { "Comment" } else { "Dialogue" };
        let style = styles[i % styles.len()];
        let actor = actors[i % actors.len()];
        let text = match i % 5 {
            0 => format!("{{\\i1}}Line {i}{{\\i0}} with {{\\c&H00FF00&}}tags{{\\r}} and text"),
            1 => format!("Plain dialogue number {i} across two\\Nbalanced lines here"),
            2 => format!("{{\\k20}}ka{{\\k30}}ra{{\\k25}}oke {i} line"),
            3 => format!("日本語の字幕ライン {i} with mixed words"),
            _ => format!("Simple subtitle line {i} for editing"),
        };
        s.push_str(&format!(
            "{kind}: 0,{},{},{style},{actor},0,0,0,,{text}\n",
            fmt_t(start_cs),
            fmt_t(end_cs)
        ));
    }
    s.push_str(
        "Dialogue: 1,0:00:12.00,0:00:13.50,Default,,0,0,0,,\
         {\\an5\\pos(960,540)\\fs72\\bord4\\blur3}Overlay drag probe\n",
    );
    SubtitleDocument::new(load_ass(s.as_bytes()).document)
}

fn proc_mib(path: &str, key: &str) -> f64 {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return 0.0;
    };
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let kb: f64 = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0.0);
            return kb / 1024.0;
        }
    }
    0.0
}

fn setup_globals(cx: &mut App, doc: SubtitleDocument) {
    install_shell_globals(cx);
    let mut services = ServiceRegistry::new();
    services.set_text_measure(Arc::new(FixedMeasure));
    cx.set_global(ServiceRegistryGlobal::new(services));
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut s = SharedSessionEntity::new();
        s.bind_workspace(&workspace, cx);
        s
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media.clone()));

    let sign_id = doc.lines().last().expect("sign probe line").id;
    let doc_id = workspace.update(cx, |ws, wcx| ws.create_unsaved(doc, wcx));
    if let Some(session) = workspace.read(cx).session_entity(doc_id) {
        session.update(cx, |ent, scx| {
            ent.set_selection(
                Selection {
                    active: Some(sign_id),
                    selected: BTreeSet::from([sign_id]),
                    anchor: Some(sign_id),
                    extent: None,
                },
                scx,
            );
        });
    }

    let tc = Timecodes::cfr(24, 1, 600);
    media.update(cx, |m, mcx| {
        m.update_timeline(
            |tl| {
                tl.set_video(
                    None,
                    VideoMetadata {
                        width: 1920,
                        height: 1080,
                        sar_num: 1,
                        sar_den: 1,
                        frame_count: 600,
                        duration_ms: 25_000,
                        ..VideoMetadata::default()
                    },
                    tc,
                    Vec::new(),
                );
                tl.set_current_frame(Some(300));
            },
            mcx,
        );
        m.seek_ms(SIGN_TIME_MS, Instant::now(), mcx);
    });

    register_visual(cx);
}

fn build_harness(
    cx: &mut TestAppContext,
    doc: SubtitleDocument,
    width: f32,
    height: f32,
) -> (
    Entity<BenchRoot>,
    Entity<VideoPanelView>,
    &mut VisualTestContext,
) {
    cx.update(|cx| setup_globals(cx, doc));
    let mut panel_slot: Option<Entity<VideoPanelView>> = None;
    let (root, vcx) = cx.add_window_view(|window, cx| {
        register_shell_window(window, cx);
        let i18n = cx.global::<I18nHandle>().0.clone();
        let panel = cx.new(|pcx| {
            let mut view = VideoPanelView::new(WindowId(0), i18n, pcx);
            let dummy = view.set_dummy_video(1920, 1080, pcx);
            dummy.set_subtitle_overlay(1920, 1080, None);
            view
        });
        panel_slot = Some(panel.clone());
        BenchRoot {
            width,
            height,
            panel,
        }
    });
    let panel = panel_slot.expect("VideoPanelView constructed");
    let _ = vcx.refresh();
    vcx.run_until_parked();
    (root, panel, vcx)
}

fn find_handle(vcx: &mut VisualTestContext, vp: &VideoViewport) -> Point2D {
    let overlay = vcx.update(|_, cx| {
        let handle = visual_tools(WindowId(0), cx);
        handle.update(cx, |ctrl, ccx| ctrl.active_overlay(vp, ccx).clone())
    });
    let dpr = f64::from(vp.scale_factor).max(1.0);
    let mut target_id: Option<i32> = None;
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;
    let mut hits = 0usize;
    let mut y = 0.0_f64;
    while y < vp.stage_rect.height {
        let mut x = 0.0_f64;
        while x < vp.stage_rect.width {
            let dev = PointF::new((x * dpr) as f32, (y * dpr) as f32);
            if let Some(id) = named_handle_at(&overlay, dev)
                && (target_id.is_none() || target_id == Some(id))
            {
                target_id = Some(id);
                sum_x += vp.stage_rect.x + x;
                sum_y += vp.stage_rect.y + y;
                hits += 1;
            }
            x += 4.0;
        }
        y += 4.0;
    }
    if hits > 0 {
        Point2D::new(sum_x / hits as f64, sum_y / hits as f64)
    } else {
        Point2D::new(
            vp.image_rect.x + vp.image_rect.width * 0.5,
            vp.image_rect.y + vp.image_rect.height * 0.5,
        )
    }
}

fn summarize_runs(
    name: &str,
    run_summaries: Vec<RunSummary>,
    observations: BTreeMap<String, f64>,
) -> BenchmarkResult {
    let p50s: Vec<f64> = run_summaries.iter().map(|r| r.p50).collect();
    let p95s: Vec<f64> = run_summaries.iter().map(|r| r.p95).collect();
    let maxs: Vec<f64> = run_summaries.iter().map(|r| r.max).collect();
    let p50_dist = distribution_of(p50s);
    let p95_dist = distribution_of(p95s.clone());
    let max_dist = distribution_of(maxs);
    let min_p95 = p95s.iter().copied().fold(f64::INFINITY, f64::min);
    let max_p95 = p95s.iter().copied().fold(0.0_f64, f64::max);
    let spread = if min_p95 > 0.0 {
        (max_p95 - min_p95) / min_p95 * 100.0
    } else {
        0.0
    };
    BenchmarkResult {
        name: name.to_owned(),
        unit: BenchUnit::Ms,
        p50: p50_dist.p50,
        p95: p95_dist.p50,
        max: max_dist.max,
        p95_spread_percent: spread,
        runs: run_summaries,
        observations,
    }
}

fn bench_video_overlay_zoom_step() -> BenchmarkResult {
    let chrome_h = CHROME_HEIGHT as f32;
    let mut cx = TestAppContext::single();
    let (_root, panel, vcx) =
        build_harness(&mut cx, overlay_50k_script(), 1000.0, 562.0 + chrome_h);
    vcx.update(|_, cx| activate_family(WindowId(0), Family::Position, cx));
    let _ = vcx.refresh();
    vcx.run_until_parked();

    let mut step = 0usize;
    let mut run_step = || -> f64 {
        let k = step % 20;
        step += 1;
        let zoom = 8.0_f64.powf(if k < 10 { k + 1 } else { 19 - k } as f64 / 10.0);
        let (video_before, overlay_before) = vcx.read(|cx| {
            let s = panel.read(cx).paint_stats();
            (s.video_paints, s.overlay_paints)
        });

        let t0 = Instant::now();
        vcx.update(|_, cx| {
            panel.update(cx, |v, pcx| v.set_zoom(zoom, pcx));
        });
        let _ = vcx.refresh();
        vcx.run_until_parked();
        let dt_ms = t0.elapsed().as_secs_f64() * 1_000.0;

        let (video_after, overlay_after, vp) = vcx.read(|cx| {
            let p = panel.read(cx);
            let s = p.paint_stats();
            (s.video_paints, s.overlay_paints, p.viewport())
        });
        assert!(
            video_after > video_before && overlay_after > overlay_before,
            "application.video.overlay_zoom_step: zoom step did not repaint video and overlay"
        );
        assert!(vp.is_valid());
        assert!(
            (vp.zoom - zoom).abs() < 1e-6,
            "application.video.overlay_zoom_step: expected zoom {zoom}, got {}",
            vp.zoom
        );
        black_box(vp.generation);
        dt_ms
    };

    let warm_start = Instant::now();
    while warm_start.elapsed() < WARM_WARMUP {
        let _ = run_step();
    }

    let base_rss_mib = proc_mib("/proc/self/status", "VmRSS:");
    let mut run_summaries = Vec::with_capacity(MEASURED_RUNS);
    let mut all_samples_ms = Vec::with_capacity(MEASURED_RUNS * ZOOM_STEPS_PER_RUN);
    for _ in 0..MEASURED_RUNS {
        let mut step_times_ms = Vec::with_capacity(ZOOM_STEPS_PER_RUN);
        for _ in 0..ZOOM_STEPS_PER_RUN {
            let dt = run_step();
            step_times_ms.push(dt);
            all_samples_ms.push(dt);
        }
        run_summaries.push(RunSummary::from(distribution_of(step_times_ms)));
    }

    let busy_dist = distribution_of(all_samples_ms);
    let mut obs = BTreeMap::new();
    obs.insert("stepsPerRun".to_owned(), ZOOM_STEPS_PER_RUN as f64);
    obs.insert("guiBusyMsP95".to_owned(), busy_dist.p95);
    obs.insert("guiBusyMsMax".to_owned(), busy_dist.max);
    let hwm = proc_mib("/proc/self/status", "VmHWM:");
    if hwm > 0.0 {
        obs.insert("peakGrowthMiB".to_owned(), (hwm - base_rss_mib).max(0.0));
    }

    let result = summarize_runs("application.video.overlay_zoom_step", run_summaries, obs);
    println!(
        "{}: p50={:.3} ms  p95={:.3} ms  max={:.3} ms  guiBusyP95={:.3} ms  spread={:.1}%",
        result.name, result.p50, result.p95, result.max, busy_dist.p95, result.p95_spread_percent
    );
    result
}

fn bench_video_overlay_drag_resize() -> BenchmarkResult {
    let chrome_h = CHROME_HEIGHT as f32;
    let mut cx = TestAppContext::single();
    let (root, panel, vcx) = build_harness(&mut cx, overlay_50k_script(), 1000.0, 562.0 + chrome_h);
    vcx.update(|_, cx| activate_family(WindowId(0), Family::Position, cx));
    let _ = vcx.refresh();
    vcx.run_until_parked();

    let base_rss_mib = proc_mib("/proc/self/status", "VmRSS:");
    let mut run_summaries = Vec::with_capacity(MEASURED_RUNS);
    let mut settle_ms = Vec::with_capacity(MEASURED_RUNS);
    let mut gap_p95_runs = Vec::with_capacity(MEASURED_RUNS);
    let mut gap_max_runs = Vec::with_capacity(MEASURED_RUNS);

    for run_idx in 0..=MEASURED_RUNS {
        let mut step_times_ms = Vec::with_capacity(RESIZE_STEPS_PER_RUN);
        let mut last_settle_ms = 0.0_f64;
        let run_origin = Instant::now();

        for step in 0..RESIZE_STEPS_PER_RUN {
            let target_time = run_origin + RESIZE_STEP_INTERVAL * step as u32;
            let now = Instant::now();
            if target_time > now {
                thread::sleep(target_time - now);
            }
            let width = if step < 150 {
                1000.0 - 2.0 * step as f32
            } else {
                1000.0 - 2.0 * (RESIZE_STEPS_PER_RUN - step) as f32
            };
            let height = (width * 0.5625).round() + chrome_h;
            let (video_before, overlay_before) = vcx.read(|cx| {
                let s = panel.read(cx).paint_stats();
                (s.video_paints, s.overlay_paints)
            });

            let t0 = Instant::now();
            vcx.update(|_, cx| {
                root.update(cx, |r, rcx| {
                    r.width = width;
                    r.height = height;
                    rcx.notify();
                });
            });
            let _ = vcx.refresh();
            vcx.run_until_parked();
            let dt_ms = t0.elapsed().as_secs_f64() * 1_000.0;

            let (video_after, overlay_after, vp) = vcx.read(|cx| {
                let p = panel.read(cx);
                let s = p.paint_stats();
                (s.video_paints, s.overlay_paints, p.viewport())
            });
            assert!(
                video_after > video_before && overlay_after > overlay_before,
                "application.video.overlay_drag: resize step did not repaint video and overlay"
            );
            assert!(vp.is_valid());
            black_box(vp.generation);
            step_times_ms.push(dt_ms);
            last_settle_ms = dt_ms;
        }

        if run_idx > 0 {
            let dist = distribution_of(step_times_ms);
            gap_p95_runs.push(dist.p95);
            gap_max_runs.push(dist.max);
            settle_ms.push(last_settle_ms);
            run_summaries.push(RunSummary::from(dist));
        }
    }

    let settle_dist = distribution_of(settle_ms);
    let mut obs = BTreeMap::new();
    obs.insert("settleMsMedian".to_owned(), settle_dist.p50);
    obs.insert("stepsPerRun".to_owned(), RESIZE_STEPS_PER_RUN as f64);
    for (idx, (p95, max)) in gap_p95_runs.iter().zip(gap_max_runs.iter()).enumerate() {
        obs.insert(format!("run{idx}GuiGapMsP95"), *p95);
        obs.insert(format!("run{idx}GuiGapMsMax"), *max);
    }
    let hwm = proc_mib("/proc/self/status", "VmHWM:");
    if hwm > 0.0 {
        obs.insert("peakGrowthMiB".to_owned(), (hwm - base_rss_mib).max(0.0));
    }
    let pss = proc_mib("/proc/self/smaps_rollup", "Pss:");
    if pss > 0.0 {
        obs.insert("pssMiBAfter".to_owned(), pss);
    }

    let result = summarize_runs("application.video.overlay_drag", run_summaries, obs);
    println!(
        "{}: p50={:.3} ms  p95={:.3} ms  max={:.3} ms  settleMedian={:.3} ms  spread={:.1}%",
        result.name, result.p50, result.p95, result.max, settle_dist.p50, result.p95_spread_percent
    );
    result
}

enum InjectedEvent {
    Move { pos: Point2D, sent_at: Instant },
    Release { pos: Point2D, sent_at: Instant },
}

fn clamp_to_image(pos: Point2D, vp: &VideoViewport) -> Point2D {
    let min_x = vp.image_rect.x + 4.0;
    let max_x = (vp.image_rect.x + vp.image_rect.width - 4.0).max(min_x);
    let min_y = vp.image_rect.y + 4.0;
    let max_y = (vp.image_rect.y + vp.image_rect.height - 4.0).max(min_y);
    Point2D::new(pos.x.clamp(min_x, max_x), pos.y.clamp(min_y, max_y))
}

fn script_on_video(cx: &App) -> Option<Vec<u8>> {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let document = workspace.active_session(cx)?.document().clone();
    let shown = document_on_video(workspace.active_document()?, document, cx);
    let options = SaveOptions {
        renderer: true,
        hide_original_on_video: false,
    };
    Some(encode_ass(shown.parts(), options))
}

fn bench_handle_drag(family: Family, tool: &str, hz: usize, duration_ms: u64) -> BenchmarkResult {
    let name = format!("app.overlay_drag.{tool}.{hz}hz");
    let mut cx = TestAppContext::single();
    let (_root, panel, vcx) = build_harness(&mut cx, overlay_50k_script(), 1536.0, 768.0);

    let overlay_updates = Arc::new(AtomicUsize::new(0));
    let updates_sub = Arc::clone(&overlay_updates);
    let _subscriptions = vcx.update(|_, cx| {
        activate_family(WindowId(0), family, cx);
        let handle = visual_tools(WindowId(0), cx);
        let media = cx.global::<MediaSessionHandle>().0.clone();
        [
            cx.subscribe(&handle, move |_, _: &VisualToolsChanged, _| {
                updates_sub.fetch_add(1, Ordering::Relaxed);
            }),
            cx.subscribe(&media, |_, event: &MediaSessionChanged, cx| {
                if event.preview_changed {
                    black_box(script_on_video(cx));
                }
            }),
        ]
    });
    let _ = vcx.refresh();
    vcx.run_until_parked();

    let vp = vcx.read(|cx| panel.read(cx).viewport());
    assert!(vp.is_valid(), "{name}: invalid initial viewport");
    let handle_pos = find_handle(vcx, &vp);
    let total_moves = (hz as u64 * duration_ms / 1000) as usize;
    let period = Duration::from_nanos(1_000_000_000 / hz as u64);

    let mut run_summaries = Vec::with_capacity(MEASURED_RUNS);
    let mut delivered_runs = Vec::with_capacity(MEASURED_RUNS);
    let mut updates_per_move_runs = Vec::with_capacity(MEASURED_RUNS);
    let mut per_frame_runs = Vec::with_capacity(MEASURED_RUNS);
    let mut queue_p95_runs = Vec::with_capacity(MEASURED_RUNS);
    let mut idle_ms_runs = Vec::with_capacity(MEASURED_RUNS);
    let mut frames_runs = Vec::with_capacity(MEASURED_RUNS);

    for run_idx in 0..=MEASURED_RUNS {
        overlay_updates.store(0, Ordering::Relaxed);

        vcx.update(|window, cx| {
            panel.update(cx, |v, vcx| {
                v.inject_pointer(
                    VideoPointerEvent {
                        kind: VideoPointerKind::Move,
                        position: handle_pos,
                        button: None,
                        modifiers: Modifiers::none(),
                    },
                    window,
                    vcx,
                );
                v.inject_pointer(
                    VideoPointerEvent {
                        kind: VideoPointerKind::Down,
                        position: handle_pos,
                        button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    },
                    window,
                    vcx,
                );
            });
        });
        let _ = vcx.refresh();
        vcx.run_until_parked();

        let (tx, rx) = mpsc::channel::<InjectedEvent>();
        let producer = thread::spawn(move || {
            let origin = Instant::now();
            let mut last_pos = handle_pos;
            for i in 1..=total_moves {
                let due = origin + period * i as u32;
                let now = Instant::now();
                if due > now {
                    thread::sleep(due - now);
                }
                let angle = std::f64::consts::TAU * i as f64 / total_moves as f64;
                let raw = Point2D::new(
                    handle_pos.x + DRAG_RADIUS_PX * (angle.cos() - 1.0),
                    handle_pos.y + DRAG_RADIUS_PX * angle.sin(),
                );
                last_pos = clamp_to_image(raw, &vp);
                let _ = tx.send(InjectedEvent::Move {
                    pos: last_pos,
                    sent_at: Instant::now(),
                });
            }
            let _ = tx.send(InjectedEvent::Release {
                pos: last_pos,
                sent_at: Instant::now(),
            });
        });

        let mut frame_stamps = vec![Instant::now()];
        let mut queue_delays_ms = Vec::with_capacity(total_moves);
        let mut release_sent_at: Option<Instant> = None;

        while release_sent_at.is_none() {
            let first = rx.recv().expect("producer dropped before release");
            let mut batch = vec![first];
            while let Ok(ev) = rx.try_recv() {
                batch.push(ev);
            }
            let paints_before = vcx.read(|cx| panel.read(cx).paint_stats().overlay_paints);
            vcx.update(|window, cx| {
                panel.update(cx, |v, vcx| {
                    for ev in batch {
                        match ev {
                            InjectedEvent::Move { pos, sent_at } => {
                                queue_delays_ms.push(sent_at.elapsed().as_secs_f64() * 1_000.0);
                                let out = v.inject_pointer(
                                    VideoPointerEvent {
                                        kind: VideoPointerKind::Move,
                                        position: pos,
                                        button: None,
                                        modifiers: Modifiers::none(),
                                    },
                                    window,
                                    vcx,
                                );
                                black_box(out);
                            }
                            InjectedEvent::Release { pos, sent_at } => {
                                release_sent_at = Some(sent_at);
                                let out = v.inject_pointer(
                                    VideoPointerEvent {
                                        kind: VideoPointerKind::Up,
                                        position: pos,
                                        button: Some(MouseButton::Left),
                                        modifiers: Modifiers::none(),
                                    },
                                    window,
                                    vcx,
                                );
                                black_box(out);
                            }
                        }
                    }
                });
            });
            let _ = vcx.refresh();
            vcx.run_until_parked();
            let paints_after = vcx.read(|cx| panel.read(cx).paint_stats().overlay_paints);
            assert!(
                paints_after > paints_before,
                "{name}: drag frame did not paint stage"
            );
            frame_stamps.push(Instant::now());
        }

        let idle_at = *frame_stamps.last().expect("final frame timestamp");
        producer.join().expect("drag producer joined");

        let undone = vcx.update(|_, cx| {
            let still_dragging = visual_tools(WindowId(0), cx).read(cx).gesture_active();
            assert!(!still_dragging, "{name}: gesture remained active after Up");
            let ws = cx.global::<WorkspaceHandle>().0.clone();
            let sess = ws.read(cx).active_session_entity().expect("active session");
            sess.update(cx, |doc, dcx| doc.undo(dcx))
        });
        assert!(undone, "{name}: drag left nothing to undo");
        let _ = vcx.refresh();
        vcx.run_until_parked();

        if run_idx > 0 {
            let mut intervals_ms = Vec::with_capacity(frame_stamps.len().saturating_sub(1));
            for pair in frame_stamps.windows(2) {
                intervals_ms.push(pair[1].duration_since(pair[0]).as_secs_f64() * 1_000.0);
            }
            let drag_frames = intervals_ms.len();
            let delivered = queue_delays_ms.len();
            let updates = overlay_updates.load(Ordering::Relaxed);
            let q_dist = distribution_of(queue_delays_ms);
            let idle_ms = idle_at
                .saturating_duration_since(release_sent_at.expect("release timestamp"))
                .as_secs_f64()
                * 1_000.0;

            delivered_runs.push(delivered as f64);
            updates_per_move_runs.push(if delivered > 0 {
                updates as f64 / delivered as f64
            } else {
                0.0
            });
            per_frame_runs.push(if drag_frames > 0 {
                delivered as f64 / drag_frames as f64
            } else {
                0.0
            });
            queue_p95_runs.push(q_dist.p95);
            idle_ms_runs.push(idle_ms);
            frames_runs.push(drag_frames as f64);
            run_summaries.push(RunSummary::from(distribution_of(intervals_ms)));
        }
    }

    let mean = |v: &[f64]| {
        if v.is_empty() {
            0.0
        } else {
            v.iter().sum::<f64>() / v.len() as f64
        }
    };
    let worst_queue = queue_p95_runs.iter().copied().fold(0.0_f64, f64::max);
    let worst_idle = idle_ms_runs.iter().copied().fold(0.0_f64, f64::max);

    let mut obs = BTreeMap::new();
    obs.insert("dragMs".to_owned(), duration_ms as f64);
    obs.insert("movesInjectedPerRun".to_owned(), total_moves as f64);
    obs.insert(
        "overlayUpdatesPerMove".to_owned(),
        mean(&updates_per_move_runs),
    );
    obs.insert("movesDeliveredPerRun".to_owned(), mean(&delivered_runs));
    obs.insert("framesPerRun".to_owned(), mean(&frames_runs));
    obs.insert("movesPerFrame".to_owned(), mean(&per_frame_runs));
    obs.insert("queueDelayP95MsWorstRun".to_owned(), worst_queue);
    obs.insert("releaseToIdleMsWorstRun".to_owned(), worst_idle);

    let result = summarize_runs(&name, run_summaries, obs);
    println!(
        "{}: p50={:.3} ms  p95={:.3} ms  max={:.3} ms  queueP95Worst={:.3} ms  idleWorst={:.3} ms  spread={:.1}%",
        result.name,
        result.p50,
        result.p95,
        result.max,
        worst_queue,
        worst_idle,
        result.p95_spread_percent
    );
    result
}

fn main() {
    let mut out_path: Option<PathBuf> = None;
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out_path = args.next().map(PathBuf::from),
            "--only" => only = args.next(),
            "--bench" => {}
            _ => {}
        }
    }

    let mut results = Vec::new();
    if wants_workload(only.as_deref(), "application.video.overlay_zoom_step") {
        results.push(bench_video_overlay_zoom_step());
    }
    if wants_workload(only.as_deref(), "application.video.overlay_drag") {
        results.push(bench_video_overlay_drag_resize());
    }
    if wants_workload(only.as_deref(), "app.overlay_drag.position.1000hz") {
        results.push(bench_handle_drag(Family::Position, "position", 1000, 500));
    }
    if wants_workload(only.as_deref(), "app.overlay_drag.position.125hz") {
        results.push(bench_handle_drag(Family::Position, "position", 125, 2000));
    }
    if wants_workload(only.as_deref(), "app.overlay_drag.scale.1000hz") {
        results.push(bench_handle_drag(Family::Scale, "scale", 1000, 500));
    }
    if wants_workload(only.as_deref(), "app.overlay_drag.scale.125hz") {
        results.push(bench_handle_drag(Family::Scale, "scale", 125, 2000));
    }

    if let Some(path) = out_path {
        let host = host::current();
        write_report(&path, &host, true, results).expect("write perf report");
    }
}
