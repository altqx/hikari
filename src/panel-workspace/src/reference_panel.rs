use std::fs;
use std::path::{Path, PathBuf};

use gpui::{
    App, Context, FocusHandle, Focusable, IntoElement, Render, SharedString, Window, div,
    prelude::*, px,
};
use hikari_ass::load_subtitle;
use hikari_document::{
    DocumentId, DocumentSession, DocumentStore, LoadError, Selection, StagedOpen,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{I18nEntity, active_theme, colour_to_rgba, panel_padding_px};
use hikari_subtitle::Line;

pub const PANEL_REFERENCE: &str = "reference";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetChromeLabels {
    pub window_title: String,
    pub grid_dock_title: String,
    pub reference_dock_title: String,
    pub reference_dock_open: bool,
    pub reference_panel_visible: bool,
    pub grid_empty_state_visible: bool,
    pub has_duplicate_grid_panel_title: bool,
    pub has_status_targets: bool,
    pub status_text: String,
    pub grid_accessible_name: String,
    pub grid_accessible_description: String,
    pub reference_accessible_name: String,
    pub editor_accessible_name: String,
    pub editing_row_count: usize,
    pub reference_row_count: usize,
}

pub struct ProtectedReferenceWorkspace {
    store: DocumentStore,
    editing_target: Option<DocumentId>,
    reference_document: Option<DocumentId>,
    reference_path: Option<PathBuf>,
    reference_open: bool,
    status_text: String,
}

impl Default for ProtectedReferenceWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl ProtectedReferenceWorkspace {
    pub fn new() -> Self {
        Self {
            store: DocumentStore::new(),
            editing_target: None,
            reference_document: None,
            reference_path: None,
            reference_open: false,
            status_text: String::new(),
        }
    }

    pub fn open_file(&mut self, path: &Path) -> Result<DocumentId, LoadError> {
        let bytes = fs::read(path).map_err(|e| LoadError::Io(e.to_string()))?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let loaded = load_subtitle(&bytes, ext).ok_or(LoadError::InvalidFormat)?;
        let id = self.store.activate(StagedOpen {
            path: path.to_path_buf(),
            loaded,
            file_bytes: bytes,
            replaces: None,
        })?;
        if let Some(session) = self.store.session_mut(id) {
            let first = session.document().lines().next().map(|l| l.id);
            if let Some(first) = first {
                session.set_selection(Selection::single(first));
            }
        }
        self.editing_target = Some(id);
        Ok(id)
    }

    pub fn open_reference(&mut self, path: &Path) -> Result<DocumentId, LoadError> {
        let bytes = fs::read(path).map_err(|e| LoadError::Io(e.to_string()))?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let loaded = load_subtitle(&bytes, ext).ok_or(LoadError::InvalidFormat)?;
        if let Some(old) = self.reference_document.take() {
            self.store.close(old);
        }
        let id = self.store.activate(StagedOpen {
            path: path.to_path_buf(),
            loaded,
            file_bytes: bytes,
            replaces: None,
        })?;
        if let Some(session) = self.store.session_mut(id) {
            session.set_protected(true);
            let first = session.document().lines().next().map(|l| l.id);
            if let Some(first) = first {
                session.set_selection(Selection::single(first));
            }
        }
        self.reference_document = Some(id);
        self.reference_path = Some(path.to_path_buf());
        self.reference_open = true;
        Ok(id)
    }

    pub fn close_reference(&mut self) {
        if let Some(id) = self.reference_document.take() {
            self.store.close(id);
        }
        self.reference_path = None;
        self.reference_open = false;
    }

    pub fn editing_target(&self) -> Option<DocumentId> {
        self.editing_target
    }

    pub fn reference_document(&self) -> Option<DocumentId> {
        self.reference_document
    }

    pub fn editing_session(&self) -> Option<&DocumentSession> {
        self.editing_target.and_then(|id| self.store.session(id))
    }

    pub fn editing_session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.editing_target
            .and_then(|id| self.store.session_mut(id))
    }

    pub fn reference_session(&self) -> Option<&DocumentSession> {
        self.reference_document
            .and_then(|id| self.store.session(id))
    }

    pub fn reference_session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.reference_document
            .and_then(|id| self.store.session_mut(id))
    }

    pub fn editor_editable(&self) -> bool {
        self.editing_session()
            .is_some_and(|session| !session.is_protected() && !session.is_read_only())
    }

    pub fn editor_line_text_read_only(&self) -> bool {
        !self.editor_editable()
    }

    pub fn editing_file_name(&self, i18n: &I18n) -> Option<String> {
        let id = self.editing_target?;
        Some(
            self.store
                .destination(id)
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map_or_else(
                    || i18n.get("documents-untitled").into_owned(),
                    str::to_owned,
                ),
        )
    }

    pub fn reference_file_name(&self) -> Option<String> {
        self.reference_path
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_owned)
    }

    pub fn set_status_text(&mut self, text: impl Into<String>) {
        self.status_text = text.into();
    }

    pub fn chrome_labels(&self, i18n: &I18n) -> TargetChromeLabels {
        let editing_name = self.editing_file_name(i18n);
        let reference_name = self.reference_file_name();

        let window_title = match &editing_name {
            Some(name) => format!("{name} - HikariSub"),
            None => "HikariSub".to_owned(),
        };
        let grid_dock_title = i18n.get("grid-grid").into_owned();
        let reference_dock_title = match &reference_name {
            Some(name) => format_arg1(i18n, "reference-reference-d360c10e", name),
            None => i18n.get("reference-reference-3926c12a").into_owned(),
        };
        let grid_accessible_description = match &editing_name {
            Some(name) => format_arg1(i18n, "grid-editing", name),
            None => i18n.get("grid-no-document-open").into_owned(),
        };
        let reference_accessible_name = match &reference_name {
            Some(name) => format_arg1(i18n, "reference-reference-protected-read-only", name),
            None => i18n.get("reference-reference-3926c12a").into_owned(),
        };
        let editor_accessible_name = match &editing_name {
            Some(name) => format_arg1(i18n, "editor-line-editor-fcf3625c", name),
            None => i18n.get("editor-line-editor-e316c392").into_owned(),
        };
        let editing_row_count = self
            .editing_session()
            .map_or(0, |s| s.document().lines().count());
        let reference_row_count = self
            .reference_session()
            .map_or(0, |s| s.document().lines().count());

        TargetChromeLabels {
            window_title,
            grid_dock_title: grid_dock_title.clone(),
            reference_dock_title,
            reference_dock_open: self.reference_open,
            reference_panel_visible: self.reference_open && self.reference_document.is_some(),
            grid_empty_state_visible: self.editing_target.is_none(),
            has_duplicate_grid_panel_title: false,
            has_status_targets: false,
            status_text: self.status_text.clone(),
            grid_accessible_name: grid_dock_title,
            grid_accessible_description,
            reference_accessible_name,
            editor_accessible_name,
            editing_row_count,
            reference_row_count,
        }
    }

    pub fn reference_lines(&self) -> Vec<Line> {
        self.reference_session()
            .map(|s| s.document().lines().map(|l| (**l).clone()).collect())
            .unwrap_or_default()
    }
}

pub struct ProtectedReferenceView {
    focus_handle: FocusHandle,
    i18n: gpui::Entity<I18nEntity>,
    workspace: ProtectedReferenceWorkspace,
}

impl ProtectedReferenceView {
    pub fn new(i18n: gpui::Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            i18n,
            workspace: ProtectedReferenceWorkspace::new(),
        }
    }

    pub fn workspace(&self) -> &ProtectedReferenceWorkspace {
        &self.workspace
    }

    pub fn workspace_mut(&mut self) -> &mut ProtectedReferenceWorkspace {
        &mut self.workspace
    }
}

impl Focusable for ProtectedReferenceView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ProtectedReferenceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let i18n = self.i18n.read(cx).runtime();
        let labels = self.workspace.chrome_labels(i18n);
        let rows = self.workspace.reference_lines();
        let mut list = div()
            .id("protected-reference-list")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .gap(px(2.0));
        for line in rows {
            list = list.child(div().text_color(colour_to_rgba(roles.text())).child(
                SharedString::from(String::from_utf8_lossy(&line.text).into_owned()),
            ));
        }
        div()
            .id("reference-panel")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .p(panel_padding_px())
            .bg(colour_to_rgba(roles.panel()))
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(labels.reference_accessible_name)),
            )
            .child(list)
    }
}

fn format_arg1(i18n: &I18n, key: &str, value: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", value);
    i18n.format(key, &args)
}
