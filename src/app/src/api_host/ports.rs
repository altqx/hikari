use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::App;
use hikari_ai::review_controller::ReviewController;
use hikari_api::{
    AiReviewHost, DocumentHost, FileHost, ProjectHost, ProjectState, SettingInfo, SettingsHost,
    TranslationHost, WorkspaceDocument,
};
use hikari_document::{
    ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument, atomic_write,
};
use hikari_settings::{
    SETTING_DEFINITIONS, SettingDefinition, SettingDisposition, SettingType, SettingValue,
    SettingsStorage as _, UNREAD_SETTINGS, WindowId, catalogue_label, find_setting, ids,
    load_project_file,
};
use hikari_shell::{CommandRegistry, I18nHandle, PanelHost as ShellPanelHost, SettingsHandle};
use serde_json::{Value, json};

use super::AfterCallQueue;

const MAX_STAGED_BEFORE_BYTES: usize = 16 * 1024 * 1024 + 1;

pub(super) struct DocumentsPort {
    pub(super) documents: Vec<WorkspaceDocument>,
    pub(super) editing_target: Option<DocumentId>,
    pub(super) sessions: HashMap<DocumentId, DocumentSession>,
    pub(super) committed: Vec<DocumentId>,
}

impl DocumentHost for DocumentsPort {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.documents.clone()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.editing_target
    }

    fn reference(&self) -> Option<DocumentId> {
        None
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(session) = self.sessions.get_mut(&document) else {
            return false;
        };
        session.set_selection(selection);
        true
    }

    fn committed(&mut self, document: DocumentId) {
        if !self.committed.contains(&document) {
            self.committed.push(document);
        }
    }
}

pub(super) struct ReviewPort {
    pub(super) controller: Arc<ReviewController>,
    pub(super) caller_id: String,
    pub(super) caller_label: String,
}

fn read_bounded(path: &str, limit: usize) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

pub(super) struct FilesPort;

impl FileHost for FilesPort {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        read_bounded(path, at_most)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        let target = fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        atomic_write(&target, bytes, None).is_ok()
    }
}

pub(super) struct ProjectPort {
    pub(super) project: Option<ProjectState>,
}

impl ProjectHost for ProjectPort {
    fn project(&self) -> Option<ProjectState> {
        self.project.clone()
    }

    fn ai_exclude(&self, project_root: &str) -> Vec<String> {
        if project_root.is_empty() {
            return Vec::new();
        }
        let Some(setting) = find_setting(ids::AI_EXCLUDE) else {
            return Vec::new();
        };
        let hikari = Path::new(project_root).join(".hikari");
        for name in ["project.local.toml", "project.toml"] {
            if let Ok(storage) = load_project_file(&hikari.join(name))
                && let Some(SettingValue::List(globs)) = storage.read(setting)
            {
                return globs;
            }
        }
        Vec::new()
    }
}

pub(super) struct TranslationPort {
    pub(super) folders: HashMap<DocumentId, String>,
}

impl TranslationHost for TranslationPort {
    fn project_folder(&self, document: DocumentId) -> Option<String> {
        self.folders.get(&document).cloned()
    }
}

impl AiReviewHost for ReviewPort {
    fn stage_file_write(
        &mut self,
        handle: &str,
        name: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<Value, String> {
        let before = read_bounded(path, MAX_STAGED_BEFORE_BYTES);
        self.controller.with_review_mut(|review| {
            review.stage_file(
                &self.caller_id,
                &self.caller_label,
                path,
                name,
                before,
                bytes,
            );
        });
        self.controller.notify_current_changed();
        Ok(json!({
            "file": handle,
            "size": bytes.len(),
            "staged": true,
        }))
    }

    fn stage_document_edit(
        &mut self,
        _document: DocumentId,
        _edits: &Value,
        _summary: &str,
    ) -> Result<Value, String> {
        Err("Document edits are applied with document.apply.".to_owned())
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
        self.controller.record(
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

fn offered_setting(id: &str) -> Option<&'static SettingDefinition> {
    let def = find_setting(id)?;
    if def.disposition != SettingDisposition::Mapped || UNREAD_SETTINGS.contains(&def.id) {
        return None;
    }
    Some(def)
}

fn setting_type_name(ty: SettingType) -> &'static str {
    match ty {
        SettingType::Bool => "boolean",
        SettingType::Int => "integer",
        SettingType::String => "string",
        SettingType::StringList => "stringList",
    }
}

fn setting_value_to_json(val: &SettingValue) -> Value {
    match val {
        SettingValue::Bool(b) => Value::Bool(*b),
        SettingValue::Int(i) => Value::from(*i),
        SettingValue::Text(s) => Value::String(s.clone()),
        SettingValue::List(list) => Value::Array(list.iter().cloned().map(Value::String).collect()),
    }
}

fn json_to_setting_value(ty: SettingType, val: &Value) -> Option<SettingValue> {
    match ty {
        SettingType::Bool => val.as_bool().map(SettingValue::Bool),
        SettingType::Int => val.as_i64().map(SettingValue::Int),
        SettingType::String => val.as_str().map(|s| SettingValue::Text(s.to_owned())),
        SettingType::StringList => val.as_array().and_then(|arr| {
            arr.iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .map(SettingValue::List)
        }),
    }
}

#[derive(Clone, Copy)]
pub(super) struct AppCell<'a, 'b>(&'a RefCell<&'b mut App>);

impl<'a, 'b> AppCell<'a, 'b> {
    pub(super) fn new(cell: &'a RefCell<&'b mut App>) -> Self {
        Self(cell)
    }

    pub(super) fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        let cx = self.0.borrow();
        f(&cx)
    }

    pub(super) fn update<R>(&self, f: impl FnOnce(&mut App) -> R) -> R {
        let mut cx = self.0.borrow_mut();
        f(&mut cx)
    }
}

pub(super) struct SettingsPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) after: AfterCallQueue,
}

impl SettingsHost for SettingsPort<'_, '_> {
    fn list(&self, _include_private: bool) -> Vec<SettingInfo> {
        self.cx.read(|cx| {
            let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) else {
                return Vec::new();
            };
            let hub = settings.hub();
            let bundled;
            let i18n = match cx.try_global::<I18nHandle>() {
                Some(handle) => handle.0.read(cx).runtime(),
                None => {
                    bundled = hikari_i18n::I18n::bundled();
                    &bundled
                }
            };
            SETTING_DEFINITIONS
                .iter()
                .filter(|def| {
                    def.disposition == SettingDisposition::Mapped
                        && !UNREAD_SETTINGS.contains(&def.id)
                })
                .map(|def| SettingInfo {
                    key: def.id.to_owned(),
                    title: catalogue_label(def.id, &|ftl| i18n.get(ftl)),
                    value: setting_value_to_json(&hub.value(def, WindowId::YOURS)),
                    default_value: setting_value_to_json(&def.default.to_value()),
                    setting_type: setting_type_name(def.setting_type).to_owned(),
                    scope: def.scope.name().to_owned(),
                    source: "app".to_owned(),
                    projectable: def.projectable(),
                    secret: false,
                })
                .collect()
        })
    }

    fn get(&self, key: &str, _include_private: bool) -> Option<Value> {
        let def = offered_setting(key)?;
        self.cx.read(|cx| {
            let hub = cx.try_global::<SettingsHandle>()?.0.read(cx).hub();
            Some(setting_value_to_json(&hub.value(def, WindowId::YOURS)))
        })
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), String> {
        let Some(def) = offered_setting(key) else {
            return Err(format!("No setting is named \"{key}\"."));
        };
        let Some(sv) = json_to_setting_value(def.setting_type, value) else {
            return Err(format!(
                "Parameter /value: expected {}.",
                setting_type_name(def.setting_type)
            ));
        };
        self.cx.update(|cx| {
            let Some(entity) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
                return Err("No settings are available.".to_owned());
            };
            entity
                .update(cx, |s, cx| s.set(def.id, sv, cx))
                .map_err(|_| "The setting cannot be changed.".to_owned())
        })
    }

    fn open(&mut self, setting: &str, project: bool) {
        let args = if setting.is_empty() {
            if project {
                json!({ "link": "hikarisub://settings?scope=project" })
            } else {
                Value::Null
            }
        } else if project {
            json!({ "link": format!("hikarisub://settings/{setting}?scope=project") })
        } else {
            json!({ "link": format!("hikarisub://settings/{setting}") })
        };
        self.after.borrow_mut().push(Box::new(move |cx| {
            if let Some(handle) = cx.try_global::<ShellPanelHost>().map(|h| h.window()) {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = CommandRegistry::dispatch_global(
                        "GLOBAL_SETTINGS",
                        &args,
                        Some(window),
                        cx,
                    );
                });
            } else {
                let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &args, None, cx);
            }
        }));
    }

    fn has_setting(&self, key: &str) -> bool {
        offered_setting(key).is_some()
    }

    fn setting_type(&self, key: &str) -> Option<String> {
        offered_setting(key).map(|def| setting_type_name(def.setting_type).to_owned())
    }
}
