#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_bench::{
    base64_payload, core_perf_ass, mixed_ass, resample_ass, shift_times_ass, x264_stats,
};
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{LineFilterModel, LineTableModel};
use hikari_perf::bench::{
    BenchSpec, BenchUnit, BenchmarkResult, MINIMUM_RUNS, MINIMUM_SAMPLES_PER_RUN, WARM_WARMUP,
    run as run_bench, run_with_setup, wants_workload, write_report,
};
use hikari_perf::host;
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{DocumentTime, FrameRate, FrameTimeline, LineId, LineVisibility, Provenance};
use hikari_tools::resample::{Edges, resize_subtitles};
use hikari_tools::{LegacyTimebase, ShiftContext, ShiftTimesSettings, plan_shift};
use hikari_visual_tools::{
    BatchPicker, Gesture, LegacyTimebase as VisualTimebase, Pointer, PointerButton, PointerKind,
    SourceGeometry, TextOnPathTool, VideoView, VisualHost, VisualTool,
};

struct Options {
    out: PathBuf,
    reference_hosts: Option<PathBuf>,
    only: Option<String>,
    filter: Option<String>,
    quick: bool,
    list: bool,
}

const USAGE: &str = "usage: hikari-perf-rust --out <report.json> [--reference-hosts <path>] \
                     [--only <workload>] [--filter <substr>] [--quick] [--list]";

const WORKLOADS: &[&str] = &[
    "core.ass_load.50k_lines",
    "core.ass_save.50k_lines",
    "core.ass_save.renderer.tlmode.50k_lines",
    "core.frame_lookup.ntsc.x1000",
    "application.keyframes.open_50mib_x264_stats",
    "application.shift_times.plan_keyframe_snap_50k_3k",
    "application.shift_times.plan_styles_50k",
    "application.resample.resize_50k_tagged",
    "application.resample.resize_50k_plain",
    "api.base64.encode.4m",
    "api.base64.decode.4m",
    "ui.grid_filter.select_all_toggle.50k_lines",
    "ui.grid_filter.run_marks_toggle.50k_lines",
    "ui.grid_model.commit_one_line.50k",
    "api.catalog.read.20_plugins",
    "api.skills.read.skill_md",
    "api.skills.read.nested_file",
    "api.skills.list.20_skills",
    "api.events.document_changed.500_history",
    "api.problems.refresh.50k",
    "api.problems.list.5k_filtered",
    "api.problems.list.50k_small",
    "api.grants.5k.version",
    "api.grants.5k.lookup_and_regrant",
    "fx.text_on_path.100_moves",
];

struct CountingMeasure {
    calls: AtomicU64,
}

impl CountingMeasure {
    fn new() -> Self {
        Self {
            calls: AtomicU64::new(0),
        }
    }
}

impl TextMeasurePort for CountingMeasure {
    fn measure(&self, _style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Some(TextExtents {
            width: 20.0 * text.chars().count() as f64,
            height: 40.0,
            descent: 8.0,
            ext_lead: 0.0,
        })
    }
}

struct PathHost {
    v: VideoView,
    s: DocumentSession,
    g: Option<Gesture>,
    picker: BatchPicker,
    measurer: CountingMeasure,
    frames: VisualTimebase,
}

impl VisualHost for PathHost {
    fn view(&self) -> &VideoView {
        &self.v
    }
    fn session(&self) -> Option<&DocumentSession> {
        Some(&self.s)
    }
    fn active_line(&self) -> Option<LineId> {
        self.s.selection().active
    }
    fn batch_targets(&self) -> Vec<LineId> {
        self.picker.targets(&self.s)
    }
    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        if self.g.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        self.g = Some(Gesture::begin(&self.s, targets, history)?);
        Ok(())
    }
    fn gesture(&self) -> Option<&Gesture> {
        self.g.as_ref()
    }
    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.g.as_mut()
    }
    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        let Some(g) = self.g.take() else {
            return Err(CommandRefusal::Invalid);
        };
        g.commit(&mut self.s)
    }
    fn cancel_gesture(&mut self) {
        self.g = None;
    }
    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * text.chars().count() as i32, 14)
    }
    fn tool_changed(&mut self) {}
    fn timebase(&self) -> VisualTimebase {
        self.frames.clone()
    }
    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        Some(&self.measurer)
    }
}

fn text_on_path_document() -> SubtitleDocument {
    let text = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
        "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, ",
        "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,DejaVu Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,",
        "{\\clip(m 100 360 b 360 120 820 600 1160 360)}",
        "This sixty character karaoke line tests text on path moves!!\n"
    );
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn parse_options() -> Result<Options, String> {
    let mut out = None;
    let mut reference_hosts = None;
    let mut only = None;
    let mut filter = None;
    let mut quick = false;
    let mut list = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--reference-hosts" => reference_hosts = args.next().map(PathBuf::from),
            "--only" => only = args.next(),
            "--filter" => filter = args.next(),
            "--quick" => quick = true,
            "--list" => list = true,
            _ => return Err(USAGE.to_owned()),
        }
    }
    if list {
        return Ok(Options {
            out: PathBuf::new(),
            reference_hosts,
            only,
            filter,
            quick,
            list,
        });
    }
    let out = out.ok_or_else(|| USAGE.to_owned())?;
    Ok(Options {
        out,
        reference_hosts,
        only,
        filter,
        quick,
        list,
    })
}

fn spec_for(name: &str, quick: bool) -> BenchSpec {
    if quick {
        BenchSpec {
            name: name.to_owned(),
            runs: 1,
            samples_per_run: 1,
            warmup: Duration::ZERO,
            unit: BenchUnit::Us,
            heap_pass: true,
            heap_pass_ops: 25,
        }
    } else {
        BenchSpec {
            name: name.to_owned(),
            runs: MINIMUM_RUNS,
            samples_per_run: MINIMUM_SAMPLES_PER_RUN,
            warmup: WARM_WARMUP,
            unit: BenchUnit::Us,
            heap_pass: false,
            heap_pass_ops: 1,
        }
    }
}

fn selected(opts: &Options, name: &str) -> bool {
    wants_workload(opts.only.as_deref(), name)
        && opts.filter.as_deref().is_none_or(|sub| name.contains(sub))
}

fn make_api_bench_ass(lines: usize) -> Vec<u8> {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(lines * 80 + 160);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let ms = i * 1000;
        let end = ms + 500;
        let _ = writeln!(
            &mut s,
            "Dialogue: 0,{}:{:02}:{:02}.00,{}:{:02}:{:02}.50,Default,,0,0,0,,Line {i}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1_000 % 60,
            end / 3_600_000,
            end / 60_000 % 60,
            end / 1_000 % 60
        );
    }
    s.into_bytes()
}

fn run_all(opts: &Options) -> Result<Vec<BenchmarkResult>, String> {
    let mut results = Vec::new();

    if selected(opts, "core.ass_load.50k_lines") || selected(opts, "core.ass_save.50k_lines") {
        let script = core_perf_ass(50_000, false);
        if selected(opts, "core.ass_load.50k_lines") {
            let res = run_bench(&spec_for("core.ass_load.50k_lines", opts.quick), || {
                let loaded = load_ass(&script);
                assert_eq!(loaded.document.lines().count(), 50_000);
                loaded
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
        if selected(opts, "core.ass_save.50k_lines") {
            let doc = load_ass(&script).document;
            let expected_len = script.len();
            let res = run_bench(&spec_for("core.ass_save.50k_lines", opts.quick), || {
                let out = encode_ass(&doc, SaveOptions::default());
                assert_eq!(out.len(), expected_len);
                out
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
    }

    if selected(opts, "core.ass_save.renderer.tlmode.50k_lines") {
        let script = core_perf_ass(50_000, true);
        let doc = load_ass(&script).document;
        let save_opts = SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        };
        let res = run_bench(
            &spec_for("core.ass_save.renderer.tlmode.50k_lines", opts.quick),
            || {
                let out = encode_ass(&doc, save_opts);
                assert!(!out.is_empty());
                out
            },
        )
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "core.frame_lookup.ntsc.x1000") {
        let rate = FrameRate::make(24_000, 1_001, Provenance::Exact).expect("valid NTSC rate");
        let timeline = FrameTimeline::constant_rate(rate, DocumentTime::from_microseconds(0), None);
        let mut t = 0_i64;
        let res = run_bench(
            &spec_for("core.frame_lookup.ntsc.x1000", opts.quick),
            || {
                let mut sum = 0_i64;
                for _ in 0..1_000 {
                    t = (t + 41_711) % 3_600_000_000;
                    sum += timeline
                        .frame_at_or_after(DocumentTime::from_microseconds(t))
                        .expect("in range")
                        .value();
                }
                sum
            },
        )
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "application.shift_times.plan_keyframe_snap_50k_3k")
        || selected(opts, "application.shift_times.plan_styles_50k")
    {
        const LINES: usize = 50_000;
        const KEYFRAMES: usize = 3_000;
        let bytes = shift_times_ass(LINES);
        let mut session = DocumentSession::from_loaded(load_ass(&bytes));
        let first_id = session.document().lines().next().expect("non-empty").id;
        session.set_selection(Selection::single(first_id));

        if selected(opts, "application.shift_times.plan_keyframe_snap_50k_3k") {
            let tb = LegacyTimebase::new((0..2_600_000).map(|i| i * 40).collect(), 25.0);
            let keyframes: Vec<i32> = (0..KEYFRAMES).map(|i| i as i32 * 800 + 50).collect();
            let ctx = ShiftContext {
                timebase: Some(&tb),
                keyframes: &keyframes,
                ..Default::default()
            };
            let snap_settings = ShiftTimesSettings {
                postprocessor: 16 | 1 | 2 | 4 | 8,
                lead_in: 120,
                lead_out: 160,
                threshold_start: 200,
                threshold_end: 300,
                keyframe_before_start: 200,
                keyframe_after_start: 200,
                keyframe_before_end: 200,
                keyframe_after_end: 200,
                ..Default::default()
            };
            let res = run_bench(
                &spec_for(
                    "application.shift_times.plan_keyframe_snap_50k_3k",
                    opts.quick,
                ),
                || {
                    let plan = plan_shift(&session, &snap_settings, &ctx, None).expect("plan");
                    assert_eq!(plan.lines.len(), LINES);
                    plan
                },
            )
            .map_err(|e| e.to_string())?;
            results.push(res);
        }

        if selected(opts, "application.shift_times.plan_styles_50k") {
            let style_settings = ShiftTimesSettings {
                time_ms: 500,
                which_lines: 5,
                styles: b"Sign,Title,Caption".to_vec(),
                ..Default::default()
            };
            let ctx = ShiftContext::default();
            let res = run_bench(
                &spec_for("application.shift_times.plan_styles_50k", opts.quick),
                || {
                    let plan = plan_shift(&session, &style_settings, &ctx, None).expect("plan");
                    assert!(!plan.lines.is_empty());
                    plan
                },
            )
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
    }

    if selected(opts, "application.resample.resize_50k_tagged") {
        let base = SubtitleDocument::new(load_ass(&resample_ass(50_000, true)).document);
        let res = run_with_setup(
            &spec_for("application.resample.resize_50k_tagged", opts.quick),
            || base.clone(),
            |mut doc| {
                resize_subtitles(&mut doc, 1.5, 1.5, false, None, Edges::default());
                doc
            },
        )
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "application.resample.resize_50k_plain") {
        let base = SubtitleDocument::new(load_ass(&resample_ass(50_000, false)).document);
        let res = run_with_setup(
            &spec_for("application.resample.resize_50k_plain", opts.quick),
            || base.clone(),
            |mut doc| {
                resize_subtitles(&mut doc, 1.5, 1.5, false, None, Edges::default());
                doc
            },
        )
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "application.keyframes.open_50mib_x264_stats") {
        let dir = std::env::temp_dir().join(format!("hikari-perf-kf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("x264_2pass.log.stats");
        let stats = x264_stats(50 * 1024 * 1024);
        std::fs::write(&path, &stats).map_err(|e| e.to_string())?;
        let res = run_bench(
            &spec_for("application.keyframes.open_50mib_x264_stats", opts.quick),
            || {
                let bytes = std::fs::read(&path).expect("reads stats fixture");
                let frames = hikari_keyframes::parse(&bytes);
                assert!(!frames.is_empty());
                frames
            },
        )
        .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        results.push(res);
    }

    if selected(opts, "api.base64.encode.4m") || selected(opts, "api.base64.decode.4m") {
        let raw = base64_payload(4 * 1024 * 1024);
        let encoded = hikari_base64::encode(&raw);
        let encoded_len = encoded.len();
        if selected(opts, "api.base64.encode.4m") {
            let res = run_bench(&spec_for("api.base64.encode.4m", opts.quick), || {
                let out = hikari_base64::encode(&raw);
                assert_eq!(out.len(), encoded_len);
                out
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
        if selected(opts, "api.base64.decode.4m") {
            let encoded_bytes = encoded.as_bytes();
            let raw_len = raw.len();
            let res = run_bench(&spec_for("api.base64.decode.4m", opts.quick), || {
                let out = hikari_base64::decode(encoded_bytes).expect("valid base64");
                assert_eq!(out.len(), raw_len);
                out
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
    }

    if selected(opts, "ui.grid_filter.select_all_toggle.50k_lines")
        || selected(opts, "ui.grid_filter.run_marks_toggle.50k_lines")
        || selected(opts, "ui.grid_model.commit_one_line.50k")
    {
        let script = mixed_ass(50_000);
        let document = SubtitleDocument::new(load_ass(&script).document);
        let mut model = LineTableModel::new();
        model.set_document(&document, None);
        let mut shown = LineFilterModel::new();
        shown.set_predicate(
            &model,
            Some(Box::new(|line| line.visibility != LineVisibility::Hidden)),
        );
        assert_eq!(shown.row_count(), model.row_count());

        if selected(opts, "ui.grid_filter.select_all_toggle.50k_lines") {
            let mut all_ids = BTreeSet::new();
            for row in 0..model.row_count() {
                if let Some(id) = model.line_at(row) {
                    all_ids.insert(id);
                }
            }
            let first = model.line_at(0);
            let all = Selection {
                active: first,
                selected: all_ids,
                anchor: first,
                extent: None,
            };
            let one = Selection {
                active: first,
                selected: first.into_iter().collect(),
                anchor: first,
                extent: None,
            };
            let mut select_all = false;
            let res = run_bench(
                &spec_for("ui.grid_filter.select_all_toggle.50k_lines", opts.quick),
                || {
                    select_all = !select_all;
                    let next = if select_all { all.clone() } else { one.clone() };
                    let changed = model.set_selection(next, one.active);
                    shown.sync(&model);
                    changed.changed_runs.len()
                },
            )
            .map_err(|e| e.to_string())?;
            results.push(res);
        }

        if selected(opts, "ui.grid_filter.run_marks_toggle.50k_lines") {
            let mut marks = false;
            let res = run_bench(
                &spec_for("ui.grid_filter.run_marks_toggle.50k_lines", opts.quick),
                || {
                    marks = !marks;
                    model.set_run_marks(marks);
                    shown.sync(&model);
                    model.run_marks_generation()
                },
            )
            .map_err(|e| e.to_string())?;
            results.push(res);
        }

        if selected(opts, "ui.grid_model.commit_one_line.50k") {
            use std::cell::RefCell;

            const COMMITS_BEFORE_NEW_HISTORY: usize = 250;
            let spread: Vec<LineId> = document.lines().map(|l| l.id).collect();
            let mut session: Option<DocumentSession> = None;
            let mut commits = 0usize;
            let init_model = LineTableModel::new();
            let mut init_shown = LineFilterModel::new();
            init_shown.set_predicate(
                &init_model,
                Some(Box::new(|line| line.visibility != LineVisibility::Hidden)),
            );
            let grid_state = RefCell::new((init_model, init_shown));
            let res = run_with_setup(
                &spec_for("ui.grid_model.commit_one_line.50k", opts.quick),
                || {
                    if commits.is_multiple_of(COMMITS_BEFORE_NEW_HISTORY) || session.is_none() {
                        let s = DocumentSession::new(document.clone(), false);
                        let mut guard = grid_state.borrow_mut();
                        let (m, sh) = &mut *guard;
                        m.set_document(s.document(), None);
                        sh.sync(m);
                        session = Some(s);
                    }
                    let s = session.as_mut().expect("session initialized");
                    let line = spread[(commits * 7_919) % spread.len()];
                    let number = commits.to_string();
                    commits += 1;
                    s.set_selection(Selection {
                        active: Some(line),
                        selected: BTreeSet::from([line]),
                        anchor: Some(line),
                        extent: None,
                    });
                    assert!(s.edit_draft_text(line, format!("Edit {number}").into_bytes()));
                    assert!(s.commit_draft());
                    (
                        s.document().clone(),
                        s.draft_record(),
                        s.selection().clone(),
                    )
                },
                |(doc, draft, sel)| {
                    let mut guard = grid_state.borrow_mut();
                    let (m, sh) = &mut *guard;
                    m.set_document(&doc, None);
                    m.set_draft(draft);
                    let anchor = sel.anchor;
                    m.set_selection(sel, anchor);
                    sh.sync(m);
                    m.row_count()
                },
            )
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
    }

    if selected(opts, "api.catalog.read.20_plugins") {
        const BENCH_MANIFEST: &str = r#"{
            "id": "com.example.bench",
            "name": "%name%",
            "description": "%desc%",
            "version": "1.0.0",
            "api": 1,
            "main": "main.lua",
            "authors": ["Bench"],
            "contributes": {"commands": [{"id": "run", "title": "%cmd%"}]}
        }"#;
        let dir = std::env::temp_dir().join(format!("hikari-perf-catalog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut folders = Vec::with_capacity(20);
        for i in 0..20 {
            let plugin_dir = dir.join(format!("plugin-{i}"));
            let i18n = plugin_dir.join("i18n");
            std::fs::create_dir_all(&i18n).map_err(|e| e.to_string())?;
            std::fs::write(
                i18n.join("en.json"),
                r#"{"name": "Bench", "desc": "Benchmark plugin", "cmd": "Run bench"}"#,
            )
            .map_err(|e| e.to_string())?;
            std::fs::write(
                i18n.join("pl.json"),
                r#"{"name": "Test", "cmd": "Uruchom"}"#,
            )
            .map_err(|e| e.to_string())?;
            std::fs::write(i18n.join("pl_PL.json"), r#"{"desc": "Wtyczka testowa"}"#)
                .map_err(|e| e.to_string())?;
            folders.push(plugin_dir);
        }
        let base = hikari_plugin_protocol::parse_manifest(BENCH_MANIFEST, 1)
            .expect("valid bench manifest");
        let res = run_bench(&spec_for("api.catalog.read.20_plugins", opts.quick), || {
            for folder in &folders {
                let mut copy = base.clone();
                hikari_plugin_protocol::localize_in(&mut copy, folder, "pl_PL");
                assert_eq!(copy.name, "Test");
            }
        })
        .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        results.push(res);
    }

    if selected(opts, "api.grants.5k.lookup_and_regrant") {
        let mut store = hikari_plugin_protocol::GrantStore::new();
        let mut paths = Vec::with_capacity(5_000);
        let mut handles = Vec::with_capacity(5_000);
        for i in 0..5_000 {
            let p = format!("/project/episode/file_{i}.txt");
            let h = store.grant_file("bench.plugin", &p, false).to_owned();
            paths.push(p);
            handles.push(h);
        }
        let res = run_bench(
            &spec_for("api.grants.5k.lookup_and_regrant", opts.quick),
            || {
                for i in 0..100 {
                    let idx = (i * 47) % paths.len();
                    let h = store.grant_file("bench.plugin", &paths[idx], false);
                    assert_eq!(h, handles[idx]);
                    assert!(store.granted_path("bench.plugin", &handles[idx]).is_some());
                }
            },
        )
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "fx.text_on_path.100_moves") {
        let mut v = VideoView::default();
        v.set_client(1280, 720, 0);
        v.set_script(1280, 720);
        v.open(SourceGeometry {
            width: 1280,
            height: 720,
            sar_num: 1,
            sar_den: 1,
        });
        let mut s = DocumentSession::new(text_on_path_document(), false);
        let first = s
            .document()
            .lines()
            .next()
            .expect("fixture has a dialogue line")
            .id;
        s.set_selection(Selection {
            active: Some(first),
            selected: BTreeSet::from([first]),
            anchor: Some(first),
            extent: None,
        });
        let mut host = PathHost {
            v,
            s,
            g: None,
            picker: BatchPicker::default(),
            measurer: CountingMeasure::new(),
            frames: VisualTimebase::default(),
        };
        let mut tool = TextOnPathTool::new();
        tool.selected(&mut host);
        if !tool.set_option("mode0", 1, &mut host) {
            return Err("TextOnPathTool failed to enter mode0".to_owned());
        }
        let mut ops = 0u64;
        let mut measure_calls = 0u64;
        let mut res = run_bench(&spec_for("fx.text_on_path.100_moves", opts.quick), || {
            let before = host.measurer.calls.load(Ordering::Relaxed);
            for i in 0..50 {
                tool.pointer(
                    &Pointer {
                        kind: PointerKind::Move,
                        x: 200 + i * 4,
                        y: 80,
                        ..Pointer::default()
                    },
                    &mut host,
                );
            }
            tool.pointer(
                &Pointer {
                    kind: PointerKind::Press,
                    x: 100,
                    y: 360,
                    button: PointerButton::Left,
                    left_down: true,
                    ..Pointer::default()
                },
                &mut host,
            );
            for i in 1..=49 {
                tool.pointer(
                    &Pointer {
                        kind: PointerKind::Move,
                        x: 100 + (i % 25) * 2,
                        y: 360 - (i % 25),
                        button: PointerButton::None,
                        left_down: true,
                        ..Pointer::default()
                    },
                    &mut host,
                );
            }
            tool.pointer(
                &Pointer {
                    kind: PointerKind::Release,
                    x: 100,
                    y: 360,
                    button: PointerButton::Left,
                    left_down: false,
                    ..Pointer::default()
                },
                &mut host,
            );
            measure_calls += host.measurer.calls.load(Ordering::Relaxed) - before;
            ops += 1;
            tool.line_count()
        })
        .map_err(|e| e.to_string())?;
        res.observations.insert(
            "measureCallsPerOp".to_owned(),
            if ops > 0 {
                measure_calls as f64 / ops as f64
            } else {
                0.0
            },
        );
        results.push(res);
    }

    if selected(opts, "api.skills.read.skill_md") || selected(opts, "api.skills.read.nested_file") {
        let dir =
            std::env::temp_dir().join(format!("hikari-perf-skills-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mine = dir.join("mine");
        let project = dir.join("project");
        let skill = project.join(".hikari").join("skills").join("bench-skill");
        std::fs::create_dir_all(&mine).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&skill).map_err(|e| e.to_string())?;
        std::fs::write(
            skill.join("SKILL.md"),
            "---\ndescription: Bench skill.\n---\nBody text.\n",
        )
        .map_err(|e| e.to_string())?;
        for d in 0..9 {
            let sub = skill.join(format!("d{d}"));
            std::fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
            for f in 0..10 {
                std::fs::write(
                    sub.join(format!("f{f}.md")),
                    format!("Reference text {}", d * 10 + f),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        let tiers = hikari_api::SkillTiers::new(mine);
        let folder = hikari_api::FolderSkills::new(
            hikari_api::SkillTiers::project_folder(&project),
            hikari_api::SkillOrigin::Project,
        );
        if selected(opts, "api.skills.read.skill_md") {
            let res = run_bench(&spec_for("api.skills.read.skill_md", opts.quick), || {
                use hikari_api::SkillHost as _;
                for _ in 0..20 {
                    let got = tiers
                        .read(&project, "bench-skill", "SKILL.md", 256 * 1024 + 1)
                        .expect("reads SKILL.md");
                    assert!(!got.is_empty());
                }
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
        if selected(opts, "api.skills.read.nested_file") {
            let res = run_bench(&spec_for("api.skills.read.nested_file", opts.quick), || {
                for _ in 0..20 {
                    let got = folder
                        .read("bench-skill", "d0/f0.md", 256 * 1024 + 1)
                        .expect("reads nested skill file");
                    assert!(!got.is_empty());
                }
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    if selected(opts, "api.skills.list.20_skills") {
        let dir =
            std::env::temp_dir().join(format!("hikari-perf-skills-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for s in 0..20 {
            let skill = dir.join(format!("skill-{}", 100 + s));
            let refs = skill.join("refs");
            std::fs::create_dir_all(&refs).map_err(|e| e.to_string())?;
            std::fs::write(
                skill.join("SKILL.md"),
                "---\ndescription: Listed skill.\n---\n",
            )
            .map_err(|e| e.to_string())?;
            for f in 0..50 {
                std::fs::write(refs.join(format!("doc-{}.md", 100 + f)), "doc")
                    .map_err(|e| e.to_string())?;
            }
        }
        let folder = hikari_api::FolderSkills::new(dir.clone(), hikari_api::SkillOrigin::Mine);
        let res = run_bench(&spec_for("api.skills.list.20_skills", opts.quick), || {
            let listed = folder.skills();
            assert_eq!(listed.len(), 20);
            listed
        })
        .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        results.push(res);
    }

    if selected(opts, "api.events.document_changed.500_history") {
        struct BenchDocHost {
            id: hikari_document::DocumentId,
            session: hikari_document::DocumentSession,
        }
        impl hikari_api::DocumentHost for BenchDocHost {
            fn documents(&self) -> Vec<hikari_api::WorkspaceDocument> {
                vec![hikari_api::WorkspaceDocument {
                    id: self.id,
                    title: "bench.ass".to_owned(),
                    path: None,
                    plugin_format: None,
                }]
            }
            fn editing_target(&self) -> Option<hikari_document::DocumentId> {
                Some(self.id)
            }
            fn session(
                &self,
                document: hikari_document::DocumentId,
            ) -> Option<&hikari_document::DocumentSession> {
                (document == self.id).then_some(&self.session)
            }
            fn session_mut(
                &mut self,
                document: hikari_document::DocumentId,
            ) -> Option<&mut hikari_document::DocumentSession> {
                (document == self.id).then_some(&mut self.session)
            }
            fn select(
                &mut self,
                _document: hikari_document::DocumentId,
                _selection: hikari_document::Selection,
            ) -> bool {
                false
            }
            fn committed(&mut self, _document: hikari_document::DocumentId) {}
        }

        let loaded = load_ass(&make_api_bench_ass(5_000));
        let mut session = hikari_document::DocumentSession::from_loaded(loaded);
        for i in 0..450 {
            let lid = hikari_subtitle::LineId(1 + (i % 100) as u64);
            assert!(session.navigate_to(lid));
            assert!(session.edit_draft_text(lid, format!("Edit {i}").into_bytes()));
            assert!(session.commit_draft_as(format!("Edit step {i}").into_bytes()));
        }
        let doc_id = hikari_document::DocumentId(1);
        let mut problems = hikari_api::ProblemStore::new();
        let mut held = Vec::with_capacity(20);
        for i in 0..20 {
            let lid = hikari_subtitle::LineId(200 + i as u64);
            let text = session.document().line(lid).unwrap().text.clone();
            held.push(hikari_api::Problem {
                line: lid,
                field: hikari_api::ProblemField::Text,
                from: None,
                to: None,
                severity: hikari_api::ProblemSeverity::Warning,
                message: "note".to_owned(),
                code: "W1".to_owned(),
                fixes: Vec::new(),
                against: text,
            });
        }
        problems.set("plugin:bench", "bench", "Bench", doc_id.0, "default", held);
        problems.refresh(doc_id, session.document());
        let mut docs = BenchDocHost {
            id: doc_id,
            session,
        };
        let mut api = hikari_api::Api::new();
        let bytes_seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for s in 0..3 {
            let caller = hikari_api::Caller {
                id: format!("plugin:sub-{s}"),
                all_documents: true,
                ..Default::default()
            };
            let counter = std::sync::Arc::clone(&bytes_seen);
            api.subscribe(
                &caller,
                ["document.changed".to_owned()],
                Box::new(move |ev| {
                    counter.fetch_add(ev.dumped().len(), std::sync::atomic::Ordering::Relaxed);
                }),
            );
        }
        let res = run_bench(
            &spec_for("api.events.document_changed.500_history", opts.quick),
            || {
                let mut host = hikari_api::ApiHost {
                    documents: Some(&mut docs),
                    problems: Some(&mut problems),
                    ..Default::default()
                };
                api.document_changed(&mut host, doc_id);
            },
        )
        .map_err(|e| e.to_string())?;
        assert!(bytes_seen.load(std::sync::atomic::Ordering::Relaxed) > 0);
        results.push(res);
    }

    if selected(opts, "api.problems.refresh.50k") {
        let mut doc =
            hikari_document::SubtitleDocument::new(load_ass(&make_api_bench_ass(50_000)).document);
        let doc_id = hikari_document::DocumentId(1);
        let mut problems = hikari_api::ProblemStore::new();
        let mut held = Vec::with_capacity(100);
        for i in 0..100 {
            let lid = hikari_subtitle::LineId(1 + (i as u64) * 499);
            let text = doc.line(lid).unwrap().text.clone();
            held.push(hikari_api::Problem {
                line: lid,
                field: hikari_api::ProblemField::Text,
                from: None,
                to: None,
                severity: hikari_api::ProblemSeverity::Warning,
                message: "note".to_owned(),
                code: "W1".to_owned(),
                fixes: Vec::new(),
                against: text,
            });
        }
        problems.set("plugin:bench", "bench", "Bench", doc_id.0, "default", held);
        problems.refresh(doc_id, &doc);
        let unrelated = hikari_subtitle::LineId(2);
        let mut tick = 0usize;
        let res = run_bench(&spec_for("api.problems.refresh.50k", opts.quick), || {
            let mut updated = (**doc.line(unrelated).unwrap()).clone();
            updated.text = format!("Typed {tick}").into_bytes();
            tick += 1;
            assert!(doc.replace_line(hikari_subtitle::SharedLine::new(updated)));
            problems.refresh(doc_id, &doc)
        })
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "api.problems.list.5k_filtered")
        || selected(opts, "api.problems.list.50k_small")
    {
        struct SingleDoc {
            id: hikari_document::DocumentId,
            session: hikari_document::DocumentSession,
        }
        impl hikari_api::DocumentHost for SingleDoc {
            fn documents(&self) -> Vec<hikari_api::WorkspaceDocument> {
                vec![hikari_api::WorkspaceDocument {
                    id: self.id,
                    title: "bench.ass".to_owned(),
                    path: None,
                    plugin_format: None,
                }]
            }
            fn editing_target(&self) -> Option<hikari_document::DocumentId> {
                Some(self.id)
            }
            fn session(
                &self,
                document: hikari_document::DocumentId,
            ) -> Option<&hikari_document::DocumentSession> {
                (document == self.id).then_some(&self.session)
            }
            fn session_mut(
                &mut self,
                document: hikari_document::DocumentId,
            ) -> Option<&mut hikari_document::DocumentSession> {
                (document == self.id).then_some(&mut self.session)
            }
            fn select(
                &mut self,
                _document: hikari_document::DocumentId,
                _selection: hikari_document::Selection,
            ) -> bool {
                false
            }
            fn committed(&mut self, _document: hikari_document::DocumentId) {}
        }

        let loaded = load_ass(&make_api_bench_ass(50_000));
        let subtitle_doc = hikari_document::SubtitleDocument::new(loaded.document);
        let line_ids: Vec<(hikari_subtitle::LineId, Vec<u8>)> = subtitle_doc
            .lines()
            .map(|l| (l.id, l.text.clone()))
            .collect();
        let caller = hikari_api::Caller {
            id: "plugin:bench".to_owned(),
            label: "Bench".to_owned(),
            all_documents: true,
            ..Default::default()
        };

        if selected(opts, "api.problems.list.5k_filtered") {
            let doc_id = hikari_document::DocumentId(1);
            let mut docs = SingleDoc {
                id: doc_id,
                session: hikari_document::DocumentSession::new(subtitle_doc.clone(), false),
            };
            let mut problems = hikari_api::ProblemStore::new();
            let mut batch = Vec::with_capacity(5_000);
            let mut filter_lines = Vec::with_capacity(5_000);
            for i in 0..5_000 {
                let (lid, ref text) = line_ids[i * 10];
                batch.push(hikari_api::Problem {
                    line: lid,
                    field: hikari_api::ProblemField::Text,
                    from: Some(0),
                    to: Some(4),
                    severity: hikari_api::ProblemSeverity::Warning,
                    message: "Check wording on line".to_owned(),
                    code: "W001".to_owned(),
                    fixes: Vec::new(),
                    against: text.clone(),
                });
                filter_lines.push(serde_json::Value::from(lid.0));
            }
            problems.set("plugin:bench", "bench", "Bench", doc_id.0, "default", batch);
            let mut api = hikari_api::Api::new();
            let params = serde_json::json!({ "lines": filter_lines });
            let res = run_bench(
                &spec_for("api.problems.list.5k_filtered", opts.quick),
                || {
                    let mut host = hikari_api::ApiHost {
                        documents: Some(&mut docs),
                        problems: Some(&mut problems),
                        ..Default::default()
                    };
                    let val = api
                        .call(&mut host, &caller, "problems.list", &params)
                        .expect("problems.list");
                    assert_eq!(val["problems"].as_array().unwrap().len(), 5_000);
                    val
                },
            )
            .map_err(|e| e.to_string())?;
            results.push(res);
        }

        if selected(opts, "api.problems.list.50k_small") {
            let doc_id = hikari_document::DocumentId(1);
            let mut docs = SingleDoc {
                id: doc_id,
                session: hikari_document::DocumentSession::new(subtitle_doc.clone(), false),
            };
            let mut problems = hikari_api::ProblemStore::new();
            let mut batch = Vec::with_capacity(10);
            for i in 0..10 {
                let (lid, ref text) = line_ids[i * 100];
                batch.push(hikari_api::Problem {
                    line: lid,
                    field: hikari_api::ProblemField::Text,
                    from: Some(0),
                    to: Some(4),
                    severity: hikari_api::ProblemSeverity::Warning,
                    message: "Check".to_owned(),
                    code: "W001".to_owned(),
                    fixes: Vec::new(),
                    against: text.clone(),
                });
            }
            problems.set("plugin:bench", "bench", "Bench", doc_id.0, "default", batch);
            let mut api = hikari_api::Api::new();
            let empty = serde_json::json!({});
            let res = run_bench(&spec_for("api.problems.list.50k_small", opts.quick), || {
                let mut host = hikari_api::ApiHost {
                    documents: Some(&mut docs),
                    problems: Some(&mut problems),
                    ..Default::default()
                };
                let val = api
                    .call(&mut host, &caller, "problems.list", &empty)
                    .expect("problems.list");
                assert_eq!(val["problems"].as_array().unwrap().len(), 10);
                val
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
    }

    if selected(opts, "api.grants.5k.version") {
        let mut api = hikari_api::Api::new();
        let caller = hikari_api::Caller {
            id: "plugin:bench".to_owned(),
            label: "Bench".to_owned(),
            all_documents: true,
            ..Default::default()
        };
        for i in 0..5_000 {
            let p = format!("/project/episode/file_{i}.txt");
            let _ = api.grant_file(&caller.id, &p, false);
        }
        let empty = serde_json::json!({});
        let res = run_bench(&spec_for("api.grants.5k.version", opts.quick), || {
            let mut host = hikari_api::ApiHost::default();
            for _ in 0..50 {
                let val = api
                    .call(&mut host, &caller, "api.version", &empty)
                    .expect("api.version");
                std::hint::black_box(val);
            }
        })
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if results.is_empty() {
        return Err("no workloads matched selection".to_owned());
    }
    Ok(results)
}

fn main() -> ExitCode {
    let opts = match parse_options() {
        Ok(opts) => opts,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    if opts.list {
        for wl in WORKLOADS {
            println!("{wl}");
        }
        return ExitCode::SUCCESS;
    }
    let results = match run_all(&opts) {
        Ok(results) => results,
        Err(err) => {
            eprintln!("hikari-perf-rust: {err}");
            return ExitCode::FAILURE;
        }
    };
    let host_info = host::current();
    let calibrated = opts
        .reference_hosts
        .as_deref()
        .is_some_and(|p| host::is_calibrated(&host_info, p));
    if let Err(err) = write_report(&opts.out, &host_info, calibrated, results.clone()) {
        eprintln!("{}: {err}", opts.out.display());
        return ExitCode::FAILURE;
    }
    for r in &results {
        println!(
            "{}: p95 {:.2} {} (p50 {:.2} {}, spread {:.1}%)",
            r.name,
            r.p95,
            r.unit.as_str(),
            r.p50,
            r.unit.as_str(),
            r.p95_spread_percent
        );
    }
    ExitCode::SUCCESS
}
