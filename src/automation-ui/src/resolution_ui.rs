use hikari_automation::{
    Resolution, ScriptResolutionPort, ScriptResolutionRequest, lacks_script_resolution,
    players_script_resolution, script_file_name,
};
use hikari_settings::{MemoryStorage, Settings, SettingsStorage, ids};

pub type ResolutionReply = Box<dyn FnOnce(Option<Resolution>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionCommitOutcome {
    Committed(Resolution),
    Skipped,
}

/// Controller for the missing `PlayResX`/`PlayResY` prompt during Automation macro runs.
pub struct ScriptResolutionPromptController<S: SettingsStorage = MemoryStorage> {
    settings: Settings<S>,
    has_window: bool,
    video_size: Option<Resolution>,
    open: bool,
    script: String,
    width: i32,
    height: i32,
    reply: Option<ResolutionReply>,
    asked_count: usize,
    run_cached: Option<Resolution>,
    pending_commit: Option<Resolution>,
}

impl Default for ScriptResolutionPromptController<MemoryStorage> {
    fn default() -> Self {
        Self::new(Settings::new(MemoryStorage::default()))
    }
}

impl<S: SettingsStorage> ScriptResolutionPromptController<S> {
    pub fn new(settings: Settings<S>) -> Self {
        Self {
            settings,
            has_window: true,
            video_size: None,
            open: false,
            script: String::new(),
            width: 384,
            height: 288,
            reply: None,
            asked_count: 0,
            run_cached: None,
            pending_commit: None,
        }
    }

    pub fn settings(&self) -> &Settings<S> {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings<S> {
        &mut self.settings
    }

    pub fn set_has_window(&mut self, has_window: bool) {
        self.has_window = has_window;
    }

    pub fn set_video_size(&mut self, size: Option<Resolution>) {
        self.video_size = size.filter(|r| r.width > 0 && r.height > 0);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn script(&self) -> &str {
        &self.script
    }

    pub fn has_video(&self) -> bool {
        self.video_size.is_some()
    }

    pub fn video_width(&self) -> i32 {
        self.video_size.map_or(0, |r| r.width)
    }

    pub fn video_height(&self) -> i32 {
        self.video_size.map_or(0, |r| r.height)
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn asked_count(&self) -> usize {
        self.asked_count
    }

    pub fn pending_commit(&self) -> Option<Resolution> {
        self.pending_commit
    }

    pub fn begin_run(&mut self) {
        self.run_cached = None;
        self.pending_commit = None;
    }

    pub fn end_run(
        &mut self,
        succeeded: bool,
        document_changed_underneath: bool,
    ) -> ResolutionCommitOutcome {
        self.withdraw();
        self.run_cached = None;
        let pending = self.pending_commit.take();
        if succeeded
            && !document_changed_underneath
            && let Some(res) = pending
        {
            return ResolutionCommitOutcome::Committed(res);
        }
        ResolutionCommitOutcome::Skipped
    }

    pub fn accept(&mut self, width: i32, height: i32, always_from_video: bool) {
        if !self.open {
            return;
        }
        self.open = false;
        let chosen = Resolution {
            width: width.max(1),
            height: height.max(1),
        };
        if always_from_video && self.has_video() {
            let _ = self
                .settings
                .set(ids::AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO, true);
        }
        self.run_cached = Some(chosen);
        self.pending_commit = Some(chosen);
        if let Some(reply) = self.reply.take() {
            reply(Some(chosen));
        }
    }

    pub fn reject(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.pending_commit = None;
        if let Some(reply) = self.reply.take() {
            reply(None);
        }
    }
}

impl<S: SettingsStorage> ScriptResolutionPort for ScriptResolutionPromptController<S> {
    fn resolve(
        &mut self,
        request: ScriptResolutionRequest,
        reply: Box<dyn FnOnce(Option<Resolution>)>,
    ) {
        if !lacks_script_resolution(request.written) {
            reply(Some(request.written));
            return;
        }
        if let Some(cached) = self.run_cached {
            reply(Some(cached));
            return;
        }
        if let Some(video) = self.video_size
            && self
                .settings
                .boolean(ids::AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO)
        {
            self.run_cached = Some(video);
            self.pending_commit = Some(video);
            reply(Some(video));
            return;
        }
        let suggested = players_script_resolution(request.written);
        if !self.has_window {
            self.run_cached = Some(suggested);
            self.pending_commit = Some(suggested);
            reply(Some(suggested));
            return;
        }
        self.script = script_file_name(&request.script).to_owned();
        self.width = suggested.width;
        self.height = suggested.height;
        self.reply = Some(reply);
        self.open = true;
        self.asked_count += 1;
    }

    fn withdraw(&mut self) {
        self.open = false;
        self.reply = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn resolution_prompt_commits_only_when_run_succeeds_and_document_unchanged() {
        let mut prompt = ScriptResolutionPromptController::default();
        prompt.begin_run();
        let chosen = Arc::new(Mutex::new(None));
        let cb = Arc::clone(&chosen);
        prompt.resolve(
            ScriptResolutionRequest {
                script: "/work/a.lua".into(),
                written: Resolution::default(),
            },
            Box::new(move |res| *cb.lock().unwrap() = res),
        );
        assert!(prompt.is_open());
        prompt.accept(1280, 720, false);
        assert_eq!(
            *chosen.lock().unwrap(),
            Some(Resolution {
                width: 1280,
                height: 720
            })
        );
        assert_eq!(prompt.end_run(true, true), ResolutionCommitOutcome::Skipped);

        prompt.begin_run();
        prompt.resolve(
            ScriptResolutionRequest {
                script: "/work/a.lua".into(),
                written: Resolution::default(),
            },
            Box::new(|_| {}),
        );
        prompt.accept(1920, 1080, false);
        assert_eq!(
            prompt.end_run(true, false),
            ResolutionCommitOutcome::Committed(Resolution {
                width: 1920,
                height: 1080
            })
        );
    }
}
