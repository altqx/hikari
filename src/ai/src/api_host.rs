use crate::ai_review::{KeepFileResult, ReviewDisk};
use crate::review_controller::{
    CheckpointSummary, CurrentLineReview, ReviewController, ReviewFileRow, ReviewLineState,
    ReviewTurnSummary, StagedFilesPrompt,
};
use hikari_api::events::ApiEvent;
use hikari_api::host::{
    AiReviewHost, ApiHost, CommandHost, CommandState, DocumentHost, FileHost, MediaHost,
    OverlayFrame, PanelHost, PanelState, PixelRect, ProjectHost, ProjectState, RenderHost,
    WorkspaceDocument,
};
use hikari_api::registry::{Api, ApiResult, Caller};
use hikari_document::{
    CommandRefusal, ContentId, DocumentId, DocumentSession, LineId, Selection, SubtitleDocument,
};
use hikari_hotkeys::{
    HotkeyKey, HotkeyWindow, default_hotkey, hotkey_actions, hotkey_id_of, hotkey_name,
    hotkey_window_of, is_ai_command,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Maximum file size read or written through [`SafeDisk`] (16 MiB, matching `hikari-api`).
pub const MAX_API_DISK_BYTES: u64 = 16 * 1024 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Symlink-refusing, root-contained, size-bounded disk implementation for [`FileHost`] and [`ReviewDisk`].
#[derive(Debug, Clone, Default)]
pub struct SafeDisk {
    allowed_roots: Vec<PathBuf>,
}

impl SafeDisk {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allow_root(&mut self, root: &Path) -> bool {
        let Ok(canonical) = fs::canonicalize(root) else {
            return false;
        };
        if !self.allowed_roots.iter().any(|r| r == &canonical) {
            self.allowed_roots.push(canonical);
        }
        true
    }

    fn validate_path(&self, raw: &str) -> Option<PathBuf> {
        let path = Path::new(raw);
        if path.as_os_str().is_empty() {
            return None;
        }
        let mut cursor = PathBuf::new();
        for comp in path.components() {
            match comp {
                Component::ParentDir => return None,
                Component::CurDir => continue,
                Component::Prefix(p) => cursor.push(p.as_os_str()),
                Component::RootDir => cursor.push(comp.as_os_str()),
                Component::Normal(part) => {
                    cursor.push(part);
                    if let Ok(meta) = fs::symlink_metadata(&cursor)
                        && meta.file_type().is_symlink()
                    {
                        return None;
                    }
                }
            }
        }
        if !self.allowed_roots.is_empty() {
            let mut existing = cursor.clone();
            let mut tail: Vec<std::ffi::OsString> = Vec::new();
            while !existing.exists() {
                let name = existing.file_name()?.to_os_string();
                tail.push(name);
                if !existing.pop() {
                    return None;
                }
            }
            let mut canonical = fs::canonicalize(&existing).ok()?;
            for part in tail.into_iter().rev() {
                canonical.push(part);
            }
            if !self
                .allowed_roots
                .iter()
                .any(|root| canonical.starts_with(root))
            {
                return None;
            }
            return Some(canonical);
        }
        Some(cursor)
    }

    pub fn read_bounded(&self, raw: &str, at_most: usize) -> Option<Vec<u8>> {
        let path = self.validate_path(raw)?;
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            return None;
        }
        let limit = (at_most as u64).min(MAX_API_DISK_BYTES);
        let file = File::open(&path).ok()?;
        let mut out = Vec::new();
        file.take(limit.saturating_add(1))
            .read_to_end(&mut out)
            .ok()?;
        if out.len() as u64 > limit {
            return None;
        }
        Some(out)
    }

    pub fn write_atomic(&self, raw: &str, bytes: &[u8]) -> bool {
        if bytes.len() as u64 > MAX_API_DISK_BYTES {
            return false;
        }
        let Some(path) = self.validate_path(raw) else {
            return false;
        };
        if let Ok(meta) = fs::symlink_metadata(&path)
            && (meta.file_type().is_symlink() || meta.is_dir())
        {
            return false;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err() {
            return false;
        }
        if !self.allowed_roots.is_empty() {
            let Ok(canonical_parent) = fs::canonicalize(parent) else {
                return false;
            };
            if !self
                .allowed_roots
                .iter()
                .any(|root| canonical_parent.starts_with(root))
            {
                return false;
            }
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let pid = std::process::id();
        let mut temp_path: Option<PathBuf> = None;
        let mut temp_file: Option<File> = None;
        for _ in 0..16 {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(".{file_name}.hikari-tmp-{pid}-{seq}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(f) => {
                    temp_path = Some(candidate);
                    temp_file = Some(f);
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return false,
            }
        }
        let (Some(temp_path), Some(mut file)) = (temp_path, temp_file) else {
            return false;
        };
        if file.write_all(bytes).is_err() || file.sync_all().is_err() {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            return false;
        }
        drop(file);
        if fs::rename(&temp_path, &path).is_ok() {
            return true;
        }
        #[cfg(windows)]
        {
            if path.exists()
                && fs::remove_file(&path).is_ok()
                && fs::rename(&temp_path, &path).is_ok()
            {
                return true;
            }
        }
        let _ = fs::remove_file(&temp_path);
        false
    }
}

impl FileHost for SafeDisk {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        self.read_bounded(path, at_most)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        self.write_atomic(path, bytes)
    }
}

impl ReviewDisk for SafeDisk {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.read_bounded(path, MAX_API_DISK_BYTES as usize)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        self.write_atomic(path, bytes)
    }

    fn remove(&mut self, path: &str) -> bool {
        let Some(validated) = self.validate_path(path) else {
            return false;
        };
        match fs::symlink_metadata(&validated) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
                fs::remove_file(&validated).is_ok()
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
            _ => false,
        }
    }
}

/// Pure-L0 dummy video state backing [`MediaHost`] and [`RenderHost`] queries.
#[derive(Debug, Clone, Default)]
pub struct DummyMediaHost {
    video: Option<DummyVideoSpec>,
    subtitle_updates: u64,
}

#[derive(Debug, Clone)]
struct DummyVideoSpec {
    fps: f64,
    frames: u64,
    width: u32,
    height: u32,
    rgb: [u8; 3],
}

impl DummyMediaHost {
    pub fn open_dummy(&mut self, spec: &str) -> bool {
        let Some(rest) = spec.strip_prefix("?dummy:") else {
            return false;
        };
        let parts: Vec<&str> = rest.split(':').collect();
        if parts.len() < 7 {
            return false;
        }
        let (Ok(fps), Ok(frames), Ok(width), Ok(height), Ok(r), Ok(g), Ok(b)) = (
            parts[0].parse::<f64>(),
            parts[1].parse::<u64>(),
            parts[2].parse::<u32>(),
            parts[3].parse::<u32>(),
            parts[4].parse::<u8>(),
            parts[5].parse::<u8>(),
            parts[6].parse::<u8>(),
        ) else {
            return false;
        };
        if !fps.is_finite() || fps <= 0.0 || width == 0 || height == 0 || frames == 0 {
            return false;
        }
        self.video = Some(DummyVideoSpec {
            fps,
            frames,
            width,
            height,
            rgb: [r, g, b],
        });
        true
    }

    pub fn fps(&self) -> f64 {
        self.video.as_ref().map(|v| v.fps).unwrap_or(25.0)
    }

    pub fn subtitle_updates(&self) -> u64 {
        self.subtitle_updates
    }

    fn note_subtitle_update(&mut self) {
        if self.video.is_some() {
            self.subtitle_updates = self.subtitle_updates.saturating_add(1);
        }
    }
}

impl MediaHost for DummyMediaHost {
    fn video_open(&self) -> bool {
        self.video.is_some()
    }

    fn video_size(&self) -> (u32, u32) {
        self.video
            .as_ref()
            .map(|v| (v.width, v.height))
            .unwrap_or((0, 0))
    }

    fn frame_count(&self) -> u64 {
        self.video.as_ref().map(|v| v.frames).unwrap_or(0)
    }

    fn frame_bgra(&mut self, frame: u64, _with_subtitles: bool) -> Option<Vec<u8>> {
        let video = self.video.as_ref()?;
        if frame >= video.frames {
            return None;
        }
        let pixel_count = (video.width as usize).checked_mul(video.height as usize)?;
        let byte_len = pixel_count.checked_mul(4)?;
        let mut buf = Vec::with_capacity(byte_len);
        let bgra = [video.rgb[2], video.rgb[1], video.rgb[0], 255u8];
        for _ in 0..pixel_count {
            buf.extend_from_slice(&bgra);
        }
        Some(buf)
    }
}

struct DummyRenderHost {
    fps: f64,
}

impl RenderHost for DummyRenderHost {
    fn render(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        frame: u64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        let stride = (width as usize).checked_mul(4)?;
        let total_bytes = stride.checked_mul(height as usize)?;
        let mut pixels = vec![0u8; total_bytes];
        let t_ms = ((frame as f64) * 1000.0 / self.fps).round() as i64;
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut any = false;

        for line in subtitle_doc.lines() {
            let start_ms = line.start.value.microseconds() / 1000;
            let end_ms = line.end.value.microseconds() / 1000;
            if t_ms < start_ms || t_ms >= end_ms {
                continue;
            }
            let Ok(text) = std::str::from_utf8(&line.text) else {
                continue;
            };
            let (Some((pos_x, pos_y)), Some((bx0, by0, bx1, by1))) =
                (parse_pos_tag(text), parse_drawing_box(text))
            else {
                continue;
            };
            let x0 = (pos_x + bx0).floor().max(0.0).min(width as f64) as u32;
            let y0 = (pos_y + by0).floor().max(0.0).min(height as f64) as u32;
            let x1 = (pos_x + bx1).ceil().max(0.0).min(width as f64) as u32;
            let y1 = (pos_y + by1).ceil().max(0.0).min(height as f64) as u32;
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            any = true;
            min_x = min_x.min(x0);
            min_y = min_y.min(y0);
            max_x = max_x.max(x1);
            max_y = max_y.max(y1);
            for y in y0..y1 {
                for x in x0..x1 {
                    let off = (y as usize) * stride + (x as usize) * 4;
                    if let Some(px) = pixels.get_mut(off..off + 4) {
                        px.copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
        }

        let bounds = if any {
            Some(PixelRect {
                x: i32::try_from(min_x).ok()?,
                y: i32::try_from(min_y).ok()?,
                width: i32::try_from(max_x.saturating_sub(min_x)).ok()?,
                height: i32::try_from(max_y.saturating_sub(min_y)).ok()?,
            })
        } else {
            None
        };
        Some(OverlayFrame {
            width,
            height,
            stride,
            pixels,
            empty: !any,
            bounds,
        })
    }
}

fn parse_pos_tag(text: &str) -> Option<(f64, f64)> {
    let idx = text.find("\\pos(")?;
    let rest = &text[idx + 5..];
    let end = rest.find(')')?;
    let (xs, ys) = rest[..end].split_once(',')?;
    Some((xs.trim().parse().ok()?, ys.trim().parse().ok()?))
}

fn parse_drawing_box(text: &str) -> Option<(f64, f64, f64, f64)> {
    let close = text.find('}')?;
    if !text[..close].contains("\\p1") {
        return None;
    }
    let body = &text[close + 1..];
    let mut nums = Vec::new();
    for token in body.split_whitespace() {
        if let Ok(v) = token.parse::<f64>()
            && v.is_finite()
        {
            nums.push(v);
        }
    }
    if nums.len() < 4 {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut i = 0;
    while i + 1 < nums.len() {
        let x = nums[i];
        let y = nums[i + 1];
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
        i += 2;
    }
    (min_x < max_x && min_y < max_y).then_some((min_x, min_y, max_x, max_y))
}

struct HostWorld {
    documents: BTreeMap<DocumentId, DocumentSession>,
    doc_titles: BTreeMap<DocumentId, String>,
    doc_paths: BTreeMap<DocumentId, Option<String>>,
    active_doc: Option<DocumentId>,
    panels: Vec<PanelState>,
    ai_off: bool,
    project: Option<ProjectState>,
    disk: SafeDisk,
    review: Arc<ReviewController>,
    media: DummyMediaHost,
    pending_events: Vec<PendingEvent>,
}

enum PendingEvent {
    DocumentChanged(DocumentId),
    SelectionChanged(DocumentId),
    CommandRan(String, bool),
    PanelChanged(String),
}

impl HostWorld {
    fn relative_project_path(project: Option<&ProjectState>, full: &str) -> String {
        if let Some(proj) = project {
            let root = Path::new(&proj.root);
            let p = Path::new(full);
            if let Ok(rel) = p.strip_prefix(root) {
                return rel.to_string_lossy().replace('\\', "/");
            }
            if let Ok(canon_root) = fs::canonicalize(root) {
                if let Ok(rel) = p.strip_prefix(&canon_root) {
                    return rel.to_string_lossy().replace('\\', "/");
                }
                let mut existing = p.to_path_buf();
                let mut tail: Vec<std::ffi::OsString> = Vec::new();
                while !existing.exists() {
                    let Some(name) = existing.file_name() else {
                        break;
                    };
                    tail.push(name.to_os_string());
                    if !existing.pop() {
                        break;
                    }
                }
                if let Ok(mut canon_path) = fs::canonicalize(&existing) {
                    for part in tail.into_iter().rev() {
                        canon_path.push(part);
                    }
                    if let Ok(rel) = canon_path.strip_prefix(&canon_root) {
                        return rel.to_string_lossy().replace('\\', "/");
                    }
                }
            }
        }
        Path::new(full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| full.to_owned())
    }
}

impl DocumentHost for HostWorld {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.documents
            .keys()
            .map(|&id| WorkspaceDocument {
                id,
                title: self
                    .doc_titles
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| format!("Document {}", id.0)),
                path: self.doc_paths.get(&id).cloned().flatten(),
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.active_doc
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.documents.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.documents.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(session) = self.documents.get_mut(&document) else {
            return false;
        };
        let changed = session.set_selection(selection);
        if changed {
            self.pending_events
                .push(PendingEvent::SelectionChanged(document));
        }
        true
    }

    fn committed(&mut self, document: DocumentId) {
        self.media.note_subtitle_update();
        self.pending_events
            .push(PendingEvent::DocumentChanged(document));
    }
}

impl CommandHost for HostWorld {
    fn list_commands(&self) -> Vec<String> {
        hotkey_actions()
            .iter()
            .filter(|action| !(self.ai_off && is_ai_command(action.symbol)))
            .map(|action| action.symbol.to_owned())
            .collect()
    }

    fn state(&self, command: &str) -> Option<CommandState> {
        if self.ai_off && is_ai_command(command) {
            return None;
        }
        let id = hotkey_id_of(command)?;
        let action = hotkey_actions().iter().find(|a| a.symbol == command)?;
        let hw = hotkey_window_of(id);
        let key_text = default_hotkey(HotkeyKey { id, window: hw });
        let keys = if key_text.is_empty() {
            Vec::new()
        } else {
            vec![key_text.to_owned()]
        };
        let enabled = match command {
            "GLOBAL_UNDO" => self
                .active_doc
                .and_then(|d| self.documents.get(&d))
                .is_some_and(DocumentSession::can_undo),
            "GLOBAL_REDO" => self
                .active_doc
                .and_then(|d| self.documents.get(&d))
                .is_some_and(DocumentSession::can_redo),
            _ => true,
        };
        let window = match hw {
            HotkeyWindow::Global => "global",
            HotkeyWindow::Grid => "grid",
            HotkeyWindow::Editor => "editor",
            HotkeyWindow::Video => "video",
            HotkeyWindow::Audio => "audio",
            HotkeyWindow::NodeGraph => "node_graph",
        };
        Some(CommandState {
            name: action.symbol.to_owned(),
            window: window.to_owned(),
            enabled,
            disabled_reason: String::new(),
            keys,
        })
    }

    fn run(&mut self, command: &str) -> bool {
        if self.ai_off && is_ai_command(command) {
            return false;
        }
        let ok = match command {
            "GLOBAL_UNDO" => {
                if let Some(doc_id) = self.active_doc
                    && let Some(session) = self.documents.get_mut(&doc_id)
                {
                    let undone = session.undo();
                    if undone {
                        self.pending_events
                            .push(PendingEvent::DocumentChanged(doc_id));
                    }
                    undone
                } else {
                    false
                }
            }
            "GLOBAL_REDO" => {
                if let Some(doc_id) = self.active_doc
                    && let Some(session) = self.documents.get_mut(&doc_id)
                {
                    let redone = session.redo();
                    if redone {
                        self.pending_events
                            .push(PendingEvent::DocumentChanged(doc_id));
                    }
                    redone
                } else {
                    false
                }
            }
            _ => hotkey_id_of(command).is_some(),
        };
        self.pending_events
            .push(PendingEvent::CommandRan(command.to_owned(), ok));
        ok
    }
}

impl PanelHost for HostWorld {
    fn panels(&self) -> Vec<PanelState> {
        self.panels
            .iter()
            .filter(|p| !(self.ai_off && p.id == "Review"))
            .cloned()
            .collect()
    }

    fn set_open(&mut self, panel: &str, open: bool) -> bool {
        if self.ai_off && panel == "Review" {
            return false;
        }
        let Some(slot) = self.panels.iter_mut().find(|p| p.id == panel) else {
            return false;
        };
        slot.open = open;
        self.pending_events
            .push(PendingEvent::PanelChanged(panel.to_owned()));
        true
    }

    fn focus(&mut self, panel: &str) -> bool {
        if self.ai_off && panel == "Review" {
            return false;
        }
        if !self.panels.iter().any(|p| p.id == panel) {
            return false;
        }
        for slot in &mut self.panels {
            slot.focused = slot.id == panel;
            if slot.focused {
                slot.open = true;
            }
        }
        self.pending_events
            .push(PendingEvent::PanelChanged(panel.to_owned()));
        true
    }
}

/// Pure-L0 runtime wiring [`hikari_api::Api`], [`DocumentSession`], [`ReviewController`],
/// [`SafeDisk`], hotkeys, panels, and API events.
pub struct ApiHostRuntime {
    api: Api,
    world: HostWorld,
    heard: Arc<Mutex<Vec<ApiEvent>>>,
}

impl ApiHostRuntime {
    pub fn new(document: DocumentId, session: DocumentSession) -> Self {
        let mut api = Api::new();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let heard_sink = Arc::clone(&heard);
        let events: BTreeSet<String> = [
            "document.changed",
            "selection.changed",
            "command.ran",
            "panel.changed",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let observer = Caller {
            id: String::from("host.observer"),
            label: String::from("Host Observer"),
            all_documents: true,
            ..Caller::default()
        };
        api.subscribe(
            &observer,
            events,
            Box::new(move |ev: &ApiEvent| {
                let mut g = heard_sink.lock().unwrap_or_else(|e| e.into_inner());
                g.push(ev.clone());
            }),
        );

        let mut documents = BTreeMap::new();
        documents.insert(document, session);
        let mut doc_titles = BTreeMap::new();
        doc_titles.insert(document, String::from("episode.ass"));

        let panels = vec![
            PanelState {
                id: String::from("Grid"),
                title: String::from("Grid"),
                open: true,
                floating: false,
                focused: false,
            },
            PanelState {
                id: String::from("Log"),
                title: String::from("Log"),
                open: false,
                floating: false,
                focused: false,
            },
            PanelState {
                id: String::from("Review"),
                title: String::from("Review"),
                open: false,
                floating: false,
                focused: false,
            },
        ];

        Self {
            api,
            world: HostWorld {
                documents,
                doc_titles,
                doc_paths: BTreeMap::new(),
                active_doc: Some(document),
                panels,
                ai_off: false,
                project: None,
                disk: SafeDisk::new(),
                review: Arc::new(ReviewController::new()),
                media: DummyMediaHost::default(),
                pending_events: Vec::new(),
            },
            heard,
        }
    }

    pub fn allow_disk_root(&mut self, root: &Path) -> bool {
        self.world.disk.allow_root(root)
    }

    pub fn set_project(&mut self, name: impl Into<String>, root: &Path) {
        self.world.disk.allow_root(root);
        self.world.project = Some(ProjectState {
            name: name.into(),
            root: root.to_string_lossy().into_owned(),
            has_project_file: true,
        });
    }

    pub fn grant_file(&mut self, caller_id: &str, path: &Path, writable: bool) -> String {
        if let Some(parent) = path.parent() {
            let _ = self.world.disk.allow_root(parent);
        }
        self.api
            .grant_file(caller_id, &path.to_string_lossy(), writable)
    }

    pub fn open_dummy_video(&mut self, spec: &str) -> bool {
        self.world.media.open_dummy(spec)
    }

    pub fn video_subtitle_updates(&self) -> u64 {
        self.world.media.subtitle_updates()
    }

    pub fn call(&mut self, caller: &Caller, operation: &str, params: Value) -> ApiResult {
        self.world.pending_events.clear();
        let result = call_with_world(&mut self.api, &mut self.world, caller, operation, params);
        let events = std::mem::take(&mut self.world.pending_events);
        self.flush_events(events);
        result
    }

    fn flush_events(&mut self, events: Vec<PendingEvent>) {
        for ev in events {
            match ev {
                PendingEvent::DocumentChanged(doc) => {
                    let mut host = ApiHost {
                        documents: Some(&mut self.world),
                        ..ApiHost::default()
                    };
                    self.api.document_changed(&mut host, doc);
                }
                PendingEvent::SelectionChanged(doc) => {
                    let host = ApiHost {
                        documents: Some(&mut self.world),
                        ..ApiHost::default()
                    };
                    self.api.selection_changed(&host, doc);
                }
                PendingEvent::CommandRan(command, ok) => {
                    self.api.command_ran(&command, ok);
                }
                PendingEvent::PanelChanged(panel) => {
                    let host = ApiHost {
                        panels: Some(&mut self.world),
                        ..ApiHost::default()
                    };
                    self.api.panel_changed(&host, &panel);
                }
            }
        }
    }

    pub fn heard_event(&self, name: &str) -> bool {
        let g = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        g.iter().any(|e| e.name == name)
    }

    pub fn clear_heard(&mut self) {
        let mut g = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        g.clear();
    }

    pub fn trigger_user_command(&mut self, command: &str) -> bool {
        let ok = self.world.run(command);
        let events = std::mem::take(&mut self.world.pending_events);
        self.flush_events(events);
        ok
    }

    pub fn move_active_line(&mut self, document: DocumentId, line: LineId) -> bool {
        let ok = self.world.select(document, Selection::single(line));
        let events = std::mem::take(&mut self.world.pending_events);
        self.flush_events(events);
        ok
    }

    pub fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.world.documents.get(&document)
    }

    pub fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.world.documents.get_mut(&document)
    }

    pub fn review(&self) -> &ReviewController {
        &self.world.review
    }

    pub fn set_ai_off(&mut self, off: bool) {
        self.world.ai_off = off;
        self.world.review.set_ai_off(off);
    }

    pub fn review_menu_shown(&self) -> bool {
        !self.world.ai_off
    }

    pub fn built_in_docks(&self) -> Vec<String> {
        self.world.panels().into_iter().map(|p| p.id).collect()
    }

    pub fn panel_open(&self, id: &str) -> bool {
        self.world
            .panels
            .iter()
            .find(|p| p.id == id)
            .is_some_and(|p| p.open && !(self.world.ai_off && p.id == "Review"))
    }

    pub fn accel_of(&self, symbol: &str) -> String {
        if self.world.ai_off && is_ai_command(symbol) {
            return String::new();
        }
        let Some(id) = hotkey_id_of(symbol) else {
            return String::new();
        };
        let window = hotkey_window_of(id);
        default_hotkey(HotkeyKey { id, window }).to_owned()
    }

    pub fn global_shortcut_symbols(&self) -> Vec<String> {
        hotkey_actions()
            .iter()
            .filter(|a| hotkey_window_of(a.id) == HotkeyWindow::Global)
            .filter(|a| !(self.world.ai_off && is_ai_command(a.symbol)))
            .map(|a| a.symbol.to_owned())
            .collect()
    }

    pub fn hotkey_option_names(&self) -> Vec<String> {
        hotkey_actions()
            .iter()
            .filter(|a| !(self.world.ai_off && is_ai_command(a.symbol)))
            .filter_map(|a| hotkey_name(a.id).map(str::to_owned))
            .collect()
    }

    pub fn waiting(&self, document: DocumentId) -> usize {
        let Some(session) = self.world.documents.get(&document) else {
            return 0;
        };
        self.world.review.waiting(document, session.document())
    }

    pub fn status_review_text(&self, document: DocumentId) -> String {
        let Some(session) = self.world.documents.get(&document) else {
            return String::new();
        };
        self.world.review.status_text(document, session.document())
    }

    pub fn review_state(&self, document: DocumentId, line: LineId) -> ReviewLineState {
        let Some(session) = self.world.documents.get(&document) else {
            return ReviewLineState::None;
        };
        self.world
            .review
            .review_state(document, session.document(), line)
    }

    pub fn current_line_review(
        &self,
        document: DocumentId,
        line: LineId,
    ) -> Option<CurrentLineReview> {
        let session = self.world.documents.get(&document)?;
        self.world
            .review
            .current_line_review(document, session.document(), line)
    }

    pub fn turns(&self, document: DocumentId) -> Vec<ReviewTurnSummary> {
        let Some(session) = self.world.documents.get(&document) else {
            return Vec::new();
        };
        self.world.review.turns(document, session.document())
    }

    pub fn file_rows(&self) -> Vec<ReviewFileRow> {
        self.world.review.file_rows(&self.world.disk)
    }

    pub fn keep_file(&mut self, id: u64, force: bool) -> KeepFileResult {
        self.world.review.keep_file(id, &mut self.world.disk, force)
    }

    pub fn undo_file(&mut self, id: u64) -> bool {
        self.world.review.undo_file(id)
    }

    pub fn keep_line(&mut self, document: DocumentId, line: LineId) {
        if let Some(session) = self.world.documents.get(&document) {
            self.world
                .review
                .keep_line(document, session.document(), line);
        }
    }

    pub fn undo_line(
        &mut self,
        document: DocumentId,
        line: LineId,
        force: bool,
    ) -> Result<bool, CommandRefusal> {
        let Some(session) = self.world.documents.get_mut(&document) else {
            return Ok(false);
        };
        self.world.review.undo_line(document, session, line, force)
    }

    pub fn undo_change(
        &mut self,
        document: DocumentId,
        change: u64,
        force: bool,
    ) -> Result<bool, CommandRefusal> {
        let Some(session) = self.world.documents.get_mut(&document) else {
            return Ok(false);
        };
        if !force
            && self
                .world
                .review
                .change_edited_since(document, session.document(), change)
                > 0
        {
            return Ok(false);
        }
        self.world
            .review
            .undo(document, session, Some(change), None, force)
    }

    pub fn keep_all(&mut self, document: DocumentId, force: bool) -> Vec<String> {
        let Some(session) = self.world.documents.get(&document) else {
            return Vec::new();
        };
        self.world
            .review
            .keep_all(document, session.document(), &mut self.world.disk, force)
    }

    pub fn undo_all(&mut self, document: DocumentId, force: bool) -> Result<bool, CommandRefusal> {
        let Some(session) = self.world.documents.get_mut(&document) else {
            return Ok(false);
        };
        self.world.review.undo_all(document, session, force)
    }

    pub fn checkpoint(&self, turn: u64) -> CheckpointSummary {
        self.world
            .review
            .checkpoint(turn, &self.world.documents, &self.world.disk)
    }

    pub fn restore(&mut self, turn: u64, force: bool) -> Result<Vec<String>, CommandRefusal> {
        let stayed = self.world.review.restore(
            turn,
            &mut self.world.documents,
            &mut self.world.disk,
            force,
        )?;
        Ok(stayed)
    }

    pub fn staged_files_quit_prompt(&self) -> Option<StagedFilesPrompt> {
        self.world.review.staged_files_quit_prompt()
    }
}

fn call_with_world(
    api: &mut Api,
    world: &mut HostWorld,
    caller: &Caller,
    operation: &str,
    params: Value,
) -> ApiResult {
    if operation == "document.apply" {
        struct ApplyReview<'a> {
            review: &'a ReviewController,
        }
        impl AiReviewHost for ApplyReview<'_> {
            fn stage_file_write(&mut self, _path: &str, _bytes: &[u8]) -> Result<Value, String> {
                Err(String::from("unexpected file write during document.apply"))
            }
            fn stage_document_edit(
                &mut self,
                _document: DocumentId,
                _edits: &Value,
                _summary: &str,
            ) -> Result<Value, String> {
                Ok(json!({ "staged": true }))
            }
            fn record_document_edit(
                &mut self,
                document: DocumentId,
                caller_id: &str,
                caller_label: &str,
                name: &str,
                before: &SubtitleDocument,
                previous: ContentId,
                session: &DocumentSession,
            ) {
                self.review.record(
                    document,
                    caller_id,
                    caller_label,
                    name,
                    before,
                    previous,
                    session,
                );
            }
        }
        let review_ref = Arc::clone(&world.review);
        let mut review_adapter = ApplyReview {
            review: &review_ref,
        };
        let mut host = ApiHost {
            documents: Some(world),
            review: Some(&mut review_adapter),
            ..ApiHost::default()
        };
        return api.call(&mut host, caller, operation, &params);
    }

    if operation.starts_with("files.") {
        struct FilesReview<'a> {
            review: &'a ReviewController,
            disk: &'a SafeDisk,
            project: Option<ProjectState>,
            caller: Caller,
        }
        impl AiReviewHost for FilesReview<'_> {
            fn stage_file_write(&mut self, path: &str, bytes: &[u8]) -> Result<Value, String> {
                let before = self.disk.read_bounded(path, MAX_API_DISK_BYTES as usize);
                let shown = HostWorld::relative_project_path(self.project.as_ref(), path);
                let id = self.review.stage_file(
                    &self.caller.id,
                    &self.caller.label,
                    path.to_owned(),
                    shown,
                    before,
                    bytes.to_vec(),
                );
                Ok(json!({
                    "written": bytes.len(),
                    "staged": true,
                    "file": id,
                }))
            }
            fn stage_document_edit(
                &mut self,
                _document: DocumentId,
                _edits: &Value,
                _summary: &str,
            ) -> Result<Value, String> {
                Ok(json!({ "staged": true }))
            }
        }
        struct StaticProject(Option<ProjectState>);
        impl ProjectHost for StaticProject {
            fn project(&self) -> Option<ProjectState> {
                self.0.clone()
            }
            fn ai_exclude(&self, _project_root: &str) -> Vec<String> {
                Vec::new()
            }
        }

        let review_ref = Arc::clone(&world.review);
        let disk_ro = world.disk.clone();
        let proj = StaticProject(world.project.clone());
        let mut review_adapter = FilesReview {
            review: &review_ref,
            disk: &disk_ro,
            project: world.project.clone(),
            caller: caller.clone(),
        };
        let mut host = ApiHost {
            files: Some(&mut world.disk),
            review: Some(&mut review_adapter),
            project: Some(&proj),
            ..ApiHost::default()
        };
        return api.call(&mut host, caller, operation, &params);
    }

    if operation.starts_with("commands.") {
        let mut host = ApiHost {
            commands: Some(world),
            ..ApiHost::default()
        };
        return api.call(&mut host, caller, operation, &params);
    }

    if operation.starts_with("panels.") {
        let mut host = ApiHost {
            panels: Some(world),
            ..ApiHost::default()
        };
        return api.call(&mut host, caller, operation, &params);
    }

    if operation.starts_with("selection.") || operation.starts_with("document.") {
        let mut host = ApiHost {
            documents: Some(world),
            ..ApiHost::default()
        };
        return api.call(&mut host, caller, operation, &params);
    }

    if operation.starts_with("video.") || operation.starts_with("audio.") {
        let mut media_slot = world.media.clone();
        let mut render_slot = DummyRenderHost {
            fps: media_slot.fps(),
        };
        let mut host = ApiHost {
            documents: Some(world),
            media: Some(&mut media_slot),
            render: Some(&mut render_slot),
            ..ApiHost::default()
        };
        return api.call(&mut host, caller, operation, &params);
    }

    let mut host = ApiHost {
        documents: Some(world),
        ..ApiHost::default()
    };
    api.call(&mut host, caller, operation, &params)
}
