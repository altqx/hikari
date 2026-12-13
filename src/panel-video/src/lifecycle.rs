use std::fs;
use std::path::{Component, Path, PathBuf};

use hikari_document::{CommandRefusal, DocumentSession};
use hikari_i18n::{FluentArgs, I18n};
use hikari_video::properties::{
    LayoutCheck, LayoutQuestion, LayoutResMismatch, LegacyColourMatrix, MatrixCheck,
    MatrixQuestion, Resolution, VideoColour, VideoPropertyAction, check_layout_resolution,
    check_matrix, convert_matrix, recommended_matrix, set_layout_resolution, set_matrix,
};
use hikari_video::sources::{
    NextFileStep, NextFileWalker, is_next_file_video, natural_name_compare,
};

/// Notice key recorded in `notices.hiddenQuestions` when suppressing the next/prev file prompt.
pub const VIDEO_FILE_WALK_NOTICE_KEY: &str = "videoFileWalk";

/// Resolves `.` and `..` path components lexically without following symlinks on disk.
pub fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Enumerates regular, non-symlink video files inside `dir` sorted in natural order.
/// Refuses symlinked root directories and skips subdirectories and symlinks.
pub fn enumerate_video_folder(dir: &Path) -> Result<Vec<String>, String> {
    let root_meta =
        fs::symlink_metadata(dir).map_err(|e| format!("failed reading video folder: {e}"))?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err("video folder must be a non-symlink directory".to_owned());
    }
    let mut entries = Vec::new();
    let iter = fs::read_dir(dir).map_err(|e| format!("failed listing video folder: {e}"))?;
    for entry in iter.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() || ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = path.to_string_lossy().into_owned();
        if is_next_file_video(&name) {
            entries.push(name);
        }
    }
    entries.sort_by(|a, b| natural_name_compare(a, b));
    Ok(entries)
}

/// Localized confirmation prompt model for stepping to the next or previous video in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFileWalkPrompt {
    pub should_ask: bool,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub target_path: Option<PathBuf>,
}

/// Stateful folder walker wrapping L0 [`NextFileWalker`] for next/previous video navigation.
#[derive(Default)]
pub struct VideoFolderNavigator {
    walker: NextFileWalker,
}

impl VideoFolderNavigator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes the next or previous video in `current`'s folder using natural filename ordering.
    /// Returns `None` when no video is open or the folder cannot be read.
    pub fn step_file(&mut self, current: Option<&Path>, next: bool) -> Option<NextFileStep> {
        let current = current?;
        let normalized = normalize_lexical_path(current);
        let dir = normalized.parent()?;
        let listing = enumerate_video_folder(dir).ok()?;
        let cur_str = normalized.to_string_lossy();
        Some(self.walker.step(Some(listing), &cur_str, next))
    }

    /// Builds the localized prompt (or auto-accepts when `videoFileWalk` is suppressed).
    pub fn prepare_prompt(
        &mut self,
        current: Option<&Path>,
        next: bool,
        hidden_questions: &[String],
        i18n: &I18n,
    ) -> VideoFileWalkPrompt {
        let title = i18n
            .get(if next {
                "video-next-file"
            } else {
                "video-previous-file"
            })
            .into_owned();
        let text = i18n
            .get(if next {
                "video-open-the-next-video-in"
            } else {
                "video-open-the-previous-video-in"
            })
            .into_owned();
        let target_path = match self.step_file(current, next) {
            Some(NextFileStep::Open(p)) => Some(PathBuf::from(p)),
            _ => None,
        };
        let detail = target_path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let suppressed = hidden_questions
            .iter()
            .any(|q| q == VIDEO_FILE_WALK_NOTICE_KEY);
        VideoFileWalkPrompt {
            should_ask: !suppressed || target_path.is_none(),
            title,
            text,
            detail,
            target_path,
        }
    }
}

/// Recent-file and dialog-folder coordinator for video, audio, and keyframes lists.
pub struct VideoRecentStore;

impl VideoRecentStore {
    /// Removes entries that are missing, directories, or symlinks.
    pub fn prune_missing(paths: &[String]) -> Vec<String> {
        paths
            .iter()
            .filter(|raw| {
                fs::symlink_metadata(Path::new(raw.as_str()))
                    .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
            })
            .cloned()
            .collect()
    }

    /// Moves or prepends `path` to the front of `list`, keeping entries unique.
    pub fn record(list: &mut Vec<String>, path: &Path) {
        let entry = path.to_string_lossy().into_owned();
        list.retain(|existing| existing != &entry);
        list.insert(0, entry);
    }

    /// Formats numbered menu labels (`"1 cfr.mkv"`, `"2 clip.mkv"`) for existing recent files.
    pub fn format_menu_rows(paths: &[String]) -> Vec<(String, PathBuf)> {
        Self::prune_missing(paths)
            .into_iter()
            .enumerate()
            .map(|(idx, raw)| {
                let pb = PathBuf::from(&raw);
                let name = pb
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(raw);
                (format!("{} {name}", idx + 1), pb)
            })
            .collect()
    }

    /// Resolves the initial file-dialog folder from an associated file or fallback directory.
    pub fn dialog_folder(associated: Option<&Path>, fallback_dir: &Path) -> PathBuf {
        associated
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| fallback_dir.to_path_buf())
    }
}

/// Legacy video open failure stages mapped to Fluent messages in `video.ftl`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoOpenFailureStage {
    Indexing(String),
    Source,
    Convert,
    Unavailable(String),
}

/// Formats a [`VideoOpenFailureStage`] into its localized legacy log/status message.
pub fn format_video_open_error(stage: &VideoOpenFailureStage, i18n: &I18n) -> String {
    match stage {
        VideoOpenFailureStage::Indexing(detail) => {
            let mut args = FluentArgs::new();
            args.set("arg1", detail.as_str());
            let mut out = String::new();
            if i18n.format_into("video-indexing-error-occurred", &args, &mut out) {
                out
            } else {
                format!("Indexing error occurred: {detail}")
            }
        }
        VideoOpenFailureStage::Source => i18n.get("video-cannot-create-videosource").into_owned(),
        VideoOpenFailureStage::Convert => {
            i18n.get("video-cannot-convert-video-to-rgba").into_owned()
        }
        VideoOpenFailureStage::Unavailable(detail) => {
            let mut args = FluentArgs::new();
            args.set("arg1", detail.as_str());
            let mut out = String::new();
            if i18n.format_into("video-video-unavailable", &args, &mut out) {
                out
            } else {
                format!("Video unavailable: {detail}")
            }
        }
    }
}

/// Log accumulator tracking video open error counts and formatted `"Open video: ..."` entries.
#[derive(Clone, Debug, Default)]
pub struct VideoOpenLog {
    last_message: String,
    error_count: usize,
    history: Vec<String>,
}

impl VideoOpenLog {
    pub fn record_failure(&mut self, stage: &VideoOpenFailureStage, i18n: &I18n) -> String {
        let msg = format_video_open_error(stage, i18n);
        self.last_message = msg.clone();
        self.error_count = self.error_count.saturating_add(1);
        self.history.push(format!("Open video: {msg}"));
        msg
    }

    pub fn last_message(&self) -> &str {
        &self.last_message
    }

    pub fn error_count(&self) -> usize {
        self.error_count
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    pub fn count_containing(&self, needle: &str) -> usize {
        self.history.iter().filter(|h| h.contains(needle)).count()
    }
}

/// Non-modal panel-scoped indexing progress bar state with deduplicated updates and cancellation.
#[derive(Clone, Debug, Default)]
pub struct VideoIndexingState {
    active: bool,
    indeterminate: bool,
    progress_permille: Option<u16>,
    progress_reports: usize,
    cancelled: bool,
    status_label: String,
}

impl VideoIndexingState {
    pub fn begin(&mut self, file_name: &str, i18n: &I18n) {
        self.active = true;
        self.indeterminate = true;
        self.progress_permille = None;
        self.progress_reports = 0;
        self.cancelled = false;
        let mut args = FluentArgs::new();
        args.set("arg1", file_name);
        let mut out = String::new();
        if i18n.format_into("video-indexing", &args, &mut out) {
            self.status_label = out;
        } else {
            self.status_label = i18n.get("video-indexing-video").into_owned();
        }
    }

    /// Records a progress fraction in `0.0..=1.0`, deduplicated to permille steps (`<= 1001`
    /// notifications) so indexing never floods the UI thread.
    pub fn report_progress(&mut self, fraction: f64) -> bool {
        if !self.active || !fraction.is_finite() {
            return false;
        }
        let permille = (fraction.clamp(0.0, 1.0) * 1000.0).round() as u16;
        if self.progress_permille == Some(permille) {
            return false;
        }
        self.indeterminate = false;
        self.progress_permille = Some(permille);
        self.progress_reports = self.progress_reports.saturating_add(1);
        true
    }

    pub fn cancel(&mut self) {
        self.active = false;
        self.indeterminate = false;
        self.cancelled = true;
    }

    pub fn finish(&mut self) {
        self.active = false;
        self.indeterminate = false;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_indeterminate(&self) -> bool {
        self.active && self.indeterminate
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn progress(&self) -> f64 {
        f64::from(self.progress_permille.unwrap_or(0)) / 1000.0
    }

    pub fn progress_reports(&self) -> usize {
        self.progress_reports
    }

    pub fn status_label(&self) -> &str {
        &self.status_label
    }
}

/// Emits migration notices when legacy `GLOBAL_VIDEO_INDEXING` ("Open video with FFMS2") hotkey
/// overrides appear in `shortcuts.hotkeys`.
pub fn warn_removed_ffms2_hotkeys(entries: &[String]) -> Vec<String> {
    let mut warnings = Vec::new();
    for entry in entries {
        if let Some(rest) = entry.strip_prefix("GLOBAL_VIDEO_INDEXING") {
            let accel = rest.split('=').nth(1).unwrap_or("").trim();
            warnings.push(format!(
                "Removed shortcut Open video with FFMS2 ({accel}) is no longer used."
            ));
        }
    }
    warnings
}

/// Choice offered in the YCbCr matrix mismatch dialog when opening a video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixPromptChoice {
    pub id: &'static str,
    pub text: String,
    pub is_default: bool,
}

/// Combined matrix + layout resolution check result evaluated on video open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoOpenPropertyOffer {
    pub matrix_check: MatrixCheck,
    pub layout_check: LayoutCheck,
    pub matrix_choices: Vec<MatrixPromptChoice>,
    pub offer_layout_resolution: bool,
}

/// Coordinates L0 [`hikari_video::properties`] checks, document updates, and RGB conversion.
pub struct VideoPropertiesCoordinator;

impl VideoPropertiesCoordinator {
    pub fn evaluate_on_open(
        session: &DocumentSession,
        video_res: Resolution,
        colour: VideoColour,
        layout_mismatch_mode: LayoutResMismatch,
        i18n: &I18n,
    ) -> VideoOpenPropertyOffer {
        let rec = recommended_matrix(colour, video_res.width, video_res.height);
        let matrix_check = check_matrix(session.document(), &rec);
        let layout_check =
            check_layout_resolution(session.document(), video_res, layout_mismatch_mode);

        let keep_label = i18n.get("visual-tools-keep").into_owned();
        let fmt_rec = |key: &str| {
            let mut args = FluentArgs::new();
            args.set("arg1", rec.as_str());
            let mut out = String::new();
            if i18n.format_into(key, &args, &mut out) {
                out
            } else {
                i18n.get(key).into_owned()
            }
        };

        let matrix_choices = match matrix_check.question {
            MatrixQuestion::None => Vec::new(),
            MatrixQuestion::Missing => vec![
                MatrixPromptChoice {
                    id: "keep",
                    text: keep_label,
                    is_default: false,
                },
                MatrixPromptChoice {
                    id: "set",
                    text: fmt_rec("main-window-set-to"),
                    is_default: true,
                },
            ],
            MatrixQuestion::Mismatch => {
                let mut choices = vec![
                    MatrixPromptChoice {
                        id: "keep",
                        text: keep_label,
                        is_default: false,
                    },
                    MatrixPromptChoice {
                        id: "set",
                        text: fmt_rec("main-window-set-to"),
                        is_default: true,
                    },
                ];
                if matrix_check.convertible {
                    choices.push(MatrixPromptChoice {
                        id: "convert",
                        text: fmt_rec("main-window-convert-colours-and-set-to"),
                        is_default: false,
                    });
                }
                choices
            }
        };

        let offer_layout_resolution = !matches!(layout_check.question, LayoutQuestion::None);
        VideoOpenPropertyOffer {
            matrix_check,
            layout_check,
            matrix_choices,
            offer_layout_resolution,
        }
    }

    pub fn apply_matrix_choice(
        session: &mut DocumentSession,
        choice_id: &str,
        recommended: &str,
    ) -> Result<VideoPropertyAction, CommandRefusal> {
        match choice_id {
            "set" => {
                set_matrix(session, recommended)?;
                Ok(VideoPropertyAction::Set)
            }
            "convert" => {
                convert_matrix(session, recommended)?;
                Ok(VideoPropertyAction::SetToPlayResOrConvert)
            }
            _ => Ok(VideoPropertyAction::Ignore),
        }
    }

    pub fn apply_layout_resolution(
        session: &mut DocumentSession,
        res: Resolution,
    ) -> Result<(), CommandRefusal> {
        set_layout_resolution(session, res)
    }

    /// Converts a limited-range YCbCr sample `(y, cb, cr)` into RGB using `matrix.applied()`.
    pub fn ycbcr_sample_to_rgb(matrix: &LegacyColourMatrix, y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let (kr, kb) = if matrix.applied().contains("601") {
            (0.299_f64, 0.114_f64)
        } else {
            (0.2126_f64, 0.0722_f64)
        };
        let yf = (f64::from(y) - 16.0) / 219.0;
        let pb = (f64::from(cb) - 128.0) / 224.0;
        let pr = (f64::from(cr) - 128.0) / 224.0;
        let r = yf + 2.0 * (1.0 - kr) * pr;
        let b = yf + 2.0 * (1.0 - kb) * pb;
        let g = (yf - kr * r - kb * b) / (1.0 - kr - kb);
        let code = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        [code(r), code(g), code(b)]
    }
}
