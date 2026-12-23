use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mux::error::{not_writable, unreadable};
use crate::mux::{MuxError, MuxPlan, is_same_file};

const MOST_QUEUE_BYTES: u64 = 16 << 20;

/// Lifecycle state of one job in [`MuxQueue`] (Q925/Q938).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuxJobState {
    Pending,
    Running,
    Done,
    DoneWithWarnings,
    Failed,
    Cancelled,
}

impl MuxJobState {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::Running)
    }
}

/// One queued mux, kept across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxJob {
    pub id: u64,
    /// The name of the file the job was made from.
    pub label: String,
    pub plan: MuxPlan,
    /// Whether the user agreed to replace a file that is in the output's place.
    pub may_replace: bool,
    pub state: MuxJobState,
    #[serde(skip)]
    pub progress: Option<u8>,
    /// What the user should know about how it ended, in their language.
    #[serde(default)]
    pub notes: Vec<String>,
    /// The muxed file, or the unfinished one that a failed job keeps.
    #[serde(default)]
    pub written: Option<PathBuf>,
}

/// The Mux queue. A job that was running when it was saved is pending again when it is loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxQueue {
    pub next_id: u64,
    pub jobs: Vec<MuxJob>,
}

impl MuxQueue {
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Adds a pending job with an id from [`new_id`](Self::new_id).
    pub fn add(&mut self, id: u64, label: impl Into<String>, plan: MuxPlan, may_replace: bool) {
        self.jobs.push(MuxJob {
            id,
            label: label.into(),
            plan,
            may_replace,
            state: MuxJobState::Pending,
            progress: None,
            notes: Vec::new(),
            written: None,
        });
    }

    pub fn job(&self, id: u64) -> Option<&MuxJob> {
        self.jobs.iter().find(|job| job.id == id)
    }

    pub fn job_mut(&mut self, id: u64) -> Option<&mut MuxJob> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    pub fn active_count(&self) -> usize {
        self.jobs.iter().filter(|job| job.state.is_active()).count()
    }

    pub fn will_write(&self, output: &Path) -> bool {
        self.jobs
            .iter()
            .any(|job| job.state.is_active() && is_same_file(&job.plan.output_path, output))
    }

    /// The next job to start while `at_once` may run, passing over one whose output is being written.
    pub fn next_to_start(&self, at_once: usize) -> Option<u64> {
        let running = || {
            self.jobs
                .iter()
                .filter(|job| job.state == MuxJobState::Running)
        };
        if running().count() >= at_once {
            return None;
        }
        let is_free = |job: &&MuxJob| {
            running().all(|other| !is_same_file(&other.plan.output_path, &job.plan.output_path))
        };
        self.jobs
            .iter()
            .filter(|job| job.state == MuxJobState::Pending)
            .find(is_free)
            .map(|job| job.id)
    }

    /// Puts a failed or cancelled job back in line.
    pub fn retry(&mut self, id: u64) -> bool {
        let ended = [MuxJobState::Failed, MuxJobState::Cancelled];
        let Some(job) = self.job_mut(id).filter(|job| ended.contains(&job.state)) else {
            return false;
        };
        job.state = MuxJobState::Pending;
        job.progress = None;
        job.notes.clear();
        job.written = None;
        true
    }

    /// Takes a job that isn't running out of the queue.
    pub fn take(&mut self, id: u64) -> Option<MuxJob> {
        let is_it = |job: &MuxJob| job.id == id && job.state != MuxJobState::Running;
        let place = self.jobs.iter().position(is_it)?;
        Some(self.jobs.remove(place))
    }

    /// Removes every job that ended, and tells which.
    pub fn clear_finished(&mut self) -> Vec<u64> {
        let ended = self.jobs.iter().filter(|job| !job.state.is_active());
        let ended: Vec<u64> = ended.map(|job| job.id).collect();
        self.jobs.retain(|job| job.state.is_active());
        ended
    }

    pub fn save(&self, file: &Path) -> Result<(), MuxError> {
        let json = serde_json::to_vec_pretty(self).map_err(bad_queue_file)?;
        let staged = file.with_extension("json.new");
        fs::write(&staged, json)
            .and_then(|()| fs::rename(&staged, file))
            .map_err(not_writable(file))
    }

    /// An empty queue when there is no such file.
    pub fn load(file: &Path) -> Result<Self, MuxError> {
        let opened = match fs::File::open(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            opened => opened.map_err(unreadable(file))?,
        };
        let mut bytes = Vec::new();
        opened
            .take(MOST_QUEUE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(unreadable(file))?;
        if bytes.len() as u64 > MOST_QUEUE_BYTES {
            return Err(bad_queue_file("too large"));
        }
        let mut queue: Self = serde_json::from_slice(&bytes).map_err(bad_queue_file)?;
        for job in &mut queue.jobs {
            if job.state == MuxJobState::Running {
                job.state = MuxJobState::Pending;
            }
        }
        Ok(queue)
    }
}

fn bad_queue_file(reason: impl std::fmt::Display) -> MuxError {
    MuxError::BadQueueFile {
        reason: reason.to_string(),
    }
}

/// Copies the files of `plan` that are inside `from` to the same places inside `into`, and makes
/// the plan name the copies. A queued job outlives the folder its window made them in.
pub fn keep_files(plan: &mut MuxPlan, from: &Path, into: &Path) -> Result<(), MuxError> {
    let tracks = plan.tracks.iter_mut().flat_map(|track| {
        let named = [&mut track.timestamps_file, &mut track.tags_file];
        std::iter::once(&mut track.source_file).chain(named.into_iter().flatten())
    });
    let named = [
        &mut plan.chapters_file,
        &mut plan.global_tags_file,
        &mut plan.segment_info_file,
    ];
    let in_sources = plan.source_attachments.iter_mut();
    let attached = plan.attachments.iter_mut();
    let files = tracks
        .chain(named.into_iter().flatten())
        .chain(in_sources.map(|attachment| &mut attachment.source_file))
        .chain(attached.map(|attachment| &mut attachment.path));
    for file in files {
        let Ok(place) = file.strip_prefix(from) else {
            continue;
        };
        let copy = into.join(place);
        if let Some(folder) = copy.parent() {
            fs::create_dir_all(folder).map_err(not_writable(folder))?;
        }
        fs::copy(&*file, &copy).map_err(not_writable(&copy))?;
        *file = copy;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::{MuxAttachmentPlan, MuxTrackPlan, TrackType};

    fn plan(output: &str) -> MuxPlan {
        MuxPlan {
            output_path: output.into(),
            ..MuxPlan::default()
        }
    }

    #[test]
    fn one_output_is_never_written_by_two_jobs_at_once() {
        let mut queue = MuxQueue::default();
        for output in ["a.mkv", "a.mkv", "b.mkv"] {
            let id = queue.new_id();
            queue.add(id, output, plan(output), true);
        }
        let start = |queue: &mut MuxQueue, at_once| {
            let id = queue.next_to_start(at_once)?;
            queue.job_mut(id)?.state = MuxJobState::Running;
            Some(id)
        };
        assert_eq!(start(&mut queue, 1), Some(1));
        assert_eq!(start(&mut queue, 1), None);
        assert_eq!(start(&mut queue, 3), Some(3));
        assert_eq!(start(&mut queue, 3), None);
        assert!(queue.take(1).is_none());

        queue.job_mut(1).unwrap().state = MuxJobState::Failed;
        assert_eq!(start(&mut queue, 3), Some(2));
        assert!(queue.retry(1) && !queue.retry(2));
        assert_eq!(queue.next_to_start(3), None);
        queue.job_mut(2).unwrap().state = MuxJobState::Done;
        assert_eq!(queue.clear_finished(), [2]);
        assert_eq!(queue.take(1).unwrap().label, "a.mkv");
        assert_eq!(queue.active_count(), 1);
    }

    #[test]
    fn a_queued_job_outlives_its_window_and_a_restart() {
        let folder = std::env::temp_dir().join(format!("hikari-mux-queue-{}", std::process::id()));
        let (window, kept) = (folder.join("window"), folder.join("kept"));
        fs::create_dir_all(window.join("fonts-0")).unwrap();
        fs::write(window.join("subtitles.ass"), "ass").unwrap();
        fs::write(window.join("fonts-0/a1"), "font").unwrap();
        let mut plan = plan("out.mkv");
        plan.tracks = vec![
            MuxTrackPlan::new("video.mkv", 0, TrackType::Video, "HEVC"),
            MuxTrackPlan::new(window.join("subtitles.ass"), 0, TrackType::Subtitles, "ASS"),
        ];
        plan.attachments = vec![MuxAttachmentPlan {
            path: window.join("fonts-0/a1"),
            name: "a.ttf".into(),
            mime_type: "font/ttf".into(),
            description: None,
            keep: true,
            is_font: true,
        }];
        keep_files(&mut plan, &window, &kept).unwrap();
        fs::remove_dir_all(&window).unwrap();

        let file = folder.join("queue.json");
        assert_eq!(MuxQueue::load(&file).unwrap(), MuxQueue::default());
        let mut queue = MuxQueue::default();
        let id = queue.new_id();
        queue.add(id, "ep04.hss", plan, false);
        queue.job_mut(id).unwrap().state = MuxJobState::Running;
        queue.save(&file).unwrap();

        let again = MuxQueue::load(&file).unwrap();
        let job = again.job(id).unwrap();
        assert_eq!(job.state, MuxJobState::Pending);
        assert_eq!(again.next_id, id);
        assert_eq!(job.plan.tracks[0].source_file, Path::new("video.mkv"));
        assert_eq!(fs::read(&job.plan.tracks[1].source_file).unwrap(), b"ass");
        assert_eq!(fs::read(&job.plan.attachments[0].path).unwrap(), b"font");

        fs::write(&file, "{").unwrap();
        assert!(matches!(
            MuxQueue::load(&file),
            Err(MuxError::BadQueueFile { .. })
        ));
        fs::remove_dir_all(folder).unwrap();
    }
}
