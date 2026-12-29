use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Task};
use hikari_document::DocumentId;
use hikari_fonts::catalogs::default_lower;
use hikari_fonts::{
    Catalog, FamilyCheck, FontAttachment, FontCatalogs, FontListPlatform, FontRequest,
    FontServiceEnvironment, FontServicePort, LoadAction, LoadChoice, PickerResolution, RenameClash,
    SessionFonts, SystemFace, catalog_choices, catalog_view, compare_no_case, decode_catalog_bytes,
    external_faces, family_check, filter_characters, font_catalogs_autosave_file, listed_family,
    load_external_fonts, memory_fonts, picker_resolution, scan, write_font_catalog_file,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_override_tags::{TokenKind, tokenize};
use hikari_seams::{MemoryFont, MemoryFontSource};
use hikari_settings::{ClashChoice, Tier, WindowId, ids};
use hikari_shell::controls::TierTransfer;
use hikari_shell::font_scan::FontScan;
use hikari_shell::{
    ActiveDocumentChanged, DocumentSessionEntity, I18nEntity, LogNoticeRequest, LogSeverity,
    ProjectChanged, ProjectsHandle, SettingsChanged, SettingsEntity, WorkspaceEntity,
    media_sessions, window_project,
};
use hikari_subtitle::{AttachedFontSections, SharedLine};
use hikari_workspace::list_files::font_catalogs_from_text;

use crate::catalog_notices::{
    post_external_folder_failed, post_external_font_unreadable, post_file_news, post_not_saved,
};
use crate::decode_document_font_attachments;
use crate::folder_watch::FolderWatch;
use crate::project_fonts::{ProjectFontsChanged, ProjectFontsEntity};
use crate::tiered_catalogs::{
    CatalogClash, CatalogKey, CatalogRow, NotSaved, TieredCatalogs, named_catalogs, same_name,
};
use crate::video_fonts::{VideoFontsChanged, VideoFontsEntity};

const DEFAULT_PREVIEW_TEXT: &str = "光 Hikari 日本";
const MAX_CATALOG_FILE_BYTES: usize = 4 * 1024 * 1024;
const AUTOSAVE_COPIES: usize = 3;

/// Summary of a catalog file load before applying user clash choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogLoadClash {
    pub name: String,
    pub local_count: usize,
    pub file_count: usize,
    pub new_in_file_count: usize,
}

/// Preview produced before importing a font catalog file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogLoadPreview {
    pub file_name: String,
    /// How many of the user's catalogues already hold the same fonts.
    pub identical: usize,
    pub clashes: Vec<CatalogLoadClash>,
    pub parsed: Vec<Catalog>,
}

/// What loading a catalogue file did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CatalogLoadCounts {
    pub added: usize,
    pub merged: usize,
    pub replaced: usize,
    pub renamed: usize,
}

impl CatalogLoadCounts {
    pub fn total(&self) -> usize {
        self.added + self.merged + self.replaced + self.renamed
    }
}

/// Autosave state for the font catalogs manager.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalogAutosaveState {
    pub failed: bool,
    pub status: String,
    pub last_saved_slot: Option<usize>,
}

/// Outcome of adding fonts from open subtitles to a catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontsFromSubtitlesOutcome {
    pub catalog_name: String,
    pub added_count: usize,
    pub saved: bool,
    pub notice: LogNoticeRequest,
}

/// Snapshot of font-related settings observed by [`FontCatalogsEntity`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontCatalogsSettings {
    pub external_directory: String,
    pub preview_text: String,
    pub preview_at_screen_size: bool,
}

impl Default for FontCatalogsSettings {
    fn default() -> Self {
        Self {
            external_directory: String::new(),
            preview_text: DEFAULT_PREVIEW_TEXT.to_owned(),
            preview_at_screen_size: false,
        }
    }
}

/// Events emitted by [`FontCatalogsEntity`].
#[derive(Clone, Debug)]
pub enum FontCatalogsEvent {
    CatalogsChanged,
    FacesUpdated,
    FontsChanged(u64),
    ResolutionReady {
        request_id: u64,
        resolution: PickerResolution,
    },
    FamiliesChecked {
        request_id: u64,
        results: BTreeMap<String, FamilyCheck>,
    },
    PreviewChanged {
        preview_key: u64,
        sample_key: u64,
    },
}

struct ResolveJob {
    id: u64,
    family: String,
    bold: bool,
    italic: bool,
    text: String,
    environment: FontServiceEnvironment,
}

struct CheckJob {
    id: u64,
    families: Vec<String>,
    environment: FontServiceEnvironment,
}

struct ScanJob {
    installed: bool,
    environment: FontServiceEnvironment,
    cancel: Arc<AtomicBool>,
}

enum WorkerOutput {
    ScanProgress,
    ScanDone {
        installed: Option<Vec<SystemFace>>,
        memory: Vec<SystemFace>,
    },
    Resolved {
        id: u64,
        resolution: PickerResolution,
    },
    Checked {
        id: u64,
        results: BTreeMap<String, FamilyCheck>,
    },
}

struct WorkerShared {
    service: Arc<dyn FontServicePort>,
    stop: bool,
    pending_scan: Option<ScanJob>,
    active_scan_cancel: Option<Arc<AtomicBool>>,
    pending_resolve: Option<ResolveJob>,
    pending_checks: VecDeque<CheckJob>,
    scan_active: bool,
    resolve_active: bool,
    outputs: VecDeque<WorkerOutput>,
    scan: Option<FontScan>,
}

struct FontWorker {
    shared: Arc<(Mutex<WorkerShared>, Condvar)>,
    scan_thread: Option<JoinHandle<()>>,
    resolve_thread: Option<JoinHandle<()>>,
}

impl FontWorker {
    fn new(service: Arc<dyn FontServicePort>) -> Self {
        let shared = Arc::new((
            Mutex::new(WorkerShared {
                service,
                stop: false,
                pending_scan: None,
                active_scan_cancel: None,
                pending_resolve: None,
                pending_checks: VecDeque::new(),
                scan_active: false,
                resolve_active: false,
                outputs: VecDeque::new(),
                scan: None,
            }),
            Condvar::new(),
        ));

        let scan_shared = Arc::clone(&shared);
        let scan_thread = thread::Builder::new()
            .name("hikari-font-scan".to_owned())
            .spawn(move || Self::scan_loop(scan_shared))
            .ok();

        let resolve_shared = Arc::clone(&shared);
        let resolve_thread = thread::Builder::new()
            .name("hikari-font-resolve".to_owned())
            .spawn(move || Self::resolve_loop(resolve_shared))
            .ok();

        Self {
            shared,
            scan_thread,
            resolve_thread,
        }
    }

    fn set_service(&self, service: Arc<dyn FontServicePort>) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.service = service;
            cvar.notify_all();
        }
    }

    fn enqueue_scan(&self, environment: FontServiceEnvironment) {
        self.enqueue_scan_job(environment, true);
    }

    fn enqueue_memory_scan(&self, environment: FontServiceEnvironment) {
        self.enqueue_scan_job(environment, false);
    }

    fn enqueue_scan_job(&self, environment: FontServiceEnvironment, installed: bool) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            let installed =
                installed || guard.pending_scan.as_ref().is_some_and(|job| job.installed);
            if installed && let Some(active) = &guard.active_scan_cancel {
                active.store(true, Ordering::Relaxed);
            }
            guard.pending_scan = Some(ScanJob {
                installed,
                environment,
                cancel: Arc::new(AtomicBool::new(false)),
            });
            cvar.notify_all();
        }
    }

    fn enqueue_resolve(&self, job: ResolveJob) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.pending_resolve = Some(job);
            cvar.notify_all();
        }
    }

    fn enqueue_check(&self, job: CheckJob) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.pending_checks.push_back(job);
            cvar.notify_all();
        }
    }

    fn is_busy(&self) -> bool {
        let (lock, _) = &*self.shared;
        lock.lock()
            .map(|g| {
                g.scan_active
                    || g.pending_scan.is_some()
                    || g.resolve_active
                    || g.pending_resolve.is_some()
                    || !g.pending_checks.is_empty()
                    || !g.outputs.is_empty()
            })
            .unwrap_or(false)
    }

    fn scan(&self) -> Option<FontScan> {
        let (lock, _) = &*self.shared;
        let guard = lock.lock().ok()?;
        let is_waiting = (guard.pending_scan.as_ref()).is_some_and(|job| job.installed);
        guard.scan.or(is_waiting.then(FontScan::default))
    }

    fn wait_scanned(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let Ok(mut guard) = lock.lock() else {
            return false;
        };
        while guard.scan_active || guard.pending_scan.is_some() {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, result) = match cvar.wait_timeout(guard, deadline - now) {
                Ok(v) => v,
                Err(_) => return false,
            };
            guard = next;
            if result.timed_out() && (guard.scan_active || guard.pending_scan.is_some()) {
                return false;
            }
        }
        true
    }

    fn wait_resolved(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let Ok(mut guard) = lock.lock() else {
            return false;
        };
        while guard.resolve_active
            || guard.pending_resolve.is_some()
            || !guard.pending_checks.is_empty()
        {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, result) = match cvar.wait_timeout(guard, deadline - now) {
                Ok(v) => v,
                Err(_) => return false,
            };
            guard = next;
            if result.timed_out()
                && (guard.resolve_active
                    || guard.pending_resolve.is_some()
                    || !guard.pending_checks.is_empty())
            {
                return false;
            }
        }
        true
    }

    fn drain_outputs(&self) -> Vec<WorkerOutput> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .map(|mut g| g.outputs.drain(..).collect())
            .unwrap_or_default()
    }

    fn scan_loop(shared: Arc<(Mutex<WorkerShared>, Condvar)>) {
        let (lock, cvar) = &*shared;
        loop {
            let (service, job) = {
                let Ok(mut guard) = lock.lock() else {
                    return;
                };
                while !guard.stop && guard.pending_scan.is_none() {
                    guard = match cvar.wait(guard) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
                if guard.stop {
                    return;
                }
                let job = guard.pending_scan.take().unwrap();
                guard.active_scan_cancel = Some(Arc::clone(&job.cancel));
                guard.scan_active = true;
                guard.scan = job.installed.then(FontScan::default);
                (Arc::clone(&guard.service), job)
            };

            let progress_shared = Arc::clone(&shared);
            let cancel_flag = Arc::clone(&job.cancel);
            let mut on_progress = |files: usize, percent: i32| -> bool {
                if cancel_flag.load(Ordering::Relaxed) {
                    return false;
                }
                let (l, _) = &*progress_shared;
                if let Ok(mut g) = l.lock() {
                    g.scan = Some(FontScan {
                        files,
                        percent: u8::try_from(percent).ok(),
                    });
                    g.outputs.push_back(WorkerOutput::ScanProgress);
                }
                true
            };
            let installed = job.installed.then(|| {
                if job.environment.system_fonts {
                    service.list_system_faces(Some(&mut on_progress))
                } else {
                    Vec::new()
                }
            });
            let mut memory = Vec::new();
            if !job.cancel.load(Ordering::Relaxed) {
                for font in &job.environment.external_fonts {
                    let parsed = hikari_fonts::external_faces(font);
                    if parsed.is_empty() {
                        let stem = Path::new(&font.name)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&font.name);
                        let label = format!("External {stem}");
                        memory.push(SystemFace {
                            families: vec![label.clone()],
                            listed_family: label,
                            external_file: font.name.clone(),
                            weight: 400,
                            ..SystemFace::default()
                        });
                    } else {
                        memory.extend(parsed);
                    }
                }
                for att in &job.environment.attachments {
                    let parsed = hikari_fonts::external_faces(att);
                    if parsed.is_empty() {
                        let label = format!("Attached {}", att.name);
                        memory.push(SystemFace {
                            families: vec![label.clone()],
                            listed_family: label,
                            external_file: att.name.clone(),
                            weight: 400,
                            ..SystemFace::default()
                        });
                    } else {
                        memory.extend(parsed);
                    }
                }
            }

            if let Ok(mut guard) = lock.lock() {
                guard.scan_active = false;
                guard.scan = None;
                guard.active_scan_cancel = None;
                if !job.cancel.load(Ordering::Relaxed) {
                    guard
                        .outputs
                        .push_back(WorkerOutput::ScanDone { installed, memory });
                }
                cvar.notify_all();
            }
        }
    }

    fn resolve_loop(shared: Arc<(Mutex<WorkerShared>, Condvar)>) {
        let (lock, cvar) = &*shared;
        loop {
            enum NextJob {
                Resolve(Arc<dyn FontServicePort>, ResolveJob),
                Check(Arc<dyn FontServicePort>, CheckJob),
            }

            let next = {
                let Ok(mut guard) = lock.lock() else {
                    return;
                };
                while !guard.stop
                    && guard.pending_resolve.is_none()
                    && guard.pending_checks.is_empty()
                {
                    guard = match cvar.wait(guard) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
                if guard.stop {
                    return;
                }
                guard.resolve_active = true;
                if let Some(job) = guard.pending_resolve.take() {
                    NextJob::Resolve(Arc::clone(&guard.service), job)
                } else if let Some(job) = guard.pending_checks.pop_front() {
                    NextJob::Check(Arc::clone(&guard.service), job)
                } else {
                    guard.resolve_active = false;
                    continue;
                }
            };

            match next {
                NextJob::Resolve(service, job) => {
                    let req = FontRequest {
                        family: job.family,
                        bold: job.bold,
                        italic: job.italic,
                        text: job.text,
                    };
                    let resolution = service
                        .resolve(&job.environment, &[req])
                        .ok()
                        .map(|report| picker_resolution(&report, 0))
                        .unwrap_or_default();
                    if let Ok(mut guard) = lock.lock() {
                        guard.resolve_active = false;
                        guard.outputs.push_back(WorkerOutput::Resolved {
                            id: job.id,
                            resolution,
                        });
                        cvar.notify_all();
                    }
                }
                NextJob::Check(service, job) => {
                    let reqs: Vec<FontRequest> = job
                        .families
                        .iter()
                        .map(|family| FontRequest {
                            family: family.clone(),
                            bold: false,
                            italic: false,
                            text: String::new(),
                        })
                        .collect();
                    let mut results = BTreeMap::new();
                    if let Ok(report) = service.resolve(&job.environment, &reqs) {
                        for (idx, family) in job.families.iter().enumerate() {
                            let res = picker_resolution(&report, idx);
                            results.insert(family.clone(), family_check(&res));
                        }
                    }
                    if let Ok(mut guard) = lock.lock() {
                        guard.resolve_active = false;
                        guard.outputs.push_back(WorkerOutput::Checked {
                            id: job.id,
                            results,
                        });
                        cvar.notify_all();
                    }
                }
            }
        }
    }
}

impl Drop for FontWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.stop = true;
            if let Some(active) = &guard.active_scan_cancel {
                active.store(true, Ordering::Relaxed);
            }
            if let Some(scan) = &guard.pending_scan {
                scan.cancel.store(true, Ordering::Relaxed);
            }
            cvar.notify_all();
        }
        if let Some(handle) = self.scan_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.resolve_thread.take() {
            let _ = handle.join();
        }
    }
}

/// GPUI entity coordinating font catalogs, system/external/attached faces, async scans, and family resolution.
pub struct FontCatalogsEntity {
    catalog_dir: PathBuf,
    tiers: TieredCatalogs,
    service: Arc<dyn FontServicePort>,
    worker: FontWorker,
    session_fonts: SessionFonts,
    faces: Vec<SystemFace>,
    installed_faces: usize,
    system_watch: Option<FolderWatch>,
    system_loading: Option<Task<()>>,
    attached: Option<AttachedFontSections<SharedLine>>,
    attached_loading: Option<Task<()>>,
    external_watch: Option<FolderWatch>,
    external_loading: Option<Task<()>>,
    external_rescan: bool,
    project_fonts: Entity<ProjectFontsEntity>,
    video_fonts: Entity<VideoFontsEntity>,
    generation: u64,
    preview_key: u64,
    sample_key: u64,
    next_request_id: AtomicU64,
    settings_state: FontCatalogsSettings,
    autosave_next_slot: usize,
    autosave_state: CatalogAutosaveState,
    last_resolutions: HashMap<u64, PickerResolution>,
    last_checks: HashMap<u64, BTreeMap<String, FamilyCheck>>,
    i18n: Option<Entity<I18nEntity>>,
    workspace: Option<Entity<WorkspaceEntity>>,
    active_doc_sub: Option<Subscription>,
    worker_polling: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<FontCatalogsEvent> for FontCatalogsEntity {}

impl FontCatalogsEntity {
    pub fn new(
        catalog_dir: PathBuf,
        service: Arc<dyn FontServicePort>,
        settings: Option<Entity<SettingsEntity>>,
        i18n: Option<Entity<I18nEntity>>,
        workspace: Option<Entity<WorkspaceEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut tiers = TieredCatalogs::open(&catalog_dir);
        let news_added = tiers.news_added();
        let worker = FontWorker::new(Arc::clone(&service));
        let mut subs = Vec::new();
        if let Some(ref settings_entity) = settings {
            subs.push(cx.subscribe(
                settings_entity,
                |this, settings_entity, _event: &SettingsChanged, cx| {
                    this.sync_from_settings(&settings_entity, cx);
                },
            ));
        }
        if let Some(ref workspace_entity) = workspace {
            subs.push(cx.subscribe(
                workspace_entity,
                |this, _ws, event: &ActiveDocumentChanged, cx| {
                    this.bind_active_document(event.session.clone(), cx);
                    this.follow_project(cx);
                },
            ));
        }
        if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&projects, |this, _, _: &ProjectChanged, cx| {
                this.follow_project(cx);
            }));
        }

        let project_fonts = cx.new(ProjectFontsEntity::new);
        subs.push(
            cx.subscribe(&project_fonts, |this, _, _: &ProjectFontsChanged, cx| {
                if !this.sync_project_fonts(cx) {
                    cx.emit(FontCatalogsEvent::FontsChanged(this.generation));
                }
            }),
        );
        let video_fonts = cx.new(|_| VideoFontsEntity::default());
        subs.push(
            cx.subscribe(&video_fonts, |this, _, _: &VideoFontsChanged, cx| {
                if !this.sync_video_fonts(cx) {
                    cx.emit(FontCatalogsEvent::FontsChanged(this.generation));
                }
            }),
        );
        if let Some(ref workspace_entity) = workspace {
            subs.push(cx.observe(workspace_entity, |this, _, cx| {
                this.sync_project_fonts(cx);
                this.sync_video_fonts(cx);
            }));
        }

        let mut entity = Self {
            catalog_dir,
            tiers,
            service,
            worker,
            session_fonts: SessionFonts::new(),
            faces: Vec::new(),
            installed_faces: 0,
            system_watch: None,
            system_loading: None,
            attached: None,
            attached_loading: None,
            external_watch: None,
            external_loading: None,
            external_rescan: false,
            project_fonts,
            video_fonts,
            generation: 0,
            preview_key: 0,
            sample_key: 0,
            next_request_id: AtomicU64::new(1),
            settings_state: FontCatalogsSettings::default(),
            autosave_next_slot: 0,
            autosave_state: CatalogAutosaveState::default(),
            last_resolutions: HashMap::new(),
            last_checks: HashMap::new(),
            i18n,
            workspace: workspace.clone(),
            active_doc_sub: None,
            worker_polling: false,
            _subs: subs,
        };

        if let Some(ref settings_entity) = settings {
            entity.sync_from_settings(settings_entity, cx);
        }
        if let Some(ref ws) = workspace {
            let active = ws.read(cx).active_session_entity();
            entity.bind_active_document(active, cx);
        }
        entity.sync_project_fonts(cx);
        entity.follow_project(cx);
        post_file_news(entity.tiers.take_news(), cx);
        if let Some(news_added) = news_added {
            Self::follow_news(news_added, cx);
        }
        entity
    }

    fn follow_news(mut added: UnboundedReceiver<()>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while added.next().await.is_some() {
                let told = this.update(cx, |this, cx| {
                    post_file_news(this.tiers.take_news(), cx);
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn follow_project(&mut self, cx: &mut Context<Self>) {
        let window = self
            .workspace
            .as_ref()
            .map_or(WindowId(0), |ws| ws.read(cx).active_window());
        let root = window_project(window, cx).map(|project| project.root);
        if self.tiers.project_root() == root.as_deref() {
            return;
        }
        let saved = self.tiers.open_project(root);
        self.report(saved, cx);
        self.catalogs_changed(cx);
    }

    fn catalogs_changed(&self, cx: &mut Context<Self>) {
        cx.emit(FontCatalogsEvent::CatalogsChanged);
        cx.notify();
    }

    fn report(&mut self, saved: Result<(), NotSaved>, cx: &mut App) -> bool {
        post_file_news(self.tiers.take_news(), cx);
        match saved {
            Ok(()) => true,
            Err(not_saved) => {
                post_not_saved(&not_saved, cx);
                false
            }
        }
    }

    pub fn catalog_dir(&self) -> &Path {
        &self.catalog_dir
    }

    pub fn set_font_service(&mut self, service: Arc<dyn FontServicePort>, cx: &mut Context<Self>) {
        self.service = Arc::clone(&service);
        self.worker.set_service(service);
        self.refresh_fonts_inner(false, cx);
    }

    pub fn is_dirty(&self) -> bool {
        self.tiers.is_dirty()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn preview_key(&self) -> u64 {
        self.preview_key
    }

    pub fn sample_key(&self) -> u64 {
        self.sample_key
    }

    pub fn preview_text(&self) -> &str {
        &self.settings_state.preview_text
    }

    /// Plain text used for character-coverage resolution after stripping ASS override blocks.
    pub fn resolved_preview_text(&self) -> String {
        strip_ass_tags(&self.settings_state.preview_text)
    }

    pub fn preview_at_screen_size(&self) -> bool {
        self.settings_state.preview_at_screen_size
    }

    pub fn set_preview_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let normalized = normalize_preview_text(&text.into());
        if self.settings_state.preview_text == normalized {
            return;
        }
        self.settings_state.preview_text = normalized;
        self.preview_key += 1;
        self.sample_key += 1;
        cx.emit(FontCatalogsEvent::PreviewChanged {
            preview_key: self.preview_key,
            sample_key: self.sample_key,
        });
        cx.notify();
    }

    pub fn session_fonts(&self) -> &SessionFonts {
        &self.session_fonts
    }

    pub fn environment(&self) -> FontServiceEnvironment {
        self.session_fonts.to_service_environment(true, "")
    }

    pub(crate) fn project_fonts(&self) -> &Entity<ProjectFontsEntity> {
        &self.project_fonts
    }

    /// Follows the videos that have fonts for each open document; `shown` is the one whose fonts are needed now.
    pub fn set_videos(
        &mut self,
        videos: HashMap<DocumentId, Vec<PathBuf>>,
        shown: Option<DocumentId>,
        cx: &mut Context<Self>,
    ) {
        self.video_fonts
            .update(cx, |fonts, cx| fonts.set_videos(videos, shown, cx));
        self.sync_video_fonts(cx);
    }

    pub(crate) fn videos(&self, document: DocumentId, cx: &App) -> Vec<PathBuf> {
        self.video_fonts.read(cx).videos(document).to_vec()
    }

    /// The fonts `window` draws `document` with besides those attached to it: its video's first,
    /// then its Project's folders and the external folder.
    pub fn font_leases(
        &self,
        window: WindowId,
        document: Option<DocumentId>,
        cx: &App,
    ) -> Vec<FontAttachment> {
        let mut seen = HashSet::new();
        let video = document.map(|document| self.video_fonts.read(cx).for_document(document));
        video
            .unwrap_or_default()
            .iter()
            .chain(self.project_fonts.read(cx).for_session(window).iter())
            .chain(self.session_fonts.external_fonts())
            .filter(|font| seen.insert(font.sha256))
            .map(|font| FontAttachment {
                name: font.name.clone(),
                bytes: Arc::clone(&font.bytes),
            })
            .collect()
    }

    pub fn autosave_state(&self) -> &CatalogAutosaveState {
        &self.autosave_state
    }

    pub fn faces(&self) -> &[SystemFace] {
        &self.faces
    }

    pub fn all_fonts(&self) -> Vec<String> {
        let mut names = sorted_unique_families(&self.faces);
        for ext in self.session_fonts.external_fonts() {
            let ext_faces = hikari_fonts::external_faces(&FontAttachment {
                name: ext.name.clone(),
                bytes: Arc::clone(&ext.bytes),
            });
            if ext_faces.is_empty() {
                let stem = Path::new(&ext.name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&ext.name);
                let label = format!("External {stem}");
                if !names.iter().any(|n| n.eq_ignore_ascii_case(&label)) {
                    names.push(label);
                }
            }
        }
        names
    }

    pub fn families_matching_characters(&self, filter: &str) -> Vec<String> {
        let chars = filter_characters(filter, FontListPlatform::default());
        if chars.is_empty() {
            return self.all_fonts();
        }
        let env = self.environment();
        let coverage = self.service.faces_cover(&self.faces, &env, &chars);
        let covered: Vec<SystemFace> = self
            .faces
            .iter()
            .zip(coverage)
            .filter(|&(_, ok)| ok)
            .map(|(face, _)| face.clone())
            .collect();
        sorted_unique_families(&covered)
    }

    /// [`Self::families_matching_characters`] with `extra`'s faces listed and checked too.
    pub fn families_with(&self, extra: &FolderFonts, characters: &str) -> Vec<String> {
        if extra.faces.is_empty() {
            return self.families_matching_characters(characters);
        }
        let chars = filter_characters(characters, FontListPlatform::default());
        if chars.is_empty() {
            let mut names = self.all_fonts();
            for family in sorted_unique_families(&extra.faces) {
                if !names.contains(&family) {
                    names.push(family);
                }
            }
            let lower = default_lower();
            names.sort_by(|a, b| compare_no_case(a, b, lower.as_ref()));
            return names;
        }
        let faces: Vec<SystemFace> = self.faces.iter().chain(&extra.faces).cloned().collect();
        let mut env = self.environment();
        env.external_fonts.extend(extra.fonts.iter().cloned());
        let coverage = self.service.faces_cover(&faces, &env, &chars);
        let covered: Vec<SystemFace> = faces
            .into_iter()
            .zip(coverage)
            .filter(|&(_, ok)| ok)
            .map(|(face, _)| face)
            .collect();
        sorted_unique_families(&covered)
    }

    /// The names of the catalogues in use: the project's, and the user's that it doesn't hide.
    pub fn catalog_names(&self) -> Vec<String> {
        self.catalogs().names().to_vec()
    }

    pub fn catalogs(&self) -> &FontCatalogs {
        self.tiers.visible()
    }

    pub fn has_project(&self) -> bool {
        self.tiers.project_root().is_some()
    }

    pub fn catalog_rows(&self) -> Vec<CatalogRow> {
        self.tiers.rows()
    }

    /// The catalogue in use under `name`, whatever its case.
    pub fn catalog_key(&self, name: &str) -> Option<CatalogKey> {
        self.tiers.key(name)
    }

    pub fn fonts_of(&self, key: &CatalogKey) -> Vec<String> {
        self.tiers
            .find(key)
            .map(|c| c.fonts.clone())
            .unwrap_or_default()
    }

    pub fn catalog_choices(&self, cx: &App) -> Vec<String> {
        let all_label = self.tr("fonts-all-fonts", cx);
        let without_label = self.tr("fonts-without-catalogue", cx);
        if self.catalogs().names().is_empty() {
            return vec![all_label, without_label];
        }
        catalog_choices(self.catalogs().names(), &all_label, &without_label)
    }

    pub fn catalog_view(
        &self,
        choice: usize,
        characters: &str,
        installed_override: Option<&[String]>,
    ) -> Vec<String> {
        let installed_owned;
        let installed = match installed_override {
            Some(list) => list,
            None => {
                installed_owned = self.families_matching_characters(characters);
                &installed_owned
            }
        };
        let value = choice
            .checked_sub(2)
            .and_then(|idx| self.catalogs().names().get(idx))
            .map(String::as_str)
            .unwrap_or("");
        self.catalog_view_of(choice, value, installed)
    }

    /// Fonts of `installed` shown for `choice`; any choice past "Without catalogue" lists catalogue `value`.
    pub fn catalog_view_of(&self, choice: usize, value: &str, installed: &[String]) -> Vec<String> {
        let mut scratch = FontCatalogs::with_default_order(default_lower());
        scratch.load(self.catalogs().catalogs());
        catalog_view(choice, value, installed, &mut scratch)
    }

    pub fn is_font_in_catalog(&self, catalog: &str, family: &str) -> bool {
        self.catalogs().contains(catalog, family)
    }

    /// Whether the picture has `family` only from the video of the active file.
    pub(crate) fn is_from_video(&self, family: &str) -> bool {
        let fonts = self.session_fonts.snapshot();
        fonts.source_of(family) == Some(MemoryFontSource::MkvAttachment)
    }

    pub fn catalogs_of(&self, family: &str) -> Vec<String> {
        self.catalogs()
            .catalogs()
            .iter()
            .filter(|c| c.fonts.iter().any(|f| f == family))
            .map(|c| c.name.clone())
            .collect()
    }

    pub fn fonts_in_catalog(&self, catalog: &str) -> Vec<String> {
        self.catalogs()
            .find(catalog)
            .map(|c| c.fonts.clone())
            .unwrap_or_default()
    }

    pub fn add_catalog(
        &mut self,
        name: &str,
        tier: Tier,
        cx: &mut Context<Self>,
    ) -> Option<CatalogKey> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let key = self.tiers.create(name, tier)?;
        self.edited(cx);
        Some(key)
    }

    /// Renames a catalogue; `clash` answers for one of the same tier that has the new name.
    pub fn rename_catalog(
        &mut self,
        key: &CatalogKey,
        to: &str,
        clash: RenameClash,
        cx: &mut Context<Self>,
    ) -> Option<CatalogKey> {
        let name = to.trim();
        if name.is_empty() {
            return None;
        }
        let renamed = self.tiers.rename(key, name, clash)?;
        self.edited(cx);
        Some(renamed)
    }

    pub fn remove_catalog(&mut self, key: &CatalogKey, cx: &mut Context<Self>) -> bool {
        let removed = self.tiers.remove(key);
        if removed {
            self.edited(cx);
        }
        removed
    }

    pub fn set_fonts_in_catalog(
        &mut self,
        key: &CatalogKey,
        families: &[String],
        add: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.tiers.set_fonts(key, families, add);
        if changed {
            self.edited(cx);
        }
        changed
    }

    /// The catalogue of the other tier that `key` would meet there under the same name.
    pub fn catalog_clash(&self, key: &CatalogKey) -> Option<CatalogClash> {
        self.tiers.clash(key)
    }

    /// Copies or moves a catalogue to the other tier and saves; where it landed.
    pub fn transfer_catalog(
        &mut self,
        key: &CatalogKey,
        choice: &ClashChoice,
        transfer: TierTransfer,
        cx: &mut Context<Self>,
    ) -> Option<CatalogKey> {
        let (saved, landed) = match self.tiers.transfer(key, choice, transfer) {
            Ok(landed) => (Ok(()), landed),
            Err(not_saved) => (Err(not_saved), None),
        };
        self.report(saved, cx);
        self.catalogs_changed(cx);
        landed
    }

    /// Adds `family` to the catalogue in use under that name, and saves.
    pub fn add_font_to_catalog(
        &mut self,
        catalog: &str,
        family: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.toggle_font(catalog, family, true, cx)
    }

    /// Takes `family` out of the catalogue in use under that name, and saves.
    pub fn remove_font_from_catalog(
        &mut self,
        catalog: &str,
        family: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.toggle_font(catalog, family, false, cx)
    }

    fn toggle_font(
        &mut self,
        catalog: &str,
        family: &str,
        add: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(key) = self.tiers.key(catalog) else {
            return false;
        };
        let changed = self.set_fonts_in_catalog(&key, &[family.to_owned()], add, cx);
        if changed {
            self.save_if_dirty(cx);
        }
        changed
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.autosave(cx);
        self.catalogs_changed(cx);
    }

    /// Compares the catalogues of a file with the user's, where they are loaded to.
    pub fn preview_load_file(&self, path: &Path) -> Option<CatalogLoadPreview> {
        let parsed = one_per_name(load_catalog_list_from_file(path)?);
        if parsed.is_empty() {
            return None;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        let mut clashes = Vec::new();
        let mut identical = 0usize;
        for catalog in &parsed {
            let Some(here) = self.tiers.mine().find_no_case(&catalog.name) else {
                continue;
            };
            let added = catalog
                .fonts
                .iter()
                .filter(|font| !here.fonts.contains(font))
                .count();
            if added == 0 && here.fonts.len() == catalog.fonts.len() {
                identical += 1;
            } else {
                clashes.push(CatalogLoadClash {
                    name: catalog.name.clone(),
                    local_count: here.fonts.len(),
                    file_count: catalog.fonts.len(),
                    new_in_file_count: added,
                });
            }
        }
        Some(CatalogLoadPreview {
            file_name,
            identical,
            clashes,
            parsed,
        })
    }

    /// Loads the file's new catalogues, and those that exist as `choices` says.
    pub fn apply_load_preview(
        &mut self,
        preview: &CatalogLoadPreview,
        choices: &HashMap<String, LoadChoice>,
        cx: &mut Context<Self>,
    ) -> CatalogLoadCounts {
        let mut counts = CatalogLoadCounts::default();
        let mut added = Vec::<String>::new();
        let mut chosen = Vec::with_capacity(preview.parsed.len());
        for catalog in &preview.parsed {
            let is_mine = |name: &str| self.tiers.mine().find_no_case(name).is_some();
            let choice = match choices.get(&catalog.name) {
                Some(choice) => choice.clone(),
                None if is_mine(&catalog.name) => LoadChoice {
                    action: LoadAction::Skip,
                    new_name: String::new(),
                },
                None => LoadChoice::default(),
            };
            let mut is_new = |name: &str| {
                let new = !is_mine(name) && !added.iter().any(|a| same_name(a, name));
                if new {
                    added.push(name.to_owned());
                }
                new
            };
            // MUST KILL: these counts mirror FontCatalogs::apply()'s rules
            match choice.action {
                LoadAction::Skip => {}
                LoadAction::Replace => counts.replaced += 1,
                LoadAction::Rename if is_new(&choice.new_name) => counts.renamed += 1,
                LoadAction::Merge if is_new(&catalog.name) => counts.added += 1,
                LoadAction::Rename | LoadAction::Merge => counts.merged += 1,
            }
            chosen.push(choice);
        }
        if counts.total() > 0 {
            self.tiers
                .edit_mine(|mine| mine.apply(&preview.parsed, &chosen));
            self.edited(cx);
        }
        counts
    }

    /// Collects fonts used by styles and `\fn` tags of active or all open documents into a catalog.
    pub fn add_fonts_from_subtitles(
        &mut self,
        requested_name: &str,
        all_open_files: bool,
        replace: bool,
        cx: &mut Context<Self>,
    ) -> Option<FontsFromSubtitlesOutcome> {
        let trimmed = requested_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let key = self
            .tiers
            .key(trimmed)
            .or_else(|| self.tiers.create(trimmed, Tier::Mine))?;
        let target_name = key.name.clone();

        let docs = self.collect_target_documents(all_open_files, cx);
        let collector_docs: Vec<hikari_fonts::CollectorDocument<'_, SharedLine>> = docs
            .iter()
            .enumerate()
            .map(|(idx, doc)| hikari_fonts::CollectorDocument {
                tab: (idx + 1) as i32,
                ass: doc.parts().format == hikari_subtitle::SubtitleFormat::Ass,
                script: Vec::new(),
                document: Some(doc),
            })
            .collect();
        let scanned = scan(&collector_docs, &|_| true);
        let mut collected = Vec::<String>::new();
        for variant in scanned.variants.values() {
            if !variant.name.is_empty()
                && !collected
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(&variant.name))
            {
                collected.push(variant.name.clone());
            }
        }

        if replace {
            let existing = self.fonts_of(&key);
            self.tiers.set_fonts(&key, &existing, false);
        }
        let held = self.fonts_of(&key);
        collected.retain(|family| !held.contains(family));
        let added_count = collected.len();
        self.tiers.set_fonts(&key, &collected, true);

        let saved = self.tiers.save().is_ok();
        let title = self.tr("fonts-add-fonts-from-subtitles-970d76e0", cx);
        let notice = if saved {
            let mut args = FluentArgs::new();
            args.set("count", added_count as i64);
            args.set("arg1", target_name.as_str());
            let body = self.tr_fmt("fonts-added-fonts-to", &args, cx);
            LogNoticeRequest::new(LogSeverity::Info, title, body)
                .details(self.fonts_came_from(all_open_files, cx))
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", target_name.as_str());
            let body = self.tr_fmt("fonts-the-fonts-were-added-to", &args, cx);
            let detail = self.tr("fonts-fonts-toml-in-the-catalogs", cx);
            LogNoticeRequest::new(LogSeverity::Warning, title, body).details(detail)
        };
        cx.emit(FontCatalogsEvent::CatalogsChanged);
        cx.notify();
        Some(FontsFromSubtitlesOutcome {
            catalog_name: target_name,
            added_count,
            saved,
            notice,
        })
    }

    /// Saves what changed, leaving untouched files as they are; reports a file that can't be written.
    pub fn save_if_dirty(&mut self, cx: &mut App) -> bool {
        let saved = self.tiers.save();
        self.report(saved, cx)
    }

    /// [`Self::save_if_dirty`] when the program ends.
    pub fn finish_saving(&mut self) -> bool {
        self.tiers.finish().is_ok()
    }

    pub fn autosave(&mut self, cx: &mut Context<Self>) -> bool {
        let dir = self.catalog_dir.join("autosave");
        if fs::create_dir_all(&dir).is_err() {
            self.autosave_state = CatalogAutosaveState {
                failed: true,
                status: String::new(),
                last_saved_slot: None,
            };
            cx.notify();
            return false;
        }
        let slot = self.autosave_next_slot % AUTOSAVE_COPIES;
        let path = dir.join(font_catalogs_autosave_file(slot as i32));
        let text = self.tiers.mine().serialize();
        if write_font_catalog_file(&path, &text) {
            self.autosave_next_slot = (slot + 1) % AUTOSAVE_COPIES;
            self.autosave_state = CatalogAutosaveState {
                failed: false,
                status: self.tr("fonts-saved", cx),
                last_saved_slot: Some(slot),
            };
            cx.notify();
            true
        } else {
            self.autosave_state = CatalogAutosaveState {
                failed: true,
                status: String::new(),
                last_saved_slot: None,
            };
            cx.notify();
            false
        }
    }

    /// Starts the first system font scan; once any scan has started this does nothing.
    pub fn scan_fonts_once(&mut self, cx: &mut Context<Self>) {
        if self.generation == 0 {
            self.refresh_fonts_inner(false, cx);
        }
    }

    pub fn refresh_fonts(&mut self, cx: &mut Context<Self>) {
        self.project_fonts.update(cx, |fonts, cx| fonts.reload(cx));
        self.video_fonts.update(cx, |fonts, cx| fonts.reload(cx));
        let external = self.settings_state.external_directory.clone();
        if external.trim().is_empty() {
            self.refresh_fonts_inner(true, cx);
        } else {
            self.load_external_directory(&external, true, cx);
        }
    }

    fn refresh_fonts_inner(&mut self, notify_service: bool, cx: &mut Context<Self>) {
        if notify_service {
            self.service.refresh();
            self.installed_fonts_reloaded(cx);
        }
        self.generation += 1;
        self.worker.enqueue_scan(self.environment());
        self.poll_worker_while_busy(cx);
        self.announce_fonts(cx);
    }

    fn installed_fonts_reloaded(&mut self, cx: &mut Context<Self>) {
        self.session_fonts.installed_fonts_reloaded();
        self.publish_media_font_environment(cx);
    }

    fn announce_fonts(&mut self, cx: &mut Context<Self>) {
        self.sample_key += 1;
        cx.emit(FontCatalogsEvent::FontsChanged(self.generation));
        cx.emit(FontCatalogsEvent::PreviewChanged {
            preview_key: self.preview_key,
            sample_key: self.sample_key,
        });
        cx.notify();
    }

    /// The reading of the installed fonts, while it runs.
    pub fn scan(&self) -> Option<FontScan> {
        self.worker.scan()
    }

    pub fn wait_scanned(&mut self, timeout: Duration, cx: &mut Context<Self>) -> bool {
        let done = self.worker.wait_scanned(timeout);
        self.poll_worker(cx);
        done
    }

    pub fn resolve_family(
        &mut self,
        family: impl Into<String>,
        bold: bool,
        italic: bool,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        self.worker.enqueue_resolve(ResolveJob {
            id,
            family: family.into(),
            bold,
            italic,
            text: text.into(),
            environment: self.environment(),
        });
        self.poll_worker_while_busy(cx);
        id
    }

    pub fn check_families(&mut self, families: Vec<String>, cx: &mut Context<Self>) -> u64 {
        let id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        self.worker.enqueue_check(CheckJob {
            id,
            families,
            environment: self.environment(),
        });
        self.poll_worker_while_busy(cx);
        id
    }

    pub fn wait_resolved(&mut self, timeout: Duration, cx: &mut Context<Self>) -> bool {
        let done = self.worker.wait_resolved(timeout);
        self.poll_worker(cx);
        done
    }

    pub fn resolution_for(&self, request_id: u64) -> Option<&PickerResolution> {
        self.last_resolutions.get(&request_id)
    }

    pub fn checked_families_for(&self, request_id: u64) -> Option<&BTreeMap<String, FamilyCheck>> {
        self.last_checks.get(&request_id)
    }

    fn poll_worker_while_busy(&mut self, cx: &mut Context<Self>) {
        if self.worker_polling {
            return;
        }
        self.worker_polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let busy = this.update(cx, |this, cx| {
                    this.poll_worker(cx);
                    this.worker_polling = this.worker.is_busy();
                    this.worker_polling
                });
                if !matches!(busy, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Drains finished background scan/resolve/check results and emits GPUI events.
    pub fn poll_worker(&mut self, cx: &mut Context<Self>) -> usize {
        let outputs = self.worker.drain_outputs();
        let count = outputs.len();
        for output in outputs {
            match output {
                WorkerOutput::ScanProgress => {}
                WorkerOutput::ScanDone { installed, memory } => {
                    if let Some(installed) = installed {
                        self.installed_faces = installed.len();
                        self.faces = installed;
                    }
                    self.faces.truncate(self.installed_faces);
                    self.faces.extend(memory);
                    cx.emit(FontCatalogsEvent::FacesUpdated);
                }
                WorkerOutput::Resolved { id, resolution } => {
                    if self.last_resolutions.len() > 256 {
                        self.last_resolutions.clear();
                    }
                    self.last_resolutions.insert(id, resolution.clone());
                    cx.emit(FontCatalogsEvent::ResolutionReady {
                        request_id: id,
                        resolution,
                    });
                }
                WorkerOutput::Checked { id, results } => {
                    if self.last_checks.len() > 256 {
                        self.last_checks.clear();
                    }
                    self.last_checks.insert(id, results.clone());
                    cx.emit(FontCatalogsEvent::FamiliesChecked {
                        request_id: id,
                        results,
                    });
                }
            }
        }
        if count > 0 {
            cx.notify();
        }
        count
    }

    fn sync_attached_fonts(
        &mut self,
        session: Option<&Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        let sections =
            session.and_then(|session| AttachedFontSections::of(session.read(cx).parts()));
        if self.attached == sections {
            return;
        }
        self.attached = sections;
        self.attached_loading = None;
        let Some(session) = session.filter(|_| self.attached.is_some()) else {
            self.set_attached_fonts(Vec::new(), cx);
            return;
        };
        let parts = session.read(cx).parts().clone();
        self.attached_loading = Some(cx.spawn(async move |this, cx| {
            let fonts = cx
                .background_executor()
                .spawn(async move {
                    memory_fonts(
                        decode_document_font_attachments(&parts),
                        MemoryFontSource::DocumentAttachment,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| this.set_attached_fonts(fonts, cx));
        }));
    }

    fn set_attached_fonts(&mut self, fonts: Vec<MemoryFont>, cx: &mut Context<Self>) {
        if self.session_fonts.set_document_attachments(fonts) {
            self.publish_media_font_environment(cx);
            self.refresh_fonts_inner(false, cx);
        }
    }

    fn memory_fonts_changed(&mut self, cx: &mut Context<Self>) {
        self.publish_media_font_environment(cx);
        let scanned_before = self.generation > 0;
        if scanned_before {
            self.worker.enqueue_memory_scan(self.environment());
            self.poll_worker_while_busy(cx);
        }
        self.announce_fonts(cx);
    }

    /// Follows the active window's Project; false when its fonts are the same.
    fn sync_project_fonts(&mut self, cx: &mut Context<Self>) -> bool {
        let window = self
            .workspace
            .as_ref()
            .map_or(WindowId(0), |workspace| workspace.read(cx).active_window());
        let fonts = self.project_fonts.read(cx).for_session(window);
        let changed = self.session_fonts.set_project_fonts(fonts);
        if changed {
            self.memory_fonts_changed(cx);
        }
        changed
    }

    /// Follows the active document's video; false when its fonts are the same.
    fn sync_video_fonts(&mut self, cx: &mut Context<Self>) -> bool {
        let document = self
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.read(cx).active_document());
        let fonts = document
            .map(|document| self.video_fonts.read(cx).for_document(document))
            .unwrap_or_default();
        let changed = self.session_fonts.set_video_fonts(fonts);
        if changed {
            self.memory_fonts_changed(cx);
        }
        changed
    }

    fn bind_active_document(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        self.active_doc_sub = None;
        let Some(session_entity) = session else {
            self.sync_attached_fonts(None, cx);
            return;
        };
        if self.system_loading.is_none() {
            self.watch_system_fonts(false, cx);
        }
        self.sync_attached_fonts(Some(&session_entity), cx);
        self.active_doc_sub = Some(cx.observe(&session_entity, |this, session_entity, cx| {
            this.sync_attached_fonts(Some(&session_entity), cx);
        }));
    }

    fn sync_from_settings(&mut self, settings: &Entity<SettingsEntity>, cx: &mut Context<Self>) {
        let store = settings.read(cx);
        let ext_dir = store.text(ids::FONTS_EXTERNAL_DIRECTORY, WindowId(0));
        let preview_raw = store.text(ids::STYLES_PREVIEW_TEXT, WindowId(0));
        let preview_text = normalize_preview_text(&preview_raw);
        let preview_at_screen = store.integer(ids::VIDEO_PREVIEW_SUBTITLES_AT, WindowId(0)) != 0;

        let mut preview_changed = false;
        if self.settings_state.preview_text != preview_text {
            self.settings_state.preview_text = preview_text;
            self.preview_key += 1;
            self.sample_key += 1;
            preview_changed = true;
        }
        if self.settings_state.preview_at_screen_size != preview_at_screen {
            self.settings_state.preview_at_screen_size = preview_at_screen;
            self.preview_key += 1;
            preview_changed = true;
        }
        if preview_changed {
            cx.emit(FontCatalogsEvent::PreviewChanged {
                preview_key: self.preview_key,
                sample_key: self.sample_key,
            });
        }

        if self.settings_state.external_directory != ext_dir {
            self.settings_state.external_directory = ext_dir.clone();
            self.load_external_directory(&ext_dir, true, cx);
        }
        cx.notify();
    }

    /// Loads the external fonts folder in the background. Without `rescan`, fonts that turn out
    /// the same change nothing.
    fn load_external_directory(&mut self, raw_dir: &str, rescan: bool, cx: &mut Context<Self>) {
        let folder = raw_dir.trim().to_owned();
        self.watch_external_directory(&folder, cx);
        if folder.is_empty() {
            self.external_loading = None;
            self.external_rescan = false;
            if self.session_fonts.set_external_fonts(Vec::new()) {
                self.publish_media_font_environment(cx);
                self.refresh_fonts_inner(true, cx);
            }
            return;
        }

        self.external_rescan |= rescan;
        let prefix = if folder.ends_with(['/', '\\']) {
            folder.clone()
        } else {
            format!("{folder}{}", std::path::MAIN_SEPARATOR)
        };
        self.external_loading = Some(cx.spawn(async move |this, cx| {
            let (opened, unreadable, fonts) = cx
                .background_executor()
                .spawn(async move {
                    let loaded = load_external_fonts(
                        &prefix,
                        default_lower().as_ref(),
                        FontListPlatform::default(),
                    );
                    let unreadable: Vec<String> = loaded
                        .fonts
                        .iter()
                        .filter(|font| external_faces(font).is_empty())
                        .map(|font| font.name.clone())
                        .collect();
                    let source = MemoryFontSource::ExternalDirectory;
                    (
                        loaded.opened,
                        unreadable,
                        memory_fonts(loaded.fonts, source),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.external_directory_loaded(&folder, opened, &unreadable, fonts, cx);
            });
        }));
    }

    fn external_directory_loaded(
        &mut self,
        folder: &str,
        opened: bool,
        unreadable: &[String],
        fonts: Vec<MemoryFont>,
        cx: &mut Context<Self>,
    ) {
        let rescan = std::mem::take(&mut self.external_rescan);
        if !self.session_fonts.set_external_fonts(fonts) && !rescan {
            return;
        }
        if !opened {
            post_external_folder_failed(folder, cx);
        }
        for name in unreadable {
            post_external_font_unreadable(name, cx);
        }
        self.publish_media_font_environment(cx);
        self.refresh_fonts_inner(true, cx);
    }

    /// Watches the folders of the installed fonts, listed again first when they have `changed`.
    fn watch_system_fonts(&mut self, changed: bool, cx: &mut Context<Self>) {
        let service = Arc::clone(&self.service);
        self.system_loading = Some(cx.spawn(async move |this, cx| {
            let folders = cx
                .background_executor()
                .spawn(async move {
                    if changed {
                        service.refresh();
                    }
                    let folders = service.font_directories().into_iter().map(PathBuf::from);
                    folders.filter(|folder| folder.is_dir()).collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !FolderWatch::covers(&this.system_watch, &folders) {
                    this.system_watch = FolderWatch::new(folders, cx, |this, cx| {
                        this.watch_system_fonts(true, cx);
                    });
                }
                if changed {
                    this.installed_fonts_reloaded(cx);
                    this.refresh_fonts_inner(false, cx);
                }
            });
        }));
    }

    fn watch_external_directory(&mut self, folder: &str, cx: &mut Context<Self>) {
        let folders: Vec<PathBuf> = (!folder.is_empty())
            .then(|| PathBuf::from(folder))
            .into_iter()
            .collect();
        if !FolderWatch::covers(&self.external_watch, &folders) {
            self.external_watch = FolderWatch::new(folders, cx, |this, cx| {
                let folder = this.settings_state.external_directory.clone();
                this.load_external_directory(&folder, false, cx);
            });
        }
    }

    fn publish_media_font_environment(&self, cx: &mut Context<Self>) {
        let snapshot = (*self.session_fonts.snapshot()).clone();
        for media in media_sessions(cx) {
            media.update(cx, |media, cx| {
                media.set_font_environment(snapshot.clone(), cx);
            });
        }
    }

    fn fonts_came_from(&self, all_open_files: bool, cx: &App) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", "\\fn");
        if all_open_files {
            return self.tr_fmt("fonts-from-the-styles-and-tags-54c14d91", &args, cx);
        }
        let file = self.workspace.as_ref().and_then(|workspace| {
            let workspace = workspace.read(cx);
            workspace.name(workspace.active_document()?)
        });
        args.set("arg2", file.unwrap_or_default());
        self.tr_fmt("fonts-from-the-styles-and-tags-9aafa76e", &args, cx)
    }

    fn collect_target_documents(
        &self,
        all_open_files: bool,
        cx: &Context<Self>,
    ) -> Vec<hikari_subtitle::Document<SharedLine>> {
        let Some(ref ws_entity) = self.workspace else {
            return Vec::new();
        };
        let ws = ws_entity.read(cx);
        if all_open_files {
            ws.open_documents()
                .iter()
                .filter_map(|id| ws.session(*id, cx).map(|s| s.document().clone()))
                .collect()
        } else {
            ws.active_session(cx)
                .map(|s| vec![s.document().clone()])
                .unwrap_or_default()
        }
    }

    fn tr(&self, id: &str, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx).get(id).into_owned()
        } else {
            I18n::bundled().get(id).into_owned()
        }
    }

    fn tr_fmt(&self, id: &str, args: &FluentArgs<'_>, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx).format(id, args)
        } else {
            I18n::bundled().format(id, args)
        }
    }
}

impl Drop for FontCatalogsEntity {
    fn drop(&mut self) {
        self.finish_saving();
    }
}

fn normalize_preview_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "Podgląd" {
        DEFAULT_PREVIEW_TEXT.to_owned()
    } else {
        raw.to_owned()
    }
}

/// Removes ASS override tag blocks `{...}` from preview text so character-coverage checks test plain text.
pub fn strip_ass_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for token in tokenize(text) {
        if token.kind == TokenKind::PlainText {
            out.push_str(token.span.as_str(text));
        }
    }
    out
}

/// The font files in a Project's font folders and their faces.
#[derive(Clone, Debug, Default)]
pub struct FolderFonts {
    pub fonts: Vec<FontAttachment>,
    pub faces: Vec<SystemFace>,
}

impl FolderFonts {
    /// Loads `folders` the way the external fonts folder is loaded; folders that can't be read add nothing.
    pub fn load(folders: Vec<PathBuf>) -> Self {
        let mut fonts = Vec::new();
        for folder in &folders {
            let prefix = format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR);
            let loaded = load_external_fonts(
                &prefix,
                default_lower().as_ref(),
                FontListPlatform::default(),
            );
            fonts.extend(loaded.fonts);
        }
        let faces = fonts
            .iter()
            .flat_map(hikari_fonts::external_faces)
            .collect();
        Self { fonts, faces }
    }
}

fn sorted_unique_families(faces: &[SystemFace]) -> Vec<String> {
    let lower = default_lower();
    let mut names = Vec::<String>::new();
    for face in faces {
        let fam = listed_family(face);
        if fam.is_empty() {
            continue;
        }
        if !names.iter().any(|n| n == fam) {
            names.push(fam.to_owned());
        }
    }
    names.sort_by(|a, b| compare_no_case(a, b, lower.as_ref()));
    names
}

pub(crate) fn moved_choice(choice: usize, name: &str, names: &[String]) -> usize {
    if choice < 2 {
        return choice;
    }
    match names.iter().position(|n| n == name) {
        Some(at) => at + 2,
        None if choice < names.len() + 2 => choice,
        None => 0,
    }
}

fn one_per_name(catalogs: Vec<Catalog>) -> Vec<Catalog> {
    let mut out = Vec::<Catalog>::new();
    for catalog in catalogs {
        match out.iter_mut().find(|c| same_name(&c.name, &catalog.name)) {
            None => out.push(catalog),
            Some(first) => {
                for font in catalog.fonts {
                    if !first.fonts.contains(&font) {
                        first.fonts.push(font);
                    }
                }
            }
        }
    }
    out
}

fn load_catalog_list_from_file(path: &Path) -> Option<Vec<Catalog>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take((MAX_CATALOG_FILE_BYTES as u64) + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CATALOG_FILE_BYTES {
        return None;
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
    {
        let text = String::from_utf8(bytes).ok()?;
        let items = font_catalogs_from_text(&text)?;
        return Some(named_catalogs(items));
    }
    let text = decode_catalog_bytes(&bytes)?;
    let parsed = FontCatalogs::parse(&text);
    Some(
        parsed
            .into_iter()
            .filter(|c| !c.name.trim().is_empty())
            .collect(),
    )
}
