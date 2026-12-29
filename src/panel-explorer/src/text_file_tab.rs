use std::path::{Path, PathBuf};
use std::time::SystemTime;

use futures::channel::oneshot;
use gpui::{
    App, AppContext as _, AsyncWindowContext, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, accesskit, div, px,
};
use gpui_component::RopeExt as _;
use gpui_component::input::{Editor, EditorState, GutterStyle, InputEvent, Redo, TabSize, Undo};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ControlColours, body_text, rgba, theme_icon};
use hikari_shell::{
    CommandError, DialogButton, DialogButtonRole, DialogSpec, I18nHandle, LayoutDirection,
    LocaleChanged, LocaleDirectionExt as _, LogNoticeRequest, LogSeverity, ProjectChanged,
    ProjectsHandle, TabView, UiFont, ViewTabId, ViewTabState, WorkspaceHandle, active_theme,
    command_window, open_view_tab, post_notice, shell_window_of, show_dialog, window_project,
    with_text_menu,
};
use hikari_theme::{TypeRole, UiFontStyled as _};
use hikari_workspace::explorer::classify;
use hikari_workspace::explorer_model::{ExplorerRow, ExplorerRowKind};
use serde_json::Value;

use crate::explorer::{
    EXPLORER_PANEL_NAME, refresh_explorers_for_saved_file, row_icon, to_native_path,
};
use crate::text_file::{
    LineEnding, LoadedTextFile, TextFileError, canonical_tab_path, changed_on_disk, display_path,
    line_count, load_text_file, resolve_regular_file_path, save_text_file, text_file_tab_key,
};

const TOOLBAR_PAD_X: f32 = 10.0;
const TOOLBAR_PAD_Y: f32 = 6.0;
const TOOLBAR_GAP: f32 = 8.0;
const STATUS_PAD_X: f32 = 10.0;
const STATUS_PAD_Y: f32 = 4.0;

fn tr(id: &str, cx: &App) -> SharedString {
    match cx.try_global::<I18nHandle>() {
        Some(handle) => handle.0.read(cx).get(id).into_owned().into(),
        None => I18n::bundled().get(id).into_owned().into(),
    }
}

fn tr_args(id: &str, pairs: &[(&str, String)], cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    for (k, v) in pairs {
        args.set(*k, v.as_str());
    }
    match cx.try_global::<I18nHandle>() {
        Some(handle) => handle.0.read(cx).format(id, &args).into(),
        None => I18n::bundled().format(id, &args).into(),
    }
}

fn tr_count(id: &str, count: usize, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    match cx.try_global::<I18nHandle>() {
        Some(handle) => handle.0.read(cx).format(id, &args).into(),
        None => I18n::bundled().format(id, &args).into(),
    }
}

fn direction(cx: &App) -> LayoutDirection {
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).direction())
        .unwrap_or(LayoutDirection::Ltr)
}

fn file_display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| to_native_path(path))
}

fn text_file_icon(path: &Path) -> &'static str {
    let name = file_display_name(path);
    let kind = ExplorerRowKind::from_file_kind(classify(&name));
    let row = ExplorerRow {
        path: path.to_path_buf(),
        name,
        depth: 0,
        kind,
        expandable: false,
        expanded: false,
    };
    row_icon(&row)
}

fn rope_equals_str(editor: &EditorState, expected: &str) -> bool {
    let rope = editor.text();
    if rope.len() != expected.len() {
        return false;
    }
    let mut rest = expected;
    for chunk in rope.chunks() {
        match rest.strip_prefix(chunk) {
            Some(next) => rest = next,
            None => return false,
        }
    }
    rest.is_empty()
}

/// Formats a [`TextFileError`] into a localized user-facing message.
pub fn format_text_file_error(error: &TextFileError, path: &Path, cx: &App) -> SharedString {
    let file = file_display_name(path);
    match error {
        TextFileError::BinaryFile => tr_args("explorer-text-binary-file", &[("file", file)], cx),
        TextFileError::InvalidUtf8 => tr_args("explorer-text-invalid-utf8", &[("file", file)], cx),
        TextFileError::TooLarge { limit, .. } => {
            let megabytes = (*limit / (1024 * 1024)).max(1).to_string();
            tr_args(
                "explorer-text-too-large",
                &[("file", file), ("megabytes", megabytes)],
                cx,
            )
        }
        TextFileError::NotAFile => tr_args("explorer-text-not-a-file", &[("file", file)], cx),
        TextFileError::SymlinkNotAllowed => {
            tr_args("explorer-text-symlink-refused", &[("file", file)], cx)
        }
        TextFileError::Io(reason) => tr_args(
            "explorer-text-open-failed",
            &[("file", file), ("error", reason.clone())],
            cx,
        ),
    }
}

fn format_save_error(error: &TextFileError, path: &Path, cx: &App) -> SharedString {
    match error {
        TextFileError::Io(reason) => tr_args(
            "explorer-text-save-failed",
            &[("file", file_display_name(path)), ("error", reason.clone())],
            cx,
        ),
        other => format_text_file_error(other, path, cx),
    }
}

async fn ask(spec: DialogSpec, cx: &mut AsyncWindowContext) -> Option<String> {
    let (tx, rx) = oneshot::channel();
    let spec = spec.on_close(move |button, _| {
        let _ = tx.send(button.map(str::to_owned));
    });
    let shown = cx.update(|window, cx| show_dialog(window, cx, spec));
    if !matches!(shown, Ok(true)) {
        return None;
    }
    rx.await.ok().flatten()
}

/// Built-in editable UTF-8 text file tab implementing [`TabView`].
pub struct TextFileTab {
    path: PathBuf,
    tab_key: SharedString,
    icon: &'static str,
    opened_in: WindowId,
    cached_project_root: Option<PathBuf>,
    cached_display_path: SharedString,
    editor: Entity<EditorState>,
    saved_content: String,
    line_ending: LineEnding,
    has_bom: bool,
    disk_modified: Option<SystemTime>,
    dirty: bool,
    can_undo: bool,
    can_redo: bool,
    line_count: usize,
    cursor_line: usize,
    cursor_col: usize,
    error_message: Option<SharedString>,
    _editor_sub: Subscription,
    _editor_obs: Subscription,
    _i18n_sub: Option<Subscription>,
    _project_sub: Option<Subscription>,
}

impl TextFileTab {
    /// Creates an editor tab for `path` from already-validated `loaded` contents.
    pub fn new(
        path: PathBuf,
        loaded: LoadedTextFile,
        opened_in: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let canonical = canonical_tab_path(&path);
        let tab_key: SharedString = text_file_tab_key(&canonical).into();
        let icon = text_file_icon(&canonical);
        let project_root = window_project(opened_in, cx).map(|p| p.root);
        let cached_display_path: SharedString =
            display_path(&canonical, project_root.as_deref()).into();
        let initial_lines = line_count(&loaded.content);
        let initial_text = loaded.content.clone();

        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language("plaintext")
                .line_number(true)
                .folding(false)
                .soft_wrap(false);
            state.set_tab_size(
                TabSize {
                    tab_size: 4,
                    hard_tabs: false,
                },
                cx,
            );
            state.set_value(initial_text, window, cx);
            state
        });

        let editor_sub = cx.subscribe(&editor, |this, editor, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.sync_content(&editor, cx);
            }
        });
        let editor_obs = cx.observe(&editor, |this, editor, cx| {
            this.sync_cursor_and_history(&editor, cx);
        });
        let i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|handle| handle.0.clone())
            .map(|i18n| {
                cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| {
                    cx.notify();
                })
            });
        let project_sub = cx
            .try_global::<ProjectsHandle>()
            .map(|handle| handle.0.clone())
            .map(|projects| {
                cx.subscribe(&projects, |this, _, event: &ProjectChanged, cx| {
                    if event.window == this.opened_in {
                        let next_root = window_project(this.opened_in, cx).map(|p| p.root);
                        this.update_cached_display_path(next_root);
                        cx.notify();
                    }
                })
            });

        Self {
            path: canonical,
            tab_key,
            icon,
            opened_in,
            cached_project_root: project_root,
            cached_display_path,
            editor,
            saved_content: loaded.content,
            line_ending: loaded.line_ending,
            has_bom: loaded.has_bom,
            disk_modified: loaded.modified,
            dirty: false,
            can_undo: false,
            can_redo: false,
            line_count: initial_lines,
            cursor_line: 1,
            cursor_col: 1,
            error_message: None,
            _editor_sub: editor_sub,
            _editor_obs: editor_obs,
            _i18n_sub: i18n_sub,
            _project_sub: project_sub,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn has_bom(&self) -> bool {
        self.has_bom
    }

    pub fn line_count(&self) -> usize {
        self.line_count
    }

    pub fn cursor_position(&self) -> (usize, usize) {
        (self.cursor_line, self.cursor_col)
    }

    pub fn disk_modified(&self) -> Option<SystemTime> {
        self.disk_modified
    }

    pub fn error_message(&self) -> Option<&SharedString> {
        self.error_message.as_ref()
    }

    pub fn editor_state(&self) -> &Entity<EditorState> {
        &self.editor
    }

    pub fn current_text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    fn update_cached_display_path(&mut self, next_root: Option<PathBuf>) {
        if next_root != self.cached_project_root {
            self.cached_display_path = display_path(&self.path, next_root.as_deref()).into();
            self.cached_project_root = next_root;
        }
    }

    fn sync_content(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let state = editor.read(cx);
        let next_dirty = !rope_equals_str(state, &self.saved_content);
        let next_lines = state.text().lines_len().max(1);
        let pos = state.cursor_position();
        let next_line = pos.line as usize + 1;
        let next_col = pos.character as usize + 1;
        let next_can_undo = state.can_undo();
        let next_can_redo = state.can_redo();

        let changed = next_dirty != self.dirty
            || next_lines != self.line_count
            || next_line != self.cursor_line
            || next_col != self.cursor_col
            || next_can_undo != self.can_undo
            || next_can_redo != self.can_redo
            || self.error_message.is_some();

        self.dirty = next_dirty;
        self.line_count = next_lines;
        self.cursor_line = next_line;
        self.cursor_col = next_col;
        self.can_undo = next_can_undo;
        self.can_redo = next_can_redo;
        self.error_message = None;
        if changed {
            cx.notify();
        }
    }

    fn sync_cursor_and_history(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let state = editor.read(cx);
        let pos = state.cursor_position();
        let next_line = pos.line as usize + 1;
        let next_col = pos.character as usize + 1;
        let next_can_undo = state.can_undo();
        let next_can_redo = state.can_redo();

        if next_line != self.cursor_line
            || next_col != self.cursor_col
            || next_can_undo != self.can_undo
            || next_can_redo != self.can_redo
        {
            self.cursor_line = next_line;
            self.cursor_col = next_col;
            self.can_undo = next_can_undo;
            self.can_redo = next_can_redo;
            cx.notify();
        }
    }

    fn changed_on_disk(&self) -> bool {
        changed_on_disk(
            &self.path,
            &self.saved_content,
            self.line_ending,
            self.has_bom,
        )
    }

    fn save_or_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if self.changed_on_disk() {
            self.ask_to_overwrite(window, cx)
        } else {
            Task::ready(self.save(cx).is_ok())
        }
    }

    fn ask_to_overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let file = file_display_name(&self.path);
        let message = tr_args(
            "explorer-text-changed-on-disk-message",
            &[("file", file)],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let spec = DialogSpec::new(
                "textFileChangedOnDisk",
                "explorer-text-changed-on-disk-title",
            )
            .message(message)
            .buttons(vec![
                DialogButton {
                    id: "overwrite".into(),
                    label_ftl: "explorer-text-overwrite".into(),
                    role: DialogButtonRole::Danger,
                },
                DialogButton {
                    id: "reload".into(),
                    label_ftl: "explorer-text-reload".into(),
                    role: DialogButtonRole::Secondary,
                },
                DialogButton {
                    id: "cancel".into(),
                    label_ftl: "explorer-cancel".into(),
                    role: DialogButtonRole::Cancel,
                },
            ])
            .default_button("cancel");
            let answer = ask(spec, cx).await;
            match answer.as_deref() {
                Some("overwrite") => this
                    .update(cx, |view, cx| view.save(cx).is_ok())
                    .unwrap_or(false),
                Some("reload") => {
                    let _ = this.update_in(cx, |view, window, cx| {
                        let _ = view.reload_from_disk(window, cx);
                    });
                    false
                }
                _ => false,
            }
        })
    }

    /// Saves the current buffer atomically to disk, preserving line endings and UTF-8 BOM, even
    /// over changes made outside the app.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), TextFileError> {
        let content = self.editor.read(cx).value().to_string();
        match save_text_file(&self.path, &content, self.line_ending, self.has_bom) {
            Ok(modified) => {
                self.saved_content = content;
                self.disk_modified = modified;
                self.dirty = false;
                self.error_message = None;
                let saved_path = self.path.clone();
                cx.defer(move |cx| refresh_explorers_for_saved_file(&saved_path, cx));
                cx.notify();
                Ok(())
            }
            Err(err) => {
                let message = format_save_error(&err, &self.path, cx);
                let title = tr("explorer-text-save-failed-title", cx);
                self.error_message = Some(message.clone());
                post_notice(
                    cx,
                    LogNoticeRequest::new(
                        LogSeverity::Error,
                        title.to_string(),
                        message.to_string(),
                    ),
                );
                cx.notify();
                Err(err)
            }
        }
    }

    /// Reloads the file from disk, replacing editor contents and clearing the dirty flag.
    pub fn reload_from_disk(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), TextFileError> {
        match load_text_file(&self.path) {
            Ok(loaded) => {
                let next_lines = line_count(&loaded.content);
                let text = loaded.content.clone();
                self.saved_content = loaded.content;
                self.line_ending = loaded.line_ending;
                self.has_bom = loaded.has_bom;
                self.disk_modified = loaded.modified;
                self.dirty = false;
                self.can_undo = false;
                self.can_redo = false;
                self.line_count = next_lines;
                self.cursor_line = 1;
                self.cursor_col = 1;
                self.error_message = None;
                self.editor.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                });
                cx.notify();
                Ok(())
            }
            Err(err) => {
                let message = format_text_file_error(&err, &self.path, cx);
                self.error_message = Some(message);
                cx.notify();
                Err(err)
            }
        }
    }

    fn request_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty {
            let _ = self.reload_from_disk(window, cx);
            return;
        }
        let file = file_display_name(&self.path);
        let message = tr_args(
            "explorer-text-reload-confirm-message",
            &[("file", file)],
            cx,
        );
        let this = cx.entity().downgrade();
        let window_handle = window.window_handle();
        let spec = DialogSpec::new("textFileReload", "explorer-text-reload-confirm-title")
            .message(message)
            .buttons(vec![
                DialogButton {
                    id: "reload".into(),
                    label_ftl: "explorer-text-reload".into(),
                    role: DialogButtonRole::Danger,
                },
                DialogButton {
                    id: "cancel".into(),
                    label_ftl: "explorer-cancel".into(),
                    role: DialogButtonRole::Cancel,
                },
            ])
            .default_button("cancel")
            .on_close(move |button, cx| {
                if button == Some("reload") {
                    let _ = window_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |view, cx| {
                            let _ = view.reload_from_disk(window, cx);
                        });
                    });
                }
            });
        cx.defer_in(window, move |_, window, cx| {
            show_dialog(window, cx, spec);
        });
    }

    fn encoding_badge_ftl(&self) -> &'static str {
        match (self.has_bom, self.line_ending) {
            (false, LineEnding::Lf) => "explorer-text-encoding-lf",
            (false, LineEnding::Crlf) => "explorer-text-encoding-crlf",
            (true, LineEnding::Lf) => "explorer-text-encoding-bom-lf",
            (true, LineEnding::Crlf) => "explorer-text-encoding-bom-crlf",
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        #[cfg(target_os = "macos")]
        let primary = mods.platform && !mods.control && !mods.alt && !mods.shift;
        #[cfg(not(target_os = "macos"))]
        let primary = mods.control && !mods.platform && !mods.alt && !mods.shift;
        if primary && event.keystroke.key.eq_ignore_ascii_case("s") {
            if self.dirty {
                self.save_or_ask(window, cx).detach();
            }
            cx.stop_propagation();
        }
    }

    fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let dir = direction(cx);
        let c = ControlColours::active(cx);
        let roles = active_theme(cx).roles;
        let shown_path = self.cached_display_path.clone();
        let encoding_badge = tr(self.encoding_badge_ftl(), cx);
        let lines_label = tr_count("explorer-text-lines", self.line_count, cx);
        let cursor_label = tr_args(
            "explorer-text-cursor",
            &[
                ("line", self.cursor_line.to_string()),
                ("col", self.cursor_col.to_string()),
            ],
            cx,
        );

        let modified_badge = self.dirty.then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(999.0))
                .bg(rgba(active_theme(cx).tint_fill(roles.warning(), 0.18)))
                .text_color(rgba(roles.warning()))
                .type_role(TypeRole::CAPTION, cx)
                .font_weight(FontWeight::MEDIUM)
                .child(div().size(px(6.0)).rounded_full().bg(rgba(roles.warning())))
                .child(tr("explorer-text-modified", cx))
        });

        let reload = Button::new("text-file-reload", tr("explorer-text-reload", cx))
            .icon("refresh")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.request_reload(window, cx);
            }));

        let save = Button::new("text-file-save", tr("explorer-text-save", cx))
            .icon("save")
            .primary()
            .disabled(!self.dirty)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.save_or_ask(window, cx).detach();
            }));

        div()
            .id("text-file-toolbar")
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .items_center()
            .gap(px(TOOLBAR_GAP))
            .px(px(TOOLBAR_PAD_X))
            .py(px(TOOLBAR_PAD_Y))
            .bg(rgba(c.panel))
            .border_b_1()
            .border_color(rgba(c.line))
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(6.0))
                    .child(theme_icon(self.icon, 16.0, true, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_middle()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgba(c.text))
                            .child(shown_path),
                    )
                    .children(modified_badge),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(10.0))
                    .type_role(TypeRole::CAPTION, cx)
                    .text_color(rgba(c.muted))
                    .child(cursor_label)
                    .child(lines_label)
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(rgba(c.raised))
                            .border_1()
                            .border_color(rgba(c.line))
                            .text_color(rgba(c.text))
                            .child(encoding_badge),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(6.0))
                    .child(reload)
                    .child(save),
            )
    }
}

impl Focusable for TextFileTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl TabView for TextFileTab {
    fn tab_key(&self) -> SharedString {
        self.tab_key.clone()
    }

    fn tab_state(&self, _cx: &App) -> ViewTabState {
        ViewTabState {
            title: file_display_name(&self.path).into(),
            icon: self.icon,
            tooltip: Some(to_native_path(&self.path).into()),
            changed: self.dirty,
            commands: vec![
                ("GLOBAL_SAVE_SUBS", self.dirty),
                ("GLOBAL_UNDO", self.can_undo),
                ("GLOBAL_REDO", self.can_redo),
            ],
            guide_panel: Some(EXPLORER_PANEL_NAME),
        }
    }

    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if !self.dirty {
            return Task::ready(true);
        }
        let file = file_display_name(&self.path);
        let message = tr_args("explorer-text-unsaved-message", &[("file", file)], cx);
        cx.spawn_in(window, async move |this, cx| {
            let spec = DialogSpec::new("textFileClose", "explorer-text-unsaved-title")
                .message(message)
                .buttons(vec![
                    DialogButton {
                        id: "save".into(),
                        label_ftl: "explorer-text-save".into(),
                        role: DialogButtonRole::Primary,
                    },
                    DialogButton {
                        id: "discard".into(),
                        label_ftl: "explorer-text-discard".into(),
                        role: DialogButtonRole::Danger,
                    },
                    DialogButton {
                        id: "cancel".into(),
                        label_ftl: "explorer-cancel".into(),
                        role: DialogButtonRole::Cancel,
                    },
                ])
                .default_button("save");
            let answer = ask(spec, cx).await;
            match answer.as_deref() {
                Some("save") => {
                    let saved = this.update_in(cx, |view, window, cx| view.save_or_ask(window, cx));
                    match saved {
                        Ok(saved) => saved.await,
                        Err(_) => false,
                    }
                }
                Some("discard") => true,
                _ => false,
            }
        })
    }

    fn run_command(
        &mut self,
        id: &str,
        _args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, CommandError> {
        match id {
            "GLOBAL_SAVE_SUBS" => {
                if self.changed_on_disk() {
                    self.ask_to_overwrite(window, cx).detach();
                    return Ok(Value::Null);
                }
                self.save(cx)
                    .map_err(|err| CommandError::Execution(format!("{err:?}")))?;
                Ok(Value::Null)
            }
            "GLOBAL_UNDO" => {
                let focus = self.editor.read(cx).focus_handle(cx);
                window.defer(cx, move |window, cx| {
                    window.focus(&focus, cx);
                    window.dispatch_action(Box::new(Undo), cx);
                });
                Ok(Value::Null)
            }
            "GLOBAL_REDO" => {
                let focus = self.editor.read(cx).focus_handle(cx);
                window.defer(cx, move |window, cx| {
                    window.focus(&focus, cx);
                    window.dispatch_action(Box::new(Redo), cx);
                });
                Ok(Value::Null)
            }
            _ => Err(CommandError::NoHandler(id.to_owned())),
        }
    }
}

impl Render for TextFileTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(shell) = shell_window_of(window.window_handle().window_id(), cx)
            && shell != self.opened_in
        {
            self.opened_in = shell;
            let next_root = window_project(shell, cx).map(|p| p.root);
            self.update_cached_display_path(next_root);
        }

        let c = ControlColours::active(cx);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let mono_family = UiFont::mono_family(cx);
        let text_size = body_text(cx);
        let file = file_display_name(&self.path);
        let aria_label = tr_args("explorer-text-editor-label", &[("file", file)], cx);

        let gutter = GutterStyle::default()
            .with_gap(px(12.0))
            .with_line_number_color(roles.muted().to_hsla())
            .with_active_line_number_color(roles.text().to_hsla())
            .with_line_number_font_family(mono_family.clone())
            .with_line_number_font_size(text_size);

        let editor = Editor::new(&self.editor)
            .gutter_style(gutter)
            .appearance(false)
            .bordered(false)
            .aria_label(aria_label)
            .font_family(mono_family)
            .text_size(text_size)
            .bg(rgba(c.field))
            .text_color(rgba(c.text))
            .size_full();

        let editor_frame = with_text_menu(
            div()
                .id("text-file-editor-surface")
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(rgba(c.field))
                .child(editor),
            &self.editor,
            window,
            cx,
        );

        let error_banner = self.error_message.as_ref().map(|message| {
            div()
                .id("text-file-error-banner")
                .role(accesskit::Role::Alert)
                .px(px(STATUS_PAD_X))
                .py(px(STATUS_PAD_Y))
                .bg(rgba(theme.danger_fill()))
                .border_b_1()
                .border_color(rgba(c.line))
                .text_color(rgba(roles.danger()))
                .type_role(TypeRole::CAPTION, cx)
                .child(message.clone())
        });

        div()
            .id("text-file-tab")
            .role(accesskit::Role::Group)
            .aria_label(file_display_name(&self.path))
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .type_role(TypeRole::BODY, cx)
            .child(self.render_toolbar(window, cx))
            .children(error_banner)
            .child(editor_frame)
    }
}

/// Opens `path` in a deduplicated [`TextFileTab`], refusing symlinks before canonicalization and
/// activating an existing tab if already open.
pub fn open_text_file_tab(
    path: &Path,
    window: &mut Window,
    cx: &mut App,
) -> Result<ViewTabId, TextFileError> {
    let resolved = resolve_regular_file_path(path)?;
    let key = text_file_tab_key(&resolved);
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone())
        && let Some(existing) = workspace.read(cx).find_view(&key)
    {
        workspace.update(cx, |ws, cx| ws.select_tab(existing.into(), cx));
        return Ok(existing);
    }

    let loaded = load_text_file(&resolved)?;
    let shell = command_window(Some(&*window), cx).unwrap_or(WindowId(0));
    let view = cx.new(|cx| TextFileTab::new(resolved, loaded, shell, window, cx));
    open_view_tab(view, shell, cx)
        .ok_or_else(|| TextFileError::Io("workspace unavailable".to_owned()))
}

/// Opens `path` in a [`TextFileTab`], posting a localized notice if it is binary, oversized, or unreadable.
pub fn open_text_file_or_notify(path: &Path, window: &mut Window, cx: &mut App) {
    if let Err(err) = open_text_file_tab(path, window, cx) {
        let title = tr("explorer-text-cannot-open-title", cx);
        let text = format_text_file_error(&err, path, cx);
        let severity = match err {
            TextFileError::BinaryFile
            | TextFileError::InvalidUtf8
            | TextFileError::TooLarge { .. }
            | TextFileError::NotAFile => LogSeverity::Warning,
            TextFileError::SymlinkNotAllowed | TextFileError::Io(_) => LogSeverity::Error,
        };
        post_notice(
            cx,
            LogNoticeRequest::new(severity, title.to_string(), text.to_string()),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use futures::FutureExt as _;
    use gpui::{
        AppContext as _, Context, Entity, EntityInputHandler as _, IntoElement, ParentElement as _,
        Render, Styled as _, TestAppContext, Window, div,
    };
    use hikari_i18n::I18n;
    use hikari_settings::WindowId;
    use hikari_shell::{
        CommandRegistry, DialogHost, I18nEntity, I18nHandle, LogPost, LogSeverity, WorkspaceEntity,
        WorkspaceHandle, ask_view_to_close, install_shell_globals, set_app_log_sink,
    };
    use hikari_workspace::explorer::FileKind;
    use serde_json::Value;

    use super::{TextFileTab, open_text_file_or_notify, open_text_file_tab};
    use crate::explorer::open_project_file;
    use crate::text_file::{LineEnding, TextFileError};

    struct TestShell {
        dialogs: Entity<DialogHost>,
        workspace: Entity<WorkspaceEntity>,
    }

    impl Render for TestShell {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let active_view = self
                .workspace
                .read(cx)
                .current_tab(WindowId(0))
                .and_then(|tab| tab.view())
                .and_then(|id| self.workspace.read(cx).view(id, cx))
                .map(|(view, _)| view);
            div()
                .size_full()
                .children(active_view)
                .child(self.dialogs.clone())
        }
    }

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hikari-text-tab-{tag}-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn replace_all(
        editor: &Entity<gpui_component::input::EditorState>,
        text: &str,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        editor.update(cx, |state, cx| {
            let len = state.value().len();
            state.set_selected_range(0..len, cx);
            state.replace_text_in_range(None, text, window, cx);
        });
    }

    #[gpui::test]
    fn text_file_tab_deduplicates_edits_saves_reloads_and_guards_close(cx: &mut TestAppContext) {
        let dir = temp_dir("lifecycle");
        let gitignore = dir.join(".gitignore");
        let binary_dat = dir.join("blob.dat");
        fs::write(&gitignore, b"*.lwi\nbuild/\n").unwrap();
        fs::write(&binary_dat, b"\x89PNG\r\n\x1a\n\0\0\0").unwrap();

        let notices: Rc<RefCell<Vec<LogPost>>> = Rc::new(RefCell::new(Vec::new()));
        let sink_notices = notices.clone();
        let (ws, dialog_host) = cx.update(|cx| {
            gpui_component::init(cx);
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n.clone()));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            let mut registry = CommandRegistry::with_builtin_actions();
            registry.register_handler("GLOBAL_SAVE_SUBS", |_, _, _| Ok("document".into()));
            cx.set_global(registry);
            set_app_log_sink(cx, move |post, _| sink_notices.borrow_mut().push(post));
            let dialog_host = cx.new(|_| DialogHost::new(i18n));
            (ws, dialog_host)
        });

        let host_for_shell = dialog_host.clone();
        let ws_for_shell = ws.clone();
        let (_shell, cx) = cx.add_window_view(move |_, _| TestShell {
            dialogs: host_for_shell,
            workspace: ws_for_shell,
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));

        #[cfg(unix)]
        {
            let ext_target = dir.join("external.txt");
            let link_path = dir.join("symlink.txt");
            fs::write(&ext_target, b"secret\n").unwrap();
            std::os::unix::fs::symlink(&ext_target, &link_path).unwrap();
            assert_eq!(
                cx.update(|window, cx| open_text_file_tab(&link_path, window, cx)),
                Err(TextFileError::SymlinkNotAllowed)
            );
            cx.update(|window, cx| open_text_file_or_notify(&link_path, window, cx));
            assert_eq!(ws.read_with(cx, |ws, _| ws.tabs_in(WindowId(0)).count()), 0);
            assert!(notices.borrow().iter().any(|post| matches!(
                post,
                LogPost::Notice(req) if req.severity == LogSeverity::Error && req.text.contains("symlink.txt")
            )));
        }

        let first = cx.update(|window, cx| open_text_file_tab(&gitignore, window, cx).unwrap());
        let dup = cx.update(|window, cx| {
            open_text_file_tab(&dir.join("./.gitignore"), window, cx).unwrap()
        });
        assert_eq!(first, dup);
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let tab_view = ws.read_with(cx, |ws, cx| {
            assert_eq!(ws.tabs_in(WindowId(0)).count(), 1);
            let state = ws.view_state(first).expect("view state");
            assert_eq!(state.title, ".gitignore");
            assert!(!state.changed);
            assert!(state.commands.contains(&("GLOBAL_SAVE_SUBS", false)));
            assert!(state.commands.contains(&("GLOBAL_UNDO", false)));
            let (any_view, _) = ws.view(first, cx).expect("view entity");
            any_view.downcast::<TextFileTab>().expect("TextFileTab")
        });

        let editor = tab_view.read_with(cx, |tab, _| {
            assert_eq!(tab.line_ending(), LineEnding::Lf);
            assert_eq!(tab.line_count(), 3);
            tab.editor_state().clone()
        });

        cx.update(|window, cx| replace_all(&editor, "*.lwi\nbuild/\n*.tmp\n", window, cx));
        cx.run_until_parked();

        ws.read_with(cx, |ws, _| {
            let state = ws.view_state(first).expect("view state");
            assert!(state.changed);
            assert!(state.commands.contains(&("GLOBAL_SAVE_SUBS", true)));
            assert!(state.commands.contains(&("GLOBAL_UNDO", true)));
        });

        let cancel_task = cx.update(|window, cx| ask_view_to_close(first, window, cx).unwrap());
        cx.run_until_parked();
        cx.update(|_, cx| {
            dialog_host.update(cx, |host, cx| {
                assert!(host.is_open());
                host.choose(Some("cancel"), cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(cancel_task.now_or_never(), Some(false));
        assert_eq!(fs::read(&gitignore).unwrap(), b"*.lwi\nbuild/\n");

        let save_task = cx.update(|window, cx| ask_view_to_close(first, window, cx).unwrap());
        cx.run_until_parked();
        cx.update(|_, cx| {
            dialog_host.update(cx, |host, cx| {
                assert!(host.is_open());
                host.choose(Some("save"), cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(save_task.now_or_never(), Some(true));
        assert_eq!(fs::read(&gitignore).unwrap(), b"*.lwi\nbuild/\n*.tmp\n");
        assert!(!tab_view.read_with(cx, |tab, _| tab.is_dirty()));

        let from_git = b"*.lwi\nfrom_git/\n";
        fs::write(&gitignore, from_git).unwrap();
        cx.update(|window, cx| replace_all(&editor, "mine/\n", window, cx));
        let answer = |button: &str, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|_, cx| {
                dialog_host.update(cx, |host, cx| {
                    assert!(host.is_open());
                    host.choose(Some(button), cx);
                });
            });
            cx.run_until_parked();
        };
        cx.run_until_parked();
        let conflict_task = cx.update(|window, cx| ask_view_to_close(first, window, cx).unwrap());
        answer("save", cx);
        assert_eq!(fs::read(&gitignore).unwrap(), from_git);
        answer("cancel", cx);
        assert_eq!(conflict_task.now_or_never(), Some(false));
        assert_eq!(fs::read(&gitignore).unwrap(), from_git);
        let asked = cx.update(|window, cx| {
            CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, Some(window), cx)
        });
        assert_eq!(asked, Ok(Value::Null));
        assert_eq!(fs::read(&gitignore).unwrap(), from_git);
        answer("overwrite", cx);
        assert_eq!(fs::read(&gitignore).unwrap(), b"mine/\n");

        cx.update(|window, cx| replace_all(&editor, "*.lwi\n", window, cx));
        cx.run_until_parked();
        let cmd_res = cx.update(|window, cx| {
            CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, Some(window), cx)
        });
        assert_eq!(cmd_res, Ok(Value::Null));
        assert_eq!(fs::read(&gitignore).unwrap(), b"*.lwi\n");

        cx.update(|window, cx| replace_all(&editor, "unsaved draft\n", window, cx));
        cx.run_until_parked();
        let discard_task = cx.update(|window, cx| ask_view_to_close(first, window, cx).unwrap());
        cx.run_until_parked();
        cx.update(|_, cx| {
            dialog_host.update(cx, |host, cx| {
                assert!(host.is_open());
                host.choose(Some("discard"), cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(discard_task.now_or_never(), Some(true));
        assert_eq!(fs::read(&gitignore).unwrap(), b"*.lwi\n");

        // Deterministic failed Save during ask_view_to_close aborts close and preserves edits.
        fs::remove_file(&gitignore).unwrap();
        fs::create_dir(&gitignore).unwrap();
        let failed_save_task =
            cx.update(|window, cx| ask_view_to_close(first, window, cx).unwrap());
        cx.run_until_parked();
        cx.update(|_, cx| {
            dialog_host.update(cx, |host, cx| {
                assert!(host.is_open());
                host.choose(Some("save"), cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(failed_save_task.now_or_never(), Some(false));
        tab_view.read_with(cx, |tab, cx| {
            assert!(tab.is_dirty());
            assert!(tab.error_message().is_some());
            assert_eq!(tab.current_text(cx), "unsaved draft\n");
        });
        fs::remove_dir(&gitignore).unwrap();

        fs::write(&gitignore, b"line1\r\nline2\r\n").unwrap();
        cx.update(|window, cx| {
            tab_view.update(cx, |tab, cx| {
                tab.reload_from_disk(window, cx).unwrap();
            });
        });
        tab_view.read_with(cx, |tab, cx| {
            assert!(!tab.is_dirty());
            assert_eq!(tab.line_ending(), LineEnding::Crlf);
            assert_eq!(tab.current_text(cx), "line1\nline2\n");
        });

        assert_eq!(
            cx.update(|window, cx| open_text_file_tab(&binary_dat, window, cx)),
            Err(TextFileError::BinaryFile)
        );
        cx.update(|window, cx| open_text_file_or_notify(&binary_dat, window, cx));
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs_in(WindowId(0)).count()), 1);
        assert!(notices.borrow().iter().any(|post| matches!(
            post,
            LogPost::Notice(req) if req.severity == LogSeverity::Warning && req.text.contains("blob.dat")
        )));

        let notes = dir.join("README.md");
        fs::write(&notes, b"# Project\n").unwrap();
        cx.update(|window, cx| open_project_file(&notes, FileKind::Other, window, cx));
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs_in(WindowId(0)).count()), 2);

        let _ = fs::remove_dir_all(&dir);
    }
}
