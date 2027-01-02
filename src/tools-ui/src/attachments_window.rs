use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, ClickEvent, Context, Entity,
    FocusHandle, Focusable, Global, KeyDownEvent, Modifiers, Pixels, ScrollHandle, SharedString,
    Subscription, TextRun, Window, accesskit::Role, div, prelude::*, px,
};
use hikari_document::{
    AttachmentFile, AttachmentKind, AttachmentRow, AttachmentWarning, AttachmentWindowModel,
    DocumentId, DocumentSession, ExtractOutcome, attach_loaded_files, attachment_file_path,
    attachment_rows, attachment_warnings, extract_attachment, load_attachment_files,
    remove_attachments,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ControlColours, ScrollBar, rgba};
use hikari_shell::{
    CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec, DocumentSessionChanged,
    DocumentSessionEntity, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter,
    I18nHandle, LastDirMemory, LocaleDirectionExt as _, LogSeverity, MessageBoxSpec, MessageChoice,
    MessageChoiceRole, MessageHost, Need, NoticeSeverity, OpenFileRequest, OpenFolderRequest,
    SaveFileRequest, SettingsHandle, WindowDocumentChanged, WorkspaceHandle, command_window,
    is_shell_window_open, log_notice, open_dialog_window, program_direction,
};
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};
use serde_json::json;

use crate::file_notice::post_file_notice;

pub const ATTACHMENTS_COMMAND_ID: &str = "GLOBAL_OPEN_ATTACHMENTS";

const FONT_EXTENSIONS: [&str; 4] = ["ttf", "ttc", "otf", "otc"];
const GRAPHIC_EXTENSIONS: [&str; 8] = ["bmp", "gif", "jpg", "jpeg", "ico", "png", "wmf", "emf"];
const FONT_ROLE: FileDialogRole = FileDialogRole::Custom("attachmentFont");
const GRAPHIC_ROLE: FileDialogRole = FileDialogRole::Custom("attachmentGraphic");
const EXTRACT_ROLE: FileDialogRole = FileDialogRole::Custom("attachmentExtract");

const LIST_WIDTH: f32 = 560.0;
const LIST_HEIGHT: f32 = 300.0;
const HEADER_HEIGHT: f32 = 26.0;
const ROW_HEIGHT: f32 = 30.0;
const COLUMN_WIDTH: f32 = 90.0;
const COLUMN_GAP: f32 = 12.0;
const PAD_LEFT: f32 = 10.0;
const PAD_RIGHT: f32 = 14.0;

#[derive(Default)]
struct AttachmentsWindows(HashMap<WindowId, Entity<AttachmentsWindow>>);

impl Global for AttachmentsWindows {}

/// The Attachments window: the fonts and graphics in the ASS subtitles open in one main window
/// (`Attachments.qml`).
pub struct AttachmentsWindow {
    shell: WindowId,
    model: Option<AttachmentWindowModel>,
    document: Option<DocumentId>,
    revision: u64,
    focus: FocusHandle,
    scroll: ScrollHandle,
    messages: Entity<MessageHost>,
    dialog: Option<DialogWindowHandle>,
    session_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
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

fn attachments_window_of(shell: WindowId, cx: &mut App) -> Entity<AttachmentsWindow> {
    let known = cx.default_global::<AttachmentsWindows>().0.get(&shell);
    known.cloned().unwrap_or_else(|| {
        let view = cx.new(|cx| AttachmentsWindow::new(shell, cx));
        let windows = cx.default_global::<AttachmentsWindows>();
        windows.0.insert(shell, view.clone());
        view
    })
}

/// Opens the Attachments window of `window`'s main window, or brings it to the front.
pub fn open_attachments_window(window: &mut Window, cx: &mut App) {
    let Some(shell) = command_window(Some(window), cx) else {
        return;
    };
    let view = attachments_window_of(shell, cx);
    view.update(cx, |this, cx| this.follow_shell_document(cx));
    if let Some(open) = view.read(cx).dialog.clone().filter(|d| d.is_open(cx)) {
        open.raise(cx);
        return;
    }
    let mut spec = DialogWindowSpec::titled("attachments", "attachments-attachments-67eef1e3");
    spec.resizable = true;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    let closing = view.downgrade();
    spec.on_enter = Some(Rc::new(move |_, cx| {
        closing.update(cx, |this, cx| this.close(cx)).ok();
    }));
    let dialog = open_dialog_window(window, cx, view.clone(), spec);
    view.update(cx, |this, _| this.dialog = dialog);
}

pub(crate) fn register_attachments_command(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(ATTACHMENTS_COMMAND_ID, |_, window, cx| {
            if let Some(window) = window {
                open_attachments_window(window, cx);
            } else if let Some(active) = cx.active_window() {
                active
                    .update(cx, |_, window, cx| open_attachments_window(window, cx))
                    .ok();
            }
            Ok(json!({ "dialog": "attachments" }))
        });
        registry.set_needs(ATTACHMENTS_COMMAND_ID, &[Need::AssDocument]);
    });
}

impl AttachmentsWindow {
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
            cx.on_window_closed(move |cx, _| {
                if !is_shell_window_open(shell, cx) {
                    let windows = cx.default_global::<AttachmentsWindows>();
                    windows.0.remove(&shell);
                }
            }),
        ];
        Self {
            shell,
            model: None,
            document: None,
            revision: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            messages: cx.new(|cx| MessageHost::new(i18n, cx)),
            dialog: None,
            session_sub: None,
            _subs: subs,
        }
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
            self.model = None;
        }
        self.document = active;
        self.session_sub = session.as_ref().map(|session| {
            cx.subscribe(session, |this, session, _: &DocumentSessionChanged, cx| {
                this.sync(session.read(cx).session(), false);
                cx.notify();
            })
        });
        if let Some(session) = session {
            self.sync(session.read(cx).session(), true);
        }
        cx.notify();
    }

    fn sync(&mut self, session: &DocumentSession, force: bool) {
        let can_attach = hikari_document::can_attach(session);
        match self.model.as_mut() {
            Some(model)
                if !force
                    && self.revision == session.revision()
                    && model.can_attach() == can_attach => {}
            Some(model) => model.sync(session),
            None => self.model = Some(AttachmentWindowModel::from_session(session)),
        }
        self.revision = session.revision();
    }

    fn close(&self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog.clone() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }

    fn rows(&self) -> &[AttachmentRow] {
        self.model.as_ref().map_or(&[], |model| model.rows())
    }

    fn can_attach(&self) -> bool {
        self.model.as_ref().is_some_and(|model| model.can_attach())
    }

    fn can_extract(&self) -> bool {
        self.model.as_ref().is_some_and(|model| model.can_extract())
    }

    fn can_remove(&self) -> bool {
        self.model.as_ref().is_some_and(|model| model.can_remove())
    }

    fn with_session<R>(
        &self,
        document: Option<DocumentId>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentSession) -> R,
    ) -> Option<R> {
        let session = Self::session_of(document?, cx)?;
        Some(session.update(cx, |session, cx| session.update_session(cx, f)))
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
        let document = self.document;
        let this = cx.entity().downgrade();
        let backend = Arc::clone(cx.global::<FileDialogService>().backend());
        backend.open_files(
            request,
            folder,
            prompt,
            cx,
            Box::new(move |outcome, cx| {
                if let FileDialogOutcome::Selected(paths) = outcome {
                    this.update(cx, |this, cx| this.load(document, kind, paths, cx))
                        .ok();
                }
            }),
        );
    }

    fn load(
        &mut self,
        document: Option<DocumentId>,
        kind: AttachmentKind,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let reading = cx.background_spawn(async move { load_attachment_files(&paths) });
        cx.spawn(async move |this, cx| {
            let loaded = reading.await;
            this.update(cx, |this, cx| match loaded {
                Ok(files) => this.attach(document, kind, files, cx),
                Err(name) => {
                    let title = tr(cx, "attachments-attachments-67eef1e3");
                    let text = tr_args(cx, "attachments-could-not-read-nothing-was", &[&name]);
                    log_notice(cx, LogSeverity::Error, title, text);
                }
            })
            .ok();
        })
        .detach();
    }

    fn attach(
        &mut self,
        document: Option<DocumentId>,
        kind: AttachmentKind,
        files: Vec<AttachmentFile>,
        cx: &mut Context<Self>,
    ) {
        let fonts = kind == AttachmentKind::Font;
        let warnings: Vec<String> = document
            .and_then(|id| Self::session_of(id, cx))
            .map(|session| attachment_warnings(session.read(cx).session(), fonts, &files))
            .unwrap_or_default()
            .iter()
            .map(|warning| warning_text(cx, warning))
            .collect();
        if warnings.is_empty() {
            self.with_session(document, cx, |session| {
                attach_loaded_files(session, kind, &files, false)
            });
            return;
        }
        let title = if fonts {
            "attachments-attach-fonts"
        } else {
            "attachments-attach-graphics"
        };
        let spec = MessageBoxSpec {
            title: tr(cx, title),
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
        self.ask(spec, cx, move |this, choice, cx| {
            if choice == "attach" {
                this.with_session(document, cx, |session| {
                    attach_loaded_files(session, kind, &files, false)
                });
            }
        });
    }

    fn ask(
        &mut self,
        spec: MessageBoxSpec,
        cx: &mut Context<Self>,
        answer: impl FnOnce(&mut Self, &str, &mut Context<Self>) + 'static,
    ) {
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
        if !self.can_remove() {
            return;
        }
        let rows = self
            .model
            .as_ref()
            .map_or_else(Vec::new, |model| model.selected_rows());
        self.with_session(self.document, cx, |session| {
            remove_attachments(session, &rows)
        });
    }

    fn extract(&mut self, cx: &mut Context<Self>) {
        let (Some(model), Some(document)) = (&self.model, self.document) else {
            return;
        };
        let chosen: Vec<(usize, String)> = model
            .selected_rows()
            .into_iter()
            .map(|row| (row, model.rows()[row].name.clone()))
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
            let mut count = FluentArgs::new();
            count.set("count", FluentValue::from(extracting.written.len() as i64));
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            let text = i18n.runtime().format("attachments-extracted", &count);
            let title = tr(cx, "attachments-attachments-67eef1e3");
            let button = "attachments-show-the-folder";
            post_file_notice(title, text, button, first.clone(), cx);
        }
        if extracting.failed.is_empty() {
            return;
        }
        let names = extracting.failed.iter().map(|name| format!("“{name}”"));
        let names = names.collect::<Vec<_>>().join(", ");
        let spec = MessageBoxSpec {
            title: tr(cx, "attachments-extract-50747070"),
            text: tr_args(cx, "attachments-could-not-write", &[&names]),
            severity: NoticeSeverity::Error,
            ..Default::default()
        };
        self.ask(spec, cx, |_, _, _| {});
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
        if let Some(model) = self.model.as_mut() {
            model.choose(row, modifiers.shift, modifiers.secondary(cx));
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            key @ ("up" | "down") => {
                if let Some(model) = self.model.as_mut() {
                    model.step(key == "down", modifiers.shift, modifiers.secondary(cx));
                    if let Some(anchor) = model.anchor() {
                        self.scroll.scroll_to_item(anchor);
                    }
                }
            }
            "delete" => self.remove(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_header(&self, c: &ControlColours, cx: &App) -> AnyElement {
        let dir = program_direction(cx);
        let label = |id: &str| {
            div()
                .type_role(TypeRole::SMALL, cx)
                .text_color(rgba(c.muted))
                .child(tr(cx, id))
        };
        div()
            .flex_none()
            .w_full()
            .h(px(HEADER_HEIGHT))
            .ps_for(dir, px(PAD_LEFT))
            .pe_for(dir, px(PAD_RIGHT))
            .pt(px(1.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(COLUMN_GAP))
            .bg(rgba(c.raised))
            .border_b_1()
            .border_color(rgba(c.line))
            .child(label("attachments-name").flex_1())
            .child(label("attachments-type").w(px(COLUMN_WIDTH)))
            .child(
                label("attachments-size")
                    .w(px(COLUMN_WIDTH))
                    .text_align_for(dir.flipped()),
            )
            .into_any_element()
    }

    fn render_row(
        &self,
        index: usize,
        row: &AttachmentRow,
        c: &ControlColours,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let chosen = self
            .model
            .as_ref()
            .is_some_and(|model| model.is_selected(index));
        let taken = PAD_LEFT + PAD_RIGHT + 2.0 * (COLUMN_GAP + COLUMN_WIDTH);
        let name_width = self.scroll.bounds().size.width - px(taken);
        let kind = if row.font {
            "attachments-font"
        } else {
            "attachments-graphic"
        };
        let hover = rgba(c.hover);
        div()
            .id(("attachment-row", index))
            .role(Role::ListItem)
            .aria_label(row.name.clone())
            .aria_selected(chosen)
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .ps_for(dir, px(PAD_LEFT))
            .pe_for(dir, px(PAD_RIGHT))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(COLUMN_GAP))
            .cursor_pointer()
            .when(chosen, |row| row.bg(rgba(c.select)))
            .when(!chosen, |row| row.hover(move |s| s.bg(hover)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(elide_middle(&row.name, name_width, window, cx)),
            )
            .child(div().w(px(COLUMN_WIDTH)).flex_none().child(tr(cx, kind)))
            .child(
                div()
                    .w(px(COLUMN_WIDTH))
                    .flex_none()
                    .text_align_for(dir.flipped())
                    .child(data_size(row.size)),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.choose(index, event.modifiers(), cx);
            }))
            .into_any_element()
    }
}

impl DialogContent for AttachmentsWindow {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new("attachments-attach-font", tr(cx, "attachments-attach-font"))
                .icon("attach")
                .disabled(!self.can_attach())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pick_files(AttachmentKind::Font, cx);
                }))
                .into_any_element(),
            Button::new(
                "attachments-attach-graphic",
                tr(cx, "attachments-attach-graphic"),
            )
            .icon("attach")
            .disabled(!self.can_attach())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.pick_files(AttachmentKind::Graphic, cx);
            }))
            .into_any_element(),
            Button::new(
                "attachments-extract",
                tr(cx, "attachments-extract-f61e919d"),
            )
            .icon("export")
            .disabled(!self.can_extract())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.extract(cx)))
            .into_any_element(),
            Button::new("attachments-remove", tr(cx, "attachments-remove"))
                .icon("delete")
                .disabled(!self.can_remove())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove(cx)))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new("attachments-close", tr(cx, "attachments-close"))
                .primary()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)))
                .into_any_element(),
        ]
    }
}

impl Focusable for AttachmentsWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AttachmentsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let rows = self.rows().to_vec();
        let items: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_row(index, row, &c, window, cx))
            .collect();
        let empty = items.is_empty().then(|| {
            let text = if self.can_attach() {
                "attachments-these-subtitles-have-no-attachments"
            } else {
                "attachments-only-ass-subtitles-hold-attachments"
            };
            div()
                .absolute()
                .inset_0()
                .px(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .text_center()
                .text_color(rgba(c.muted))
                .child(tr(cx, text))
        });
        let list = div()
            .id("attachments-list")
            .role(Role::List)
            .aria_label(tr(cx, "attachments-attachments-67eef1e3"))
            .track_focus(&self.focus)
            .tab_index(0)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(items);
        let bar = ScrollBar::vertical("attachments-scroll", &self.scroll).at_edge();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(LIST_WIDTH))
                    .min_h(px(LIST_HEIGHT))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(4.0))
                    .bg(rgba(c.field))
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(self.render_header(&c, cx))
                    .child(div().relative().flex_1().min_h_0().child(list).child(bar))
                    .children(empty),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgba(c.muted))
                    .child(tr(cx, "attachments-attached-fonts-are-used-to")),
            )
            .child(
                div()
                    .absolute()
                    .child(self.messages.read(cx).box_view().clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Empty, TestAppContext};
    use hikari_shell::{I18nEntity, WorkspaceEntity, register_shell_window};

    use super::*;

    #[gpui::test]
    fn a_main_window_takes_its_attachments_window_along_when_it_closes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace));
        });
        let mains = [(); 2].map(|()| cx.add_window(|_, _| Empty));
        let [closed, kept] = mains.map(|main| {
            main.update(cx, |_, window, cx| {
                let shell = register_shell_window(window, cx);
                attachments_window_of(shell, cx).downgrade()
            })
            .expect("open")
        });
        mains[0]
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        assert!(closed.upgrade().is_none());
        assert!(kept.upgrade().is_some());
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
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let document = workspace.update(cx, |workspace, cx| workspace.create_new(cx));
            let session = AttachmentsWindow::session_of(document, cx).expect("open");
            let files = names.map(|name| AttachmentFile {
                name: name.to_owned(),
                bytes: b"image".to_vec(),
            });
            session.update(cx, |session, cx| {
                session.update_session(cx, |session| {
                    attach_loaded_files(session, AttachmentKind::Graphic, &files, false)
                })
            });
            let queue = names.iter().enumerate().map(|(row, name)| Extraction {
                row,
                name: (*name).to_owned(),
                target: Some(folder.join(name)),
                may_replace: false,
            });
            let extracting = Extracting::new(document, queue.collect());
            let view = cx.new(|cx| AttachmentsWindow::new(WindowId(0), cx));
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
