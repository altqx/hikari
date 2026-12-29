use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use gpui::{App, Entity};
use hikari_document::{LoadPhase, LoadProgress};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{ToastHost, ToastLevel};
use hikari_workspace::{OpenJobId, OpenToastState};

pub type CancelOpenCallback = Arc<dyn Fn(OpenJobId) + Send + Sync>;

pub fn format_open_file_size(bytes: u64) -> Option<String> {
    if bytes == 0 {
        return None;
    }
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        Some(format!("{:.1} GiB", b / GIB))
    } else if b >= MIB {
        Some(format!("{:.1} MiB", b / MIB))
    } else if b >= KIB {
        Some(format!("{:.1} KiB", b / KIB))
    } else {
        Some(format!("{bytes} B"))
    }
}

pub fn format_open_toast_message(i18n: &I18n, state: &OpenToastState) -> String {
    let name = state
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| state.path.to_string_lossy().into_owned());
    let size = format_open_file_size(state.progress.total_bytes);
    let parsing = matches!(state.progress.phase, LoadPhase::Parsing);
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    match (parsing, size) {
        (true, Some(size)) => {
            args.set("arg2", size);
            i18n.format("documents-opening-file-parsing-size", &args)
        }
        (true, None) => i18n.format("documents-opening-file-parsing", &args),
        (false, Some(size)) => {
            args.set("arg2", size);
            i18n.format("documents-opening-file-reading-size", &args)
        }
        (false, None) => i18n.format("documents-opening-file-reading", &args),
    }
}

/// Converts [`LoadProgress`] into an optional `0.0..=1.0` progress bar fraction (`None` when size is unknown).
pub fn open_progress_fraction(progress: LoadProgress) -> Option<f32> {
    if progress.total_bytes == 0 && !matches!(progress.phase, LoadPhase::Done) {
        None
    } else {
        let frac = progress.fraction();
        frac.is_finite().then(|| frac.clamp(0.0, 1.0))
    }
}

#[derive(Default)]
pub struct OpenToastSync {
    active: BTreeMap<OpenJobId, u64>,
}

impl OpenToastSync {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn toast_id(&self, job: OpenJobId) -> Option<u64> {
        self.active.get(&job).copied().filter(|&id| id != 0)
    }

    pub fn sync(
        &mut self,
        states: &[OpenToastState],
        i18n: &I18n,
        toasts: &Entity<ToastHost>,
        on_cancel: &CancelOpenCallback,
        cx: &mut App,
    ) {
        let visible_jobs: BTreeSet<OpenJobId> =
            states.iter().filter(|s| s.visible).map(|s| s.job).collect();

        let gone: Vec<OpenJobId> = self
            .active
            .keys()
            .copied()
            .filter(|job| !visible_jobs.contains(job))
            .collect();
        for job in gone {
            if let Some(toast_id) = self.active.remove(&job)
                && toast_id != 0
            {
                toasts.update(cx, |host, cx| {
                    host.dismiss(toast_id, cx);
                });
            }
        }

        for state in states.iter().filter(|s| s.visible) {
            let message = format_open_toast_message(i18n, state);
            let fraction = open_progress_fraction(state.progress);
            if let Some(&toast_id) = self.active.get(&state.job) {
                if toast_id != 0 {
                    let updated = toasts.update(cx, |host, cx| {
                        host.update_progress(toast_id, message, fraction, cx)
                    });
                    if !updated {
                        self.active.insert(state.job, 0);
                    }
                }
                continue;
            }
            let job = state.job;
            let cancel_cb = Arc::clone(on_cancel);
            let toast_id = toasts.update(cx, |host, cx| {
                host.push_progress(
                    ToastLevel::Info,
                    message,
                    fraction,
                    Some(Cow::Borrowed("documents-cancel")),
                    Some(Arc::new(move |_| cancel_cb(job))),
                    cx,
                )
            });
            self.active.insert(job, toast_id);
        }
    }

    pub fn clear(&mut self, toasts: &Entity<ToastHost>, cx: &mut App) {
        let ids: Vec<u64> = self
            .active
            .values()
            .copied()
            .filter(|&id| id != 0)
            .collect();
        self.active.clear();
        if !ids.is_empty() {
            toasts.update(cx, |host, cx| {
                for id in ids {
                    host.dismiss(id, cx);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;
    use hikari_document::DocumentId;
    use hikari_shell::I18nEntity;
    use hikari_test_support::run_headless_no_gpu;
    use hikari_workspace::OpenEntryPoint;
    use std::path::PathBuf;
    use std::sync::Mutex;

    #[test]
    fn open_toast_sync_delays_until_threshold_updates_and_dismisses_on_cancel() {
        run_headless_no_gpu(|session| async move {
            let cancelled = session.update(|cx| {
                let i18n_entity = cx.new(|_| I18nEntity::bundled());
                let toasts = cx.new(|_| ToastHost::new(i18n_entity));
                let i18n = I18n::bundled();
                let cancelled = Arc::new(Mutex::new(Vec::<OpenJobId>::new()));
                let cancel_log = Arc::clone(&cancelled);
                let on_cancel: CancelOpenCallback = Arc::new(move |job| {
                    if let Ok(mut guard) = cancel_log.lock() {
                        guard.push(job);
                    }
                });

                let mut sync = OpenToastSync::new();
                let job = OpenJobId(9);
                let early = vec![OpenToastState {
                    job,
                    path: PathBuf::from("/tmp/movie.ass"),
                    entry_point: OpenEntryPoint::FileOpen,
                    tab: Some(DocumentId(3)),
                    progress: LoadProgress {
                        phase: LoadPhase::Reading,
                        bytes_processed: 512 * 1024,
                        total_bytes: 2 * 1024 * 1024,
                    },
                    visible: false,
                }];
                sync.sync(&early, &i18n, &toasts, &on_cancel, cx);
                assert!(toasts.read(cx).is_empty());

                let reading = vec![OpenToastState {
                    visible: true,
                    ..early[0].clone()
                }];
                sync.sync(&reading, &i18n, &toasts, &on_cancel, cx);
                let tid = sync.toast_id(job).expect("toast shown once visible");
                {
                    let host = toasts.read(cx);
                    let item = host.toast(tid).expect("toast present");
                    assert!(item.message.contains("movie.ass"));
                    assert!(item.message.contains("2.0 MiB"));
                    assert_eq!(item.progress, Some(0.25));
                }

                let parsing = vec![OpenToastState {
                    progress: LoadProgress {
                        phase: LoadPhase::Parsing,
                        bytes_processed: 1024 * 1024,
                        total_bytes: 2 * 1024 * 1024,
                    },
                    ..reading[0].clone()
                }];
                sync.sync(&parsing, &i18n, &toasts, &on_cancel, cx);
                assert_eq!(sync.toast_id(job), Some(tid));
                {
                    let host = toasts.read(cx);
                    let item = host.toast(tid).expect("updated in place");
                    assert!(item.message.contains("Parsing"));
                    assert_eq!(item.progress, Some(0.5));
                }

                assert!(toasts.update(cx, |host, cx| host.trigger_action(tid, cx)));
                sync.sync(&[], &i18n, &toasts, &on_cancel, cx);
                assert_eq!(sync.toast_id(job), None);
                cancelled
            });
            assert_eq!(cancelled.lock().unwrap().as_slice(), &[OpenJobId(9)]);
            Ok(())
        })
        .expect("headless gpui sync test");
    }
}
