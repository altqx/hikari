use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mux::error::{not_writable, unreadable};
use crate::mux::presets::stays_inside;
use crate::mux::{MayReplace, MuxError, MuxPlan, OutputPlaces, output_place};

const MOST_QUEUE_BYTES: u64 = 16 << 20;
/// The log of a job has every note.
const MOST_NOTES: usize = 20;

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
    pub label: String,
    pub plan: MuxPlan,
    #[serde(default)]
    pub replaces: MayReplace,
    /// The jobs whose outputs, once made, this one may replace.
    #[serde(default)]
    pub replaces_outputs_of: Vec<u64>,
    #[serde(default)]
    pub places: OutputPlaces,
    #[serde(default)]
    pub confined: Option<Confined>,
    pub state: MuxJobState,
    /// Whether the user has it open to edit. It doesn't start until they are done.
    #[serde(skip)]
    pub held: bool,
    #[serde(skip)]
    pub progress: Option<u8>,
    /// What the user should know about how it ended, in their language.
    #[serde(default)]
    pub notes: Vec<String>,
    /// The muxed file, or the unfinished one that a failed job keeps.
    #[serde(default)]
    pub written: Option<PathBuf>,
}

/// The files that an untrusted folder named inside itself. They have to stay there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confined {
    folder: PathBuf,
    files: Vec<PathBuf>,
}

impl Confined {
    /// A file outside `folder` is there because the user chose it.
    pub fn new(plan: &MuxPlan, folder: PathBuf) -> Self {
        let files = plan
            .named_files()
            .filter(|file| stays_inside(file, &folder));
        let files = files.map(Path::to_path_buf).collect();
        Self { folder, files }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn check(&self) -> Result<(), MuxError> {
        let mut files = self.files.iter();
        match files.find(|file| !stays_inside(file, &self.folder)) {
            Some(file) => Err(MuxError::LeadsOutside { file: file.clone() }),
            None => Ok(()),
        }
    }
}

/// A file that a job in the queue writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedOutput {
    pub job: u64,
    pub file: PathBuf,
    /// Whether it is the first of the parts that both write.
    pub has_other_parts: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NewMuxJob {
    pub label: String,
    pub plan: MuxPlan,
    pub replaces: MayReplace,
    pub replaces_outputs_of: Vec<u64>,
    pub confined: Option<Confined>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxQueue {
    pub next_id: u64,
    pub jobs: Vec<MuxJob>,
}

impl MuxJob {
    fn pending(id: u64, job: NewMuxJob) -> Self {
        Self {
            id,
            label: job.label,
            places: OutputPlaces::of(&job.plan),
            plan: job.plan,
            replaces: job.replaces,
            replaces_outputs_of: job.replaces_outputs_of,
            confined: job.confined,
            state: MuxJobState::Pending,
            held: false,
            progress: None,
            notes: Vec::new(),
            written: None,
        }
    }

    pub fn is_finished(&self) -> bool {
        !self.held && !self.state.is_active()
    }

    pub fn end(&mut self, state: MuxJobState, notes: &[String], written: Option<PathBuf>) {
        self.state = state;
        self.progress = None;
        self.notes = notes.iter().take(MOST_NOTES).cloned().collect();
        self.written = written;
    }
}

/// What was read of a queue file. A job of another version can be unreadable without the others.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LoadedQueue {
    pub queue: MuxQueue,
    pub unreadable_jobs: usize,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct QueueFile {
    next_id: u64,
    jobs: Vec<serde_json::Value>,
}

impl MuxQueue {
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Adds a pending job with an id from [`new_id`](Self::new_id).
    pub fn add(&mut self, id: u64, job: NewMuxJob) {
        self.jobs.push(MuxJob::pending(id, job));
    }

    /// Puts an edited job in the place of job `old`, or after the jobs whose outputs it replaces.
    pub fn replace(&mut self, old: u64, id: u64, job: NewMuxJob) {
        let place = self.jobs.iter().position(|job| job.id == old);
        let waits_for_others = !job.replaces_outputs_of.is_empty();
        let job = MuxJob::pending(id, job);
        match place {
            Some(place) if !waits_for_others => self.jobs[place] = job,
            _ => {
                self.jobs.retain(|job| job.id != old);
                self.jobs.push(job);
            }
        }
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

    /// What the jobs that haven't ended write in the places of `plan`.
    pub fn will_write(&self, plan: &MuxPlan) -> Vec<QueuedOutput> {
        let places = OutputPlaces::of(plan);
        let jobs = self.jobs.iter().filter(|job| job.state.is_active());
        let jobs = jobs.filter(|job| job.places.meet(&places));
        let outputs = jobs.map(|job| {
            let both_split = job.plan.has_numbered_parts() && plan.has_numbered_parts();
            QueuedOutput {
                job: job.id,
                file: match job.plan.has_numbered_parts() {
                    true => plan.first_output(),
                    false => job.plan.output_path.clone(),
                },
                has_other_parts: both_split,
            }
        });
        outputs.collect()
    }

    /// Lets the jobs whose user agreed to replace what job `id` makes replace `files`.
    pub fn made(&mut self, id: u64, files: &[PathBuf]) {
        let jobs = self.jobs.iter_mut().filter(|job| job.state.is_active());
        for job in jobs.filter(|job| job.replaces_outputs_of.contains(&id)) {
            job.replaces.agree(files.iter().cloned());
        }
    }

    /// Whether a job that hasn't ended reads or writes `file`.
    pub fn uses(&self, file: &Path) -> bool {
        let place = output_place(file);
        let mut jobs = self.jobs.iter().filter(|job| job.state.is_active());
        jobs.any(|job| {
            job.places.include(&place)
                || job
                    .plan
                    .named_files()
                    .any(|file| output_place(file) == place)
        })
    }

    /// The next job to start while `at_once` may run, passing over a held one, and one whose output
    /// is being written or comes after a held one's.
    pub fn next_to_start(&self, at_once: usize) -> Option<u64> {
        let running = || {
            self.jobs
                .iter()
                .filter(|job| job.state == MuxJobState::Running)
        };
        if running().count() >= at_once {
            return None;
        }
        let waiting = || {
            let jobs = self.jobs.iter().enumerate();
            jobs.filter(|(_, job)| job.state == MuxJobState::Pending)
        };
        let is_free = |(place, job): &(usize, &MuxJob)| {
            let held = waiting().filter(|(held, other)| other.held && held < place);
            let mut before = running().chain(held.map(|(_, other)| other));
            !job.held && before.all(|other| !other.places.meet(&job.places))
        };
        waiting().find(is_free).map(|(_, job)| job.id)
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

    /// Keeps a job that isn't running from starting, and gives it to edit.
    pub fn hold(&mut self, id: u64) -> Option<&MuxJob> {
        let job = self.job_mut(id)?;
        if job.state == MuxJobState::Running {
            return None;
        }
        job.held = true;
        Some(job)
    }

    pub fn release(&mut self, id: u64) {
        if let Some(job) = self.job_mut(id) {
            job.held = false;
        }
    }

    /// Takes a job that isn't running out of the queue.
    pub fn take(&mut self, id: u64) -> Option<MuxJob> {
        let is_it = |job: &MuxJob| job.id == id && job.state != MuxJobState::Running;
        let place = self.jobs.iter().position(is_it)?;
        Some(self.jobs.remove(place))
    }

    /// Removes every job that ended and isn't held, and tells which.
    pub fn clear_finished(&mut self) -> Vec<u64> {
        let ended = self.jobs.iter().filter(|job| job.is_finished());
        let ended: Vec<u64> = ended.map(|job| job.id).collect();
        self.jobs.retain(|job| !job.is_finished());
        ended
    }

    pub fn save(&self, file: &Path) -> Result<(), MuxError> {
        let json = serde_json::to_vec_pretty(self).map_err(bad_queue_file)?;
        let staged = file.with_extension("json.new");
        fs::write(&staged, json)
            .and_then(|()| fs::rename(&staged, file))
            .map_err(not_writable(file))
    }

    /// Makes the jobs pending that ran when the app that ran them ended.
    pub fn go_on(&mut self) {
        for job in &mut self.jobs {
            if job.state == MuxJobState::Running {
                job.state = MuxJobState::Pending;
            }
        }
    }

    /// An empty queue when there is no such file.
    pub fn load(file: &Path) -> Result<LoadedQueue, MuxError> {
        let opened = match fs::File::open(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(LoadedQueue::default()),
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
        let kept: QueueFile = serde_json::from_slice(&bytes).map_err(bad_queue_file)?;
        let count = kept.jobs.len();
        let jobs = kept.jobs.into_iter();
        let mut jobs: Vec<MuxJob> = jobs
            .filter_map(|job| serde_json::from_value(job).ok())
            .collect();
        for job in &mut jobs {
            if job.places.is_unknown() {
                job.places = OutputPlaces::of(&job.plan);
            }
        }
        let used = jobs.iter().map(|job| job.id).max().unwrap_or_default();
        Ok(LoadedQueue {
            unreadable_jobs: count - jobs.len(),
            queue: Self {
                next_id: kept.next_id.max(used),
                jobs,
            },
        })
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
        .chain(&mut plan.appended)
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
        for output in ["a.mkv", "away/../a.mkv", "b.mkv"] {
            let id = queue.new_id();
            let job = NewMuxJob {
                label: output.to_owned(),
                plan: plan(output),
                ..NewMuxJob::default()
            };
            queue.add(id, job);
        }
        let start = |queue: &mut MuxQueue, at_once| {
            let id = queue.next_to_start(at_once)?;
            queue.job_mut(id)?.state = MuxJobState::Running;
            Some(id)
        };
        let writes = |queue: &MuxQueue, plan: &MuxPlan| {
            let outputs = queue.will_write(plan).into_iter();
            let outputs = outputs.map(|output| (output.job, output.file, output.has_other_parts));
            outputs.collect::<Vec<_>>()
        };
        assert_eq!(writes(&queue, &plan("./new/../a.mkv")).len(), 2);
        assert!(queue.will_write(&plan("ep-002.mkv")).is_empty());
        let split = MuxPlan {
            split: Some("size:1G".to_owned()),
            ..plan("ep.mkv")
        };
        let job = NewMuxJob {
            plan: split.clone(),
            ..NewMuxJob::default()
        };
        let mut with_parts = MuxQueue::default();
        with_parts.add(1, job);
        let single = plan("ep-002.mkv");
        let expected = [(1, "ep-002.mkv".into(), false)];
        assert_eq!(writes(&with_parts, &single), expected);
        assert_eq!(
            writes(&with_parts, &split),
            [(1, "ep-001.mkv".into(), true)]
        );
        for other in ["ep.mkv", "ep-1080.mkv", "ep-0002.mkv"] {
            assert!(with_parts.will_write(&plan(other)).is_empty(), "{other}");
        }
        let mut with_episode = MuxQueue::default();
        let episode = NewMuxJob {
            plan: single,
            ..NewMuxJob::default()
        };
        with_episode.add(1, episode);
        assert_eq!(
            writes(&with_episode, &split),
            [(1, "ep-002.mkv".into(), false)]
        );
        let after_it = NewMuxJob {
            plan: split,
            replaces_outputs_of: vec![1],
            ..NewMuxJob::default()
        };
        with_episode.add(2, after_it);
        with_episode.made(1, &["ep-002.mkv".into()]);
        with_episode.made(3, &["ep-003.mkv".into()]);
        let agreed = with_episode.job(2).unwrap().replaces.files.iter();
        let agreed: Vec<_> = agreed.map(|agreed| agreed.file.as_path()).collect();
        assert_eq!(agreed, [Path::new("ep-002.mkv")]);
        assert!(with_parts.uses(Path::new("ep-002.mkv")) && !with_parts.uses(Path::new("a.mkv")));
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
    fn a_job_being_edited_waits_in_its_place_until_it_is_replaced_or_let_go() {
        let job = |output: &str, after: &[u64]| NewMuxJob {
            plan: plan(output),
            replaces_outputs_of: after.to_vec(),
            ..NewMuxJob::default()
        };
        let ids = |queue: &MuxQueue| queue.jobs.iter().map(|job| job.id).collect::<Vec<_>>();
        let mut queue = MuxQueue::default();
        queue.add(1, job("a.mkv", &[]));
        queue.add(2, job("a.mkv", &[1]));
        queue.add(3, job("b.mkv", &[]));
        let before = queue.clone();

        assert_eq!(queue.hold(1).unwrap().plan, plan("a.mkv"));
        assert_eq!(queue.next_to_start(1), Some(3));
        queue.release(1);
        assert_eq!(queue, before);
        assert_eq!(queue.next_to_start(1), Some(1));

        queue.hold(1);
        queue.replace(1, 4, job("c.mkv", &[]));
        assert_eq!(ids(&queue), [4, 2, 3]);
        assert_eq!(queue.next_to_start(1), Some(4));
        queue.replace(4, 5, job("a.mkv", &[2]));
        assert_eq!(ids(&queue), [2, 3, 5]);

        queue.job_mut(3).unwrap().state = MuxJobState::Failed;
        queue.hold(3);
        assert!(queue.clear_finished().is_empty());
        queue.job_mut(2).unwrap().state = MuxJobState::Running;
        assert!(queue.hold(2).is_none());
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
        assert_eq!(MuxQueue::load(&file).unwrap(), LoadedQueue::default());
        let mut queue = MuxQueue::default();
        let id = queue.new_id();
        let job = NewMuxJob {
            plan,
            ..NewMuxJob::default()
        };
        queue.add(id, job);
        queue.job_mut(id).unwrap().state = MuxJobState::Running;
        queue.save(&file).unwrap();

        let LoadedQueue {
            queue: mut again,
            unreadable_jobs,
        } = MuxQueue::load(&file).unwrap();
        assert_eq!(unreadable_jobs, 0);
        assert_eq!(again.job(id).unwrap().state, MuxJobState::Running);
        again.go_on();
        let job = again.job(id).unwrap();
        assert_eq!(job.state, MuxJobState::Pending);
        assert_eq!(again.next_id, id);
        assert_eq!(job.plan.tracks[0].source_file, Path::new("video.mkv"));
        assert_eq!(fs::read(&job.plan.tracks[1].source_file).unwrap(), b"ass");
        assert_eq!(fs::read(&job.plan.attachments[0].path).unwrap(), b"font");

        let saved = fs::read_to_string(&file).unwrap();
        let mut newer: serde_json::Value = serde_json::from_str(&saved).unwrap();
        let mut unknown = newer["jobs"][0].clone();
        unknown["state"] = "paused".into();
        newer["jobs"].as_array_mut().unwrap().push(unknown);
        let plan = newer["jobs"][0]["plan"].as_object_mut().unwrap();
        assert!(plan.remove("webm_mode").is_some());
        fs::write(&file, newer.to_string()).unwrap();
        let loaded = MuxQueue::load(&file).unwrap();
        assert_eq!((loaded.queue.jobs.len(), loaded.unreadable_jobs), (1, 1));

        fs::write(&file, "{").unwrap();
        assert!(matches!(
            MuxQueue::load(&file),
            Err(MuxError::BadQueueFile { .. })
        ));
        fs::remove_dir_all(folder).unwrap();
    }
}
