use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use gpui::{App, Entity, WeakEntity};
use hikari_document::{Command, document_files::relative_file_path};
use hikari_hss::{HssBlock, HssDocument, IncludeLimits, resolve_includes};
use hikari_hss_mux::{picks_of, picks_with_includes, set_picks};
use hikari_hss_session::{FsIncludeResolver, HssBinding, edit_hss};
use hikari_matroska::mux::picks::{MuxPicks, PicksBefore, PicksPlace, changed_picks};
use hikari_matroska::mux::{MuxError, MuxPlan};
use hikari_shell::{DocumentSessionEntity, OpenProject};
use hikari_workspace::nearest_project_root;
use hikari_workspace::project_file::ProjectFile;

use super::{Script, Video};

pub(super) enum KeptIn {
    Hss(WeakEntity<DocumentSessionEntity>),
    Project { root: PathBuf, file: String },
}

/// The choices kept for the file that is muxed.
pub(super) struct FilePicks {
    pub kept_in: KeptIn,
    pub own: MuxPicks,
    /// What the series files that a `.hss` includes choose.
    pub series: MuxPicks,
    /// Set when the file isn't in a trusted project.
    pub confined_to: Option<PathBuf>,
    folder: PathBuf,
}

/// What a mux starts with, and what the file and its preset gave the window.
#[derive(Clone, Copy)]
pub(super) struct Choices<'a> {
    pub plan: &'a MuxPlan,
    pub without_own: &'a MuxPlan,
    pub as_shown: &'a MuxPlan,
    pub video: &'a Video,
    pub is_new_video: bool,
    pub script: &'a Script,
}

pub(super) enum NotRemembered {
    Choices(MuxError),
    FileClosed,
    NotWritten,
}

impl FilePicks {
    /// `None` when the choices for `file` have no place, and an error when they can't be read.
    pub(super) fn of_document(
        file: &Path,
        session: &Entity<DocumentSessionEntity>,
        project: Option<&OpenProject>,
        cx: &App,
    ) -> Result<Option<Self>, String> {
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let project = project.filter(|project| file.starts_with(&project.root));
        let confined_to = match project {
            Some(project) if project.trusted => None,
            Some(project) => Some(project.root.clone()),
            None => Some(folder.clone()),
        };
        let document = session.read(cx).document();
        let (kept_in, own, series) = if let Some(binding) = HssBinding::of(document) {
            let hss = binding.hss();
            let kept_in = KeptIn::Hss(session.downgrade());
            (kept_in, picks_of(hss), series_picks(hss, file))
        } else {
            let Some(project) = project else {
                return Ok(None);
            };
            let Some(name) = relative_file_path(&project.root, file) else {
                return Ok(None);
            };
            let mux = ProjectFile::open(&project.root).mux();
            let kept = mux.get("files").and_then(|files| files.get(&name));
            let own = kept.cloned().map(toml::Value::try_into).transpose();
            let own = own.map_err(|error: toml::de::Error| error.to_string())?;
            let kept_in = KeptIn::Project {
                root: project.root.clone(),
                file: name,
            };
            (kept_in, own.unwrap_or_default(), MuxPicks::default())
        };
        Ok(Some(Self {
            kept_in,
            own,
            series,
            confined_to,
            folder,
        }))
    }

    pub(super) fn video(&self) -> Option<PathBuf> {
        let source = self.own.source.as_ref().or(self.series.source.as_ref())?;
        Some(self.folder.join(source)).filter(|video| video.is_file())
    }

    pub(super) fn place<'a>(&'a self, video: &'a Video, script: &'a Script) -> PicksPlace<'a> {
        PicksPlace {
            source: &video.source,
            this: &script.ass,
            folder: &self.folder,
            tokens: &video.tokens,
            confined_to: self.confined_to.as_deref(),
        }
    }

    pub(super) fn remember(
        &mut self,
        choices: Choices<'_>,
        undo_name: &str,
        cx: &mut App,
    ) -> Result<(), NotRemembered> {
        let before = PicksBefore {
            without: choices.without_own,
            with: choices.as_shown,
            own: &self.own,
        };
        let place = self.place(choices.video, choices.script);
        let now = changed_picks(choices.plan, before, place);
        let mut now = now.map_err(NotRemembered::Choices)?;
        let source = relative_file_path(&self.folder, &choices.video.file);
        if let Some(source) = source.filter(|_| choices.is_new_video) {
            now.source = Some(source);
        }
        if now == self.own {
            return Ok(());
        }
        match &self.kept_in {
            KeptIn::Hss(session) => store_in_hss(session, &now, undo_name, cx)?,
            KeptIn::Project { root, file } => {
                let table = toml::Table::try_from(&now).map_err(|_| NotRemembered::NotWritten)?;
                if !ProjectFile::open(root).set_mux_file(file, &table) {
                    return Err(NotRemembered::NotWritten);
                }
            }
        }
        self.own = now;
        Ok(())
    }
}

fn series_picks(hss: &HssDocument, file: &Path) -> MuxPicks {
    let mut without_own = hss.clone();
    let is_own = |block: &HssBlock| matches!(block, HssBlock::Mux(_) | HssBlock::MuxTrack(_));
    without_own.blocks.retain(|block| !is_own(block));
    let includes = FsIncludeResolver::new(file, nearest_project_root(file).as_deref());
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    resolve_includes(&without_own, &name, &includes, IncludeLimits::default())
        .map(|resolved| picks_with_includes(&resolved))
        .unwrap_or_default()
}

fn store_in_hss(
    session: &WeakEntity<DocumentSessionEntity>,
    picks: &MuxPicks,
    undo_name: &str,
    cx: &mut App,
) -> Result<(), NotRemembered> {
    let stored = session.update(cx, |session, cx| {
        let revision = session.session().revision();
        let command = Command::new(
            undo_name.as_bytes().to_vec(),
            revision,
            BTreeSet::new(),
            true,
            |document| edit_hss(document, |hss| set_picks(hss, picks)).is_ok(),
        );
        let ran = session.run(command, cx).is_ok();
        let binding = HssBinding::of(session.document());
        ran && binding.is_some_and(|binding| picks_of(binding.hss()) == *picks)
    });
    match stored {
        Ok(true) => Ok(()),
        Ok(false) => Err(NotRemembered::NotWritten),
        Err(_) => Err(NotRemembered::FileClosed),
    }
}
