use hikari_i18n::{FluentArgs, I18n};
use hikari_matroska::mux::MuxPlan;
use hikari_matroska::mux::runner::{MuxJob, MuxJobState, MuxQueue};

/// Pure controller driving the Mux queue sidebar (panel 22).
#[derive(Debug, Clone, Default)]
pub struct MuxQueueController {
    pub queue: MuxQueue,
    pub max_concurrent_jobs: u8,
    pub last_batch_summary: Option<String>,
    pub selected_job_id: Option<u64>,
    pub showing_log_job_id: Option<u64>,
}

impl MuxQueueController {
    pub fn new() -> Self {
        Self {
            queue: MuxQueue::default(),
            max_concurrent_jobs: 1,
            last_batch_summary: None,
            selected_job_id: None,
            showing_log_job_id: None,
        }
    }

    pub fn set_max_concurrent_jobs(&mut self, jobs: u8) {
        self.max_concurrent_jobs = jobs.clamp(1, 4);
    }

    pub fn badge_count(&self) -> usize {
        self.queue.active_count()
    }

    pub fn enqueue(&mut self, label: impl Into<String>, plan: MuxPlan) -> u64 {
        self.queue.enqueue(label, plan)
    }

    pub fn record_batch_run(&mut self, command: &str, queued: usize, skipped: usize) {
        self.record_batch_run_with(command, queued, skipped, &I18n::bundled());
    }

    pub fn record_batch_run_with(
        &mut self,
        command: &str,
        queued: usize,
        skipped: usize,
        i18n: &I18n,
    ) {
        let mut args = FluentArgs::new();
        args.set("arg1", command);
        args.set("arg2", queued as i64);
        args.set("arg3", skipped as i64);
        self.last_batch_summary = Some(i18n.format("matroska-mux-batch-summary", &args));
    }

    pub fn cancel_job(&mut self, id: u64) -> bool {
        if let Some(job) = self.queue.jobs.iter_mut().find(|j| j.id == id)
            && matches!(job.state, MuxJobState::Pending | MuxJobState::Running)
        {
            job.state = MuxJobState::Cancelled;
            return true;
        }
        false
    }

    pub fn retry_job(&mut self, id: u64) -> bool {
        if let Some(job) = self.queue.jobs.iter_mut().find(|j| j.id == id)
            && matches!(job.state, MuxJobState::Failed | MuxJobState::Cancelled)
        {
            job.state = MuxJobState::Pending;
            job.progress = 0;
            job.warnings.clear();
            return true;
        }
        false
    }

    pub fn take_for_edit(&mut self, id: u64) -> Option<MuxJob> {
        if self.selected_job_id == Some(id) {
            self.selected_job_id = None;
        }
        if self.showing_log_job_id == Some(id) {
            self.showing_log_job_id = None;
        }
        self.queue.take_for_edit(id)
    }

    pub fn clear_finished(&mut self) {
        self.queue.clear_finished();
    }
}
