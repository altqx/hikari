use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gpui::{App, Entity, WeakEntity};
use hikari_document::{Command, document_files::relative_file_path};
use hikari_hss::{HssBlock, HssDocument, IncludeError, IncludeLimits, resolve_includes};
use hikari_hss_mux::{picks_of, picks_with_includes, set_picks};
use hikari_hss_session::{FsIncludeResolver, HssBinding, edit_hss};
use hikari_matroska::mux::picks::{MuxPicks, PicksBefore, PicksPlace, changed_picks, named_file};
use hikari_matroska::mux::presets::{NamePatterns, stays_inside};
use hikari_matroska::mux::{MuxError, MuxPlan};
use hikari_shell::{DocumentSessionEntity, OpenProject, WorkspaceHandle};
use hikari_video::sources::is_dummy_video;
use hikari_workspace::nearest_project_root;
use hikari_workspace::project_file::{NotChanged, ProjectFile};

use super::{OtherFiles, Script, Video};

pub(super) enum KeptIn {
    Hss(WeakEntity<DocumentSessionEntity>),
    Project {
        root: PathBuf,
        file: String,
        table: toml::Table,
    },
}

/// The video that the choices name.
#[derive(Debug, PartialEq)]
pub(super) enum PickedVideo {
    Here(PathBuf),
    /// The choices aren't trusted and it is outside their folder, so nothing looked at it.
    Outside,
    Missing(String),
}

/// The choices kept for the file that is muxed.
pub(super) struct FilePicks {
    /// `None` for a saved file that isn't open.
    pub kept_in: Option<KeptIn>,
    pub own: MuxPicks,
    /// What the series files that a `.hss` includes choose.
    pub series: MuxPicks,
    pub series_unread: Option<IncludeError>,
    pub imported: MuxPicks,
    /// The video of a `.hss` header, for a recipe that names no source.
    header_video: Option<String>,
    /// Set when the file isn't in a trusted project.
    pub confined_to: Option<PathBuf>,
    file: PathBuf,
    pub folder: PathBuf,
}

/// What a mux starts with, and what the file and its preset gave the window.
#[derive(Clone, Copy)]
pub(super) struct Choices<'a> {
    pub plan: &'a MuxPlan,
    pub without_own: &'a MuxPlan,
    pub as_kept: &'a MuxPlan,
    pub video: &'a Video,
    pub is_new_video: bool,
    pub script: &'a Script,
    pub names: &'a NamePatterns,
    pub fonts: &'a [(String, Option<bool>)],
}

pub(super) enum NotRemembered {
    Choices(MuxError),
    FileClosed,
    ChangedMeanwhile,
    WouldLoseText,
    NotWritten,
}

fn video_in_header(hss: &HssDocument) -> Option<String> {
    let video = hss.header.video.clone();
    video.filter(|video| !is_dummy_video(video))
}

impl FilePicks {
    /// `None` when the choices for `file` have no place, and an error when they can't be read.
    pub(super) fn of_document(
        file: &Path,
        session: &Entity<DocumentSessionEntity>,
        project: Option<&OpenProject>,
        cx: &App,
    ) -> Result<Option<Self>, String> {
        let project = project.filter(|project| file.starts_with(&project.root));
        let document = session.read(cx).document();
        let mut header_video = None;
        let (kept_in, own, series) = if let Some(binding) = HssBinding::of(document) {
            let hss = binding.hss();
            header_video = video_in_header(hss);
            let kept_in = KeptIn::Hss(session.downgrade());
            let series = series_picks(hss, file).unwrap_or_default();
            (kept_in, picks_of(hss), series)
        } else {
            let Some(project) = project else {
                return Ok(None);
            };
            let Some(name) = relative_file_path(&project.root, file) else {
                return Ok(None);
            };
            let name = name_in_project(&project.root, name);
            let table = table_of(&project.root, &name);
            let own = table.clone().try_into();
            let own = own.map_err(|error: toml::de::Error| error.to_string())?;
            let kept_in = KeptIn::Project {
                root: project.root.clone(),
                file: name,
                table,
            };
            (kept_in, own, MuxPicks::default())
        };
        Ok(Some(Self {
            header_video,
            ..Self::new(file, project, Some(kept_in), own, series)
        }))
    }

    /// The choices of a saved `.hss` in `project`.
    pub(super) fn of_saved_hss(file: &Path, hss: &HssDocument, project: &OpenProject) -> Self {
        let (series, series_unread) = match series_picks(hss, file) {
            Ok(series) => (series, None),
            Err(why) => (MuxPicks::default(), Some(why)),
        };
        Self {
            series_unread,
            header_video: video_in_header(hss),
            ..Self::new(file, Some(project), None, picks_of(hss), series)
        }
    }

    /// The choices that `project` keeps for a saved file that isn't a `.hss`.
    pub(super) fn of_saved_file(file: &Path, project: &OpenProject) -> Result<Self, String> {
        let name = relative_file_path(&project.root, file).unwrap_or_default();
        let name = name_in_project(&project.root, name);
        let own = table_of(&project.root, &name).try_into();
        let own = own.map_err(|error: toml::de::Error| error.to_string())?;
        Ok(Self::new(
            file,
            Some(project),
            None,
            own,
            MuxPicks::default(),
        ))
    }

    fn new(
        file: &Path,
        project: Option<&OpenProject>,
        kept_in: Option<KeptIn>,
        own: MuxPicks,
        series: MuxPicks,
    ) -> Self {
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let confined_to = match project {
            Some(project) if project.trusted => None,
            Some(project) => Some(project.root.clone()),
            None => Some(folder.clone()),
        };
        Self {
            kept_in,
            own,
            series,
            series_unread: None,
            imported: MuxPicks::default(),
            header_video: None,
            confined_to,
            file: file.to_path_buf(),
            folder,
        }
    }

    pub(super) fn none_in(folder: &Path) -> Self {
        let nothing = MuxPicks::default();
        Self::new(
            &folder.join("untitled"),
            None,
            None,
            nothing.clone(),
            nothing,
        )
    }

    pub(super) fn is_empty(&self) -> bool {
        self.own == MuxPicks::default() && self.series == MuxPicks::default()
    }

    pub(super) fn video(&self) -> Option<PickedVideo> {
        let source = self.own.source.as_ref().or(self.series.source.as_ref())?;
        Some(self.look_for(source))
    }

    /// The video of the file's header.
    pub(super) fn header_video(&self) -> Option<PickedVideo> {
        self.header_video.as_deref().map(|name| self.look_for(name))
    }

    fn look_for(&self, name: &str) -> PickedVideo {
        let video = named_file(&self.folder, name);
        let folder = self.confined_to.as_deref();
        if folder.is_some_and(|folder| !stays_inside(&video, folder)) {
            PickedVideo::Outside
        } else if video.is_file() {
            PickedVideo::Here(video)
        } else {
            PickedVideo::Missing(name.to_owned())
        }
    }

    /// The files besides the video that the choices name, except the ones they may not use.
    pub(super) fn other_files(&self) -> OtherFiles {
        let confined_to = self.confined_to.as_deref();
        let all = [
            (&self.own, confined_to),
            (&self.series, confined_to),
            (&self.imported, None),
        ];
        let here = |names: fn(&MuxPicks) -> BTreeSet<&str>| {
            let files = all.into_iter().flat_map(|(picks, folder)| {
                let files = names(picks).into_iter();
                let files = files.map(|file| named_file(&self.folder, file));
                files.filter(move |file| folder.is_none_or(|folder| stays_inside(file, folder)))
            });
            let files: BTreeSet<PathBuf> = files.filter(|file| file.is_file()).collect();
            files.into_iter().collect()
        };
        OtherFiles {
            tracks: here(MuxPicks::files),
            attached: here(|picks| {
                let attached = picks.attachment.iter();
                attached.filter_map(|picks| picks.file.as_deref()).collect()
            }),
        }
    }

    pub(super) fn add_names_to(&self, names: &mut NamePatterns) {
        for picks in [&self.imported, &self.own, &self.series] {
            names.add(picks.output.as_deref(), picks.title.as_deref());
        }
    }

    pub(super) fn chosen_attachments(&self) -> BTreeMap<String, bool> {
        let all = [&self.series, &self.own, &self.imported].into_iter();
        all.flat_map(|picks| &picks.attachment)
            .filter(|picks| picks.file.is_none())
            .map(|picks| (picks.name.clone(), !picks.drop))
            .collect()
    }

    pub(super) fn sets_more_than_shown(&self) -> bool {
        let all = [&self.own, &self.series, &self.imported].into_iter();
        all.into_iter().any(MuxPicks::sets_more_than_the_basics)
    }

    pub(super) fn imported_options(&self) -> Vec<String> {
        let of_tracks = self.imported.track.iter().map(|track| &track.options);
        let all = of_tracks.chain([&self.imported.options]);
        all.flatten().cloned().collect()
    }

    pub(super) fn imported_from_elsewhere(&self) -> Vec<PathBuf> {
        let files = self.imported.read_files().into_iter();
        files
            .map(|file| named_file(&self.folder, file))
            .filter(|file| !stays_inside(file, &self.folder))
            .collect()
    }

    pub(super) fn place<'a>(&'a self, video: &'a Video, script: &'a Script) -> PicksPlace<'a> {
        PicksPlace {
            source: &video.source,
            this: &script.ass,
            folder: &self.folder,
            tokens: &video.tokens,
            added: &video.added,
            attached: &video.attached,
            confined_to: self.confined_to.as_deref(),
        }
    }

    pub(super) fn remember(
        &mut self,
        choices: Choices<'_>,
        undo_name: &str,
        cx: &mut App,
    ) -> Result<(), NotRemembered> {
        self.refuse_changed_meanwhile(cx)?;
        let before = PicksBefore {
            without: choices.without_own,
            with: choices.as_kept,
            own: &self.own,
            names: choices.names,
            fonts: choices.fonts,
        };
        let place = self.place(choices.video, choices.script);
        let from_folder = |file: &Path| name_from(&self.folder, file);
        let now = changed_picks(choices.plan, before, place, from_folder);
        let mut now = now.map_err(NotRemembered::Choices)?;
        if choices.is_new_video {
            now.source = from_folder(&choices.video.file);
        }
        if now == self.own {
            return Ok(());
        }
        match &mut self.kept_in {
            None => return Err(NotRemembered::FileClosed),
            Some(KeptIn::Hss(session)) => store_in_hss(session, &now, undo_name, cx)?,
            Some(KeptIn::Project { root, file, table }) => {
                let new = now.over_table(table).map_err(NotRemembered::Choices)?;
                let written = ProjectFile::open(&*root).set_mux_file(file, &new);
                written.map_err(|why| match why {
                    NotChanged::WouldLoseText => NotRemembered::WouldLoseText,
                    NotChanged::NotWritten => NotRemembered::NotWritten,
                })?;
                *table = new;
            }
        }
        self.own = now;
        Ok(())
    }
}

impl FilePicks {
    /// Refuses when the file was saved elsewhere, or got other choices, since the window read them.
    fn refuse_changed_meanwhile(&self, cx: &App) -> Result<(), NotRemembered> {
        let kept_in = self.kept_in.as_ref().ok_or(NotRemembered::FileClosed)?;
        let is_same = match kept_in {
            KeptIn::Project { root, file, table } => table_of(root, file) == *table,
            KeptIn::Hss(session) => {
                let session = session.upgrade().ok_or(NotRemembered::FileClosed)?;
                let place = cx.try_global::<WorkspaceHandle>().and_then(|workspace| {
                    let workspace = workspace.0.read(cx);
                    let document = workspace.document_of(&session)?;
                    Some(workspace.destination(document)?.to_path_buf())
                });
                let own = HssBinding::of(session.read(cx).document());
                place.is_none_or(|place| place == self.file)
                    && own.is_some_and(|binding| picks_of(binding.hss()) == self.own)
            }
        };
        is_same.then_some(()).ok_or(NotRemembered::ChangedMeanwhile)
    }
}

pub(super) fn name_from(folder: &Path, file: &Path) -> Option<String> {
    let name = relative_file_path(folder, file)?;
    Some(name).filter(|name| !name.contains('\\'))
}

/// The key that the Project has for `file` already, however it spells the path.
fn name_in_project(root: &Path, file: String) -> String {
    let plain = |name: &str| {
        let name = name.replace('\\', "/");
        let name = name.trim_start_matches("./");
        if cfg!(windows) {
            name.to_lowercase()
        } else {
            name.to_owned()
        }
    };
    let mux = ProjectFile::open(root).mux();
    let files = mux.get("files").and_then(toml::Value::as_table);
    let Some(files) = files.filter(|files| !files.contains_key(&file)) else {
        return file;
    };
    let same = files.keys().find(|name| plain(name) == plain(&file));
    same.cloned().unwrap_or(file)
}

fn table_of(root: &Path, file: &str) -> toml::Table {
    let mux = ProjectFile::open(root).mux();
    let kept = mux.get("files").and_then(|files| files.get(file));
    let table = kept.and_then(toml::Value::as_table);
    table.cloned().unwrap_or_default()
}

fn series_picks(hss: &HssDocument, file: &Path) -> Result<MuxPicks, IncludeError> {
    let mut without_own = hss.clone();
    let is_own = |block: &HssBlock| {
        matches!(
            block,
            HssBlock::Mux(_) | HssBlock::MuxTrack(_) | HssBlock::MuxAttachment(_)
        )
    };
    without_own.blocks.retain(|block| !is_own(block));
    let includes = FsIncludeResolver::new(file, nearest_project_root(file).as_deref());
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    resolve_includes(&without_own, &name, &includes, IncludeLimits::default())
        .map(|resolved| picks_with_includes(&resolved))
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
