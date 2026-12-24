use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hikari_hss::{encode_hss, parse_hss};
use hikari_hss_mux::set_picks;
use hikari_matroska::mux::export::export_mux;
use hikari_matroska::mux::mtxcfg::{ImportedMtxcfg, MtxcfgPlace, import_mtxcfg};
use hikari_matroska::mux::picks::{MuxPicks, PicksBefore, PicksPlace, changed_picks};
use hikari_matroska::mux::presets::NamePatterns;
use hikari_matroska::mux::{MkvToolNixTools, MuxError, MuxPlan};

use super::fonts::FontProof;
use super::hashes::input_hash;
use super::picks::name_from;
use super::presets::AllowedPreset;
use super::subset::{WithFonts, with_fonts};
use super::{Script, Video, not_writable, plan_for_file, unreadable};

const MOST_SETTINGS_BYTES: u64 = 16 << 20;
const FILES: &str = "mux-files";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Recipe,
    Options,
    Command,
}

impl Part {
    pub(super) const ALL: [Self; 3] = [Self::Recipe, Self::Options, Self::Command];

    pub(super) const fn ending(self) -> &'static str {
        match self {
            Self::Recipe => "mux.hss",
            Self::Options => "options.json",
            Self::Command => "command.txt",
        }
    }

    fn file(self, name: &Path) -> PathBuf {
        name.with_added_extension(self.ending())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Chosen<'a> {
    pub plan: &'a MuxPlan,
    pub video: &'a Video,
    pub script: &'a Script,
    pub names: &'a NamePatterns,
    pub fonts: &'a [(String, Option<bool>)],
}

impl Chosen<'_> {
    fn picks(self, folder: &Path) -> Result<MuxPicks, MuxError> {
        let without = plan_for_file(AllowedPreset::default(), None, self.video, self.script)?;
        let before = PicksBefore {
            without: &without.plan,
            with: &without.plan,
            own: &MuxPicks::default(),
            names: self.names,
            fonts: self.fonts,
        };
        let place = PicksPlace {
            source: &self.video.source,
            this: &self.script.ass,
            folder,
            tokens: &self.video.tokens,
            added: &self.video.added,
            attached: &self.video.attached,
            confined_to: None,
        };
        changed_picks(self.plan, before, place, |file| name_from(folder, file))
    }
}

fn recipe_file(mut picks: MuxPicks) -> Result<Vec<u8>, MuxError> {
    let mut hss = parse_hss(b"HikariSub Source 1\n").document;
    picks.source = None;
    set_picks(&mut hss, &picks).map_err(|why| MuxError::BadRecipe {
        reason: format!("{why:?}"),
    })?;
    Ok(encode_hss(&hss))
}

pub(super) struct Export {
    name: PathBuf,
    parts: Vec<Part>,
    recipe: Vec<u8>,
    plan: MuxPlan,
    script: Arc<Script>,
    tools: MkvToolNixTools,
    proof: Option<FontProof>,
    may_replace: bool,
}

#[derive(Debug)]
pub(super) struct Exported {
    pub files: Vec<PathBuf>,
    pub command_line: Option<String>,
    pub whole_fonts: Vec<String>,
}

impl Export {
    pub(super) fn new(
        file: &Path,
        parts: Vec<Part>,
        chosen: Chosen<'_>,
        script: &Arc<Script>,
        tools: &MkvToolNixTools,
    ) -> Result<Self, MuxError> {
        let name = without_ending(file);
        let folder = name.parent().unwrap_or(Path::new(""));
        Ok(Self {
            recipe: recipe_file(chosen.picks(folder)?)?,
            name,
            parts,
            plan: chosen.plan.clone(),
            script: Arc::clone(script),
            tools: tools.clone(),
            proof: None,
            may_replace: false,
        })
    }

    pub(super) fn replacing(mut self, may_replace: bool) -> Self {
        self.may_replace = may_replace;
        self
    }

    fn files(&self) -> Vec<PathBuf> {
        let parts = self.parts.iter();
        parts.map(|part| part.file(&self.name)).collect()
    }

    fn files_folder(&self) -> Option<PathBuf> {
        let runs = self.parts.iter().any(|part| *part != Part::Recipe);
        runs.then(|| self.name.with_added_extension(FILES))
    }

    pub(super) fn taken(&self) -> Vec<PathBuf> {
        let written = self.files().into_iter().chain(self.files_folder());
        written
            .filter(|file| file.symlink_metadata().is_ok())
            .collect()
    }

    pub(super) fn proven_by(mut self, proof: Option<FontProof>) -> Self {
        self.proof = proof;
        self
    }

    pub(super) fn write(mut self, cancel: &AtomicBool) -> Result<Exported, MuxError> {
        let files = self.files();
        let taken = self.taken();
        if !self.may_replace && !taken.is_empty() {
            return Err(MuxError::OutputExists { files: taken });
        }
        let mut whole_fonts = Vec::new();
        let run = if let Some(beside) = self.files_folder() {
            self.plan.input_hash = Some(input_hash(&self.plan, cancel)?);
            let from = &self.script.folder;
            let WithFonts { plan, whole, .. } = with_fonts(self.plan, self.proof, cancel)?;
            whole_fonts = whole;
            Some(export_mux(plan, from, &beside, &self.tools)?)
        } else {
            None
        };
        let run = run.as_ref();
        for (part, file) in self.parts.iter().zip(&files) {
            let bytes = match part {
                Part::Recipe => self.recipe.clone(),
                Part::Options => run
                    .map(|run| run.options_json.clone())
                    .unwrap_or_default()
                    .into(),
                Part::Command => {
                    let line = run.map(|run| run.command_line.clone()).unwrap_or_default();
                    format!("{line}\n").into()
                }
            };
            write(file, &bytes, self.may_replace)?;
        }
        Ok(Exported {
            files,
            command_line: run.map(|run| run.command_line.clone()),
            whole_fonts,
        })
    }
}

fn without_ending(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let endings = Part::ALL.map(Part::ending).into_iter();
    let mut endings = endings.chain(["hss", "json", "txt"]);
    let stem = endings.find_map(|ending| name.strip_suffix(ending)?.strip_suffix('.'));
    match stem.filter(|stem| !stem.is_empty()) {
        Some(stem) => file.with_file_name(stem),
        None => file.to_path_buf(),
    }
}

fn write(file: &Path, bytes: &[u8], may_replace: bool) -> Result<(), MuxError> {
    let mut options = OpenOptions::new();
    options.write(true);
    if may_replace {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let written = options
        .open(file)
        .and_then(|mut file| file.write_all(bytes));
    written.map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => MuxError::OutputExists {
            files: vec![file.to_path_buf()],
        },
        _ => not_writable(file)(error),
    })
}

pub(super) fn import(
    settings: &Path,
    folder: &Path,
    document: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<ImportedMtxcfg, MuxError> {
    let mut bytes = Vec::new();
    fs::File::open(settings)
        .and_then(|file| file.take(MOST_SETTINGS_BYTES + 1).read_to_end(&mut bytes))
        .map_err(unreadable(settings))?;
    if bytes.len() as u64 > MOST_SETTINGS_BYTES {
        return Err(MuxError::BadMtxcfg {
            reason: "too large".to_owned(),
        });
    }
    let place = MtxcfgPlace {
        this: document,
        relative: &|file| name_from(folder, file),
        known: &[folder, settings],
        cancel,
    };
    let imported = import_mtxcfg(&bytes, place)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(MuxError::Cancelled);
    }
    Ok(imported)
}

pub(super) fn import_as_recipe(
    settings: &Path,
    recipe: &Path,
    may_replace: bool,
    cancel: &AtomicBool,
) -> Result<ImportedMtxcfg, MuxError> {
    let folder = recipe.parent().unwrap_or(Path::new(""));
    let imported = import(settings, folder, None, cancel)?;
    write(recipe, &recipe_file(imported.picks.clone())?, may_replace)?;
    Ok(imported)
}
