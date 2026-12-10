#![forbid(unsafe_code)]

use gpui::{App, Bounds, Entity, Window, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;
use hikari_spike_grid::generate::write_generated_ass;
use hikari_spike_grid::grid::SubtitleGridView;
use hikari_spike_grid::metrics::{MemorySample, linear_slope, read_linux_memory, summarize};
use hikari_spike_grid::model::{ColumnId, GridModel, NavMove};
use hikari_spike_grid::tags::GridTagsMode;
use std::cell::RefCell;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

fn format_gpu(window: &Window) -> String {
    match window.gpu_specs() {
        Some(specs) => format!(
            "device=\"{}\" driver=\"{}\" info=\"{}\" software={}",
            specs.device_name, specs.driver_name, specs.driver_info, specs.is_software_emulated
        ),
        None => "device=\"none\" driver=\"none\" info=\"none\" software=true".to_string(),
    }
}

fn mib(kib: u64) -> f64 {
    (kib as f64) / 1024.0
}

fn open_bounds(cx: &App) -> Bounds<gpui::Pixels> {
    Bounds::centered(None, size(px(1536.0), px(768.0)), cx)
}

fn run_bench_open(path: PathBuf) {
    let t0 = Instant::now();
    let bytes = fs::read(&path).expect("read generated ass");
    let read_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t_parse = Instant::now();
    let model = GridModel::from_ass_bytes(&bytes);
    let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;
    let rows = model.row_count();

    let t_app = Instant::now();
    let model_cell = RefCell::new(Some(model));
    application().run(move |cx: &mut App| {
        let app_init_ms = t_app.elapsed().as_secs_f64() * 1000.0;
        let bounds = open_bounds(cx);
        let t_win = Instant::now();
        let model = model_cell.borrow_mut().take().unwrap();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                let scale = window.scale_factor();
                cx.new(|cx| {
                    let mut view = SubtitleGridView::new(model, cx);
                    view.on_first_paint = Some(Box::new(move |window, cx| {
                        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
                        let paint_ms = t_win.elapsed().as_secs_f64() * 1000.0;
                        let mem = read_linux_memory();
                        let gpu_now = format_gpu(window);
                        println!(
                            "OPEN rows={rows} read_ms={read_ms:.2} parse_ms={parse_ms:.2} app_init_ms={app_init_ms:.2} first_paint_ms={paint_ms:.2} total_ms={total_ms:.2} pss_mib={:.2} rss_mib={:.2} scale={scale:.2} {gpu_now}",
                            mib(mem.pss_kib),
                            mib(mem.rss_kib)
                        );
                        cx.quit();
                    }));
                    view
                })
            },
        )
        .detach_and_log_err(cx);
    });
}

enum InteractPhase {
    Warmup(usize),
    Scroll {
        rep: usize,
        step: usize,
        last_frame: Instant,
        samples: Vec<f64>,
    },
    Select {
        rep: usize,
        step: usize,
        op_start: Instant,
        samples: Vec<f64>,
    },
}

struct InteractState {
    reps: usize,
    steps: usize,
    phase: InteractPhase,
    prepaint_ms: Vec<f64>,
    paint_ms: Vec<f64>,
    peak_pss_kib: u64,
    peak_rss_kib: u64,
}

impl InteractState {
    fn sample_mem(&mut self) {
        let mem = read_linux_memory();
        self.peak_pss_kib = self.peak_pss_kib.max(mem.pss_kib);
        self.peak_rss_kib = self.peak_rss_kib.max(mem.rss_kib);
    }
}

fn schedule_interact_step(
    view: Entity<SubtitleGridView>,
    state: Rc<RefCell<InteractState>>,
    window: &mut Window,
) {
    window.on_next_frame(move |window, cx| {
        let now = Instant::now();
        let mut st = state.borrow_mut();
        st.sample_mem();
        if !matches!(st.phase, InteractPhase::Warmup(_)) {
            let (pre_ms, pnt_ms) = view.read_with(cx, |v, _| (v.last_prepaint_ms, v.last_paint_ms));
            st.prepaint_ms.push(pre_ms);
            st.paint_ms.push(pnt_ms);
        }
        let reps = st.reps;
        let steps = st.steps;
        let peak_pss_kib = st.peak_pss_kib;
        let peak_rss_kib = st.peak_rss_kib;

        let next_phase = match &mut st.phase {
            InteractPhase::Warmup(done) => {
                *done += 1;
                let step = *done;
                view.update(cx, |v, cx| {
                    v.model.scroll_by(0.0, v.model.row_height * 5.0);
                    v.model.click_row(step * 10, false, false);
                    cx.notify();
                });
                if *done >= 12 {
                    view.update(cx, |v, cx| {
                        v.model.set_scroll_y(0.0);
                        v.model.click_row(0, false, false);
                        v.model.tags_mode = GridTagsMode::Show;
                        cx.notify();
                    });
                    Some(InteractPhase::Scroll {
                        rep: 0,
                        step: 0,
                        last_frame: Instant::now(),
                        samples: Vec::with_capacity(steps),
                    })
                } else {
                    None
                }
            }
            InteractPhase::Scroll {
                rep,
                step,
                last_frame,
                samples,
            } => {
                if *step > 0 {
                    samples.push(now.duration_since(*last_frame).as_secs_f64() * 1000.0);
                }
                *last_frame = now;
                let cur_step = *step;
                let cur_rep = *rep;
                if cur_step >= steps {
                    let s = summarize(samples);
                    println!(
                        "SCROLL rep={} count={} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} max_ms={:.3}",
                        cur_rep + 1,
                        s.count,
                        s.p50,
                        s.p95,
                        s.p99,
                        s.max
                    );
                    if cur_rep + 1 < reps {
                        view.update(cx, |v, cx| {
                            v.model.set_scroll_y(0.0);
                            v.model.tags_mode = GridTagsMode::Show;
                            cx.notify();
                        });
                        Some(InteractPhase::Scroll {
                            rep: cur_rep + 1,
                            step: 0,
                            last_frame: Instant::now(),
                            samples: Vec::with_capacity(steps),
                        })
                    } else {
                        view.update(cx, |v, cx| {
                            v.model.set_scroll_y(0.0);
                            v.model.tags_mode = GridTagsMode::Show;
                            v.model.click_row(0, false, false);
                            cx.notify();
                        });
                        Some(InteractPhase::Select {
                            rep: 0,
                            step: 0,
                            op_start: Instant::now(),
                            samples: Vec::with_capacity(steps),
                        })
                    }
                } else {
                    *step += 1;
                    view.update(cx, |v, cx| {
                        let rows = v.model.row_count();
                        let rh = v.model.row_height;
                        let mode = match (cur_step / 80) % 3 {
                            0 => GridTagsMode::Show,
                            1 => GridTagsMode::ReplaceWithSymbol,
                            _ => GridTagsMode::Hide,
                        };
                        v.model.tags_mode = mode;
                        match cur_step % 10 {
                            0..=5 => v.model.scroll_by(0.0, rh * 3.0),
                            6 => v.model.scroll_by(0.0, rh * (v.model.page_rows() as f32)),
                            7 => {
                                let target = ((cur_step * 397) % rows.max(1)) as f32 * rh;
                                v.model.set_scroll_y(target);
                            }
                            8 => {
                                let w = 80.0 + ((cur_step % 7) as f32) * 14.0;
                                v.model.resize_column(ColumnId::Style.index(), w);
                            }
                            _ => v.model.scroll_by(0.0, -rh * 4.0),
                        }
                        cx.notify();
                    });
                    None
                }
            }
            InteractPhase::Select {
                rep,
                step,
                op_start,
                samples,
            } => {
                if *step > 0 {
                    samples.push(now.duration_since(*op_start).as_secs_f64() * 1000.0);
                }
                let cur_step = *step;
                let cur_rep = *rep;
                if cur_step >= steps {
                    let s = summarize(samples);
                    println!(
                        "SELECT rep={} count={} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} max_ms={:.3}",
                        cur_rep + 1,
                        s.count,
                        s.p50,
                        s.p95,
                        s.p99,
                        s.max
                    );
                    if cur_rep + 1 < reps {
                        view.update(cx, |v, cx| {
                            v.model.click_row(0, false, false);
                            cx.notify();
                        });
                        Some(InteractPhase::Select {
                            rep: cur_rep + 1,
                            step: 0,
                            op_start: Instant::now(),
                            samples: Vec::with_capacity(steps),
                        })
                    } else {
                        let (hits, misses, cache_len, painted) = view.read_with(cx, |v, _| {
                            (
                                v.cache.hits,
                                v.cache.misses,
                                v.cache.len(),
                                v.last_painted_rows,
                            )
                        });
                        let pre = summarize(&st.prepaint_ms);
                        let pnt = summarize(&st.paint_ms);
                        println!(
                            "CPU_FRAME count={} prepaint_p50_ms={:.3} prepaint_p95_ms={:.3} prepaint_max_ms={:.3} paint_p50_ms={:.3} paint_p95_ms={:.3} paint_max_ms={:.3}",
                            pre.count, pre.p50, pre.p95, pre.max, pnt.p50, pnt.p95, pnt.max
                        );
                        println!(
                            "INTERACT_DONE painted_rows={painted} cache_len={cache_len} cache_hits={hits} cache_misses={misses} peak_pss_mib={:.2} peak_rss_mib={:.2}",
                            mib(peak_pss_kib),
                            mib(peak_rss_kib)
                        );
                        cx.quit();
                        return;
                    }
                } else {
                    *step += 1;
                    *op_start = Instant::now();
                    view.update(cx, |v, cx| {
                        let rows = v.model.row_count().max(1);
                        match cur_step % 8 {
                            0 => v.model.click_row((cur_step * 311) % rows, false, false),
                            1 => {
                                let target = ((cur_step * 311) + rows / 2) % rows;
                                v.model.click_row(target, true, false);
                            }
                            2 => v.model.click_row((cur_step * 17) % rows, false, true),
                            3 => v.model.navigate(NavMove::PageDown, false),
                            4 => v.model.navigate(NavMove::Down, true),
                            5 => v.model.select_all(),
                            6 => v.model.navigate(NavMove::End, false),
                            _ => v.model.navigate(NavMove::Home, false),
                        }
                        cx.notify();
                    });
                    None
                }
            }
        };

        if let Some(phase) = next_phase {
            st.phase = phase;
        }
        drop(st);
        schedule_interact_step(view, state, window);
    });
}

fn run_bench_interact(path: PathBuf, reps: usize, steps: usize) {
    let bytes = fs::read(&path).expect("read generated ass");
    let model = GridModel::from_ass_bytes(&bytes);
    let rows = model.row_count();
    let model_cell = RefCell::new(Some(model));

    application().run(move |cx: &mut App| {
        let bounds = open_bounds(cx);
        let model = model_cell.borrow_mut().take().unwrap();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                let mem = read_linux_memory();
                println!(
                    "INTERACT_INIT rows={rows} scale={:.2} pss_mib={:.2} rss_mib={:.2} {}",
                    window.scale_factor(),
                    mib(mem.pss_kib),
                    mib(mem.rss_kib),
                    format_gpu(window)
                );
                let view = cx.new(|cx| SubtitleGridView::new(model, cx));
                let state = Rc::new(RefCell::new(InteractState {
                    reps,
                    steps,
                    phase: InteractPhase::Warmup(0),
                    prepaint_ms: Vec::with_capacity(reps * steps * 2),
                    paint_ms: Vec::with_capacity(reps * steps * 2),
                    peak_pss_kib: mem.pss_kib,
                    peak_rss_kib: mem.rss_kib,
                }));
                schedule_interact_step(view.clone(), state, window);
                view
            },
        )
        .detach_and_log_err(cx);
    });
}

enum CycleStep {
    Load,
    Scroll(usize),
    Clear,
    Idle(usize),
}

struct CyclesState {
    path: PathBuf,
    priming: usize,
    total_cycles: usize,
    cycle: usize,
    step: CycleStep,
    measured_pss_mib: Vec<f64>,
    peak_mem: MemorySample,
}

fn schedule_cycle_step(
    view: Entity<SubtitleGridView>,
    state: Rc<RefCell<CyclesState>>,
    window: &mut Window,
) {
    window.on_next_frame(move |window, cx| {
        let mut st = state.borrow_mut();
        match st.step {
            CycleStep::Load => {
                let bytes = fs::read(&st.path).expect("read ass in cycle");
                let model = GridModel::from_ass_bytes(&bytes);
                view.update(cx, |v, cx| v.set_document(model, cx));
                st.step = CycleStep::Scroll(0);
            }
            CycleStep::Scroll(n) => {
                view.update(cx, |v, cx| {
                    let rows = v.model.row_count().max(1);
                    let target = ((n + 1) * (rows / 10)) % rows;
                    v.model.set_scroll_y(target as f32 * v.model.row_height);
                    v.model.click_row(target, false, false);
                    cx.notify();
                });
                let mem = read_linux_memory();
                st.peak_mem.pss_kib = st.peak_mem.pss_kib.max(mem.pss_kib);
                st.peak_mem.rss_kib = st.peak_mem.rss_kib.max(mem.rss_kib);
                if n + 1 >= 8 {
                    st.step = CycleStep::Clear;
                } else {
                    st.step = CycleStep::Scroll(n + 1);
                }
            }
            CycleStep::Clear => {
                view.update(cx, |v, cx| v.clear_document(cx));
                st.step = CycleStep::Idle(0);
            }
            CycleStep::Idle(n) => {
                if n + 1 < 3 {
                    view.update(cx, |_, cx| cx.notify());
                    st.step = CycleStep::Idle(n + 1);
                } else {
                    let mem = read_linux_memory();
                    let pss_mib = mib(mem.pss_kib);
                    let completed = st.cycle + 1;
                    if completed > st.priming {
                        st.measured_pss_mib.push(pss_mib);
                    }
                    println!(
                        "CYCLE idx={completed} kind={} pss_mib={pss_mib:.2} rss_mib={:.2}",
                        if completed <= st.priming {
                            "priming"
                        } else {
                            "measured"
                        },
                        mib(mem.rss_kib)
                    );
                    st.cycle = completed;
                    if st.cycle >= st.priming + st.total_cycles {
                        let first = st.measured_pss_mib.first().copied().unwrap_or(0.0);
                        let last = st.measured_pss_mib.last().copied().unwrap_or(0.0);
                        let tail_start = st.measured_pss_mib.len().saturating_sub(10);
                        let slope = linear_slope(&st.measured_pss_mib[tail_start..]);
                        println!(
                            "CYCLES_DONE priming={} measured={} start_pss_mib={first:.2} end_pss_mib={last:.2} growth_mib={:.2} last10_slope_mib={slope:.4} peak_pss_mib={:.2} peak_rss_mib={:.2}",
                            st.priming,
                            st.measured_pss_mib.len(),
                            last - first,
                            mib(st.peak_mem.pss_kib),
                            mib(st.peak_mem.rss_kib)
                        );
                        cx.quit();
                        return;
                    }
                    st.step = CycleStep::Load;
                }
            }
        }
        drop(st);
        schedule_cycle_step(view, state, window);
    });
}

fn run_bench_cycles(path: PathBuf, priming: usize, total_cycles: usize) {
    application().run(move |cx: &mut App| {
        let bounds = open_bounds(cx);
        let path_clone = path.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                println!("CYCLES_INIT {}", format_gpu(window));
                let view = cx.new(|cx| SubtitleGridView::new(GridModel::empty(), cx));
                let state = Rc::new(RefCell::new(CyclesState {
                    path: path_clone,
                    priming,
                    total_cycles,
                    cycle: 0,
                    step: CycleStep::Load,
                    measured_pss_mib: Vec::with_capacity(total_cycles),
                    peak_mem: MemorySample::default(),
                }));
                schedule_cycle_step(view.clone(), state, window);
                view
            },
        )
        .detach_and_log_err(cx);
    });
}

fn run_interactive(path: PathBuf) {
    let bytes = fs::read(&path).expect("read ass file");
    let model = GridModel::from_ass_bytes(&bytes);
    let model_cell = RefCell::new(Some(model));

    application().run(move |cx: &mut App| {
        let bounds = open_bounds(cx);
        let model = model_cell.borrow_mut().take().unwrap();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                eprintln!("GPU {}", format_gpu(window));
                cx.new(|cx| SubtitleGridView::new(model, cx))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--generate") => {
            let path = PathBuf::from(args.get(1).expect("missing path"));
            let lines: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(100_000);
            let (bytes, sha) = write_generated_ass(&path, lines).expect("write generated ass");
            println!(
                "GENERATED path={} lines={lines} bytes={bytes} sha256={sha}",
                path.display()
            );
        }
        Some("--bench-open") => {
            let path = PathBuf::from(args.get(1).expect("missing path"));
            run_bench_open(path);
        }
        Some("--bench-interact") => {
            let path = PathBuf::from(args.get(1).expect("missing path"));
            let reps = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let steps = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(250);
            run_bench_interact(path, reps, steps);
        }
        Some("--bench-cycles") => {
            let path = PathBuf::from(args.get(1).expect("missing path"));
            let priming = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let cycles = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(30);
            run_bench_cycles(path, priming, cycles);
        }
        Some(path) => run_interactive(PathBuf::from(path)),
        None => {
            eprintln!(
                "Usage:\n  \
                 hikari-spike-grid --generate <path> [lines]\n  \
                 hikari-spike-grid --bench-open <path>\n  \
                 hikari-spike-grid --bench-interact <path> [reps] [steps]\n  \
                 hikari-spike-grid --bench-cycles <path> [priming] [cycles]\n  \
                 hikari-spike-grid <path>"
            );
            std::process::exit(2);
        }
    }
}
