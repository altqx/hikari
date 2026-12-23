use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{Context, Task};
use hikari_audio_core::detect_vocal_onsets;
use hikari_shell::{active_shell_window, set_status_text, show_status_message, status_bar_in};

use super::AudioPanelView;

struct Search {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// The vocal onsets of the open audio, searched off the UI thread.
#[derive(Default)]
pub(super) struct VocalOnsets {
    found: Option<Vec<i32>>,
    search: Option<Search>,
}

impl VocalOnsets {
    pub(super) fn found(&self) -> &[i32] {
        self.found.as_deref().unwrap_or_default()
    }

    fn searching(&self) -> bool {
        self.search.is_some()
    }
}

impl AudioPanelView {
    pub(super) fn find_onsets(&mut self, cx: &mut Context<Self>) {
        let was_searching = self.onsets.searching();
        self.start_or_stop_onset_search(cx);
        if was_searching != self.onsets.searching() {
            self.show_onset_status(cx);
        }
    }

    pub(super) fn find_onsets_in_new_audio(&mut self, cx: &mut Context<Self>) {
        let was_searching = self.onsets.searching();
        self.onsets = VocalOnsets::default();
        self.start_or_stop_onset_search(cx);
        if was_searching || self.onsets.searching() {
            self.show_onset_status(cx);
        }
    }

    fn show_onset_status(&self, cx: &mut Context<Self>) {
        let finding = self.tr("audio-finding-vocal-onsets", cx);
        if self.onsets.searching() {
            set_status_text(finding, cx);
            return;
        }
        let still_shown = status_bar_in(active_shell_window(cx), cx)
            .is_some_and(|bar| *bar.read(cx).status_text() == finding);
        if !still_shown {
            return;
        }
        if self.onsets.found.is_some() {
            let found = self.tr("audio-vocal-onsets-found", cx);
            show_status_message(found, Duration::from_secs(5), cx);
        } else {
            set_status_text("", cx);
        }
    }

    fn start_or_stop_onset_search(&mut self, cx: &mut Context<Self>) {
        if !self.audio_settings.onset_snap || !self.karaoke_mode {
            self.onsets.search = None;
            return;
        }
        if self.onsets.found.is_some() || self.onsets.search.is_some() {
            return;
        }
        let audio = self
            .shared
            .audio
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let Some(audio) = audio.filter(|audio| audio.finished()) else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        let search = cx
            .background_executor()
            .spawn(async move { detect_vocal_onsets(audio.as_ref(), Some(&stop)) });
        let task = cx.spawn(async move |panel, cx| {
            let found = search.await;
            let _ = panel.update(cx, |panel, cx| {
                panel.onsets.found = found;
                panel.onsets.search = None;
                panel.show_onset_status(cx);
                cx.notify();
            });
        });
        self.onsets.search = Some(Search {
            cancelled,
            _task: task,
        });
    }
}
