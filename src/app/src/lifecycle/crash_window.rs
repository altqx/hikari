use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{
    App, AsyncApp, ClipboardItem, Context, FocusHandle, FontWeight, Global, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, div, prelude::*, px,
};
use hikari_crash_report::{
    CrashRecord, CrashReports, CrashReportsConfig, ReportEvents, TelemetrySink,
};
use hikari_os_hooks::RecoveryCallback;
use hikari_settings::{MemoryStorage, Settings, SettingsStorage, WindowId, find_setting};
use hikari_shell::{SettingsHandle, ToastHandle, ToastLevel};
use serde_json::{Map, Value};

use super::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, dialog_chrome, field_box, icon, open_dialog, palette,
    plain_button, tr, tr_args, tr_count,
};

const START: &str = "start";
const FREEZE: &str = "freeze";

/// Stand-in until usage data is wired: reports go out only through "Open GitHub issue".
struct NoTelemetry;

impl TelemetrySink for NoTelemetry {
    fn active(&self) -> bool {
        false
    }

    fn can_send_reports(&self) -> bool {
        false
    }

    fn capture(&mut self, _event: &str, _properties: Map<String, Value>) -> bool {
        false
    }

    fn begin_send_report(&mut self, _events: ReportEvents) -> bool {
        false
    }
}

pub(super) type Reports = CrashReports<MemoryStorage>;

struct CrashUi {
    reports: Rc<RefCell<Reports>>,
    freezes: futures::channel::mpsc::UnboundedSender<CrashRecord>,
    copied: Rc<RefCell<Option<String>>>,
    current_file: Rc<RefCell<Option<PathBuf>>>,
}

impl Global for CrashUi {}

fn settings_snapshot(cx: &App) -> Settings<MemoryStorage> {
    let mut storage = MemoryStorage::default();
    if let Some(handle) = cx.try_global::<SettingsHandle>() {
        let entity = handle.0.read(cx);
        for id in entity.modified_setting_ids(WindowId(0)) {
            if let Some(def) = find_setting(id) {
                storage.write(def, entity.value(id, WindowId(0)));
            }
        }
    }
    Settings::new(storage)
}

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
    let crashes = super::crash_folder(user_folder);
    adopt_minidumps(&crashes, version);
    let reports_dir = crashes.join("reports");
    let copied = Rc::new(RefCell::new(None));
    let current_file = Rc::new(RefCell::new(None));
    let config = CrashReportsConfig {
        crash_record: Some(crashes.join("crash-record.txt")),
        freeze_record: Some(crashes.join("hang-record.txt")),
        pending_file: Some(reports_dir.join("crash-report.json")),
        log_tail: Some(reports_dir.join("log-tail.txt")),
        windows: Some(reports_dir.join("windows.json")),
        attachments: Some(reports_dir.join("issue")),
        version: version.to_owned(),
        open_url: Box::new(open::url),
        copy: {
            let copied = Rc::clone(&copied);
            Box::new(move |text| *copied.borrow_mut() = Some(text.to_owned()))
        },
        ..CrashReportsConfig::default()
    };
    let settings = Rc::new(RefCell::new(settings_snapshot(cx)));
    let mut reports = CrashReports::new(settings, &NoTelemetry, config);
    let file = Rc::clone(&current_file);
    reports.set_current_file(move || file.borrow().clone());
    let reports = Rc::new(RefCell::new(reports));
    let (tx, mut rx) = unbounded::<CrashRecord>();
    cx.set_global(CrashUi {
        reports: Rc::clone(&reports),
        freezes: tx,
        copied,
        current_file,
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(record) = rx.next().await {
            cx.update(|cx| freeze_recovered(record, cx));
        }
    })
    .detach();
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

/// Runs `f` on the crash-report model, then puts whatever it copied on the clipboard.
pub(super) fn with_reports<R>(
    cx: &mut App,
    f: impl FnOnce(&mut Reports, &dyn TelemetrySink) -> R,
) -> Option<R> {
    let (reports, copied) = cx
        .try_global::<CrashUi>()
        .map(|c| (Rc::clone(&c.reports), Rc::clone(&c.copied)))?;
    let result = f(&mut reports.borrow_mut(), &NoTelemetry);
    if let Some(text) = copied.borrow_mut().take() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    Some(result)
}

pub(super) fn peek<R>(cx: &App, f: impl FnOnce(&Reports, &dyn TelemetrySink) -> R) -> Option<R> {
    let reports = cx.try_global::<CrashUi>()?.reports.borrow();
    Some(f(&reports, &NoTelemetry))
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

fn notice(level: ToastLevel, text: SharedString, cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push(level, text, Some(Duration::from_secs(10)), cx);
        });
    }
}

fn freeze_recovered(record: CrashRecord, cx: &mut App) {
    let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
        return;
    };
    let Some(seconds) = reports
        .borrow_mut()
        .freeze_recovered(&mut NoTelemetry, record)
    else {
        return;
    };
    let title = tr_count(
        cx,
        "reports-hikarisub-stopped-responding-for-seconds-eecaeaa2",
        i64::from(seconds),
        &[],
    );
    let text = tr(cx, "reports-it-works-again-send-a");
    let message = SharedString::from(format!("{title}\n{text}"));
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push_with_action(
                ToastLevel::Warning,
                message,
                None,
                Some("reports-report-ff602d80".into()),
                Some(std::sync::Arc::new(|cx: &mut App| {
                    CrashReportWindow::open(FREEZE, cx)
                })),
                cx,
            );
        });
    }
}

/// Offers the report a crash or freeze left, once the main window shows; Qt's `crashReports.started`.
pub(crate) fn started(cx: &mut App) {
    let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
        return;
    };
    reports
        .borrow_mut()
        .started(&mut NoTelemetry, hikari_os_package(), 1, 1.0, "editing");
    let always = cx.try_global::<SettingsHandle>().is_some_and(|s| {
        s.0.read(cx)
            .boolean(hikari_crash_report::ALWAYS_SEND_SETTING, WindowId(0))
    });
    if !reports.borrow().pending().is_empty() && !(always && NoTelemetry.can_send_reports()) {
        CrashReportWindow::open(START, cx);
    }
}

fn hikari_os_package() -> &'static str {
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
}

impl CrashReportWindow {
    pub(crate) fn open(source: &'static str, cx: &mut App) {
        let Some(reports) = cx.try_global::<CrashUi>().map(|c| Rc::clone(&c.reports)) else {
            return;
        };
        let kind = if source == FREEZE {
            FREEZE.to_owned()
        } else {
            reports.borrow().pending().to_owned()
        };
        let title = if kind == "crash" {
            tr(cx, "reports-hikarisub-closed-unexpectedly")
        } else if source == FREEZE {
            tr(cx, "reports-report-a-freeze")
        } else {
            tr(cx, "reports-hikarisub-stopped-responding")
        };
        let spec = DialogSpec {
            id: "crashReport",
            title,
            width: 620.0,
            height: 330.0,
            resizable: false,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            window.on_window_should_close(cx, |_, cx| {
                dismiss_unanswered(source, cx);
                true
            });
            Self {
                focus,
                source,
                kind,
                expanded: false,
            }
        });
    }
}

fn dismiss_unanswered(source: &str, cx: &mut App) {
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
        let (when, seconds, report_text) = {
            let r = reports.borrow();
            (r.when(source), r.seconds(source), r.text(source, ""))
        };
        let when = when_text(when, cx);
        let headline = if crashed {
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
        let subline = if crashed {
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
        let entity = cx.entity().downgrade();
        let mut contents = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .id("crashReportContents")
                .flex()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    });
                })
                .child(div().child(if expanded { "▾" } else { "▸" }))
                .child(div().child(tr(cx, "reports-what-the-report-contains")))
                .child(div().text_color(p.muted).child(summary)),
        );
        if expanded {
            let copy_text = report_text.clone();
            let mut copy = div()
                .id("crashReportCopy")
                .absolute()
                .top(px(4.0))
                .right(px(16.0))
                .p(px(4.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()))
                });
            if let Some(glyph) = icon("edit-copy", 16.0, p.raw_text, p.raw_accent, window, cx) {
                copy = copy.child(glyph);
            }
            contents = contents
                .child(
                    div()
                        .relative()
                        .h(px(220.0))
                        .child(
                            field_box(cx)
                                .id("crashReportText")
                                .size_full()
                                .p(px(6.0))
                                .overflow_y_scroll()
                                .font_family("monospace")
                                .text_size(px(12.0))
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

        let github = plain_button(
            "crashReportGitHub",
            tr(cx, "reports-open-github-issue"),
            true,
            cx,
            {
                let reports = Rc::clone(&reports);
                move |_, window, cx| {
                    let result = reports.borrow_mut().open_on_github(source, "");
                    match result {
                        Some(r) if r.opened => {
                            if !r.complete {
                                notice(
                                    ToastLevel::Warning,
                                    tr(cx, "reports-the-report-is-too-long-d0943502"),
                                    cx,
                                );
                            }
                            window.remove_window();
                        }
                        _ => notice(
                            ToastLevel::Warning,
                            tr(cx, "reports-the-browser-did-not-open"),
                            cx,
                        ),
                    }
                }
            },
        );
        let dont = plain_button(
            "crashReportDontSend",
            tr(cx, "reports-don-t-send"),
            true,
            cx,
            {
                move |_, window, cx| {
                    dismiss_unanswered(source, cx);
                    window.remove_window();
                }
            },
        );
        dialog_chrome(
            DialogChrome {
                body: vec![
                    header.into_any_element(),
                    section_head(
                        tr(cx, "reports-report-b42f8907"),
                        Some(tr(cx, "reports-nothing-is-sent-until-you")),
                        cx,
                    )
                    .into_any_element(),
                    contents.into_any_element(),
                ],
                leading: Vec::new(),
                buttons: vec![github.into_any_element(), dont.into_any_element()],
                flush: false,
            },
            &self.focus,
            cx,
            move |window, cx| {
                dismiss_unanswered(source, cx);
                window.remove_window();
            },
            |_, _| {},
        )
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
