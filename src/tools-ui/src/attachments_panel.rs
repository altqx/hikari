use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, Pixels, Point, ScrollHandle,
    SharedString, Subscription, TextRun, Window, accesskit::Role, div, point, prelude::*, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelState, ShowFocusedContextMenu,
};
use hikari_document::{
    AttachmentFile, AttachmentKind, AttachmentList, AttachmentRow, AttachmentWarning, DocumentId,
    DocumentSession, ExtractOutcome, attach_loaded_files, attachment_file_path, attachment_rows,
    attachment_warnings, extract_attachment, load_attachment_files, remove_attachments,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ControlColours, ScrollBar, ToolButton, rgba, row_focus_frame, tab_focused, theme_icon,
    with_tooltip,
};
use hikari_shell::{
    CommandRegistry, ContextMenuSpec, DocumentSessionChanged, DocumentSessionEntity,
    EmptyStateView, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nEntity,
    I18nHandle, LastDirMemory, LiteralMenuItem, LocaleDirectionExt as _, LogSeverity, MenuItem,
    MessageBoxSpec, MessageChoice, MessageChoiceRole, MessageHost, Need, NoticeSeverity,
    OpenFileRequest, OpenFolderRequest, PanelAction, PanelDescriptor, PanelRegistration,
    SaveFileRequest, SettingsHandle, WindowDocumentChanged, WorkspaceHandle, command_window,
    file_drop_area, log_notice, post_undo_notice, program_direction, request_panel_in,
    show_context_menu,
};
use hikari_subtitle::SubtitleFormat;
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};
use serde_json::json;

use crate::file_notice::post_file_notice;
use crate::minor_dialogs::{NOTHING_CHANGED, say_refused};
use crate::shift_parts::{measure_width, rule_line};
use crate::timing_postprocessor_panel::settings_window;

pub const ATTACHMENTS_PANEL_NAME: &str = "Attachments";
pub const ATTACHMENTS_COMMAND_ID: &str = "GLOBAL_OPEN_ATTACHMENTS";
const TITLE: &str = "attachments-attachments-67eef1e3";

const FONT_EXTENSIONS: [&str; 4] = ["ttf", "ttc", "otf", "otc"];
const GRAPHIC_EXTENSIONS: [&str; 8] = ["bmp", "gif", "jpg", "jpeg", "ico", "png", "wmf", "emf"];
const FONT_ROLE: FileDialogRole = FileDialogRole::Custom("attachmentFont");
const GRAPHIC_ROLE: FileDialogRole = FileDialogRole::Custom("attachmentGraphic");
const EXTRACT_ROLE: FileDialogRole = FileDialogRole::Custom("attachmentExtract");

const ROW_HEIGHT: f32 = 28.0;
const ROW_PADDING: f32 = 8.0;
const ROW_GAP: f32 = 8.0;
const ROW_ICON: f32 = 16.0;
const SIZE_WIDTH: f32 = 64.0;
const TOOLBAR_PADDING: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AttachmentAction {
    AttachFont,
    AttachGraphic,
    Extract,
    Remove,
}

impl AttachmentAction {
    const ALL: [Self; 4] = [
        Self::AttachFont,
        Self::AttachGraphic,
        Self::Extract,
        Self::Remove,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::AttachFont => "attachments-attach-font",
            Self::AttachGraphic => "attachments-attach-graphic",
            Self::Extract => "attachments-extract",
            Self::Remove => "attachments-remove",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Extract => "attachments-extract-f61e919d",
            _ => self.id(),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::AttachFont => "tag-font",
            Self::AttachGraphic => "image",
            Self::Extract => "export",
            Self::Remove => "delete",
        }
    }
}

/// The fonts and graphics in the active ASS subtitles of one main window.
struct AttachmentsPanel {
    shell: WindowId,
    list: Option<AttachmentList>,
    document: Option<DocumentId>,
    is_stale: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    width: Rc<Cell<f32>>,
    messages: Entity<MessageHost>,
    session_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct Chosen<T> {
    fonts: Vec<T>,
    graphics: Vec<T>,
}

impl Chosen<PathBuf> {
    fn of_kind(kind: AttachmentKind, paths: Vec<PathBuf>) -> Self {
        let mut chosen = Self::default();
        match kind {
            AttachmentKind::Font => chosen.fonts = paths,
            AttachmentKind::Graphic => chosen.graphics = paths,
        }
        chosen
    }

    fn sort(paths: &[PathBuf]) -> (Self, Vec<PathBuf>) {
        let mut chosen = Self::default();
        let mut others = Vec::new();
        for path in paths {
            let extension = path.extension().unwrap_or_default().to_string_lossy();
            let extension = extension.to_lowercase();
            if FONT_EXTENSIONS.contains(&extension.as_str()) {
                chosen.fonts.push(path.clone());
            } else if GRAPHIC_EXTENSIONS.contains(&extension.as_str()) {
                chosen.graphics.push(path.clone());
            } else {
                others.push(path.clone());
            }
        }
        (chosen, others)
    }

    fn read(&self) -> Result<Chosen<AttachmentFile>, String> {
        Ok(Chosen {
            fonts: load_attachment_files(&self.fonts)?,
            graphics: load_attachment_files(&self.graphics)?,
        })
    }
}

impl<T> Chosen<T> {
    fn is_empty(&self) -> bool {
        self.fonts.is_empty() && self.graphics.is_empty()
    }

    fn title(&self) -> &'static str {
        match (self.fonts.is_empty(), self.graphics.is_empty()) {
            (false, true) => "attachments-attach-fonts",
            (true, false) => "attachments-attach-graphics",
            _ => TITLE,
        }
    }
}

/// One attachment on its way to a file, held by name because rows can move while a picker is open.
struct Extraction {
    row: usize,
    name: String,
    target: Option<PathBuf>,
    may_replace: bool,
}

impl Extraction {
    fn would_replace(&self) -> bool {
        self.target.as_deref().is_some_and(Path::exists)
    }
}

struct Extracting {
    document: DocumentId,
    queue: Vec<Extraction>,
    replaces_all: bool,
    written: Vec<PathBuf>,
    failed: Vec<String>,
}

impl Extracting {
    fn new(document: DocumentId, queue: Vec<Extraction>) -> Self {
        Self {
            document,
            queue,
            replaces_all: false,
            written: Vec::new(),
            failed: Vec::new(),
        }
    }

    fn note(&mut self, extraction: Extraction, outcome: ExtractOutcome) {
        match (outcome, extraction.target) {
            (ExtractOutcome::Written, Some(file)) => self.written.push(file),
            _ => self.failed.push(extraction.name),
        }
    }
}

fn tr(cx: &App, id: &str) -> String {
    cx.global::<I18nHandle>().0.read(cx).get(id).into_owned()
}

fn tr_args(cx: &App, id: &str, args: &[&str]) -> String {
    let mut fluent = FluentArgs::new();
    for (i, arg) in args.iter().enumerate() {
        fluent.set(format!("arg{}", i + 1), FluentValue::from(*arg));
    }
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    i18n.runtime().format(id, &fluent)
}

fn tr_count(cx: &App, id: &str, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", FluentValue::from(count as i64));
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    i18n.runtime().format(id, &args)
}

fn quoted(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| format!("“{name}”")).collect();
    names.join(", ")
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0))
}

/// A size as Qt's `QLocale::formattedDataSize(bytes, 1)` writes it.
fn data_size(bytes: usize) -> String {
    const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let power = bytes.checked_ilog2().unwrap_or(0) / 10;
    match power.checked_sub(1) {
        None => format!("{bytes} bytes"),
        Some(unit) => format!(
            "{:.1} {}",
            bytes as f64 / 1024f64.powi(power as i32),
            UNITS[unit as usize]
        ),
    }
}

fn warning_text(cx: &App, warning: &AttachmentWarning) -> String {
    match warning {
        AttachmentWarning::LargeFile { name, bytes } => tr_args(
            cx,
            "attachments-is-mb-over-10-mb",
            &[name, &megabytes(*bytes)],
        ),
        AttachmentWarning::RestrictedLicence { name } => tr_args(
            cx,
            "attachments-the-licence-of-restricts-embedding",
            &[name],
        ),
        AttachmentWarning::LargeTotal { bytes } => tr_args(
            cx,
            "attachments-the-attachments-would-total-mb",
            &[&megabytes(*bytes)],
        ),
    }
}

fn elide_middle(text: &str, width: Pixels, window: &Window, cx: &App) -> SharedString {
    let style = window.text_style();
    let size = UiFont::current(cx).role_size(TypeRole::BODY);
    let fits = |text: &str| {
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(text.to_owned().into(), size, &[run], None);
        line.width <= width
    };
    if width <= px(0.0) || fits(text) {
        return text.to_owned().into();
    }
    let chars: Vec<char> = text.chars().collect();
    let shortened = |kept: usize| -> String {
        let head = kept.div_ceil(2);
        let tail = chars.len() - (kept - head);
        let mut out: String = chars[..head].iter().collect();
        out.push('…');
        out.extend(&chars[tail..]);
        out
    };
    let (mut low, mut high) = (0, chars.len().saturating_sub(1));
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(&shortened(middle)) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    shortened(low).into()
}

pub(crate) fn start_folder(role: FileDialogRole, shell: WindowId, cx: &App) -> PathBuf {
    let memory = cx
        .try_global::<LastDirMemory>()
        .cloned()
        .unwrap_or_default();
    let settings = cx.try_global::<SettingsHandle>().map(|s| s.0.read(cx));
    memory.resolve(
        role,
        None,
        None,
        settings.and_then(|s| s.file_store()),
        shell,
    )
}

pub(crate) fn register_attachments_command(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(ATTACHMENTS_COMMAND_ID, |_, window, cx| {
            if let Some(shell) = command_window(window.as_deref(), cx) {
                request_panel_in(shell, ATTACHMENTS_PANEL_NAME, PanelAction::Show, cx);
            }
            Ok(json!({ "panel": ATTACHMENTS_PANEL_NAME }))
        });
        registry.set_needs(ATTACHMENTS_COMMAND_ID, &[Need::AssDocument]);
    });
}

impl AttachmentsPanel {
    fn new(shell: WindowId, cx: &mut Context<Self>) -> Self {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let subs = vec![
            cx.subscribe(
                &workspace,
                move |this, _, event: &WindowDocumentChanged, cx| {
                    if event.window == shell {
                        this.follow_shell_document(cx);
                    }
                },
            ),
            cx.observe(&i18n, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            shell,
            list: None,
            document: None,
            is_stale: true,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            width: Rc::default(),
            messages: cx.new(|cx| MessageHost::new(i18n, cx)),
            session_sub: None,
            _subs: subs,
        };
        this.follow_shell_document(cx);
        this
    }

    fn session_of(document: DocumentId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        workspace.session_entity(document)
    }

    fn follow_shell_document(&mut self, cx: &mut Context<Self>) {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let active = workspace.active_in(self.shell);
        let session = active.and_then(|id| Self::session_of(id, cx));
        if active != self.document || session.is_none() {
            self.list = None;
        }
        self.document = active;
        self.session_sub = session.map(|session| {
            cx.subscribe(&session, |this, _, _: &DocumentSessionChanged, cx| {
                this.is_stale = true;
                cx.notify();
            })
        });
        self.is_stale = true;
        cx.notify();
    }

    fn refresh(&mut self, cx: &App) {
        if !std::mem::take(&mut self.is_stale) {
            return;
        }
        let Some(session) = self.document.and_then(|id| Self::session_of(id, cx)) else {
            self.list = None;
            return;
        };
        let session = session.read(cx).session();
        match &mut self.list {
            Some(list) => list.sync(session),
            None => self.list = Some(AttachmentList::from_session(session)),
        }
    }

    fn rows(&self) -> &[AttachmentRow] {
        self.list.as_ref().map_or(&[], |list| list.rows())
    }

    fn can_attach(&self) -> bool {
        self.list.as_ref().is_some_and(|list| list.can_attach())
    }

    fn can_extract(&self) -> bool {
        self.list.as_ref().is_some_and(|list| list.can_extract())
    }

    fn can_remove(&self) -> bool {
        self.list.as_ref().is_some_and(|list| list.can_remove())
    }

    fn is_enabled(&self, action: AttachmentAction) -> bool {
        match action {
            AttachmentAction::AttachFont | AttachmentAction::AttachGraphic => self.can_attach(),
            AttachmentAction::Extract => self.can_extract(),
            AttachmentAction::Remove => self.can_remove(),
        }
    }

    fn run(&mut self, action: AttachmentAction, cx: &mut Context<Self>) {
        self.refresh(cx);
        if !self.is_enabled(action) {
            return;
        }
        match action {
            AttachmentAction::AttachFont => self.pick_files(AttachmentKind::Font, cx),
            AttachmentAction::AttachGraphic => self.pick_files(AttachmentKind::Graphic, cx),
            AttachmentAction::Extract => self.extract(cx),
            AttachmentAction::Remove => self.remove(cx),
        }
    }

    fn edit(
        document: DocumentId,
        title: &str,
        cx: &mut App,
        edit: impl FnOnce(&mut DocumentSession) -> bool,
    ) -> Option<Entity<DocumentSessionEntity>> {
        let session = Self::session_of(document, cx)?;
        let is_done = session.update(cx, |session, cx| session.update_session(cx, edit));
        if !is_done {
            let reason = crate::refused_edit_key(session.read(cx).session());
            say_refused(title, reason.unwrap_or(NOTHING_CHANGED), cx);
        }
        is_done.then_some(session)
    }

    fn pick_files(&mut self, kind: AttachmentKind, cx: &mut Context<Self>) {
        let (title, filter, role) = if kind == AttachmentKind::Font {
            (
                "attachments-attach-fonts",
                FileFilter::new("attachments-font-files-ttf-ttc-otf", FONT_EXTENSIONS),
                FONT_ROLE,
            )
        } else {
            (
                "attachments-attach-graphics",
                FileFilter::new("attachments-graphics-bmp-gif-jpg-jpeg", GRAPHIC_EXTENSIONS),
                GRAPHIC_ROLE,
            )
        };
        let folder = start_folder(role, self.shell, cx);
        let request = OpenFileRequest {
            role,
            prompt_ftl: title.into(),
            filters: vec![filter, FileFilter::new("attachments-all-files", ["*"])],
            multiple: true,
        };
        let prompt = tr(cx, title).into();
        let Some(document) = self.document else {
            return;
        };
        let this = cx.entity().downgrade();
        let backend = Arc::clone(cx.global::<FileDialogService>().backend());
        backend.open_files(
            request,
            folder,
            prompt,
            cx,
            Box::new(move |outcome, cx| {
                if let FileDialogOutcome::Selected(paths) = outcome {
                    let files = Chosen::of_kind(kind, paths);
                    this.update(cx, |this, cx| this.load(document, files, cx))
                        .ok();
                }
            }),
        );
    }

    fn take_dropped(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let Some(document) = self.document else {
            return;
        };
        let (files, others) = Chosen::sort(paths);
        if !others.is_empty() {
            let names: Vec<String> = others
                .iter()
                .map(|path| path.file_name().unwrap_or(path.as_os_str()))
                .map(|name| name.to_string_lossy().into_owned())
                .collect();
            let text = tr_args(cx, "attachments-not-fonts-or-images", &[&quoted(&names)]);
            let title = tr(cx, TITLE);
            log_notice(cx, LogSeverity::Warning, title, text);
        }
        if !files.is_empty() {
            self.load(document, files, cx);
        }
    }

    fn load(&mut self, document: DocumentId, files: Chosen<PathBuf>, cx: &mut Context<Self>) {
        let reading = cx.background_spawn(async move { files.read() });
        cx.spawn(async move |this, cx| {
            let loaded = reading.await;
            this.update(cx, |this, cx| match loaded {
                Ok(files) => this.attach(document, files, cx),
                Err(name) => {
                    let text = tr_args(cx, "attachments-could-not-read-nothing-was", &[&name]);
                    let title = tr(cx, TITLE);
                    log_notice(cx, LogSeverity::Error, title, text);
                }
            })
            .ok();
        })
        .detach();
    }

    fn attach_now(document: DocumentId, files: &Chosen<AttachmentFile>, cx: &mut App) {
        Self::edit(document, files.title(), cx, |session| {
            attach_loaded_files(session, &files.fonts, &files.graphics)
        });
    }

    fn attach(
        &mut self,
        document: DocumentId,
        files: Chosen<AttachmentFile>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = Self::session_of(document, cx) else {
            return;
        };
        let session = session.read(cx).session();
        let warnings: Vec<String> = attachment_warnings(session, &files.fonts, &files.graphics)
            .iter()
            .map(|warning| warning_text(cx, warning))
            .collect();
        if warnings.is_empty() {
            return Self::attach_now(document, &files, cx);
        }
        let spec = MessageBoxSpec {
            title: tr(cx, files.title()),
            text: warnings.join("\n"),
            detail: Some(tr(cx, "attachments-attach-them-anyway")),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "attach",
                    tr(cx, "attachments-attach"),
                    MessageChoiceRole::Accept,
                    false,
                ),
                MessageChoice::new(
                    "cancel",
                    tr(cx, "attachments-cancel"),
                    MessageChoiceRole::Reject,
                    true,
                ),
            ],
            ..Default::default()
        };
        self.ask(spec, cx, move |_, choice, cx| {
            if choice == "attach" {
                Self::attach_now(document, &files, cx);
            }
        });
    }

    fn ask(
        &mut self,
        spec: MessageBoxSpec,
        cx: &mut Context<Self>,
        answer: impl FnOnce(&mut Self, &str, &mut Context<Self>) + 'static,
    ) {
        request_panel_in(self.shell, ATTACHMENTS_PANEL_NAME, PanelAction::Show, cx);
        let this = cx.entity().downgrade();
        self.messages.update(cx, |messages, cx| {
            messages.ask(
                spec,
                Some(Box::new(move |outcome, _, cx| {
                    cx.defer(move |cx| {
                        this.update(cx, |this, cx| answer(this, &outcome.choice_id, cx))
                            .ok();
                    });
                })),
                cx,
            );
        });
        cx.notify();
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let (Some(list), Some(document)) = (&self.list, self.document) else {
            return;
        };
        let rows = list.selected_rows();
        let done = Self::edit(document, TITLE, cx, |session| {
            remove_attachments(session, &rows)
        });
        let Some(session) = done else {
            return;
        };
        let text = tr_count(cx, "attachments-removed", rows.len());
        post_undo_notice(&session, tr(cx, TITLE), text, cx);
        self.refresh(cx);
        if let Some(list) = &mut self.list {
            let last = list.rows().len().saturating_sub(1);
            list.choose(rows[0].min(last), false, false);
        }
        cx.notify();
    }

    fn extract(&mut self, cx: &mut Context<Self>) {
        let (Some(list), Some(document)) = (&self.list, self.document) else {
            return;
        };
        let chosen: Vec<(usize, String)> = list
            .selected_rows()
            .into_iter()
            .map(|row| (row, list.rows()[row].name.clone()))
            .collect();
        let folder = start_folder(EXTRACT_ROLE, self.shell, cx);
        let backend = Arc::clone(cx.global::<FileDialogService>().backend());
        let this = cx.entity().downgrade();
        match chosen.as_slice() {
            [] => {}
            [(row, name)] => {
                let suggested_name = Self::session_of(document, cx)
                    .and_then(|s| attachment_file_path(&folder, s.read(cx).session(), *row))
                    .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()));
                let request = SaveFileRequest {
                    role: EXTRACT_ROLE,
                    prompt_ftl: "attachments-extract-50747070".into(),
                    filters: Vec::new(),
                    suggested_name,
                    default_extension: None,
                };
                let prompt = tr(cx, "attachments-extract-50747070").into();
                let (row, name) = (*row, name.clone());
                backend.save_file(
                    request,
                    folder,
                    prompt,
                    cx,
                    Box::new(move |outcome, cx| {
                        if let FileDialogOutcome::Selected(mut paths) = outcome {
                            let target = paths.pop();
                            let system_dialog_asked = true;
                            let queue = vec![Extraction {
                                row,
                                name,
                                target,
                                may_replace: system_dialog_asked,
                            }];
                            this.update(cx, |this, cx| {
                                this.extract_all(Extracting::new(document, queue), cx);
                            })
                            .ok();
                        }
                    }),
                );
            }
            _ => {
                let request = OpenFolderRequest {
                    role: EXTRACT_ROLE,
                    prompt_ftl: "attachments-extract-to-folder".into(),
                    multiple: false,
                };
                let prompt = tr(cx, "attachments-extract-to-folder").into();
                backend.open_folders(
                    request,
                    folder,
                    prompt,
                    cx,
                    Box::new(move |outcome, cx| {
                        let FileDialogOutcome::Selected(folders) = outcome else {
                            return;
                        };
                        let (Some(folder), Some(session)) =
                            (folders.first(), Self::session_of(document, cx))
                        else {
                            return;
                        };
                        let queue = chosen
                            .into_iter()
                            .map(|(row, name)| Extraction {
                                row,
                                name,
                                target: attachment_file_path(
                                    folder,
                                    session.read(cx).session(),
                                    row,
                                ),
                                may_replace: false,
                            })
                            .collect();
                        this.update(cx, |this, cx| {
                            this.extract_all(Extracting::new(document, queue), cx);
                        })
                        .ok();
                    }),
                );
            }
        }
    }

    fn write(
        document: DocumentId,
        extraction: &Extraction,
        replace: bool,
        cx: &App,
    ) -> ExtractOutcome {
        let (Some(session), Some(target)) =
            (Self::session_of(document, cx), extraction.target.as_deref())
        else {
            return ExtractOutcome::Failed;
        };
        let session = session.read(cx).session();
        let same = attachment_rows(session)
            .get(extraction.row)
            .is_some_and(|row| row.name == extraction.name);
        if same {
            extract_attachment(session, extraction.row, target, replace)
        } else {
            ExtractOutcome::Failed
        }
    }

    fn extract_all(&mut self, mut extracting: Extracting, cx: &mut Context<Self>) {
        while !extracting.queue.is_empty() {
            let next = extracting.queue.remove(0);
            let replace = next.may_replace || extracting.replaces_all;
            match Self::write(extracting.document, &next, replace, cx) {
                ExtractOutcome::Exists => return self.ask_replace(next, extracting, cx),
                outcome => extracting.note(next, outcome),
            }
        }
        if let Some(first) = extracting.written.first() {
            let text = tr_count(cx, "attachments-extracted", extracting.written.len());
            let title = tr(cx, TITLE);
            let button = "attachments-show-the-folder";
            post_file_notice(title, text, button, first.clone(), cx);
        }
        if extracting.failed.is_empty() {
            return;
        }
        let text = tr_args(
            cx,
            "attachments-could-not-write",
            &[&quoted(&extracting.failed)],
        );
        let title = tr(cx, TITLE);
        log_notice(cx, LogSeverity::Error, title, text);
    }

    fn ask_replace(
        &mut self,
        next: Extraction,
        mut extracting: Extracting,
        cx: &mut Context<Self>,
    ) {
        let file = next
            .target
            .as_deref()
            .and_then(|path| path.file_name())
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let choice = |id: &str, label: &str, role, is_default| {
            MessageChoice::new(id, tr(cx, label), role, is_default)
        };
        let replace = choice(
            "replace",
            "attachments-replace",
            MessageChoiceRole::Destructive,
            false,
        );
        let others_exist = extracting.queue.iter().any(Extraction::would_replace);
        let replace_all = others_exist.then(|| {
            let role = MessageChoiceRole::Destructive;
            choice("replaceAll", "attachments-replace-all", role, false)
        });
        let skip = choice("skip", "attachments-skip", MessageChoiceRole::Reject, true);
        let spec = MessageBoxSpec {
            title: tr(cx, "attachments-extract-50747070"),
            text: tr_args(cx, "attachments-already-exists-replace-it", &[&file]),
            severity: NoticeSeverity::Warning,
            choices: [replace]
                .into_iter()
                .chain(replace_all)
                .chain([skip])
                .collect(),
            ..Default::default()
        };
        self.ask(spec, cx, move |this, choice, cx| {
            extracting.replaces_all = choice == "replaceAll";
            if extracting.replaces_all || choice == "replace" {
                let outcome = Self::write(extracting.document, &next, true, cx);
                extracting.note(next, outcome);
            }
            this.extract_all(extracting, cx);
        });
    }

    fn choose(&mut self, row: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        if let Some(list) = self.list.as_mut() {
            list.choose(row, modifiers.shift, modifiers.secondary(cx));
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let Some(list) = self.list.as_mut() else {
            return;
        };
        match event.keystroke.key.as_str() {
            key @ ("up" | "down") => {
                list.step(key == "down", modifiers.shift, modifiers.secondary(cx));
                if let Some(anchor) = list.anchor() {
                    self.scroll.scroll_to_item(anchor);
                }
            }
            "a" if modifiers.secondary(cx) => list.select_all(),
            "delete" if !modifiers.modified() => self.run(AttachmentAction::Remove, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn open_menu_at_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.list.as_ref().map(AttachmentList::selected_rows);
        let Some(row) = selected.and_then(|rows| rows.first().copied()) else {
            return;
        };
        let Some(bounds) = self.scroll.bounds_for_item(row) else {
            return;
        };
        let below = point(bounds.left(), bounds.bottom() + self.scroll.offset().y);
        self.open_menu(below, window, cx);
    }

    fn open_menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let item = |action: AttachmentAction| {
            LiteralMenuItem::new(action.id(), tr(cx, action.label()))
                .icon(action.icon())
                .enabled(self.is_enabled(action))
        };
        let items = vec![
            item(AttachmentAction::Extract).into(),
            item(AttachmentAction::Remove).shortcut("Del").into(),
            MenuItem::Separator,
            item(AttachmentAction::AttachFont).into(),
            item(AttachmentAction::AttachGraphic).into(),
        ];
        let panel = cx.entity().downgrade();
        let menu = ContextMenuSpec::new(at, items).on_activate(move |command, _, _, cx| {
            let Some(action) = AttachmentAction::ALL
                .into_iter()
                .find(|a| a.id() == command)
            else {
                return false;
            };
            panel.update(cx, |this, cx| this.run(action, cx)).is_ok()
        });
        show_context_menu(window, cx, menu);
    }

    fn is_ass(&self, cx: &App) -> bool {
        let session = self.document.and_then(|id| Self::session_of(id, cx));
        session
            .is_some_and(|session| session.read(cx).session().parts().format == SubtitleFormat::Ass)
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_read_only = !self.can_attach();
        let button = |action: AttachmentAction, cx: &mut Context<Self>| {
            let button = ToolButton::new(action.id(), action.icon(), tr(cx, action.label()))
                .disabled(!self.is_enabled(action))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.run(action, cx)));
            if is_read_only && action != AttachmentAction::Extract {
                button.tip(tr(cx, "hss-generated-read-only"))
            } else {
                button
            }
        };
        let buttons = AttachmentAction::ALL.map(|action| button(action, cx));
        div()
            .flex_none()
            .p(px(TOOLBAR_PADDING))
            .flex()
            .flex_row_for(program_direction(cx))
            .gap(px(TOOLBAR_PADDING))
            .children(buttons)
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = if self.is_ass(cx) {
            "attachments-these-subtitles-have-no-attachments"
        } else {
            "attachments-only-ass-subtitles-hold-attachments"
        };
        let empty = EmptyStateView::new(tr(cx, title)).with_icon("attach");
        if !self.can_attach() {
            return empty.into_any_element();
        }
        let button = |action: AttachmentAction| {
            Button::new(action.id(), tr(cx, action.label()))
                .icon(action.icon())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.run(action, cx)))
        };
        empty
            .with_detail(tr(cx, "attachments-attached-fonts-are-used-to"))
            .with_detail(tr(cx, "attachments-drop-files-here"))
            .with_button(button(AttachmentAction::AttachFont))
            .with_button(button(AttachmentAction::AttachGraphic))
            .into_any_element()
    }

    fn render_row(
        &self,
        index: usize,
        row: &AttachmentRow,
        has_keyboard: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let c = ControlColours::active(cx);
        let list = self.list.as_ref();
        let is_chosen = list.is_some_and(|list| list.is_selected(index));
        let is_current = list.is_some_and(|list| list.anchor() == Some(index));
        let taken = 2.0 * ROW_PADDING + 2.0 * ROW_GAP + ROW_ICON + SIZE_WIDTH;
        let name = elide_middle(&row.name, px(self.width.get() - taken), window, cx);
        let (icon, kind) = if row.font {
            ("tag-font", "attachments-font")
        } else {
            ("image", "attachments-graphic")
        };
        let size = data_size(row.size);
        let kind = tr(cx, kind);
        let hover = rgba(c.hover);
        let element = div()
            .id(("attachment-row", index))
            .role(Role::ListItem)
            .aria_label(format!("{}, {kind}, {size}", row.name))
            .aria_selected(is_chosen)
            .relative()
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(ROW_PADDING))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(ROW_GAP))
            .when(is_chosen, |row| row.bg(rgba(c.select)))
            .when(!is_chosen, |row| row.hover(move |s| s.bg(hover)))
            .child(
                div()
                    .flex_none()
                    .child(theme_icon(icon, ROW_ICON, true, window, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_align_for(dir)
                    .child(name),
            )
            .child(
                div()
                    .w(px(SIZE_WIDTH))
                    .flex_none()
                    .whitespace_nowrap()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(rgba(c.muted))
                    .text_align_for(dir.flipped())
                    .child(size.clone()),
            )
            .when(is_current && has_keyboard, |row| {
                row.child(row_focus_frame(&c))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.choose(index, event.modifiers(), cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    let list = this.list.as_ref();
                    if !list.is_some_and(|list| list.is_selected(index)) {
                        this.choose(index, Modifiers::default(), cx);
                    }
                    this.open_menu(event.position, window, cx);
                }),
            );
        let tip = format!("{}\n{kind} · {size}", row.name);
        with_tooltip(element, Some(tip.into())).into_any_element()
    }

    fn render_list(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let has_keyboard = tab_focused(&self.focus, window, cx);
        let rows = self.rows().iter().enumerate();
        let rows: Vec<AnyElement> = rows
            .map(|(index, row)| self.render_row(index, row, has_keyboard, window, cx))
            .collect();
        let list = div()
            .id("attachments-list")
            .role(Role::List)
            .aria_label(tr(cx, TITLE))
            .track_focus(&self.focus)
            .tab_index(0)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &ShowFocusedContextMenu, window, cx| {
                this.open_menu_at_row(window, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(measure_width(&self.width, cx))
            .child(list)
            .child(ScrollBar::vertical("attachments-scroll", &self.scroll).at_edge())
            .into_any_element()
    }
}

impl Focusable for AttachmentsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<PanelEvent> for AttachmentsPanel {}

impl BasePanel for AttachmentsPanel {
    fn panel_name(&self) -> &'static str {
        ATTACHMENTS_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        PanelState::new(ATTACHMENTS_PANEL_NAME)
    }
}

impl Panel for AttachmentsPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(tr(cx, TITLE))
    }
}

impl Render for AttachmentsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(cx);
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgba(ControlColours::active(cx).text));
        let root = if self.rows().is_empty() {
            let empty = div()
                .track_focus(&self.focus)
                .size_full()
                .child(self.render_empty(cx));
            root.child(empty)
        } else {
            root.child(self.render_toolbar(cx))
                .child(rule_line(cx))
                .child(self.render_list(window, cx))
        };
        let panel = cx.weak_entity();
        root.when(self.can_attach(), |root| {
            root.child(file_drop_area(window, cx, move |paths, _, cx| {
                let _ = panel.update(cx, |this, cx| this.take_dropped(paths, cx));
            }))
        })
        .child(
            div()
                .absolute()
                .child(self.messages.read(cx).box_view().clone()),
        )
    }
}

pub struct AttachmentsPanelRegistration;

impl PanelRegistration for AttachmentsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("attach".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(220.0), px(160.0)),
            ..PanelDescriptor::new(ATTACHMENTS_PANEL_NAME, TITLE)
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let shell = settings_window(window, cx);
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let panel = cx.new(|cx| AttachmentsPanel::new(shell, cx));
        DockPanelEntry::new(meta, panel)
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_shell::WorkspaceEntity;

    use super::*;

    const SHELL: WindowId = WindowId(0);

    fn graphic(name: &str) -> AttachmentFile {
        AttachmentFile {
            name: name.to_owned(),
            bytes: b"image".to_vec(),
        }
    }

    fn open_with_graphics(
        names: &[&str],
        cx: &mut App,
    ) -> (DocumentId, Entity<DocumentSessionEntity>) {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let document = workspace.update(cx, |workspace, cx| workspace.create_new(cx));
        let session = AttachmentsPanel::session_of(document, cx).expect("open");
        let files: Vec<AttachmentFile> = names.iter().map(|name| graphic(name)).collect();
        session.update(cx, |session, cx| {
            session.update_session(cx, |session| attach_loaded_files(session, &[], &files))
        });
        (document, session)
    }

    fn install(cx: &mut App) {
        let i18n = cx.new(|_| I18nEntity::bundled());
        cx.set_global(I18nHandle(i18n));
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace));
    }

    #[gpui::test]
    fn remove_acts_on_the_document_shown_now_and_one_undo_brings_all_back(cx: &mut TestAppContext) {
        let (panel, first, second) = cx.update(|cx| {
            install(cx);
            let (_, first) = open_with_graphics(&["first.png"], cx);
            let panel = cx.new(|cx| AttachmentsPanel::new(SHELL, cx));
            panel.update(cx, |panel, cx| {
                panel.refresh(cx);
                panel.choose(0, Modifiers::default(), cx);
            });
            let (_, second) = open_with_graphics(&["a.png", "b.png", "c.png"], cx);
            (panel, first, second)
        });
        cx.run_until_parked();
        let names = |session: &Entity<DocumentSessionEntity>, cx: &mut TestAppContext| {
            let rows = session.read_with(cx, |session, _| attachment_rows(session.session()));
            rows.into_iter().map(|row| row.name).collect::<Vec<_>>()
        };
        panel.update(cx, |panel, cx| {
            panel.run(AttachmentAction::Remove, cx);
            panel.choose(0, Modifiers::default(), cx);
            panel.choose(1, Modifiers::shift(), cx);
            panel.run(AttachmentAction::Remove, cx);
        });
        assert_eq!(names(&first, cx), ["first.png"]);
        assert_eq!(names(&second, cx), ["c.png"]);
        second.update(cx, |session, cx| session.undo(cx));
        assert_eq!(names(&second, cx), ["a.png", "b.png", "c.png"]);
    }

    #[gpui::test]
    fn replace_all_answers_for_the_files_left_and_skip_for_one(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hk-extract-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let names = ["a.png", "b.png", "c.png"];
        for name in names {
            std::fs::write(folder.join(name), "earlier").expect("write");
        }
        let view = cx.update(|cx| {
            install(cx);
            let (document, _) = open_with_graphics(&names, cx);
            let queue = names.iter().enumerate().map(|(row, name)| Extraction {
                row,
                name: (*name).to_owned(),
                target: Some(folder.join(name)),
                may_replace: false,
            });
            let extracting = Extracting::new(document, queue.collect());
            let view = cx.new(|cx| AttachmentsPanel::new(SHELL, cx));
            view.update(cx, |view, cx| view.extract_all(extracting, cx));
            view
        });
        let answer = |choice: &str, cx: &mut TestAppContext| {
            view.update(cx, |view, cx| {
                let question = view.messages.read(cx).box_view().clone();
                question.update(cx, |question, cx| assert!(question.choose(choice, cx)));
            });
            cx.run_until_parked();
        };
        answer("skip", cx);
        answer("replaceAll", cx);
        let now = names.map(|name| std::fs::read(folder.join(name)).expect("read"));
        std::fs::remove_dir_all(&folder).expect("clean up");
        assert_eq!(
            now,
            [b"earlier".to_vec(), b"image".to_vec(), b"image".to_vec()]
        );
    }

    #[test]
    fn sizes_read_like_qt_formatted_data_size() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (1023, "1023 bytes"),
            (1024, "1.0 KiB"),
            (1_151, "1.1 KiB"),
            (10 * 1024 * 1024, "10.0 MiB"),
        ] {
            assert_eq!(data_size(bytes), text);
        }
    }
}
