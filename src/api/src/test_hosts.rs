use std::fs;
use std::path::{Path, PathBuf};

use hikari_ass::load_ass;
use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_hss_session::{open_hss, open_hss_file};
use serde_json::Value;

use crate::AppPlaces;
use crate::host::{
    DocumentHost, FileHost, ProjectHost, ProjectState, SettingInfo, SettingRefusal, SettingsHost,
    WorkspaceDocument,
};
use crate::kept_files::ProjectList;

pub(crate) struct DiskFiles;

impl FileHost for DiskFiles {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        Some(fs::read(path).ok()?.into_iter().take(at_most).collect())
    }
    fn write(&mut self, _path: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn app_places(&self) -> AppPlaces {
        AppPlaces::default()
    }
}

pub(crate) struct SingleDocHost {
    pub(crate) id: DocumentId,
    pub(crate) path: Option<String>,
    pub(crate) session: DocumentSession,
}

impl SingleDocHost {
    pub(crate) fn hss(source: &str) -> Self {
        let loaded = open_hss(source.as_bytes(), None);
        Self {
            id: DocumentId(1),
            path: None,
            session: DocumentSession::new(SubtitleDocument::new(loaded.document), false),
        }
    }

    pub(crate) fn hss_at(source: &str, path: &Path, project: Option<&Path>) -> Self {
        let loaded = open_hss_file(source.as_bytes(), path, project);
        Self {
            id: DocumentId(1),
            path: Some(path.to_string_lossy().into_owned()),
            session: DocumentSession::new(SubtitleDocument::new(loaded.document), false),
        }
    }

    pub(crate) fn ass() -> Self {
        Self::ass_from("[Events]\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hi\n")
    }

    pub(crate) fn ass_from(source: &str) -> Self {
        let loaded = load_ass(source.as_bytes());
        Self {
            id: DocumentId(1),
            path: None,
            session: DocumentSession::new(SubtitleDocument::new(loaded.document), false),
        }
    }
}

impl DocumentHost for SingleDocHost {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        vec![WorkspaceDocument {
            id: self.id,
            title: "ep01.hss".to_owned(),
            path: self.path.clone(),
            plugin_format: None,
        }]
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(self.id)
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        (document == self.id).then_some(&self.session)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        (document == self.id).then_some(&mut self.session)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        document == self.id && self.session.set_selection(selection)
    }

    fn committed(&mut self, _document: DocumentId) {}
}

pub(crate) struct StaticProjectHost {
    pub(crate) root: PathBuf,
}

impl ProjectHost for StaticProjectHost {
    fn project(&self) -> Option<ProjectState> {
        Some(ProjectState {
            name: "test".to_owned(),
            root: self.root.to_string_lossy().into_owned(),
            trusted: true,
        })
    }

    fn project_of(&self, _document: DocumentId) -> Option<ProjectState> {
        self.project()
    }

    fn kept_from_ai(&self, _folder: &Path) -> ProjectList {
        ProjectList::NoProject
    }

    fn unreadable_settings(&self, _settings_file: &Path) -> String {
        "unreadable".to_owned()
    }
}

pub(crate) struct StaticExcludeSettings {
    pub(crate) patterns: Vec<String>,
}

impl SettingsHost for StaticExcludeSettings {
    fn list(&self) -> Vec<SettingInfo> {
        vec![SettingInfo {
            key: "ai.exclude".to_owned(),
            value: Value::Array(self.patterns.iter().cloned().map(Value::String).collect()),
            ..SettingInfo::default()
        }]
    }

    fn set(&mut self, _key: &str, _value: &Value) -> Result<(), SettingRefusal> {
        Err(SettingRefusal::Refused)
    }

    fn open(&mut self, _setting: &str, _project: bool) {}
}
