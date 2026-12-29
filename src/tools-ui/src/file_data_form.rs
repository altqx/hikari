use std::borrow::Cow;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::accesskit::Role;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::document_files::relative_file_path;
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::{CURRENT_ENGINE, IncludeError, IncludeSpec, format_hss_time, parse_hss_time};
use hikari_hss_session::{
    EpisodeInfo, FsIncludeResolver, HssBinding, HssEditError, IncludeContents, IncludeEntry,
    include_contents, set_episode_info, set_included_files,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ControlColours, RADIUS, TextField, ToolButton, rgba};
use hikari_shell::{
    CommandRegistry, DocumentSessionChanged, DocumentSessionEntity, FileDialogOutcome,
    FileDialogRole, FileDialogService, FileFilter, LocaleDirectionExt as _, OpenFileRequest,
    program_direction,
};
use hikari_subtitle::DocumentTime;
use hikari_theme::{TypeRole, UiFontStyled as _};
use serde_json::Value;

use crate::file_problems::file_text;
use crate::find_replace_panel::OpenFoundFile;
use crate::qt_controls::{FormSection, form_row, role_px};
use crate::with_app_i18n;

const ROW_HEIGHT: f32 = 32.0;
const LEAST_ROWS: f32 = 2.0;
const DELAY_WIDTH: f32 = 90.0;
const UPDATE_RULES_COMMAND: &str = "GLOBAL_UPDATE_GENERATED_LINE_RULES";

fn t(key: &str, cx: &App) -> String {
    with_app_i18n(cx, |i| i.get(key).into_owned())
}

fn t_args(key: &str, args: &[(&'static str, FluentValue<'static>)], cx: &App) -> String {
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    with_app_i18n(cx, |i| i.format(key, &fluent))
}

struct IncludeRow {
    path: String,
    was: Option<usize>,
    contents: Result<IncludeContents, IncludeError>,
    delay: Entity<InputState>,
    _changed: Subscription,
}

/// Why the last file wasn't added.
enum Refusal {
    Outside(PathBuf),
    Said(String),
}

pub(crate) struct FileDataChanges {
    info: Option<EpisodeInfo>,
    includes: Option<(Vec<IncludeEntry>, PathBuf, Option<PathBuf>)>,
}

/// Why nothing was changed, with the error of the included file when it is one.
pub(crate) struct NotChanged(pub Option<IncludeError>);

impl FileDataChanges {
    pub fn apply(&self, session: &mut DocumentSession, step: &str) -> Result<(), NotChanged> {
        if self.info.is_none() && self.includes.is_none() {
            return Ok(());
        }
        let mut failed = None;
        let command = Command::new(
            step.as_bytes(),
            session.revision(),
            Default::default(),
            false,
            |document: &mut SubtitleDocument| {
                if let Some(info) = &self.info
                    && set_episode_info(document, info).is_err()
                {
                    return false;
                }
                let Some((entries, file, project)) = &self.includes else {
                    return true;
                };
                let set = set_included_files(document, entries, file, project.as_deref());
                if let Err(HssEditError::Edit(error)) = &set {
                    failed = Some(error.clone());
                }
                set.is_ok()
            },
        );
        session.run(command).map_err(|_| NotChanged(failed))
    }
}

/// The parts of Script properties that only a `.hss` has.
pub(crate) struct FileDataForm {
    file: Option<PathBuf>,
    project: Option<PathBuf>,
    window: WindowId,
    fields: [Entity<InputState>; 3],
    rows: Vec<IncludeRow>,
    read: Vec<IncludeEntry>,
    chosen: Option<usize>,
    list: FocusHandle,
    refusal: Option<Refusal>,
    read_only: bool,
    engine: u32,
    _session_sub: Subscription,
}

impl FileDataForm {
    /// `None` for a Document of another format.
    pub fn new(
        session: Entity<DocumentSessionEntity>,
        file: Option<PathBuf>,
        project: Option<PathBuf>,
        shell: WindowId,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let (info, read, read_only, engine) = {
            let document = session.read(cx).document();
            let binding = HssBinding::of(document)?;
            (
                binding.episode_info(),
                binding.included_files(),
                !binding.read_only().is_empty(),
                binding.hss().header.engine,
            )
        };
        Some(cx.new(|cx| {
            let fields = [info.episode, info.language, info.source_language].map(|text| {
                cx.new(|cx| {
                    let mut state = InputState::new(window, cx);
                    state.set_value(text, window, cx);
                    state
                })
            });
            let session_sub = cx.subscribe(
                &session,
                |this: &mut Self, session, _: &DocumentSessionChanged, cx| {
                    if let Some(binding) = HssBinding::of(session.read(cx).document()) {
                        this.engine = binding.hss().header.engine;
                        this.read_only = !binding.read_only().is_empty();
                        cx.notify();
                    }
                },
            );
            let mut form = Self {
                file,
                project,
                window: shell,
                fields,
                rows: Vec::new(),
                read: read.clone(),
                chosen: None,
                list: cx.focus_handle(),
                refusal: None,
                read_only,
                engine,
                _session_sub: session_sub,
            };
            for entry in read {
                let contents = form.contents(&entry.spec.path);
                let row = form.row(entry, contents, window, cx);
                form.rows.push(row);
            }
            form
        }))
    }

    fn resolver(&self) -> Option<FsIncludeResolver> {
        let file = self.file.as_deref()?;
        Some(FsIncludeResolver::new(file, self.project.as_deref()))
    }

    fn contents(&self, path: &str) -> Result<IncludeContents, IncludeError> {
        match self.resolver() {
            Some(resolver) => include_contents(&resolver, path),
            None => Err(IncludeError::NotFound(path.to_owned())),
        }
    }

    fn row(
        &self,
        entry: IncludeEntry,
        contents: Result<IncludeContents, IncludeError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> IncludeRow {
        let delay = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(format_hss_time(entry.spec.offset), window, cx);
            state
        });
        let changed = cx.subscribe(&delay, |_, _, _: &InputEvent, cx| cx.notify());
        IncludeRow {
            path: entry.spec.path,
            was: entry.was,
            contents,
            delay,
            _changed: changed,
        }
    }

    fn delay_of(row: &IncludeRow, cx: &App) -> Option<DocumentTime> {
        let text = row.delay.read(cx).value();
        let text = text.trim();
        if text.is_empty() {
            return Some(DocumentTime::from_microseconds(0));
        }
        parse_hss_time(text.strip_prefix('+').unwrap_or(text), true).ok()
    }

    pub fn can_save(&self, cx: &App) -> bool {
        !self.read_only
            && self
                .rows
                .iter()
                .all(|row| Self::delay_of(row, cx).is_some())
    }

    fn entries(&self, cx: &App) -> Vec<IncludeEntry> {
        let entries = self.rows.iter().map(|row| IncludeEntry {
            spec: IncludeSpec {
                path: row.path.clone(),
                offset: Self::delay_of(row, cx).unwrap_or_default(),
            },
            was: row.was,
        });
        entries.collect()
    }

    fn info(&self, cx: &App) -> EpisodeInfo {
        let [episode, language, source_language] = self
            .fields
            .each_ref()
            .map(|field| field.read(cx).value().trim().to_owned());
        EpisodeInfo {
            episode,
            language,
            source_language,
        }
    }

    /// What the form asks to change in `document`.
    pub fn changes(&self, document: &SubtitleDocument, cx: &App) -> FileDataChanges {
        let (info, entries) = (self.info(cx), self.entries(cx));
        let held = HssBinding::of(document).map(HssBinding::episode_info);
        let file = self.file.clone().filter(|_| entries != self.read);
        FileDataChanges {
            info: Some(info).filter(|info| held.is_some_and(|held| held != *info)),
            includes: file.map(|file| (entries, file, self.project.clone())),
        }
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = cx
            .try_global::<FileDialogService>()
            .map(|service| Arc::clone(service.backend()))
        else {
            return;
        };
        let folder = self.file.as_deref().and_then(Path::parent);
        let request = OpenFileRequest {
            role: FileDialogRole::Custom("includedHss"),
            prompt_ftl: Cow::Borrowed("script-properties-add-file-title"),
            filters: vec![FileFilter::new("documents-hikarisub-source-hss", ["hss"])],
            multiple: false,
            initial_dir: None,
        };
        let form = cx.weak_entity();
        let shown_in = window.window_handle();
        backend.open_files(
            request,
            folder.map(Path::to_path_buf).unwrap_or_default(),
            t("script-properties-add-file-title", cx).into(),
            cx,
            Box::new(move |outcome, cx| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = shown_in.update(cx, |_, window, cx| {
                    let _ = form.update(cx, |form, cx| form.add(&path, window, cx));
                });
            }),
        );
    }

    pub fn refuse(&mut self, error: &IncludeError, cx: &mut Context<Self>) {
        let said = file_text(error, cx).to_string();
        self.refusal = Some(Refusal::Said(said));
        cx.notify();
    }

    pub fn add(&mut self, added: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.file.clone() else {
            return;
        };
        self.refusal = None;
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let folder = real(file.parent().unwrap_or(Path::new("")));
        let outside = |added: &Path| Some(Refusal::Outside(added.to_path_buf()));
        let Some(path) = relative_file_path(&folder, &real(added)) else {
            self.refusal = outside(added);
            cx.notify();
            return;
        };
        if real(&file) == real(added) {
            return self.refuse(&IncludeError::Cycle(vec![path.clone(), path]), cx);
        }
        match self.contents(&path) {
            Ok(contents) => {
                let entry = IncludeEntry {
                    spec: IncludeSpec {
                        path,
                        offset: DocumentTime::from_microseconds(0),
                    },
                    was: None,
                };
                let row = self.row(entry, Ok(contents), window, cx);
                self.rows.push(row);
                self.chosen = Some(self.rows.len() - 1);
            }
            Err(IncludeError::OutsideProject(_)) => self.refusal = outside(added),
            Err(error) => self.refuse(&error, cx),
        }
        cx.notify();
    }

    fn copy_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Refusal::Outside(from)) = self.refusal.take() else {
            return;
        };
        let folder = self.file.as_deref().and_then(Path::parent);
        match folder.map(|folder| copy_into(&from, folder)) {
            Some(Ok(copy)) => self.add(&copy, window, cx),
            Some(Err(error)) => {
                let name = from.file_name().unwrap_or_default().to_string_lossy();
                let said = t_args(
                    "script-properties-not-copied",
                    &[
                        ("file", name.into_owned().into()),
                        ("reason", error.to_string().into()),
                    ],
                    cx,
                );
                self.refusal = Some(Refusal::Said(said));
            }
            None => {}
        }
        cx.notify();
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.chosen.filter(|at| *at < self.rows.len()) else {
            return;
        };
        self.rows.remove(at);
        self.chosen = self.rows.len().checked_sub(1).map(|last| at.min(last));
        self.refusal = None;
        cx.notify();
    }

    fn target(&self, down: bool) -> Option<(usize, usize)> {
        let from = self.chosen?;
        let to = if down { from + 1 } else { from.checked_sub(1)? };
        (to < self.rows.len()).then_some((from, to))
    }

    fn shift(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some((from, to)) = self.target(down) {
            self.rows.swap(from, to);
            self.chosen = Some(to);
            cx.notify();
        }
    }

    fn open_chosen(&self, cx: &mut Context<Self>) {
        let path = self.chosen.and_then(|at| self.rows.get(at));
        let folder = self.file.as_deref().and_then(Path::parent);
        let (Some(row), Some(folder)) = (path, folder) else {
            return;
        };
        let (path, window) = (folder.join(&row.path), self.window);
        if let Some(open) = cx.try_global::<OpenFoundFile>().map(|open| open.0) {
            cx.defer(move |cx| open(path, window, Box::new(|_, _| {}), cx));
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.list.is_focused(window) || self.rows.is_empty() {
            return;
        }
        let pressed = &event.keystroke;
        let last = self.rows.len() - 1;
        match pressed.key.as_str() {
            "up" | "down" if pressed.modifiers.alt => self.shift(pressed.key == "down", cx),
            "down" => self.chosen = Some(self.chosen.map_or(0, |at| (at + 1).min(last))),
            "up" => self.chosen = Some(self.chosen.map_or(0, |at| at.saturating_sub(1))),
            "delete" => self.remove(cx),
            "enter" => {
                if let Some(row) = self.chosen.and_then(|at| self.rows.get(at)) {
                    row.delay.update(cx, |delay, cx| delay.focus(window, cx));
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn holds(row: &IncludeRow, cx: &App) -> String {
        match &row.contents {
            Ok(contents) => [
                ("script-properties-lines-in-file", contents.lines),
                ("script-properties-styles-in-file", contents.styles),
            ]
            .map(|(key, count)| t_args(key, &[("count", (count as i64).into())], cx))
            .join(", "),
            Err(error) => file_text(error, cx).to_string(),
        }
    }

    pub fn episode_section(&self, cx: &App) -> impl IntoElement + use<> {
        const FIELDS: [(&str, &str); 3] = [
            ("propEpisode", "script-properties-episode"),
            ("propLanguage", "script-properties-language"),
            ("propSourceLanguage", "script-properties-source-language"),
        ];
        let title = t("script-properties-episode-and-languages", cx);
        let mut section = FormSection::new("propEpisodeHeader", title);
        for ((id, key), field) in FIELDS.into_iter().zip(&self.fields) {
            let name = SharedString::from(t(key, cx));
            let field = TextField::new(id, field).aria_label(name.clone());
            let field = div().flex_1().min_w_0().child(field);
            section = section.child(form_row(name, field, cx));
        }
        section.render(cx)
    }

    fn include_row(
        &self,
        at: usize,
        c: &ControlColours,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let row = &self.rows[at];
        let dir = program_direction(cx);
        let chosen = self.chosen == Some(at);
        let holds = Self::holds(row, cx);
        let failed = row.contents.is_err();
        let hover = c.hover;
        let delay_name = t("script-properties-start-later-by", cx);
        div()
            .id(("propInclude", at))
            .role(Role::ListItem)
            .aria_label(format!("{}, {holds}", row.path))
            .aria_selected(chosen)
            .when(chosen, |row| row.aria_active_descendant())
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .px(px(6.0))
            .min_h(px(ROW_HEIGHT))
            .rounded(px(RADIUS))
            .cursor_pointer()
            .when(chosen, |row| row.bg(rgba(c.select)))
            .when(!chosen, |row| row.hover(move |s| s.bg(rgba(hover))))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.chosen = Some(at);
                this.list.focus(window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(row.path.clone()))
                    .child(
                        div()
                            .truncate()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(rgba(if failed { c.danger } else { c.muted }))
                            .child(holds),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(rgba(c.muted))
                    .child(delay_name.clone()),
            )
            .child(
                div().w(px(DELAY_WIDTH)).flex_none().child(
                    TextField::new(("propIncludeDelay", at), &row.delay)
                        .aria_label(delay_name)
                        .error(Self::delay_of(row, cx).is_none()),
                ),
            )
    }

    fn refusal_row(&self, c: &ControlColours, cx: &mut Context<Self>) -> Option<Div> {
        let refusal = self.refusal.as_ref()?;
        let dir = program_direction(cx);
        let said = match refusal {
            Refusal::Outside(_) => t("script-properties-included-in-project-folder", cx),
            Refusal::Said(said) => said.clone(),
        };
        let outside = matches!(refusal, Refusal::Outside(_));
        let copy = t("script-properties-copy-it-here", cx);
        Some(
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgba(c.danger))
                        .child(said),
                )
                .when(outside, |row| {
                    row.child(
                        Button::new("propIncludeCopy", copy).on_click(
                            cx.listener(|this, _, window, cx| this.copy_here(window, cx)),
                        ),
                    )
                }),
        )
    }

    pub fn includes_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let title = t("script-properties-included-files", cx);
        let rows: Vec<_> = (0..self.rows.len())
            .map(|at| self.include_row(at, &c, cx))
            .collect();
        let focused = c.focus;
        let empty = rows.is_empty().then(|| {
            let key = if self.file.is_some() {
                "script-properties-no-included-files"
            } else {
                "script-properties-save-before-including"
            };
            div()
                .p(px(6.0))
                .text_size(role_px(TypeRole::SMALL, cx))
                .text_color(rgba(c.muted))
                .child(t(key, cx))
        });
        let list = div()
            .id("propIncludes")
            .role(Role::List)
            .aria_label(title.clone())
            .track_focus(&self.list)
            .tab_index(0)
            .on_key_down(cx.listener(Self::on_key))
            .w_full()
            .min_h(px(ROW_HEIGHT * LEAST_ROWS))
            .p(px(1.0))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line))
            .rounded(px(RADIUS))
            .focus_visible(move |list| list.border_color(rgba(focused)))
            .children(rows)
            .children(empty);
        let chosen = self.chosen.and_then(|at| self.rows.get(at));
        let can_open = |row: &&IncludeRow| {
            use IncludeError::{AbsolutePathNotAllowed, InvalidPath, OutsideProject};
            !matches!(
                row.contents,
                Err(AbsolutePathNotAllowed(_) | InvalidPath(_) | OutsideProject(_))
            )
        };
        let open = chosen.filter(can_open).map(|row| {
            let name = row.path.rsplit('/').next().unwrap_or(&row.path).to_owned();
            t_args("script-properties-open-file", &[("file", name.into())], cx)
        });
        let can_move = |down| self.target(down).is_some();
        let buttons = div()
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                Button::new("propIncludeAdd", t("script-properties-add-file", cx))
                    .icon("add")
                    .disabled(self.file.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.choose_file(window, cx))),
            )
            .child(
                Button::new("propIncludeRemove", t("script-properties-remove", cx))
                    .disabled(chosen.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
            )
            .child(
                ToolButton::new(
                    "propIncludeUp",
                    "move-up",
                    t("script-properties-move-up", cx),
                )
                .disabled(!can_move(false))
                .on_click(cx.listener(|this, _, _, cx| this.shift(false, cx))),
            )
            .child(
                ToolButton::new(
                    "propIncludeDown",
                    "move-down",
                    t("script-properties-move-down", cx),
                )
                .disabled(!can_move(true))
                .on_click(cx.listener(|this, _, _, cx| this.shift(true, cx))),
            )
            .children(open.map(|label| {
                Button::new("propIncludeOpen", label)
                    .on_click(cx.listener(|this, _, _, cx| this.open_chosen(cx)))
            }));
        FormSection::new("propIncludesHeader", title)
            .child(list)
            .children(self.refusal_row(&c, cx))
            .child(buttons)
            .render(cx)
    }

    fn update_rules_disabled_reason(&self, cx: &App) -> Option<String> {
        if self.read_only {
            Some(t("hss-generated-read-only", cx))
        } else if self.engine >= CURRENT_ENGINE {
            Some(t("hss-rules-are-newest", cx))
        } else {
            None
        }
    }

    pub fn generated_lines_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let title = t("script-properties-generated-lines", cx);
        let about = rules_text(self.engine, cx);
        let disabled_reason = self.update_rules_disabled_reason(cx);
        let mut button = Button::new("propUpdateRules", t("script-properties-update-rules", cx))
            .disabled(disabled_reason.is_some());
        if let Some(reason) = disabled_reason {
            button = button.tooltip(reason.clone()).aria_description(reason);
        } else {
            button = button.on_click(cx.listener(|_, _, _, cx| {
                cx.defer(|cx| {
                    let _ = CommandRegistry::dispatch_global(
                        UPDATE_RULES_COMMAND,
                        &Value::Null,
                        None,
                        cx,
                    );
                });
            }));
        }
        FormSection::new("propGeneratedLinesHeader", title)
            .child(
                div()
                    .w_full()
                    .text_size(role_px(TypeRole::SMALL, cx))
                    .text_color(rgba(c.muted))
                    .child(about),
            )
            .child(div().flex().flex_row_for(dir).child(button))
            .render(cx)
    }
}

fn rules_version(engine: u32) -> Option<&'static str> {
    match engine {
        1 => Some("0.1"),
        _ => None,
    }
}

fn rules_text(engine: u32, cx: &App) -> String {
    match rules_version(engine) {
        Some(version) => t_args(
            "script-properties-rules-version",
            &[("version", version.into())],
            cx,
        ),
        None => t_args(
            "script-properties-rules-level",
            &[("level", i64::from(engine).into())],
            cx,
        ),
    }
}

/// Copies `file` into `folder`, under a new name when another file has its name there.
fn copy_into(file: &Path, folder: &Path) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(file)?;
    let part = |part: Option<&std::ffi::OsStr>| {
        part.map(|part| part.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (stem, extension) = (part(file.file_stem()), part(file.extension()));
    let mut number = 1;
    loop {
        let name = match number {
            1 => format!("{stem}.{extension}"),
            _ => format!("{stem} {number}.{extension}"),
        };
        let copy = folder.join(name);
        match std::fs::File::create_new(&copy) {
            Ok(mut new) => {
                let written = new.write_all(&bytes);
                drop(new);
                if written.is_err() {
                    let _ = std::fs::remove_file(&copy);
                }
                return written.map(|()| copy);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                if std::fs::read(&copy).is_ok_and(|held| held == bytes) {
                    return Ok(copy);
                }
                number += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::copy_into;

    #[test]
    fn a_copy_never_replaces_another_file_with_its_name() {
        let root = std::env::temp_dir().join(format!("hikari-include-copy-{}", std::process::id()));
        let (there, here) = (root.join("there"), root.join("here"));
        for folder in [&there, &here] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(there.join("op.hss"), "new").unwrap();
        std::fs::write(here.join("op.hss"), "mine").unwrap();

        let copy = copy_into(&there.join("op.hss"), &here).unwrap();
        assert_eq!(copy, here.join("op 2.hss"));
        assert_eq!(std::fs::read(&copy).unwrap(), b"new");
        assert_eq!(std::fs::read(here.join("op.hss")).unwrap(), b"mine");
        assert_eq!(copy_into(&there.join("op.hss"), &here).unwrap(), copy);
        std::fs::remove_dir_all(root).unwrap();
    }
}
