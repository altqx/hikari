use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Context, Task};
use hikari_audio_core::detect_vocal_onsets;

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
}

impl AudioPanelView {
    /// Starts or stops the search to match the audio, the mode and the setting.
    pub(super) fn find_onsets(&mut self, cx: &mut Context<Self>) {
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
        let Some(audio) = audio else {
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
                cx.notify();
            });
        });
        self.onsets.search = Some(Search {
            cancelled,
            _task: task,
        });
    }
}
