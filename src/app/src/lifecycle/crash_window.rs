use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{
    AnyElement, App, AsyncApp, ClipboardItem, Context, FocusHandle, FontWeight, Global,
    IntoElement, ParentElement, Render, SharedString, Styled, Window, canvas, div, prelude::*, px,
};
use gpui::{Entity, Focusable as _, Subscription};
use gpui_component::input::{InputEvent, OutdentInline, TextareaState};
use hikari_crash_report::{CrashRecord, CrashReports, CrashReportsConfig, TelemetrySink};
use hikari_os_hooks::RecoveryCallback;
use hikari_settings::WindowId;
use hikari_shell::{CommandRegistry, SettingsHandle, ToastButton, ToastHandle, ToastLevel};
use serde_json::Value;

use super::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, dialog_chrome, field_box, icon, icon_text_button,
    open_dialog, palette, plain_button, primary_button, tr, tr_args, tr_count,
};
use super::report_issue::check_box;
use super::telemetry::{self, EntitySettings};

const START: &str = "start";
const FREEZE: &str = "freeze";
const SENT: &str = "sent";

pub(super) type Reports = CrashReports<EntitySettings>;

struct CrashUi {
    reports: Rc<RefCell<Reports>>,
    freezes: futures::channel::mpsc::UnboundedSender<CrashRecord>,
    copied: Rc<RefCell<Option<String>>>,
    current_file: Rc<RefCell<Option<PathBuf>>>,
    last_note: Rc<RefCell<String>>,
    attachments: PathBuf,
}

impl Global for CrashUi {}

const MINIDUMP_EXCEPTION_STREAM: u32 = 6;

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

/// Signal number from a minidump's exception stream; on Linux the exception code is the signal.
fn minidump_signal(dump: &[u8]) -> Option<u32> {
    if dump.get(..4)? != b"MDMP" {
        return None;
    }
    let streams = read_u32(dump, 8)? as usize;
    let directory = read_u32(dump, 12)? as usize;
    (0..streams.min(256)).find_map(|i| {
        let entry = directory + i * 12;
        (read_u32(dump, entry)? == MINIDUMP_EXCEPTION_STREAM)
            .then(|| read_u32(dump, read_u32(dump, entry + 8)? as usize + 8))
            .flatten()
    })
}

fn signal_name(signal: Option<u32>) -> &'static str {
    match signal {
        Some(4) => "SIGILL",
        Some(5) => "SIGTRAP",
        Some(6) => "SIGABRT",
        Some(7) => "SIGBUS",
        Some(8) => "SIGFPE",
        Some(11) => "SIGSEGV",
        _ => "NATIVE_CRASH",
    }
}

/// The out-of-process crash monitor leaves only a minidump, so a crash record is written from it here.
fn adopt_minidumps(crashes: &Path, version: &str) {
    let record = crashes.join("crash-record.txt");
    for dump in hikari_os_hooks::discover_pending_dumps(crashes) {
        if !record.exists() {
            let signal = std::fs::read(&dump).ok().and_then(|d| minidump_signal(&d));
            let body = format!(
                "hikari-crash 1\nversion {version}\ntype {}\nmechanism signal\n",
                signal_name(signal)
            );
            let _ = std::fs::write(&record, body);
        }
        let _ = std::fs::rename(&dump, dump.with_extension("dmp-seen"));
    }
}

pub(crate) fn install(user_folder: &Path, version: &str, cx: &mut App) {
    telemetry::install(version, cx);
    let Some(settings) = telemetry::settings(cx) else {
        return;
    };
    let crashes = super::crash_folder(user_folder);
    adopt_minidumps(&crashes, version);
    let reports_dir = crashes.join("reports");
    let attachments = reports_dir.join("issue");
    let copied = Rc::new(RefCell::new(None));
    let current_file = Rc::new(RefCell::new(None));
    let config = CrashReportsConfig {
        crash_record: Some(crashes.join("crash-record.txt")),
        freeze_record: Some(crashes.join("hang-record.txt")),
        pending_file: Some(reports_dir.join("crash-report.json")),
        log_tail: Some(reports_dir.join("log-tail.txt")),
        windows: Some(reports_dir.join("windows.json")),
        attachments: Some(attachments.clone()),
        version: version.to_owned(),
        open_url: Box::new(open::url),
        copy: {
            let copied = Rc::clone(&copied);
            Box::new(move |text| *copied.borrow_mut() = Some(text.to_owned()))
        },
        ..CrashReportsConfig::default()
    };
    let mut reports = CrashReports::new(settings, &telemetry::report_sink(cx), config);
    let file = Rc::clone(&current_file);
    reports.set_current_file(move || file.borrow().clone());
    let reports = Rc::new(RefCell::new(reports));
    let (tx, mut rx) = unbounded::<CrashRecord>();
    cx.set_global(CrashUi {
        reports: Rc::clone(&reports),
        freezes: tx,
        copied,
        current_file,
        last_note: Rc::default(),
        attachments,
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(record) = rx.next().await {
            cx.update(|cx| freeze_recovered(record, cx));
        }
    })
    .detach();
    if cfg!(debug_assertions)
        && let Ok(how) = std::env::var("HIKARISUB_CRASH_TEST")
    {
        crash_for_test(&how, cx);
    }
}

fn crash_for_test(how: &str, cx: &mut App) {
    eprintln!("HIKARISUB_CRASH_TEST={how}");
    match how {
        "hang" => cx
            .spawn(async move |cx: &mut AsyncApp| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                cx.update(|_| std::thread::sleep(Duration::from_secs(15)));
            })
            .detach(),
        "abort" => std::process::abort(),
        "rust-panic" => panic!("HIKARISUB_CRASH_TEST=rust-panic"),
        _ => {}
    }
}

mod open {
    use std::process::{Command, Stdio};

    pub(super) fn url(url: &str) -> bool {
        let program = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        Command::new(program)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
}

pub(super) fn has_reports(cx: &App) -> bool {
    cx.has_global::<CrashUi>()
}

pub(super) fn attachments_folder(cx: &App) -> Option<PathBuf> {
    cx.has_global::<CrashUi>()
        .then(|| cx.global::<CrashUi>().attachments.clone())
}

/// Runs `f` on the crash-report model, then puts whatever it copied on the clipboard.
pub(super) fn with_reports<R>(
    cx: &mut App,
    f: impl FnOnce(&mut Reports, &mut dyn TelemetrySink) -> R,
) -> Option<R> {
    let (reports, copied) = cx
        .try_global::<CrashUi>()
        .map(|c| (Rc::clone(&c.reports), Rc::clone(&c.copied)))?;
    let mut sink = telemetry::report_sink(cx);
    let result = f(&mut reports.borrow_mut(), &mut sink);
    if let Some(text) = copied.borrow_mut().take() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    telemetry::finish_report_sink(sink, cx, report_finished);
    Some(result)
}

pub(super) fn peek<R>(cx: &App, f: impl FnOnce(&Reports, &dyn TelemetrySink) -> R) -> Option<R> {
    let reports = cx.try_global::<CrashUi>()?.reports.borrow();
    Some(f(&reports, &telemetry::report_sink(cx)))
}

pub(crate) fn telemetry_active_changed(active: bool, cx: &mut App) {
    if let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) {
        reports.borrow_mut().telemetry_active_changed(active);
    }
}

fn notice(
    level: ToastLevel,
    title: SharedString,
    text: SharedString,
    actions: Vec<ToastButton>,
    cx: &mut App,
) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(level, title, text, actions, cx);
    });
}

// MUST KILL: Settings opens through GLOBAL_SETTINGS with a setting link because there is no open-at-page call.
fn open_crash_report_settings(cx: &mut App) {
    if let Some(main) = super::dialog_window::main_window(cx) {
        let _ = main.update(cx, |_, window, cx| {
            let _ = CommandRegistry::dispatch_global(
                "GLOBAL_SETTINGS",
                &serde_json::json!({ "link": "hikarisub://settings/privacy.alwaysSendCrashReports" }),
                Some(window),
                cx,
            );
        });
    }
}

fn report_finished(ok: bool, cx: &mut App) {
    let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
        return;
    };
    let Some(done) = reports.borrow_mut().finish_report_send(ok) else {
        return;
    };
    let failed = if done.source == START {
        tr(cx, "reports-the-crash-report-could-not-6a1c14a3")
    } else {
        tr(cx, "reports-the-crash-report-could-not-042f03f0")
    };
    let source = done.source.clone();
    if done.automatic {
        if ok {
            let title = if done.kind == FREEZE {
                tr(cx, "reports-hikarisub-stopped-responding-a-freeze")
            } else {
                tr(cx, "reports-hikarisub-closed-unexpectedly-a-crash")
            };
            let kind = done.kind.clone();
            notice(
                ToastLevel::Info,
                title,
                tr(cx, "reports-always-send-crash-reports-is-ed07951a"),
                vec![
                    ToastButton::new(
                        "reports-show-report",
                        Some(Arc::new(move |cx: &mut App| {
                            CrashReportWindow::open_kind(SENT, &kind, cx);
                        })),
                    ),
                    ToastButton::new(
                        "reports-settings",
                        Some(Arc::new(open_crash_report_settings)),
                    ),
                ],
                cx,
            );
        } else {
            let actions = source_of(&source)
                .map(|source| {
                    ToastButton::new(
                        "reports-show-report",
                        Some(Arc::new(move |cx: &mut App| {
                            CrashReportWindow::open(source, cx);
                        })),
                    )
                })
                .into_iter()
                .collect();
            notice(
                ToastLevel::Warning,
                tr(cx, "reports-send-report"),
                failed,
                actions,
                cx,
            );
        }
        return;
    }
    if ok {
        notice(
            ToastLevel::Info,
            tr(cx, "reports-crash-report-sent-thank-you"),
            SharedString::default(),
            Vec::new(),
            cx,
        );
        return;
    }
    let note = cx
        .try_global::<CrashUi>()
        .map(|c| c.last_note.borrow().clone())
        .unwrap_or_default();
    let actions = source_of(&source)
        .map(|source| {
            let retry_note = note.clone();
            vec![
                ToastButton::new(
                    "reports-try-again",
                    Some(Arc::new(move |cx: &mut App| {
                        with_reports(cx, |reports, telemetry| {
                            reports.send(telemetry, source, &retry_note)
                        });
                    })),
                ),
                ToastButton::new(
                    "reports-open-github-issue",
                    Some(Arc::new(move |cx: &mut App| {
                        open_issue(source, &note, cx);
                    })),
                ),
            ]
        })
        .unwrap_or_default();
    notice(
        ToastLevel::Warning,
        tr(cx, "reports-send-report"),
        failed,
        actions,
        cx,
    );
}

fn source_of(source: &str) -> Option<&'static str> {
    match source {
        START => Some(START),
        FREEZE => Some(FREEZE),
        _ => None,
    }
}

pub(super) fn set_current_file(file: Option<PathBuf>, cx: &App) {
    if let Some(ui) = cx.try_global::<CrashUi>() {
        *ui.current_file.borrow_mut() = file;
    }
}

pub(crate) fn freeze_sink(cx: &App) -> RecoveryCallback {
    let tx = cx.try_global::<CrashUi>().map(|c| c.freezes.clone());
    std::sync::Arc::new(move |record| {
        if let Some(tx) = &tx {
            let _ = tx.unbounded_send(record);
        }
    })
}

/// Records an AI component rollback in usage data and reports it; whether a report was sent.
pub(crate) fn ai_component_rolled_back(version: &str, reason: &str, cx: &mut App) -> bool {
    telemetry::with_analytics(cx, |analytics| {
        let versions = analytics.ai_versions();
        analytics.ai_component_rolled_back(version, reason, &versions);
    });
    let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
        return false;
    };
    let mut sink = telemetry::report_sink(cx);
    let sent = reports
        .borrow()
        .ai_component_failed(&mut sink, version, reason);
    telemetry::finish_report_sink(sink, cx, |_, _| {});
    sent
}

fn freeze_recovered(record: CrashRecord, cx: &mut App) {
    let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
        return;
    };
    let mut sink = telemetry::report_sink(cx);
    let seconds = reports.borrow_mut().freeze_recovered(&mut sink, record);
    telemetry::finish_report_sink(sink, cx, report_finished);
    let Some(seconds) = seconds else {
        return;
    };
    let title = tr_count(
        cx,
        "reports-hikarisub-stopped-responding-for-seconds-eecaeaa2",
        i64::from(seconds),
        &[],
    );
    notice(
        ToastLevel::Warning,
        title,
        tr(cx, "reports-it-works-again-send-a"),
        vec![ToastButton::new(
            "reports-report-ff602d80",
            Some(Arc::new(|cx: &mut App| {
                CrashReportWindow::open(FREEZE, cx);
            })),
        )],
        cx,
    );
}

/// Offers the report a crash or freeze left, once the main window shows; Qt's `crashReports.started`.
pub(crate) fn started(cx: &mut App) {
    let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
        return;
    };
    let facts = telemetry::start_facts(cx);
    let mut sink = telemetry::report_sink(cx);
    let auto_sending = reports.borrow_mut().started(
        &mut sink,
        &facts.package,
        facts.screens,
        facts.scale,
        &facts.layout,
    );
    telemetry::finish_report_sink(sink, cx, report_finished);
    if !auto_sending && !reports.borrow().pending().is_empty() {
        CrashReportWindow::open(START, cx);
    }
}

pub(crate) fn usage_package() -> &'static str {
    match hikari_package_info::detect_current_package_kind().kind {
        hikari_package_info::PackageKind::NsisUser
        | hikari_package_info::PackageKind::NsisMachine => "installer",
        hikari_package_info::PackageKind::AppImage => "appimage",
        hikari_package_info::PackageKind::Deb => "deb",
        hikari_package_info::PackageKind::Rpm => "rpm",
        hikari_package_info::PackageKind::Arch => "aur",
        hikari_package_info::PackageKind::Portable | hikari_package_info::PackageKind::Flatpak => {
            "build_tree"
        }
    }
}

fn utc_offset_secs() -> i64 {
    std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| {
            let text = text.trim();
            let sign = if text.starts_with('-') { -1 } else { 1 };
            let digits = text.trim_start_matches(['+', '-']);
            let hours: i64 = digits.get(0..2)?.parse().ok()?;
            let minutes: i64 = digits.get(2..4)?.parse().ok()?;
            Some(sign * (hours * 3600 + minutes * 60))
        })
        .unwrap_or(0)
}

fn when_text(when_secs: Option<i64>, cx: &App) -> String {
    let Some(when) = when_secs else {
        return String::new();
    };
    let offset = utc_offset_secs();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let local = when + offset;
    let days = (now + offset).div_euclid(86_400) - local.div_euclid(86_400);
    let seconds_of_day = local.rem_euclid(86_400);
    let (hour, minute) = (seconds_of_day / 3600, (seconds_of_day / 60) % 60);
    let (h12, suffix) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    let time = format!("{h12}:{minute:02}\u{202f}{suffix}");
    match days {
        0 => tr_args(cx, "reports-today-at", &[("arg1", time)]).to_string(),
        1 => tr_args(cx, "reports-yesterday-at", &[("arg1", time)]).to_string(),
        _ => {
            let (y, m, d) = civil_from_days(local.div_euclid(86_400));
            tr_args(
                cx,
                "reports-on-at",
                &[("arg1", format!("{m}/{d}/{:02}", y % 100)), ("arg2", time)],
            )
            .to_string()
        }
    }
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub(crate) struct CrashReportWindow {
    focus: FocusHandle,
    source: &'static str,
    kind: String,
    expanded: bool,
    note: Entity<TextareaState>,
    work: Option<UnsavedWork>,
    work_height: f32,
    _subscriptions: [Subscription; 3],
}

/// What a crash left that can be opened again; Qt's `StartupOffer` while its kind is "crash".
#[derive(PartialEq)]
struct UnsavedWork {
    detail: SharedString,
    restorable: bool,
    has_autosaves: bool,
}

impl UnsavedWork {
    fn left(source: &str, cx: &App) -> Option<Self> {
        let offer = super::session::startup_offer(cx);
        (source == START && offer["kind"] == "crash").then(|| Self {
            detail: offer["detail"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
                .into(),
            restorable: offer["restorable"] == true,
            has_autosaves: offer["autosave_count"].as_u64() > Some(0),
        })
    }
}

impl CrashReportWindow {
    pub(crate) fn open(source: &'static str, cx: &mut App) {
        Self::open_kind(source, "", cx);
    }

    pub(crate) fn open_kind(source: &'static str, kind: &str, cx: &mut App) {
        let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
            return;
        };
        let kind = if !kind.is_empty() {
            kind.to_owned()
        } else if source == FREEZE {
            FREEZE.to_owned()
        } else {
            reports.borrow().pending().to_owned()
        };
        let title = if source == SENT {
            tr(cx, "reports-crash-report")
        } else if kind == "crash" {
            tr(cx, "reports-hikarisub-closed-unexpectedly")
        } else if source == FREEZE {
            tr(cx, "reports-report-a-freeze")
        } else {
            tr(cx, "reports-hikarisub-stopped-responding")
        };
        let spec = DialogSpec {
            id: "crashReport",
            title,
            width: CRASH_SIZE.0,
            height: CRASH_SIZE.1,
            resizable: false,
            activate: true,
        };
        let placeholder = if kind == "crash" {
            tr(cx, "reports-what-were-you-doing-when-fd8d0970")
        } else {
            tr(cx, "reports-what-were-you-doing-when-0eeebbe4")
        };
        open_dialog(spec, cx, move |window, cx| {
            let focus = cx.focus_handle();
            let note = super::report_issue::text_area_state(placeholder, window, cx);
            let note_events = cx.subscribe_in(
                &note,
                window,
                |_: &mut Self, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let limit = Reports::note_limit();
                    let text = input.read(cx).value();
                    if text.chars().count() > limit {
                        let kept: String = text.chars().take(limit).collect();
                        input.update(cx, |input, cx| input.set_value(kept, window, cx));
                    }
                    cx.notify();
                },
            );
            let offer_events = super::session::observe_startup_offer(cx, Self::refresh_work);
            let activation = cx.observe_window_activation(window, |this: &mut Self, _, cx| {
                this.refresh_work(cx);
            });
            if source == SENT {
                window.focus(&focus, cx);
            } else {
                let note_focus = note.read(cx).focus_handle(cx);
                window.focus(&note_focus, cx);
            }
            window.on_window_should_close(cx, move |_, cx| {
                dismiss_unanswered(source, cx);
                true
            });
            Self {
                focus,
                source,
                kind,
                expanded: source == SENT,
                note,
                work: UnsavedWork::left(source, cx),
                work_height: 0.0,
                _subscriptions: [note_events, offer_events, activation],
            }
        });
    }
}

impl CrashReportWindow {
    fn refresh_work(&mut self, cx: &mut Context<Self>) {
        let work = UnsavedWork::left(self.source, cx);
        if work != self.work {
            self.work = work;
            cx.notify();
        }
    }

    fn work_section(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let work = self.work.as_ref()?;
        let p = palette(cx);
        let mut row = div()
            .flex()
            .items_start()
            .gap(px(10.0))
            .children(icon(
                "last-session",
                16.0,
                p.raw_text,
                p.raw_accent,
                window,
                cx,
            ))
            .child(div().flex_1().min_w_0().child(work.detail.clone()));
        if work.restorable {
            row = row.child(icon_text_button(
                "crashReportRestore",
                "last-session",
                tr(cx, "session-restore-session"),
                true,
                window,
                cx,
                |_, _, cx| run("app.startup_offer.restore", cx),
            ));
        }
        if work.has_autosaves {
            row = row.child(icon_text_button(
                "crashReportAutosaves",
                "autosave",
                tr(cx, "session-autosaves-924803ce"),
                true,
                window,
                cx,
                |_, _, cx| run("GLOBAL_OPEN_AUTO_SAVE", cx),
            ));
        }
        let weak = cx.weak_entity();
        let measured = canvas(
            move |bounds, _, cx| {
                let height = f32::from(bounds.size.height).ceil();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if this.work_height != height {
                            this.work_height = height;
                            cx.notify();
                        }
                    });
                });
            },
            |_, _, _, _| {},
        );
        Some(
            div()
                .relative()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(BODY_GAP))
                .child(section_head(tr(cx, "reports-your-work"), None, cx))
                .child(row)
                .child(measured.absolute().size_full())
                .into_any_element(),
        )
    }
}

fn run(command: &'static str, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = CommandRegistry::dispatch_global(command, &Value::Null, None, cx);
    });
}

const CRASH_SIZE: (f32, f32) = (620.0, 280.0);
const BODY_GAP: f32 = 12.0;
const NOTE_HEIGHT: f32 = 56.0;
const CONTENTS_HEIGHT: f32 = 220.0;
const CONTENTS_EXTRA: f32 = 8.0 + CONTENTS_HEIGHT + 8.0 + 18.0;
const REPORT_SECTION: f32 = 6.0 + 18.0 + 4.0 + 1.0 + 12.0 + NOTE_HEIGHT + 12.0;

fn dismiss_unanswered(source: &str, cx: &mut App) {
    if source == SENT {
        return;
    }
    if let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) {
        reports.borrow_mut().dismiss(source);
    }
}

fn section_head(title: SharedString, note: Option<SharedString>, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    let mut row = div()
        .flex()
        .items_center()
        .child(div().font_weight(FontWeight::BOLD).child(title))
        .child(div().flex_1());
    if let Some(note) = note {
        row = row.child(
            div()
                .text_color(p.muted)
                .text_size(px(BODY_TEXT_PX * 12.0 / 13.0))
                .child(note),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .mt(px(6.0))
        .child(row)
        .child(div().h(px(1.0)).w_full().bg(p.line))
}

impl Render for CrashReportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
            return div();
        };
        let crashed = self.kind == "crash";
        let source = self.source;
        let sent = source == SENT;
        let note_text = self.note.read(cx).value().to_string();
        let (when, seconds, report_text, sending) = {
            let r = reports.borrow();
            (
                r.when(source),
                r.seconds(source),
                if sent {
                    r.sent_text().to_owned()
                } else {
                    r.text(source, &note_text)
                },
                r.sending(),
            )
        };
        let can_send = telemetry::report_sink(cx).can_send_reports();
        let when = when_text(when, cx);
        let headline = if sent {
            tr(cx, "reports-a-crash-report-was-sent")
        } else if crashed {
            tr_args(cx, "reports-hikarisub-crashed", &[("arg1", when)])
        } else if source == FREEZE {
            tr_count(
                cx,
                "reports-hikarisub-stopped-responding-for-seconds-ba12549f",
                i64::from(seconds),
                &[("arg1", when)],
            )
        } else {
            tr_args(
                cx,
                "reports-hikarisub-stopped-responding-and-was",
                &[("arg1", when)],
            )
        };
        let subline = if sent {
            tr(cx, "reports-always-send-crash-reports-is-4d175a72")
        } else if crashed {
            tr(cx, "reports-a-report-helps-find-the")
        } else if source == FREEZE {
            tr(cx, "reports-it-works-again-a-report")
        } else {
            tr(cx, "reports-it-froze-for-10-seconds")
        };
        let (role, colour) = if crashed {
            ("notice-error", p.raw_danger)
        } else {
            ("notice-warning", p.raw_warning)
        };
        let mut header = div().flex().gap(px(14.0)).w(px(572.0));
        if let Some(glyph) = icon(role, 32.0, colour, colour, window, cx) {
            header = header.child(glyph);
        }
        header = header.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .flex_1()
                .child(
                    div()
                        .text_size(px(BODY_TEXT_PX * 15.0 / 13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(headline),
                )
                .child(div().text_color(p.muted).child(subline)),
        );

        let summary = if crashed {
            tr(cx, "reports-crash-record-system-settings-last")
        } else {
            tr(cx, "reports-freeze-record-system-settings-last")
        };
        let expanded = self.expanded;
        let height = px(CRASH_SIZE.1 + if expanded { CONTENTS_EXTRA } else { 0.0 }
            - if sent { REPORT_SECTION } else { 0.0 }
            + self
                .work
                .as_ref()
                .map_or(0.0, |_| self.work_height + BODY_GAP));
        if window.bounds().size.height != height {
            window.resize(gpui::size(window.bounds().size.width, height));
        }
        let entity = cx.entity().downgrade();
        let mut toggle = div()
            .id("crashReportContents")
            .flex()
            .items_center()
            .gap(px(4.0))
            .min_h(px(20.0))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.expanded = !this.expanded;
                    cx.notify();
                });
            });
        let chevron = if expanded {
            "chevron-down"
        } else {
            "chevron-right"
        };
        if let Some(glyph) = icon(chevron, 16.0, p.raw_text, p.raw_text, window, cx) {
            toggle = toggle.child(glyph);
        }
        toggle = toggle
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(tr(cx, "reports-what-the-report-contains")),
            )
            .child(div().ml(px(4.0)).text_color(p.muted).child(summary));
        let mut contents = div().flex().flex_col().gap(px(8.0)).child(toggle);
        if expanded {
            let copy_text = report_text.clone();
            let mut copy = plain_button(
                "crashReportCopy",
                SharedString::default(),
                true,
                cx,
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone())),
            )
            .absolute()
            .top(px(4.0))
            .right(px(4.0))
            .min_w(px(0.0))
            .w(px(40.0))
            .h(px(24.0))
            .px(px(0.0));
            if let Some(glyph) = icon("edit-copy", 16.0, p.raw_text, p.raw_accent, window, cx) {
                copy = copy.child(glyph);
            }
            contents = contents
                .child(
                    div()
                        .relative()
                        .h(px(CONTENTS_HEIGHT))
                        .child(
                            field_box(cx)
                                .id("crashReportText")
                                .size_full()
                                .px(px(8.0))
                                .py(px(6.0))
                                .overflow_y_scroll()
                                .font_family("monospace")
                                .text_size(px(BODY_TEXT_PX))
                                .child(SharedString::from(report_text)),
                        )
                        .child(copy),
                )
                .child(
                    div()
                        .text_color(p.muted)
                        .child(tr(cx, "reports-file-names-become-file1-file2")),
                );
        }

        let mut body = vec![header.into_any_element()];
        body.extend(self.work_section(window, cx));
        let mut leading = Vec::new();
        let mut buttons = Vec::new();
        if sent {
            buttons.push(
                primary_button(
                    "crashReportClose",
                    tr(cx, "reports-close"),
                    true,
                    cx,
                    |_, window, _| window.remove_window(),
                )
                .into_any_element(),
            );
        } else {
            body.push(
                section_head(
                    tr(cx, "reports-report-b42f8907"),
                    Some(tr(cx, "reports-nothing-is-sent-until-you")),
                    cx,
                )
                .into_any_element(),
            );
            body.push(
                div()
                    .w_full()
                    .capture_action(|_: &OutdentInline, window, cx| {
                        window.focus_prev(cx);
                        cx.stop_propagation();
                    })
                    .child(super::report_issue::text_area(
                        "reports-note",
                        &self.note,
                        NOTE_HEIGHT,
                        tr(cx, "reports-note"),
                        window,
                        cx,
                    ))
                    .into_any_element(),
            );
            if can_send {
                let always = cx.try_global::<SettingsHandle>().is_some_and(|s| {
                    s.0.read(cx)
                        .boolean(hikari_crash_report::ALWAYS_SEND_SETTING, WindowId(0))
                });
                let toggle_always = move |cx: &mut App| {
                    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                        settings.update(cx, |s, cx| {
                            let _ = s.set(hikari_crash_report::ALWAYS_SEND_SETTING, !always, cx);
                        });
                    }
                };
                leading.push(
                    div()
                        .id("crashReportAlwaysSend")
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .child(check_box("crashReportAlwaysSendBox", always, cx, |_| {}))
                        .child(tr(cx, "reports-always-send-crash-reports"))
                        .on_click(move |_, _, cx| toggle_always(cx))
                        .into_any_element(),
                );
                let note = note_text.clone();
                buttons.push(
                    primary_button(
                        "crashReportSend",
                        tr(cx, "reports-send-report"),
                        !sending,
                        cx,
                        move |_, window, cx| send_report(source, &note, window, cx),
                    )
                    .into_any_element(),
                );
            }
            let note = note_text.clone();
            buttons.push(
                plain_button(
                    "crashReportGitHub",
                    tr(cx, "reports-open-github-issue"),
                    true,
                    cx,
                    move |_, window, cx| open_on_github(source, &note, window, cx),
                )
                .into_any_element(),
            );
            buttons.push(
                plain_button(
                    "crashReportDontSend",
                    tr(cx, "reports-don-t-send"),
                    true,
                    cx,
                    move |_, window, cx| {
                        dismiss_unanswered(source, cx);
                        window.remove_window();
                    },
                )
                .into_any_element(),
            );
        }
        body.push(contents.into_any_element());
        let note = note_text;
        let note_focus = self.note.read(cx).focus_handle(cx);
        dialog_chrome(
            DialogChrome {
                body,
                leading,
                buttons,
                flush: false,
            },
            &self.focus,
            cx,
            move |window, cx| {
                dismiss_unanswered(source, cx);
                window.remove_window();
            },
            move |window, cx| {
                if note_focus.is_focused(window) {
                    return;
                }
                if sent {
                    window.remove_window();
                } else if can_send {
                    if !sending {
                        send_report(source, &note, window, cx);
                    }
                } else {
                    open_on_github(source, &note, window, cx);
                }
            },
        )
    }
}

fn send_report(source: &'static str, note: &str, window: &mut Window, cx: &mut App) {
    if let Some(ui) = cx.try_global::<CrashUi>() {
        *ui.last_note.borrow_mut() = note.to_owned();
    }
    if with_reports(cx, |reports, telemetry| {
        reports.send(telemetry, source, note)
    }) == Some(true)
    {
        window.remove_window();
    }
}

fn open_issue(source: &'static str, note: &str, cx: &mut App) -> bool {
    match with_reports(cx, |reports, _| reports.open_on_github(source, note)).flatten() {
        Some(r) if r.opened => {
            if !r.complete {
                notice(
                    ToastLevel::Info,
                    tr(cx, "reports-open-github-issue"),
                    tr(cx, "reports-the-report-is-too-long-238713f8"),
                    Vec::new(),
                    cx,
                );
            }
            true
        }
        _ => {
            notice(
                ToastLevel::Warning,
                tr(cx, "reports-open-github-issue"),
                tr(cx, "reports-the-browser-did-not-open"),
                Vec::new(),
                cx,
            );
            false
        }
    }
}

fn open_on_github(source: &'static str, note: &str, window: &mut Window, cx: &mut App) {
    if open_issue(source, note, cx) {
        window.remove_window();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minidump_with_signal(signal: u32) -> Vec<u8> {
        let mut dump = Vec::new();
        dump.extend_from_slice(b"MDMP");
        dump.extend_from_slice(&0xa793_u32.to_le_bytes());
        dump.extend_from_slice(&2_u32.to_le_bytes());
        dump.extend_from_slice(&32_u32.to_le_bytes());
        dump.resize(32, 0);
        for (kind, rva) in [(3_u32, 0_u32), (MINIDUMP_EXCEPTION_STREAM, 56)] {
            dump.extend_from_slice(&kind.to_le_bytes());
            dump.extend_from_slice(&16_u32.to_le_bytes());
            dump.extend_from_slice(&rva.to_le_bytes());
        }
        dump.extend_from_slice(&7_u32.to_le_bytes());
        dump.extend_from_slice(&0_u32.to_le_bytes());
        dump.extend_from_slice(&signal.to_le_bytes());
        dump
    }

    #[test]
    fn monitor_minidump_becomes_one_crash_record() {
        let dir = std::env::temp_dir().join(format!("hk-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("hikari-1-2-0.dmp"), minidump_with_signal(11)).expect("dump");
        std::fs::write(dir.join("hikari-1-2-1.dmp"), b"not a dump").expect("junk");

        adopt_minidumps(&dir, "0.1.0-beta.8");

        let record = std::fs::read_to_string(dir.join("crash-record.txt")).expect("record");
        let parsed =
            hikari_crash_report::parse_strict_crash_record(&record).expect("strict record");
        assert_eq!(parsed.record_type, "SIGSEGV");
        assert_eq!(parsed.mechanism, "signal");
        assert!(hikari_os_hooks::discover_pending_dumps(&dir).is_empty());
        assert_eq!(
            minidump_signal(b"MDMP\0\0\0\0\x09\0\0\0\xff\xff\xff\xff"),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
