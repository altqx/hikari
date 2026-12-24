use std::path::{Path, PathBuf};
use std::{fs, io};

use gpui::App;
use hikari_matroska::mux::presets::{NamePatterns, PresetId, Presets};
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
    project_file_unread: Option<PresetUnread>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum PresetUnread {
    ProjectFile {
        file: PathBuf,
        line: usize,
        reason: String,
    },
    Preset {
        id: PresetId,
        reason: String,
    },
}

/// A preset as this window may use it.
#[derive(Clone, Default)]
pub(super) struct AllowedPreset {
    pub preset: MuxPreset,
    /// The folder of an untrusted Project: its preset gets no options and no output elsewhere.
    pub confined_to: Option<PathBuf>,
}

impl AllowedPreset {
    pub(super) fn add_names_to(&self, names: &mut NamePatterns) {
        let MuxPreset { output, title, .. } = &self.preset;
        names.add(output.as_deref(), title.as_deref());
    }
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
        let mut project_file_unread = None;
        if let Some(project) = &project {
            let file = ProjectFile::open(&project.root);
            presets.add_project(&file.mux());
            let problem = file.problems().first();
            project_file_unread = problem.map(|problem| PresetUnread::ProjectFile {
                file: problem.file.clone(),
                line: problem.failure.line,
                reason: problem.failure.message.clone(),
            });
        }
        if let Some(folder) = &personal {
            presets.add_personal(folder);
        }
        Self {
            project,
            personal,
            presets,
            project_file_unread,
        }
    }

    /// Fails when the Project's file can't be read, so its choices and its presets aren't known.
    pub(super) fn refuse_unread_project(&self) -> Result<(), PresetUnread> {
        self.project_file_unread.clone().map_or(Ok(()), Err)
    }

    /// The preset of muxes that no window shows, where nobody would see that it can't be read.
    pub(super) fn for_batch(&self) -> Result<AllowedPreset, PresetUnread> {
        self.refuse_unread_project()?;
        let default = PresetId::ProjectDefault;
        if let Some((id, reason)) = self.unreadable().iter().find(|(id, _)| *id == default) {
            return Err(PresetUnread::Preset {
                id: id.clone(),
                reason: reason.clone(),
            });
        }
        Ok(self.allowed(&default).unwrap_or_default())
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
