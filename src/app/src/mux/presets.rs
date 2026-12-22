use std::io;
use std::path::{Path, PathBuf};

use gpui::App;
use hikari_matroska::mux::presets::{PresetId, Presets};
use hikari_matroska::mux::recipes::MuxPreset;
use hikari_settings::{WindowId, write_file_atomically};
use hikari_workspace::project_file::ProjectFile;

struct Project {
    root: PathBuf,
    trusted: bool,
}

/// The presets a Mux window offers.
pub(super) struct PresetList {
    project: Option<Project>,
    personal: Option<PathBuf>,
    presets: Presets,
}

/// A preset as this window may use it.
#[derive(Clone, Default)]
pub(super) struct AllowedPreset {
    pub preset: MuxPreset,
    /// The folder of an untrusted Project: its preset gets no options and no output elsewhere.
    pub confined_to: Option<PathBuf>,
}

impl PresetList {
    pub(super) fn for_window(window: Option<WindowId>, cx: &App) -> Self {
        let project = window
            .and_then(|window| crate::projects::project_of(window, cx))
            .map(|(root, trusted)| Project { root, trusted });
        Self::read(project, crate::lifecycle::mux_preset_folder(cx))
    }

    fn read(project: Option<Project>, personal: Option<PathBuf>) -> Self {
        let mut presets = Presets::default();
        if let Some(project) = &project {
            presets.add_project(&ProjectFile::open(&project.root).mux());
        }
        if let Some(folder) = &personal {
            presets.add_personal(folder);
        }
        Self {
            project,
            personal,
            presets,
        }
    }

    /// The preset a video starts with: the Project's own.
    pub(super) fn first(&self) -> Option<PresetId> {
        let default = PresetId::ProjectDefault;
        self.presets.get(&default).map(|_| default)
    }

    pub(super) fn allowed(&self, id: &PresetId) -> Option<AllowedPreset> {
        let untrusted = self.project.as_ref().filter(|project| !project.trusted);
        Some(AllowedPreset {
            preset: self.presets.get(id)?.clone(),
            confined_to: untrusted
                .filter(|_| id.is_project())
                .map(|project| project.root.clone()),
        })
    }

    pub(super) fn get(&self, id: &PresetId) -> Option<&MuxPreset> {
        self.presets.get(id)
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &PresetId> {
        self.presets.found.iter().map(|(id, _)| id)
    }

    pub(super) fn unreadable(&self) -> &[(PresetId, String)] {
        &self.presets.refused
    }

    pub(super) fn has_project(&self) -> bool {
        self.project.is_some()
    }

    pub(super) fn has_personal_folder(&self) -> bool {
        self.personal.is_some()
    }

    pub(super) fn is_taken(&self, id: &PresetId) -> bool {
        let names = self.presets.found.iter().map(|(id, _)| id);
        let refused = self.presets.refused.iter().map(|(id, _)| id);
        names.chain(refused).any(|taken| is_same_place(taken, id))
    }

    pub(super) fn save(&mut self, id: &PresetId, preset: &MuxPreset) -> io::Result<()> {
        let table = toml::Table::try_from(preset).map_err(io::Error::other)?;
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let project_name = match id {
            PresetId::Personal(name) => {
                let folder = self.personal.as_deref().ok_or_else(missing)?;
                let text = toml::to_string(&table).map_err(io::Error::other)?;
                write_file_atomically(&personal_file(folder, name), text.as_bytes(), None)?;
                None
            }
            PresetId::ProjectDefault => Some(None),
            PresetId::Project(name) => Some(Some(name.as_str())),
        };
        if let Some(name) = project_name {
            let root = &self.project.as_ref().ok_or_else(missing)?.root;
            if !ProjectFile::open(root).set_mux_preset(name, &table) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
        }
        *self = Self::read(self.project.take(), self.personal.take());
        Ok(())
    }
}

fn personal_file(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.toml"))
}

/// Two personal presets whose names differ only in case are one file on Windows and macOS.
fn is_same_place(a: &PresetId, b: &PresetId) -> bool {
    match (a, b) {
        (PresetId::Personal(a), PresetId::Personal(b)) => a.to_lowercase() == b.to_lowercase(),
        _ => a == b,
    }
}
