use std::path::{Path, PathBuf};
use std::{fs, io};

use gpui::App;
use hikari_matroska::mux::presets::{PresetId, Presets};
use hikari_matroska::mux::recipes::MuxPreset;
use hikari_settings::{WindowId, write_file_atomically};
use hikari_shell::{OpenProject, window_project};
use hikari_workspace::project_file::{NotChanged, ProjectFile};
use hikari_workspace::toml_file::patch_toml_keys;

/// The presets a Mux window offers.
pub(super) struct PresetList {
    project: Option<OpenProject>,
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

pub(super) enum NotSaved {
    /// The preset there has comments that would go away.
    WouldLoseText,
    Io(io::Error),
}

impl From<io::Error> for NotSaved {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl PresetList {
    pub(super) fn for_window(window: Option<WindowId>, cx: &App) -> Self {
        let project = window.and_then(|window| window_project(window, cx));
        Self::read(project, crate::lifecycle::mux_preset_folder(cx))
    }

    pub(super) fn of_project(project: OpenProject, personal: Option<PathBuf>) -> Self {
        Self::read(Some(project), personal)
    }

    /// The Project's preset called `name`, or else the personal one.
    pub(super) fn named(&self, name: &str) -> Option<PresetId> {
        let ids = [PresetId::Project, PresetId::Personal].map(|kind| kind(name.to_owned()));
        ids.into_iter().find(|id| self.presets.get(id).is_some())
    }

    fn read(project: Option<OpenProject>, personal: Option<PathBuf>) -> Self {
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

    pub(super) fn save(&mut self, id: &PresetId, preset: &MuxPreset) -> Result<(), NotSaved> {
        let table = toml::Table::try_from(preset).map_err(io::Error::other)?;
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let project_name = match id {
            PresetId::Personal(name) => {
                let folder = self.personal.as_deref().ok_or_else(missing)?;
                write_personal(&personal_file(folder, name), &table)?;
                None
            }
            PresetId::ProjectDefault => Some(None),
            PresetId::Project(name) => Some(Some(name.as_str())),
        };
        if let Some(name) = project_name {
            let root = &self.project.as_ref().ok_or_else(missing)?.root;
            let saved = ProjectFile::open(root).set_mux_preset(name, &table);
            saved.map_err(|why| match why {
                NotChanged::WouldLoseText => NotSaved::WouldLoseText,
                NotChanged::NotWritten => io::Error::from(io::ErrorKind::PermissionDenied).into(),
            })?;
        }
        *self = Self::read(self.project.take(), self.personal.take());
        Ok(())
    }
}

fn write_personal(file: &Path, preset: &toml::Table) -> Result<(), NotSaved> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let old = text.parse().map_err(io::Error::other)?;
    let text = patch_toml_keys(&text, &[], &old, preset).ok_or(NotSaved::WouldLoseText)?;
    write_file_atomically(file, text.as_bytes(), None)?;
    Ok(())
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
