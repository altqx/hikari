//! Gives crash reports and issues the Log's last lines, without the user's file names and subtitles.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gpui::{App, Global};
use hikari_crash_report::{LogSeverity as ReportSeverity, Window};
use hikari_panel_workspace::{LogEntry, LogSeverity, watch_app_log};
use hikari_shell::{WorkspaceChanged, WorkspaceEntity, WorkspaceHandle};

use super::crash_window::Reports;
use crate::tab_media::tab_media;
use crate::windows;

const TAIL_DELAY: Duration = Duration::from_millis(500);

/// What a report must not show: file names, and the text of the open Lines.
#[derive(Default)]
struct OpenWork {
    names: Vec<String>,
    texts: Vec<String>,
    texts_key: Vec<u64>,
}

/// The open work now and before its last change. An entry can come right after its Line or document has gone.
#[derive(Default)]
struct LatestWork {
    now: OpenWork,
    before: OpenWork,
}

#[derive(Clone, Default)]
struct HiddenWork(Arc<Mutex<LatestWork>>);

impl HiddenWork {
    fn lock(&self) -> MutexGuard<'_, LatestWork> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hide_in(&self, reports: &mut Reports) {
        fn both<T: Clone>(work: &HiddenWork, part: fn(&OpenWork) -> &Vec<T>) -> Vec<T> {
            let work = work.lock();
            [part(&work.now).as_slice(), part(&work.before)].concat()
        }
        let (names, texts, key) = (self.clone(), self.clone(), self.clone());
        reports.set_known(
            Box::new(move || both(&names, |work| &work.names)),
            Box::new(move || both(&texts, |work| &work.texts)),
            Some(Box::new(move || both(&key, |work| &work.texts_key))),
        );
    }

    fn update(&self, cx: &App) {
        let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
            return;
        };
        let workspace = workspace.0.read(cx);
        let (names, texts_key) = (names(workspace, cx), texts_key(workspace, cx));
        let mut work = self.lock();
        if work.now.names == names && work.now.texts_key == texts_key {
            return;
        }
        let texts = if work.now.texts_key == texts_key {
            work.now.texts.clone()
        } else {
            texts(workspace, cx)
        };
        let now = OpenWork {
            names,
            texts,
            texts_key,
        };
        work.before = std::mem::replace(&mut work.now, now);
    }
}

fn names(workspace: &WorkspaceEntity, cx: &App) -> Vec<String> {
    let mut names = Vec::new();
    for &id in workspace.open_documents() {
        names.extend(workspace.title(id).map(str::to_owned));
        if let Some(media) = tab_media(id, cx) {
            let audio = [&media.audio, &media.opened_audio];
            let others = [&media.video, &media.keyframes, &media.timecodes];
            names.extend(audio.into_iter().chain(others).cloned());
        }
    }
    names.retain(|name| !name.is_empty());
    names
}

fn texts_key(workspace: &WorkspaceEntity, cx: &App) -> Vec<u64> {
    let mut key = Vec::new();
    for &id in workspace.open_documents() {
        if let Some(session) = workspace.session(id, cx) {
            key.extend([id.0, workspace.generation(id), session.revision()]);
        }
    }
    key
}

/// Each Line's text and translation, as they are and without their tags.
fn texts(workspace: &WorkspaceEntity, cx: &App) -> Vec<String> {
    let mut texts = Vec::new();
    let sessions = workspace.open_documents().iter();
    let sessions = sessions.filter_map(|&id| workspace.session(id, cx));
    for line in sessions.flat_map(|session| session.document().lines()) {
        for body in [&line.text, &line.translation] {
            let text = String::from_utf8_lossy(body).into_owned();
            let plain = without_tags(&text);
            if plain != text {
                texts.push(plain);
            }
            texts.push(text);
        }
    }
    texts
}

fn without_tags(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        plain.push_str(&rest[..open]);
        rest = &rest[open + close + 1..];
    }
    plain.push_str(rest);
    plain
}

struct ReportLog {
    reports: Rc<RefCell<Reports>>,
    hidden: HiddenWork,
    writes_soon: bool,
}

impl Global for ReportLog {}

pub(super) fn install(reports: &Rc<RefCell<Reports>>, cx: &mut App) {
    let hidden = HiddenWork::default();
    hidden.hide_in(&mut reports.borrow_mut());
    cx.set_global(ReportLog {
        reports: Rc::clone(reports),
        hidden,
        writes_soon: false,
    });
    watch_app_log(cx, |entry, cx| {
        let entry = entry.clone();
        cx.defer(move |cx| entry_added(&entry, cx));
    });
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.clone()) else {
        return;
    };
    cx.subscribe(&workspace, |_, _: &WorkspaceChanged, cx| note_windows(cx))
        .detach();
}

fn entry_added(entry: &LogEntry, cx: &mut App) {
    let severity = match entry.severity {
        LogSeverity::Info => ReportSeverity::Info,
        LogSeverity::Warning => ReportSeverity::Warning,
        LogSeverity::Error => ReportSeverity::Error,
    };
    let log = cx.global::<ReportLog>();
    log.hidden.update(cx);
    log.reports.borrow_mut().entry_added(
        &entry.time,
        severity,
        &entry.title,
        &entry.text,
        &entry.details,
    );
    note_windows(cx);
    write_tail_soon(cx);
}

fn write_tail_soon(cx: &mut App) {
    if std::mem::replace(&mut cx.global_mut::<ReportLog>().writes_soon, true) {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(TAIL_DELAY).await;
        let write = cx.update(|cx| {
            let log = cx.global_mut::<ReportLog>();
            log.writes_soon = false;
            log.reports.borrow().tail_write()
        });
        if let Some(write) = write {
            cx.background_executor().spawn(async move { write() }).await;
        }
    })
    .detach();
}

fn note_windows(cx: &App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
        return;
    };
    let workspace = workspace.0.read(cx);
    let windows = windows::shells(cx)
        .into_iter()
        .map(|shell| Window {
            tabs: i32::try_from(workspace.documents_in(shell).count()).unwrap_or(i32::MAX),
            active: workspace.active_window() == shell,
        })
        .collect();
    let reports = &cx.global::<ReportLog>().reports;
    reports.borrow_mut().set_windows(windows);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui::{AppContext as _, Entity, TestAppContext};
    use hikari_crash_report::{CrashReports, CrashReportsConfig};
    use hikari_document::{DocumentId, LoadCompletion, start_background_load};
    use hikari_settings::Settings;
    use hikari_shell::{install_shell_globals, log_line};
    use hikari_task_pool::TaskPool;

    use super::super::telemetry::{self, EntitySettings};
    use super::*;
    use crate::tab_media::update_tab_media;

    const SUBTITLES: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Kenta waits{\\i0} at the station\n";

    fn open(
        folder: &Path,
        name: &str,
        workspace: &Entity<WorkspaceEntity>,
        cx: &mut App,
    ) -> DocumentId {
        let file = folder.join(name);
        std::fs::write(&file, SUBTITLES).expect("subtitles");
        let pool = TaskPool::new(1);
        let (_, loaded) = start_background_load(&pool, file, None, None);
        let Ok(LoadCompletion::Loaded(staged)) = loaded.recv() else {
            panic!("{name} loads");
        };
        let opened = workspace.update(cx, |ws, cx| ws.activate_staged(staged, cx));
        opened.expect("opens")
    }

    #[gpui::test]
    fn open_lines_and_file_names_in_the_log_reach_no_report(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-report-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("folder");
        let tail_file = folder.join("reports").join("log-tail.txt");
        let (reports, workspace) = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let settings = Rc::new(RefCell::new(Settings::new(EntitySettings::default())));
            let config = CrashReportsConfig {
                log_tail: Some(tail_file.clone()),
                ..CrashReportsConfig::default()
            };
            let reports = CrashReports::new(settings, &telemetry::report_sink(cx), config);
            let reports = Rc::new(RefCell::new(reports));
            install(&reports, cx);
            (reports, workspace)
        });

        let log = |text: &str, cx: &mut TestAppContext| {
            cx.update(|cx| log_line(cx, LogSeverity::Info, "Macro", text));
        };
        let id = cx.update(|cx| {
            let id = open(&folder, "Secret show 04.ass", &workspace, cx);
            update_tab_media(id, cx, |media| media.set_video("dummy: secret raw".into()));
            id
        });
        log("in {\\i1}Kenta waits{\\i0} at the station", cx);
        log("said Kenta waits at the station in Secret show 04.ass", cx);
        log("Secret show 04.ass uses dummy: secret raw", cx);
        cx.update(|cx| {
            workspace.update(cx, |ws, cx| ws.close(id, cx));
            log_line(
                cx,
                LogSeverity::Info,
                "",
                "closed: Kenta waits at the station",
            );
        });
        cx.executor().advance_clock(TAIL_DELAY);
        cx.run_until_parked();

        reports.borrow_mut().begin_issue();
        let written = std::fs::read_to_string(&tail_file).expect("tail");
        for shown in [reports.borrow().issue_log_text(), &written] {
            assert_eq!(shown.lines().count(), 4, "{shown}");
            for hidden in ["Kenta", "station", "ecret"] {
                assert!(!shown.contains(hidden), "{hidden}: {shown}");
            }
            assert!(shown.contains("Macro: said"), "{shown}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
