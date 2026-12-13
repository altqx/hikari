use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use gpui::{
    Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
};
use hikari_ass::{Loaded, load_ass};
use hikari_document::{
    Command, DEFAULT_ASS_SCRIPT, DocumentId, DocumentSession, DocumentStore, SaveCompletion,
    SaveError, SavePlan, Selection, SharedLine, SubtitleDocument,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::colour_to_rgba;
use hikari_subtitle::{Document, DocumentTime, Line, LineId, SubtitleFormat, TimeField};
use hikari_task_pool::TaskPool;
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_workspace::Workspace;

use crate::tab_bar::to_native_path;

const MAX_READ_BYTES: u64 = 16 * 1024 * 1024;
const GENERATOR_VERSION: &[u8] = b"0.1.0-beta.7";

fn read_bounded_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() as u64 <= limit).then_some(buf)
}

/// Callback invoked off the UI thread when a burst of document/media closes settles.
pub type FreedMemoryHook = Arc<dyn Fn() + Send + Sync + 'static>;

/// Debounced freed-memory reclaimer that coalesces close bursts and runs off the UI thread.
pub struct FreedMemoryReclaimer {
    pool: Arc<TaskPool>,
    settle_delay: Duration,
    hook: Arc<Mutex<Option<FreedMemoryHook>>>,
    generation: Arc<AtomicU64>,
    pending: Arc<AtomicBool>,
}

impl FreedMemoryReclaimer {
    pub fn new(pool: Arc<TaskPool>, settle_delay: Duration) -> Self {
        Self {
            pool,
            settle_delay,
            hook: Arc::new(Mutex::new(None)),
            generation: Arc::new(AtomicU64::new(0)),
            pending: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_hook(&self, hook: Option<FreedMemoryHook>) {
        if let Ok(mut guard) = self.hook.lock() {
            *guard = hook;
        }
    }

    pub fn schedule(&self) {
        let target_gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let delay = self.settle_delay;
        let generation = Arc::clone(&self.generation);
        let pending = Arc::clone(&self.pending);
        let hook = Arc::clone(&self.hook);
        self.pool.submit(move || {
            let mut observed = target_gen;
            loop {
                if !delay.is_zero() {
                    thread::sleep(delay);
                }
                let latest = generation.load(Ordering::Acquire);
                if latest == observed {
                    pending.store(false, Ordering::Release);
                    let after = generation.load(Ordering::Acquire);
                    if after != latest {
                        if pending.swap(true, Ordering::AcqRel) {
                            return;
                        }
                        observed = after;
                        continue;
                    }
                    let cb = hook.lock().ok().and_then(|g| g.clone());
                    if let Some(cb) = cb {
                        cb();
                    }
                    return;
                }
                observed = latest;
            }
        });
    }

    pub fn wait_idle(&self) {
        self.pool.wait_idle();
    }
}

/// Reason a close review was initiated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloseReason {
    Close,
    Quit,
    New,
}

/// One dirty document row presented in the unsaved-changes review dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReviewDocumentRow {
    pub id: DocumentId,
    pub title: String,
    pub untitled: bool,
    pub folder_label: String,
    pub choose_file_visible: bool,
    pub format: SubtitleFormat,
    pub save: bool,
    pub chosen_path: Option<PathBuf>,
}

/// User decision for one reviewed document row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloseDecision {
    pub id: DocumentId,
    pub save: bool,
    pub path: Option<PathBuf>,
}

/// Single-document close prompt (`closeQuestion` dialog).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SingleCloseQuestion {
    pub visible: bool,
    pub title: String,
    pub text: String,
}

/// Multi-document close review dialog (`closeReview` dialog).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MultiCloseReview {
    pub visible: bool,
    pub title: String,
    pub text: String,
    pub count_text: String,
    pub save_and_close_label: String,
    pub without_saving_label: String,
    pub rows: Vec<ReviewDocumentRow>,
}

/// Save As file picker state driven by the close review flow.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReviewSaveAsPicker {
    pub visible: bool,
    pub title: String,
    pub row_index: Option<usize>,
    pub selected_file: Option<PathBuf>,
    pub continue_on_accept: bool,
}

/// Confirmation message box shown when converting a non-ASS file to `.ass` during close review.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ConvertToAssPrompt {
    pub visible: bool,
    pub title: String,
    pub text: String,
    pub row_index: Option<usize>,
    pub target_path: Option<PathBuf>,
}

/// One staged or suggested Kanji Timer pair for a document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KanjiTimerPair {
    pub source_line: LineId,
    pub kanji_line: LineId,
    pub source_text: String,
    pub kanji_text: String,
    pub status: KanjiPairStatus,
}

/// Pairing status for a Kanji Timer entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KanjiPairStatus {
    Suggested,
    Accepted,
}

impl KanjiPairStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Suggested => "suggested",
            Self::Accepted => "accepted",
        }
    }
}

#[derive(Clone, Debug)]
struct PendingKanjiDoc {
    pairs: Vec<KanjiTimerPair>,
}

/// Lightweight Kanji Timer pending-pair coordinator bridged into close review.
#[derive(Clone, Debug)]
pub struct KanjiTimerBridge {
    open: bool,
    suggest: bool,
    multi: bool,
    active_doc: Option<DocumentId>,
    by_doc: BTreeMap<DocumentId, PendingKanjiDoc>,
}

impl Default for KanjiTimerBridge {
    fn default() -> Self {
        Self {
            open: false,
            suggest: true,
            multi: false,
            active_doc: None,
            by_doc: BTreeMap::new(),
        }
    }
}

impl KanjiTimerBridge {
    pub fn suggest(&self) -> bool {
        self.suggest
    }

    pub fn set_suggest(&mut self, value: bool) {
        self.suggest = value;
    }

    pub fn multi(&self) -> bool {
        self.multi
    }

    pub fn set_multi(&mut self, value: bool) {
        self.multi = value;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn pending(&self) -> usize {
        self.by_doc
            .values()
            .map(|doc| {
                doc.pairs
                    .iter()
                    .filter(|p| p.status == KanjiPairStatus::Accepted)
                    .count()
            })
            .sum()
    }

    pub fn pending_for(&self, id: DocumentId) -> usize {
        self.by_doc.get(&id).map_or(0, |doc| {
            doc.pairs
                .iter()
                .filter(|p| p.status == KanjiPairStatus::Accepted)
                .count()
        })
    }

    pub fn pairs(&self) -> Vec<KanjiTimerPair> {
        self.active_doc
            .and_then(|id| self.by_doc.get(&id))
            .map(|doc| doc.pairs.clone())
            .unwrap_or_default()
    }

    fn refresh_for(&mut self, id: DocumentId, session: &DocumentSession) {
        self.active_doc = Some(id);
        let existing_accepted: BTreeMap<(LineId, LineId), (String, String)> = self
            .by_doc
            .get(&id)
            .map(|d| {
                d.pairs
                    .iter()
                    .filter(|p| p.status == KanjiPairStatus::Accepted)
                    .map(|p| {
                        (
                            (p.source_line, p.kanji_line),
                            (p.source_text.clone(), p.kanji_text.clone()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
        let mut pairs = Vec::new();
        for src in &lines {
            let src_style = String::from_utf8_lossy(&src.style);
            let src_text = String::from_utf8_lossy(&src.text);
            if !src_text.contains("\\k") {
                continue;
            }
            let expected_kanji_style = format!("{src_style} kanji");
            if let Some(dst) = lines.iter().find(|cand| {
                cand.id != src.id
                    && cand.start.value == src.start.value
                    && cand.end.value == src.end.value
                    && String::from_utf8_lossy(&cand.style) == expected_kanji_style
            }) {
                let dst_text = String::from_utf8_lossy(&dst.text).into_owned();
                if dst_text.contains("\\k") {
                    continue;
                }
                let key = (src.id, dst.id);
                let kept_accepted = existing_accepted
                    .get(&key)
                    .is_some_and(|(s, k)| s == src_text.as_ref() && k == &dst_text);
                if kept_accepted {
                    pairs.push(KanjiTimerPair {
                        source_line: src.id,
                        kanji_line: dst.id,
                        source_text: src_text.into_owned(),
                        kanji_text: dst_text,
                        status: KanjiPairStatus::Accepted,
                    });
                } else if self.suggest {
                    pairs.push(KanjiTimerPair {
                        source_line: src.id,
                        kanji_line: dst.id,
                        source_text: src_text.into_owned(),
                        kanji_text: dst_text,
                        status: KanjiPairStatus::Suggested,
                    });
                }
            }
        }
        self.by_doc.insert(id, PendingKanjiDoc { pairs });
    }

    fn accept_all_active(&mut self) -> usize {
        let Some(id) = self.active_doc else {
            return 0;
        };
        let Some(doc) = self.by_doc.get_mut(&id) else {
            return 0;
        };
        let mut count = 0;
        for pair in &mut doc.pairs {
            pair.status = KanjiPairStatus::Accepted;
            count += 1;
        }
        count
    }

    fn discard_for(&mut self, id: DocumentId) {
        self.by_doc.remove(&id);
    }

    fn apply_pending_to_session(&mut self, id: DocumentId, session: &mut DocumentSession) -> bool {
        let Some(doc) = self.by_doc.remove(&id) else {
            return false;
        };
        let mut applied = false;
        let multi = self.multi;
        for pair in doc
            .pairs
            .into_iter()
            .filter(|p| p.status == KanjiPairStatus::Accepted)
        {
            let Some(current_src) = session.document().line(pair.source_line) else {
                continue;
            };
            let Some(current_dst) = session.document().line(pair.kanji_line) else {
                continue;
            };
            if current_src.text != pair.source_text.as_bytes()
                || current_dst.text != pair.kanji_text.as_bytes()
            {
                continue;
            }
            let rendered = apply_kanji_syllables(&pair.source_text, &pair.kanji_text, multi);
            let target_id = pair.kanji_line;
            let mut touches = BTreeSet::new();
            touches.insert(target_id);
            let cmd = Command::new(
                b"Kanji timer".to_vec(),
                session.revision(),
                touches,
                false,
                move |d| {
                    let Some(line) = d.line(target_id) else {
                        return false;
                    };
                    let mut updated = (**line).clone();
                    updated.text = rendered.into_bytes();
                    updated.edited = true;
                    d.replace_line(SharedLine::new(updated))
                },
            );
            if session.run(cmd).is_ok() {
                applied = true;
            }
        }
        applied
    }
}

fn parse_karaoke_syllables(src: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(open) = rest.find("{\\") {
        let after = &rest[open + 2..];
        let Some(close) = after.find('}') else {
            break;
        };
        let tag = &after[..close];
        let after_tag = &after[close + 1..];
        let next_open = after_tag.find("{\\").unwrap_or(after_tag.len());
        let text = &after_tag[..next_open];
        if let Some(digits) = tag
            .strip_prefix("kf")
            .or_else(|| tag.strip_prefix("ko"))
            .or_else(|| tag.strip_prefix('k'))
            && let Ok(dur) = digits.parse::<u32>()
        {
            out.push((dur, text.to_owned()));
        }
        rest = &after_tag[next_open..];
    }
    out
}

fn apply_kanji_syllables(source: &str, kanji: &str, multi: bool) -> String {
    let syllables = parse_karaoke_syllables(source);
    if syllables.is_empty() {
        return kanji.to_owned();
    }
    let chars: Vec<char> = kanji.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() == 1 {
        let total: u32 = syllables.iter().map(|(d, _)| *d).sum();
        return format!("{{\\k{total}}}{}", chars[0]);
    }
    if multi && syllables.len() > chars.len() {
        let extra = syllables.len() - chars.len();
        let mut out = String::new();
        out.push_str(&format!("{{\\k{}}}{}", syllables[0].0, chars[0]));
        for &(dur, _) in &syllables[1..=extra] {
            out.push_str(&format!("{{\\k{dur}}}#"));
        }
        for (idx, ch) in chars.iter().enumerate().skip(1) {
            let dur = syllables[idx + extra].0;
            out.push_str(&format!("{{\\k{dur}}}{ch}"));
        }
        return out;
    }
    let mut out = String::new();
    let per = syllables.len() / chars.len();
    let rem = syllables.len() % chars.len();
    let mut cursor = 0usize;
    for (idx, ch) in chars.iter().enumerate() {
        let take = per + usize::from(idx < rem);
        let dur: u32 = syllables[cursor..cursor + take]
            .iter()
            .map(|(d, _)| *d)
            .sum();
        cursor += take;
        out.push_str(&format!("{{\\k{dur}}}{ch}"));
    }
    out
}

struct InFlightReviewWrite {
    id: DocumentId,
    expected_revision: u64,
    rx: mpsc::Receiver<SaveCompletion>,
}

struct PendingCloseBatch {
    reason: CloseReason,
    target_docs: Vec<DocumentId>,
    in_flight: Vec<InFlightReviewWrite>,
    discard_docs: Vec<DocumentId>,
    failed_any: bool,
    converting_to_ass: BTreeSet<DocumentId>,
}

/// Dock panel visibility tracked across window close and review cancellation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloseWindowPanels {
    pub video_dock: bool,
    pub audio_dock: bool,
    pub editor_dock: bool,
    pub grid_dock: bool,
}

impl Default for CloseWindowPanels {
    fn default() -> Self {
        Self {
            video_dock: true,
            audio_dock: true,
            editor_dock: true,
            grid_dock: true,
        }
    }
}

impl CloseWindowPanels {
    pub fn all_open(&self) -> bool {
        self.video_dock && self.audio_dock && self.editor_dock && self.grid_dock
    }
}

/// Coordinates close-review dialogs, deferred write acknowledgement, Kanji Timer pending pairs,
/// SRT-to-ASS close conversion prompts, and debounced freed-memory reclamation.
pub struct CloseReviewController {
    i18n: I18n,
    pool: Arc<TaskPool>,
    reclaimer: FreedMemoryReclaimer,
    workspace: Workspace,
    store: DocumentStore,
    kanji: KanjiTimerBridge,
    video_open: bool,
    audio_open: bool,
    window_visible: bool,
    panels: CloseWindowPanels,
    quit_approved: bool,
    active_reason: Option<CloseReason>,
    active_review_docs: Vec<DocumentId>,
    pending_batch: Option<PendingCloseBatch>,
    close_finished_events: Vec<bool>,
    single_question: SingleCloseQuestion,
    multi_review: MultiCloseReview,
    save_as_picker: ReviewSaveAsPicker,
    convert_prompt: ConvertToAssPrompt,
    write_gate: Option<Arc<Mutex<()>>>,
}

impl CloseReviewController {
    pub fn new(i18n: I18n) -> Self {
        Self::with_reclaim_delay(i18n, Duration::from_millis(20))
    }

    pub fn with_reclaim_delay(i18n: I18n, settle_delay: Duration) -> Self {
        let pool = Arc::new(TaskPool::new(2));
        let reclaimer = FreedMemoryReclaimer::new(Arc::clone(&pool), settle_delay);
        let mut store = DocumentStore::new();
        store.set_generator_version(Some(GENERATOR_VERSION.to_vec()));
        Self {
            i18n,
            pool,
            reclaimer,
            workspace: Workspace::new(),
            store,
            kanji: KanjiTimerBridge::default(),
            video_open: false,
            audio_open: false,
            window_visible: true,
            panels: CloseWindowPanels::default(),
            quit_approved: false,
            active_reason: None,
            active_review_docs: Vec::new(),
            pending_batch: None,
            close_finished_events: Vec::new(),
            single_question: SingleCloseQuestion::default(),
            multi_review: MultiCloseReview::default(),
            save_as_picker: ReviewSaveAsPicker::default(),
            convert_prompt: ConvertToAssPrompt::default(),
            write_gate: None,
        }
    }

    pub fn set_freed_memory_hook(&self, hook: Option<FreedMemoryHook>) {
        self.reclaimer.set_hook(hook);
    }

    pub fn set_write_gate(&mut self, gate: Option<Arc<Mutex<()>>>) {
        self.write_gate = gate;
    }

    pub fn wait_reclaimer(&self) {
        self.reclaimer.wait_idle();
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn store(&self) -> &DocumentStore {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut DocumentStore {
        &mut self.store
    }

    pub fn editing_target(&self) -> Option<DocumentId> {
        self.workspace.editing_target()
    }

    pub fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.store.session(id)
    }

    pub fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.store.session_mut(id)
    }

    pub fn target_session(&self) -> Option<&DocumentSession> {
        self.editing_target().and_then(|id| self.store.session(id))
    }

    pub fn target_session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.editing_target()
            .and_then(|id| self.store.session_mut(id))
    }

    pub fn target_untitled(&self) -> bool {
        self.editing_target()
            .is_some_and(|id| self.store.destination(id).is_none())
    }

    pub fn closed_to_home(&self) -> bool {
        self.workspace.editing_target().is_none()
            && self.workspace.documents().is_empty()
            && self.workspace.tabs().is_empty()
    }

    pub fn window_visible(&self) -> bool {
        self.window_visible
    }

    pub fn panels(&self) -> &CloseWindowPanels {
        &self.panels
    }

    pub fn quit_approved(&self) -> bool {
        self.quit_approved
    }

    pub fn close_finished_events(&self) -> &[bool] {
        &self.close_finished_events
    }

    pub fn single_question(&self) -> &SingleCloseQuestion {
        &self.single_question
    }

    pub fn multi_review(&self) -> &MultiCloseReview {
        &self.multi_review
    }

    pub fn save_as_picker(&self) -> &ReviewSaveAsPicker {
        &self.save_as_picker
    }

    pub fn convert_prompt(&self) -> &ConvertToAssPrompt {
        &self.convert_prompt
    }

    pub fn open_video_dummy(&mut self) {
        self.video_open = true;
    }

    pub fn has_video(&self) -> bool {
        self.video_open
    }

    pub fn unload_video(&mut self) -> bool {
        if !self.video_open {
            return false;
        }
        self.video_open = false;
        self.reclaimer.schedule();
        true
    }

    pub fn open_audio_dummy(&mut self) {
        self.audio_open = true;
    }

    pub fn has_audio(&self) -> bool {
        self.audio_open
    }

    pub fn close_audio(&mut self) {
        if !self.audio_open {
            return;
        }
        self.audio_open = false;
        self.reclaimer.schedule();
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) -> Option<DocumentId> {
        let path = path.as_ref().to_path_buf();
        let bytes = read_bounded_bytes(&path, MAX_READ_BYTES)?;
        let is_srt = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("srt"));
        let loaded = if is_srt {
            parse_srt_as_loaded(&bytes)
        } else {
            load_ass(&bytes)
        };
        let staged = hikari_document::StagedOpen {
            path: path.clone(),
            file_bytes: bytes,
            loaded,
            replaces: None,
        };
        let id = self.store.activate(staged).ok()?;
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        self.workspace.add_with_id(id, title, false);
        self.workspace.set_editing_target(id);
        Some(id)
    }

    pub fn add_page(&mut self) -> DocumentId {
        let id = self.store.create_new();
        let title = self.i18n.get("documents-untitled").into_owned();
        self.workspace.add_with_id(id, title, false);
        self.workspace.set_editing_target(id);
        id
    }

    pub fn current_tab(&self) -> Option<usize> {
        let target = self.editing_target()?;
        self.workspace.tabs().iter().position(|&id| id == target)
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        let tabs = self.workspace.tabs();
        let Some(&id) = tabs.get(index) else {
            return false;
        };
        self.workspace.set_editing_target(id)
    }

    pub fn edit_target_first_line(&mut self, text: &str) -> bool {
        let Some(id) = self.editing_target() else {
            return false;
        };
        self.edit_line_at(id, 0, text)
    }

    pub fn edit_line_at(&mut self, doc_id: DocumentId, row: usize, text: &str) -> bool {
        let Some(session) = self.store.session_mut(doc_id) else {
            return false;
        };
        let Some(line_id) = session.document().lines().nth(row).map(|l| l.id) else {
            return false;
        };
        let new_bytes = text.as_bytes().to_vec();
        let mut touches = BTreeSet::new();
        touches.insert(line_id);
        let cmd = Command::new(
            b"Set text".to_vec(),
            session.revision(),
            touches,
            false,
            move |d| {
                let Some(line) = d.line(line_id) else {
                    return false;
                };
                let mut updated = (**line).clone();
                updated.text = new_bytes;
                updated.edited = true;
                d.replace_line(SharedLine::new(updated))
            },
        );
        session.run(cmd).is_ok()
    }

    pub fn close_editing_target(&mut self) -> bool {
        let Some(id) = self.editing_target() else {
            return false;
        };
        self.close_document_now(id)
    }

    fn close_document_now(&mut self, id: DocumentId) -> bool {
        self.kanji.discard_for(id);
        let removed_ws = self.workspace.remove(id);
        let removed_store = self.store.close(id);
        if removed_ws || removed_store {
            self.reclaimer.schedule();
            true
        } else {
            false
        }
    }

    pub fn kanji_open(&mut self) {
        self.kanji.open = true;
        if let Some(id) = self.editing_target()
            && let Some(session) = self.store.session(id)
        {
            self.kanji.refresh_for(id, session);
        }
    }

    pub fn kanji_close(&mut self) {
        self.kanji.open = false;
    }

    pub fn kanji_accept_all(&mut self) -> usize {
        self.kanji.accept_all_active()
    }

    pub fn kanji_pending(&self) -> usize {
        self.kanji.pending()
    }

    pub fn kanji_suggest(&self) -> bool {
        self.kanji.suggest()
    }

    pub fn set_kanji_suggest(&mut self, value: bool) {
        self.kanji.set_suggest(value);
    }

    pub fn kanji_multi(&self) -> bool {
        self.kanji.multi()
    }

    pub fn set_kanji_multi(&mut self, value: bool) {
        self.kanji.set_multi(value);
    }

    pub fn kanji_pairs(&self) -> Vec<KanjiTimerPair> {
        self.kanji.pairs()
    }

    fn is_document_reviewable(&self, id: DocumentId) -> bool {
        let dirty = self.store.session(id).is_some_and(|s| s.is_dirty());
        dirty || self.kanji.pending_for(id) > 0
    }

    fn build_review_row(&self, id: DocumentId) -> ReviewDocumentRow {
        let title = self.workspace.title(id).unwrap_or("").to_owned();
        let dest = self.store.destination(id);
        let untitled = dest.is_none();
        let folder_label = match dest.and_then(Path::parent) {
            Some(parent) => to_native_path(parent),
            None => self.i18n.get("documents-not-saved-yet").into_owned(),
        };
        let format = self
            .store
            .session(id)
            .map_or(SubtitleFormat::Ass, |s| s.parts().format);
        ReviewDocumentRow {
            id,
            title,
            untitled,
            folder_label,
            choose_file_visible: untitled,
            format,
            save: true,
            chosen_path: None,
        }
    }

    pub fn review_close(&mut self, reason: CloseReason) -> Vec<ReviewDocumentRow> {
        let candidates: Vec<DocumentId> = match reason {
            CloseReason::Quit => self.workspace.documents(),
            CloseReason::Close | CloseReason::New => self.editing_target().into_iter().collect(),
        };
        self.active_reason = Some(reason);
        self.active_review_docs = candidates.clone();
        candidates
            .into_iter()
            .filter(|&id| self.is_document_reviewable(id))
            .map(|id| self.build_review_row(id))
            .collect()
    }

    pub fn finish_close(&mut self) {
        let Some(reason) = self.active_reason.take() else {
            return;
        };
        let docs = std::mem::take(&mut self.active_review_docs);
        for id in docs {
            self.close_document_now(id);
        }
        match reason {
            CloseReason::Quit => {
                self.quit_approved = true;
                self.window_visible = false;
            }
            CloseReason::New => {
                self.add_page();
            }
            CloseReason::Close => {}
        }
    }

    pub fn cancel_close(&mut self) {
        self.active_reason = None;
        self.active_review_docs.clear();
        self.single_question = SingleCloseQuestion::default();
        self.multi_review = MultiCloseReview::default();
        self.save_as_picker = ReviewSaveAsPicker::default();
        self.convert_prompt = ConvertToAssPrompt::default();
    }

    pub fn resolve_close(&mut self, decisions: &[CloseDecision]) {
        let reason = self.active_reason.unwrap_or(CloseReason::Close);
        let mut target_docs = self.active_review_docs.clone();
        if target_docs.is_empty() {
            target_docs = decisions.iter().map(|d| d.id).collect();
        }
        let mut in_flight = Vec::new();
        let mut discard_docs = Vec::new();
        let mut failed_any = false;
        let mut converting_to_ass = BTreeSet::new();

        for decision in decisions {
            if !decision.save {
                discard_docs.push(decision.id);
                continue;
            }
            if let Some(session) = self.store.session_mut(decision.id) {
                self.kanji.apply_pending_to_session(decision.id, session);
            }
            let converting = decision.path.as_ref().is_some_and(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ass"))
                    && self
                        .store
                        .session(decision.id)
                        .is_some_and(|s| s.parts().format != SubtitleFormat::Ass)
            });
            if converting {
                converting_to_ass.insert(decision.id);
                if let Some(session) = self.store.session_mut(decision.id) {
                    convert_session_to_ass(session);
                }
            }
            let save_as = decision.path.clone();
            let plan = match self.store.prepare_save(decision.id, save_as, None) {
                Ok(plan) => plan,
                Err(_) => {
                    failed_any = true;
                    continue;
                }
            };
            if let Some(parent) = plan.destination.parent()
                && !parent.as_os_str().is_empty()
                && !parent.is_dir()
            {
                failed_any = true;
                continue;
            }
            let expected_revision = plan.snapshot.revision;
            let rx = match self.start_gated_save(plan) {
                Ok(rx) => rx,
                Err(_) => {
                    failed_any = true;
                    continue;
                }
            };
            in_flight.push(InFlightReviewWrite {
                id: decision.id,
                expected_revision,
                rx,
            });
        }

        if in_flight.is_empty() {
            if failed_any {
                self.close_finished_events.push(false);
                return;
            }
            for id in discard_docs {
                self.close_document_now(id);
            }
            for id in &target_docs {
                if self.store.session(*id).is_some() && !self.is_document_reviewable(*id) {
                    self.close_document_now(*id);
                }
            }
            self.active_reason = None;
            self.active_review_docs.clear();
            if reason == CloseReason::Quit {
                self.quit_approved = true;
                self.window_visible = false;
            } else if reason == CloseReason::New {
                self.add_page();
            }
            self.close_finished_events.push(true);
            return;
        }

        self.pending_batch = Some(PendingCloseBatch {
            reason,
            target_docs,
            in_flight,
            discard_docs,
            failed_any,
            converting_to_ass,
        });
    }

    fn start_gated_save(
        &mut self,
        plan: SavePlan,
    ) -> Result<mpsc::Receiver<SaveCompletion>, hikari_document::SaveRefusal> {
        let Some(gate) = self.write_gate.clone() else {
            let (_permit, rx) = self.store.start_save(&self.pool, plan, true, None)?;
            return Ok(rx);
        };
        let (tx, rx) = mpsc::channel();
        let (_permit, inner_rx) = self.store.start_save(&self.pool, plan, true, None)?;
        self.pool.submit(move || {
            let _hold = gate.lock();
            if let Ok(completion) = inner_rx.recv() {
                let _ = tx.send(completion);
            }
        });
        Ok(rx)
    }

    pub fn save_as(&mut self, path: impl AsRef<Path>) -> bool {
        let Some(id) = self.editing_target() else {
            return false;
        };
        let dest = path.as_ref().to_path_buf();
        if self
            .store
            .save_sync(id, Some(dest.clone()), None, true)
            .is_err()
        {
            return false;
        }
        if let Some(name) = dest.file_name().and_then(|n| n.to_str()) {
            self.workspace.set_title(id, name);
        }
        true
    }

    pub fn wait_for_writes(&mut self) {
        let Some(batch) = self.pending_batch.take() else {
            return;
        };
        let mut all_ok = !batch.failed_any;
        let mut saved_and_unchanged = Vec::new();
        for write in batch.in_flight {
            let Ok(completion) = write.rx.recv() else {
                all_ok = false;
                continue;
            };
            let published = completion.outcome.published() && completion.error.is_none();
            self.store.apply_save_completion(completion);
            if !published {
                all_ok = false;
                continue;
            }
            let current_rev = self.store.session(write.id).map(|s| s.revision());
            let still_dirty = self.store.session(write.id).is_some_and(|s| s.is_dirty());
            if current_rev == Some(write.expected_revision) && !still_dirty {
                saved_and_unchanged.push(write.id);
            } else {
                all_ok = false;
            }
        }
        let _ = batch.converting_to_ass;
        if all_ok {
            for id in batch.discard_docs {
                self.close_document_now(id);
            }
            for id in saved_and_unchanged {
                self.close_document_now(id);
            }
            for id in batch.target_docs {
                if self.store.session(id).is_some() && !self.is_document_reviewable(id) {
                    self.close_document_now(id);
                }
            }
            self.active_reason = None;
            self.active_review_docs.clear();
            if batch.reason == CloseReason::Quit {
                self.quit_approved = true;
                self.window_visible = false;
            } else if batch.reason == CloseReason::New {
                self.add_page();
            }
            self.close_finished_events.push(true);
        } else {
            self.close_finished_events.push(false);
        }
    }

    pub fn request_window_close(&mut self) {
        let rows = self.review_close(CloseReason::Quit);
        if rows.is_empty() {
            self.finish_close();
            return;
        }
        if rows.len() == 1 {
            let title = self.i18n.get("documents-quit").into_owned();
            let mut args = FluentArgs::new();
            args.set("arg1", rows[0].title.clone());
            let text = self
                .i18n
                .format("documents-save-the-changes-to-before-6f9b955f", &args);
            self.single_question = SingleCloseQuestion {
                visible: true,
                title,
                text,
            };
            self.multi_review = MultiCloseReview::default();
        } else {
            let mut args = FluentArgs::new();
            args.set("count", rows.len() as i64);
            let text = self
                .i18n
                .format("documents-save-the-changes-to-documents-81da8443", &args);
            self.multi_review = MultiCloseReview {
                visible: true,
                title: self.i18n.get("documents-quit").into_owned(),
                text,
                count_text: self.format_saves_discards(&rows),
                save_and_close_label: self.i18n.get("documents-save-and-quit").into_owned(),
                without_saving_label: self.i18n.get("documents-quit-without-saving").into_owned(),
                rows,
            };
            self.single_question = SingleCloseQuestion::default();
        }
    }

    fn format_saves_discards(&self, rows: &[ReviewDocumentRow]) -> String {
        let saves = rows.iter().filter(|r| r.save).count() as i64;
        let discards = rows.len() as i64 - saves;
        let mut args = FluentArgs::new();
        args.set("arg1", saves);
        args.set("arg2", discards);
        self.i18n.format("documents-saves-discards", &args)
    }

    pub fn answer_single_question(&mut self, answer: &str) {
        if !self.single_question.visible {
            return;
        }
        self.single_question.visible = false;
        let Some(&doc) = self.active_review_docs.first() else {
            return;
        };
        match answer {
            "discard" => {
                self.resolve_close(&[CloseDecision {
                    id: doc,
                    save: false,
                    path: None,
                }]);
            }
            "save" => {
                self.resolve_close(&[CloseDecision {
                    id: doc,
                    save: true,
                    path: None,
                }]);
            }
            _ => {
                self.cancel_close();
            }
        }
    }

    pub fn set_review_row_save(&mut self, row_index: usize, save: bool) -> bool {
        let Some(row) = self.multi_review.rows.get_mut(row_index) else {
            return false;
        };
        row.save = save;
        self.multi_review.count_text = self.format_saves_discards(&self.multi_review.rows);
        true
    }

    pub fn open_row_file_picker(&mut self, row_index: usize) -> bool {
        let Some(row) = self.multi_review.rows.get(row_index) else {
            return false;
        };
        let mut args = FluentArgs::new();
        args.set("arg1", row.title.clone());
        let title = self.i18n.format("documents-save-as-15999272", &args);
        self.save_as_picker = ReviewSaveAsPicker {
            visible: true,
            title,
            row_index: Some(row_index),
            selected_file: None,
            continue_on_accept: false,
        };
        true
    }

    pub fn click_save_and_close(&mut self) {
        if let Some(next_untitled) = self
            .multi_review
            .rows
            .iter()
            .position(|r| r.save && r.untitled && r.chosen_path.is_none())
        {
            self.open_row_file_picker(next_untitled);
            self.save_as_picker.continue_on_accept = true;
            return;
        }
        let decisions: Vec<CloseDecision> = self
            .multi_review
            .rows
            .iter()
            .map(|r| CloseDecision {
                id: r.id,
                save: r.save,
                path: r.chosen_path.clone(),
            })
            .collect();
        self.multi_review.visible = false;
        self.resolve_close(&decisions);
    }

    pub fn accept_save_as_picker(&mut self, chosen: impl AsRef<Path>) {
        let Some(row_index) = self.save_as_picker.row_index else {
            return;
        };
        let continue_after = self.save_as_picker.continue_on_accept;
        let mut path = chosen.as_ref().to_path_buf();
        if path.extension().is_none() {
            path.set_extension("ass");
        }
        self.save_as_picker.visible = false;
        self.save_as_picker.selected_file = Some(path.clone());

        let needs_convert = self.multi_review.rows.get(row_index).is_some_and(|r| {
            r.format != SubtitleFormat::Ass
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ass"))
        });
        if needs_convert {
            let doc_title = self.multi_review.rows[row_index].title.clone();
            let mut args = FluentArgs::new();
            args.set("arg1", doc_title);
            self.convert_prompt = ConvertToAssPrompt {
                visible: true,
                title: self.i18n.get("documents-save-as-ass").into_owned(),
                text: self
                    .i18n
                    .format("documents-convert-to-ass-before-saving", &args),
                row_index: Some(row_index),
                target_path: Some(path),
            };
            return;
        }

        if let Some(row) = self.multi_review.rows.get_mut(row_index) {
            row.chosen_path = Some(path);
        }
        if continue_after {
            self.click_save_and_close();
        }
    }

    pub fn answer_convert_prompt(&mut self, answer: &str) {
        if !self.convert_prompt.visible {
            return;
        }
        let row_index = self.convert_prompt.row_index;
        let target_path = self.convert_prompt.target_path.clone();
        self.convert_prompt = ConvertToAssPrompt::default();
        if answer == "convert"
            && let (Some(idx), Some(path)) = (row_index, target_path)
            && let Some(row) = self.multi_review.rows.get_mut(idx)
        {
            row.chosen_path = Some(path);
        }
    }

    pub fn save_error_text(&self, title: &str, err: &SaveError) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", title.to_owned());
        args.set("arg2", format!("{err:?}"));
        self.i18n
            .format("documents-could-not-be-saved-4243307c", &args)
    }
}

fn parse_srt_timestamp(raw: &str) -> Option<DocumentTime> {
    let trimmed = raw.trim();
    let (hms, ms_str) = trimmed.split_once([',', '.'])?;
    let mut parts = hms.split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let s: i64 = parts.next()?.parse().ok()?;
    let ms: i64 = ms_str.parse().ok()?;
    let total_ms = h
        .checked_mul(3_600)?
        .checked_add(m.checked_mul(60)?)?
        .checked_add(s)?
        .checked_mul(1_000)?
        .checked_add(ms)?;
    Some(DocumentTime::from_microseconds(
        total_ms.checked_mul(1_000)?,
    ))
}

fn parse_srt_as_loaded(bytes: &[u8]) -> Loaded {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let mut loaded = load_ass(DEFAULT_ASS_SCRIPT);
    let mut doc: SubtitleDocument = Document::new(loaded.document);
    let default_ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    for id in default_ids {
        doc.remove_line(id);
    }
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.len() < 2 {
            continue;
        }
        let time_idx = lines.iter().position(|l| l.contains("-->"));
        let Some(idx) = time_idx else {
            continue;
        };
        let Some((start_s, end_s)) = lines[idx].split_once("-->") else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_srt_timestamp(start_s), parse_srt_timestamp(end_s))
        else {
            continue;
        };
        let body = lines[idx + 1..].join("\\N");
        let line = Line {
            start: TimeField {
                lexeme: Vec::new(),
                value: start,
            },
            end: TimeField {
                lexeme: Vec::new(),
                value: end,
            },
            style: b"Default".to_vec(),
            text: body.into_bytes(),
            edited: true,
            inserted: true,
            ..Line::default()
        };
        doc.append_line(&SharedLine::new(line));
    }
    doc.set_format(SubtitleFormat::Srt);
    loaded.document = doc.parts().clone();
    loaded
}

fn convert_session_to_ass(session: &mut DocumentSession) {
    let template = load_ass(DEFAULT_ASS_SCRIPT);
    let mut doc: SubtitleDocument = Document::new(template.document);
    let existing: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    for id in existing {
        doc.remove_line(id);
    }
    let old_doc = Document::new(session.parts().clone());
    for line in old_doc.lines() {
        let mut cloned = (**line).clone();
        if cloned.style.is_empty() {
            cloned.style = b"Default".to_vec();
        }
        cloned.edited = true;
        cloned.inserted = true;
        doc.append_line(&SharedLine::new(cloned));
    }
    doc.set_format(SubtitleFormat::Ass);
    let first = doc.lines().next().map(|l| l.id);
    let mut converted = DocumentSession::new(doc, false);
    converted.mark_unsaved();
    if let Some(id) = first {
        converted.set_selection(Selection::single(id));
    }
    *session = converted;
}

/// GPUI view rendering the unsaved-changes close review dialog.
pub struct CloseReviewView {
    controller: CloseReviewController,
    theme: BuiltinTheme,
    focus_handle: FocusHandle,
}

impl CloseReviewView {
    pub fn new(
        controller: CloseReviewController,
        theme: BuiltinTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            controller,
            theme,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn controller(&self) -> &CloseReviewController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut CloseReviewController {
        &mut self.controller
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.controller.cancel_close();
            cx.notify();
        }
    }
}

impl Focusable for CloseReviewView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CloseReviewView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resolved = builtin_resolved(self.theme, &ThemePicks::default());
        let bg = colour_to_rgba(resolved.roles.panel());
        let raised = colour_to_rgba(resolved.roles.raised());
        let fg = colour_to_rgba(resolved.roles.text());
        let muted = colour_to_rgba(resolved.roles.muted());
        let accent = colour_to_rgba(resolved.roles.accent());
        let on_accent = colour_to_rgba(resolved.roles.on_accent());
        let line = colour_to_rgba(resolved.roles.line());

        let review = self.controller.multi_review().clone();
        let mut list = div()
            .id("close-review-rows")
            .flex()
            .flex_col()
            .overflow_y_scroll();
        for (idx, row) in review.rows.iter().enumerate() {
            list = list.child(
                div()
                    .id(("close-review-row", idx))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(line)
                    .bg(raised)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_color(fg)
                                    .child(SharedString::from(row.title.clone())),
                            )
                            .child(
                                div()
                                    .text_color(muted)
                                    .child(SharedString::from(row.folder_label.clone())),
                            ),
                    ),
            );
        }

        div()
            .id("close-review-dialog")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(div().px_4().py_3().child(SharedString::from(review.text)))
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .px_4()
                    .py_3()
                    .child(
                        div()
                            .text_color(muted)
                            .child(SharedString::from(review.count_text)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .bg(raised)
                                    .text_color(fg)
                                    .child(SharedString::from(review.without_saving_label)),
                            )
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .bg(accent)
                                    .text_color(on_accent)
                                    .child(SharedString::from(review.save_and_close_label)),
                            ),
                    ),
            )
    }
}
