#![forbid(unsafe_code)]

#[cfg(not(panic = "unwind"))]
compile_error!("hikarisub must be built with panic = \"unwind\" (#1884)");

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, AsyncApp, BorrowAppContext, Bounds, Context, Entity, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use hikari_os_hooks::{
    AcquireOutcome, CRASH_MONITOR_FLAG, CrashGuard, InstanceEndpoint, SingleInstancePayload,
    SingleInstanceServer, acquire_or_forward, install_panic_record_hook, run_crash_monitor_server,
    session_scope_key,
};
use hikari_settings::{UserFolder, UserFolderEnv};
use hikari_shell::{
    ContextMenuHost, DialogHost, ForwardedLaunchQueue, ForwardedRequest, I18nEntity, Keymap,
    MenuBarHost, SheetHost, StatusBarHost, ToastHost, WindowRequest, active_theme, colour_to_rgba,
    default_menu_bar, install_shell_globals, launch_files,
};
use hikari_theme::HikariAssets;

#[derive(Debug, Clone, PartialEq, Eq)]
enum AppMode {
    CrashMonitor { socket: PathBuf, dump_dir: PathBuf },
    Desktop(Config),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Config {
    quit_after_first_frame: bool,
    idle_ms: u64,
    trace_path: Option<PathBuf>,
    no_single_instance: bool,
    window_request: WindowRequest,
    pick_folder: bool,
    files: Vec<String>,
}

impl Config {
    fn from_args_and_env<I, S>(
        args: I,
        cwd: &Path,
        trace_env: Option<String>,
        quit_after_env: Option<String>,
    ) -> AppMode
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let collected: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
        if collected.first().map(String::as_str) == Some(CRASH_MONITOR_FLAG) && collected.len() >= 3
        {
            return AppMode::CrashMonitor {
                socket: PathBuf::from(&collected[1]),
                dump_dir: PathBuf::from(&collected[2]),
            };
        }

        let mut quit_after_first_frame = quit_after_env.as_deref() == Some("first_frame");
        let mut idle_ms = 0;
        let mut no_single_instance = false;
        let mut window_request = WindowRequest::Default;
        let mut pick_folder = false;
        let mut positional = Vec::new();
        let mut after_double_dash = false;
        let mut idx = 0;

        while idx < collected.len() {
            let arg = collected[idx].as_str();
            if after_double_dash {
                positional.push(collected[idx].clone());
                idx += 1;
                continue;
            }
            match arg {
                "--" => after_double_dash = true,
                "--quit-after-first-frame" => quit_after_first_frame = true,
                "--no-single-instance" => no_single_instance = true,
                "--new-window" => window_request = WindowRequest::New,
                "--pick-folder" => pick_folder = true,
                "--idle-ms" => {
                    if let Some(v) = collected.get(idx + 1) {
                        idle_ms = v.parse().unwrap_or(0);
                        idx += 1;
                    }
                }
                other if !other.starts_with('-') => positional.push(collected[idx].clone()),
                _ => {}
            }
            idx += 1;
        }

        let files = launch_files(&positional, cwd);
        let trace_path = trace_env.filter(|v| !v.is_empty()).map(PathBuf::from);
        AppMode::Desktop(Self {
            quit_after_first_frame,
            idle_ms,
            trace_path,
            no_single_instance,
            window_request,
            pick_folder,
            files,
        })
    }

    fn from_process() -> AppMode {
        let trace_env = env::var("HIKARISUB_PERF_TRACE").ok();
        let quit_after_env = env::var("HIKARISUB_PERF_QUIT_AFTER").ok();
        let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::from_args_and_env(env::args().skip(1), &cwd, trace_env, quit_after_env)
    }

    fn to_payload(&self) -> SingleInstancePayload {
        SingleInstancePayload {
            files: self.files.clone(),
            activation_token: env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default(),
            window_mode: match self.window_request {
                WindowRequest::Default => String::new(),
                WindowRequest::Current => "current".to_owned(),
                WindowRequest::New => "new".to_owned(),
            },
            pick_folder: self.pick_folder,
        }
    }
}

fn payload_to_forwarded(payload: SingleInstancePayload) -> ForwardedRequest {
    let window = match payload.window_mode.as_str() {
        "current" => WindowRequest::Current,
        "new" => WindowRequest::New,
        _ => WindowRequest::Default,
    };
    ForwardedRequest {
        files: payload.files,
        activation_token: payload.activation_token,
        window,
        pick_folder: payload.pick_folder,
    }
}

fn wall_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn write_trace(path: &Option<PathBuf>, line: &str) {
    let Some(path) = path else {
        return;
    };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct MemorySample {
    rss_bytes: u64,
    peak_bytes: u64,
    pss_bytes: u64,
    anon_bytes: u64,
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_memory(status: &str, smaps_rollup: &str) -> MemorySample {
    let parse_kib = |rest: &str| {
        rest.split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            .saturating_mul(1024)
    };
    let mut sample = MemorySample::default();
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            sample.rss_bytes = parse_kib(rest);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            sample.peak_bytes = parse_kib(rest);
        } else if let Some(rest) = line.strip_prefix("RssAnon:") {
            sample.anon_bytes = parse_kib(rest);
        }
    }
    for line in smaps_rollup.lines() {
        if let Some(rest) = line.strip_prefix("Pss:") {
            sample.pss_bytes = parse_kib(rest);
            break;
        }
    }
    sample
}

#[cfg(target_os = "linux")]
fn process_memory() -> MemorySample {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let smaps = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    parse_proc_memory(&status, &smaps)
}

#[cfg(not(target_os = "linux"))]
fn process_memory() -> MemorySample {
    MemorySample::default()
}

struct ShellWindow {
    menu_bar: Entity<MenuBarHost>,
    status_bar: Entity<StatusBarHost>,
    dialogs: Entity<DialogHost>,
    sheets: Entity<SheetHost>,
    toasts: Entity<ToastHost>,
    context_menu: Entity<ContextMenuHost>,
}

impl ShellWindow {
    fn new(cx: &mut Context<Self>) -> Self {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let keymap = Keymap::with_defaults();
        let menu_bar =
            cx.new(|_| MenuBarHost::new(default_menu_bar(), i18n.clone(), keymap.clone()));
        let status_bar = cx.new(|_| StatusBarHost::new(i18n.clone()));
        let dialogs = cx.new(|_| DialogHost::new(i18n.clone()));
        let sheets = cx.new(|_| SheetHost::new(i18n.clone()));
        let toasts = cx.new(|_| ToastHost::new(i18n.clone()));
        let context_menu = cx.new(|_| ContextMenuHost::new(i18n, keymap));
        Self {
            menu_bar,
            status_bar,
            dialogs,
            sheets,
            toasts,
            context_menu,
        }
    }
}

impl Render for ShellWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(self.menu_bar.clone())
            .child(div().flex_1().size_full())
            .child(self.status_bar.clone())
            .child(self.sheets.clone())
            .child(self.dialogs.clone())
            .child(self.toasts.clone())
            .child(self.context_menu.clone())
    }
}

fn runtime_ipc_dir(user_folder: &Path) -> PathBuf {
    #[cfg(unix)]
    if let Ok(xdg) = env::var("XDG_RUNTIME_DIR")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("hikarisub");
    }
    user_folder.join("runtime")
}

fn setup_crash_capture(user_folder: &Path) -> Option<CrashGuard> {
    let crash_dir = user_folder.join("crashes");
    install_panic_record_hook(
        crash_dir.join("crash-record.txt"),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    let exe = env::current_exe().ok()?;
    let ipc_dir = runtime_ipc_dir(user_folder);
    let socket = ipc_dir.join(format!("crash-{}.sock", std::process::id()));
    match CrashGuard::spawn_monitor_and_attach(&exe, &socket, &crash_dir) {
        Ok(guard) => Some(guard),
        Err(err) => {
            eprintln!("crash monitor disabled: {err}");
            None
        }
    }
}

fn main() -> ExitCode {
    let start = Instant::now();
    let config = match Config::from_process() {
        AppMode::CrashMonitor { socket, dump_dir } => {
            let stop = Arc::new(AtomicBool::new(false));
            return match run_crash_monitor_server(&socket, &dump_dir, &stop) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("crash monitor failed: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        AppMode::Desktop(cfg) => cfg,
    };

    write_trace(
        &config.trace_path,
        &format!("process_start 0 wall={}", wall_ns()),
    );

    let interactive = !config.quit_after_first_frame && !config.no_single_instance;
    let user_folder = UserFolder::locate(&UserFolderEnv::current(false, None))
        .root()
        .to_path_buf();

    let mut single_instance: Option<SingleInstanceServer> = None;
    if interactive {
        let ipc_dir = runtime_ipc_dir(&user_folder);
        let scope = session_scope_key(&user_folder);
        if let Ok(endpoint) = InstanceEndpoint::for_scope(&ipc_dir, &scope) {
            match acquire_or_forward(endpoint, &config.to_payload(), None) {
                Ok(AcquireOutcome::Forwarded) => return ExitCode::SUCCESS,
                Ok(AcquireOutcome::Primary(server)) => {
                    single_instance = Some(server);
                }
                Err(err) => {
                    eprintln!("single-instance IPC unavailable: {err}");
                }
            }
        }
    }

    let _crash_guard = if interactive {
        setup_crash_capture(&user_folder)
    } else {
        None
    };

    let initial_request = payload_to_forwarded(config.to_payload());
    let trace_path = config.trace_path.clone();
    let quit_after_first = config.quit_after_first_frame;
    let idle_ms = config.idle_ms;
    let failed = Arc::new(AtomicBool::new(false));
    let failed_for_open = Arc::clone(&failed);

    gpui_platform::application()
        .with_assets(HikariAssets)
        .run(move |cx: &mut App| {
            install_shell_globals(cx);
            if !initial_request.files.is_empty() || initial_request.pick_folder {
                cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| {
                    queue.take_request(initial_request);
                });
            }

            if let Some(server) = single_instance {
                cx.spawn(async move |cx: &mut AsyncApp| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(100))
                            .await;
                        let incoming = server.drain();
                        if incoming.is_empty() {
                            continue;
                        }
                        cx.update(|cx| {
                            cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| {
                                for item in incoming {
                                    queue.take_request(payload_to_forwarded(item));
                                }
                            });
                            cx.activate(true);
                        });
                    }
                })
                .detach();
            }

            let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("HikariSub".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let trace_for_frame = trace_path.clone();
            let opened = cx.open_window(options, move |window: &mut Window, cx: &mut App| {
                window.on_next_frame(move |window: &mut Window, cx: &mut App| {
                    let ns = start.elapsed().as_nanos();
                    let mem = process_memory();
                    write_trace(
                        &trace_for_frame,
                        &format!("first_frame {ns} wall={}", wall_ns()),
                    );
                    write_trace(
                        &trace_for_frame,
                        &format!(
                            "memory.first_frame {ns} rss={} peak={} pss={} anon={}",
                            mem.rss_bytes, mem.peak_bytes, mem.pss_bytes, mem.anon_bytes
                        ),
                    );
                    match window.gpu_specs() {
                        Some(specs) => println!(
                            "gpu_specs: device={:?} driver={:?} info={:?} software={}",
                            specs.device_name,
                            specs.driver_name,
                            specs.driver_info,
                            specs.is_software_emulated
                        ),
                        None => println!("gpu_specs: none"),
                    }
                    println!("first_frame_ms: {:.3}", ns as f64 / 1_000_000.0);
                    println!(
                        "memory_first_frame: rss={} peak={} pss={} anon={}",
                        mem.rss_bytes, mem.peak_bytes, mem.pss_bytes, mem.anon_bytes
                    );
                    if quit_after_first && idle_ms == 0 {
                        cx.quit();
                    } else if idle_ms > 0 {
                        let trace_for_idle = trace_for_frame.clone();
                        cx.spawn(async move |cx: &mut AsyncApp| {
                            cx.background_executor()
                                .timer(Duration::from_millis(idle_ms))
                                .await;
                            let idle_ns = start.elapsed().as_nanos();
                            let idle_mem = process_memory();
                            write_trace(
                                &trace_for_idle,
                                &format!("idle {idle_ns} wall={}", wall_ns()),
                            );
                            write_trace(
                                &trace_for_idle,
                                &format!(
                                    "memory.idle {idle_ns} rss={} peak={} pss={} anon={}",
                                    idle_mem.rss_bytes,
                                    idle_mem.peak_bytes,
                                    idle_mem.pss_bytes,
                                    idle_mem.anon_bytes
                                ),
                            );
                            println!(
                                "memory_idle: rss={} peak={} pss={} anon={}",
                                idle_mem.rss_bytes,
                                idle_mem.peak_bytes,
                                idle_mem.pss_bytes,
                                idle_mem.anon_bytes
                            );
                            cx.update(|cx| cx.quit());
                        })
                        .detach();
                    }
                });
                cx.new(ShellWindow::new)
            });
            cx.spawn(async move |cx: &mut AsyncApp| {
                if let Err(err) = opened.await {
                    eprintln!("open_window failed: {err:#}");
                    failed_for_open.store(true, Ordering::Relaxed);
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });

    if failed.load(Ordering::Relaxed) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_and_perf_env() {
        let cwd = Path::new("/work");
        let AppMode::Desktop(cfg) = Config::from_args_and_env(
            [
                "--quit-after-first-frame",
                "--idle-ms",
                "250",
                "--new-window",
                "ep01.ass",
                "hikarisub://settings/theme",
            ],
            cwd,
            Some("/tmp/trace.log".to_owned()),
            None,
        ) else {
            panic!("expected desktop mode");
        };
        assert!(cfg.quit_after_first_frame);
        assert_eq!(cfg.idle_ms, 250);
        assert_eq!(cfg.window_request, WindowRequest::New);
        assert_eq!(cfg.trace_path, Some(PathBuf::from("/tmp/trace.log")));
        assert_eq!(cfg.files.len(), 2);
        assert_eq!(cfg.files[1], "hikarisub://settings/theme");

        let AppMode::Desktop(env_quit) = Config::from_args_and_env(
            Vec::<&str>::new(),
            cwd,
            Some(String::new()),
            Some("first_frame".to_owned()),
        ) else {
            panic!("expected desktop mode");
        };
        assert!(env_quit.quit_after_first_frame);
        assert_eq!(env_quit.idle_ms, 0);
        assert_eq!(env_quit.trace_path, None);

        let mode = Config::from_args_and_env(
            [CRASH_MONITOR_FLAG, "/tmp/c.sock", "/tmp/dumps"],
            cwd,
            None,
            None,
        );
        assert_eq!(
            mode,
            AppMode::CrashMonitor {
                socket: PathBuf::from("/tmp/c.sock"),
                dump_dir: PathBuf::from("/tmp/dumps"),
            }
        );
    }

    #[test]
    fn parses_linux_proc_memory_fields() {
        let status =
            "Name:\thikarisub\nVmHWM:\t  128000 kB\nVmRSS:\t   96000 kB\nRssAnon:\t32000 kB\n";
        let smaps = "00400000-7fff00000000 ---p 00000000 00:00 0 [rollup]\nPss:\t   64000 kB\n";
        assert_eq!(
            parse_proc_memory(status, smaps),
            MemorySample {
                rss_bytes: 96_000 * 1024,
                peak_bytes: 128_000 * 1024,
                pss_bytes: 64_000 * 1024,
                anon_bytes: 32_000 * 1024,
            }
        );
    }

    #[test]
    fn shell_window_renders_offscreen_background_pixels() {
        let result = hikari_test_support::run_headless(|session| async move {
            let expected = session.update(|cx| {
                install_shell_globals(cx);
                let bg = active_theme(cx).roles.background();
                [bg.r(), bg.g(), bg.b(), bg.a()]
            });
            let win = session
                .open_window(hikari_test_support::viewport(320, 240), |_, cx| {
                    cx.new(ShellWindow::new)
                })
                .await?;
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (320, 240));
            hikari_test_support::assert_pixel_near(frame.pixel(160, 120), expected, 2);
            Ok(())
        });
        result.expect("shell window renders offscreen");
    }
}
