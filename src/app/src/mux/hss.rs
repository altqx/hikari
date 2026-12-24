use std::path::{Path, PathBuf};

use hikari_document::SubtitleDocument;
use hikari_export::ExportOptions;
use hikari_hss::{HssDiagnosticKind, HssSeverity, parse_hss};
use hikari_hss_compile::{
    CompileFailure, CompileJob, Problem, ProblemKind, Target, compile_document,
};
use hikari_hss_mux::chapters_of;
use hikari_hss_session::HssBinding;
use hikari_matroska::mux::chapters::{ChapterAtom, ChapterSet};
use hikari_workspace::nearest_project_root;
use serde::{Deserialize, Serialize};

use crate::line_generators::LineGenerators;

/// What a `.hss` gives a mux besides its compiled subtitles.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct FromHss {
    pub chapters: ChapterSet,
    pub language: String,
    pub title: String,
    pub episode: String,
    pub seed: Option<String>,
    pub included_chapters_left_out: bool,
    /// The fonts of its text that weren't there to measure it with.
    #[serde(default)]
    pub missing_fonts: Vec<String>,
    /// Its video, which may have them but can't be read.
    #[serde(default)]
    pub unread_video: Option<String>,
    /// The files that its header includes, which no output may replace.
    #[serde(default)]
    pub includes: Vec<PathBuf>,
}

/// Why a `.hss` can't be muxed as it is.
#[derive(Debug, PartialEq)]
pub(super) enum NotCompiled {
    /// The first thing that is wrong in it.
    Refused(Box<Problem>),
    /// The user or the end of the app stopped it.
    Stopped,
    /// It opened read-only without an error, as a file from a newer version does.
    ReadOnly,
    /// Saving it says why.
    NotSaveable,
}

pub(super) fn is_hss(document: &SubtitleDocument) -> bool {
    HssBinding::of(document).is_some()
}

/// Compiles an open `.hss` with its unsaved edits. `file` is where it is saved, or would be, and
/// `generators` what makes its Lines.
pub(super) fn compile(
    document: &SubtitleDocument,
    file: &Path,
    generators: &LineGenerators,
) -> Result<(Vec<u8>, FromHss), NotCompiled> {
    if let Some(why) = read_only(document, file) {
        return Err(why);
    }
    let compiled = generators.run(file, |generators| {
        let project = nearest_project_root(file);
        let job = CompileJob {
            file,
            project: project.as_deref(),
            output: file,
            target: Target::Ass {
                include_sources: false,
                embed_fonts: true,
            },
            forced_only: false,
            no_sdh: false,
            app_version: &crate::app_version(),
            export: ExportOptions::default(),
            generators,
        };
        compile_document(document, &job)
    });
    if generators.inputs.stop.is_stopped() {
        return Err(NotCompiled::Stopped);
    }
    let compiled = compiled.map_err(not_compiled)?;
    let saved = HssBinding::of(document)
        .and_then(|binding| binding.encode(document).ok())
        .ok_or(NotCompiled::NotSaveable)?;
    let hss = parse_hss(&saved.bytes).document;
    let mut chapters = chapters_of(&hss);
    for edition in chapters.editions.iter_mut().filter(|e| !e.ordered) {
        sort_by_start(&mut edition.atoms);
    }
    let dropped =
        |kind: &HssDiagnosticKind| matches!(kind, HssDiagnosticKind::IncludeChaptersDropped { .. });
    let folder = file.parent().unwrap_or(Path::new(""));
    let includes = hss
        .header
        .includes
        .iter()
        .map(|include| folder.join(&include.path));
    let (mut missing_fonts, mut unread_video) = (Vec::new(), None);
    for problem in generators.font_problems(file, &saved.bytes) {
        match problem.kind {
            ProblemKind::FontNotFound(family) => missing_fonts.push(family),
            ProblemKind::VideoNotRead(video) => unread_video = Some(video),
            _ => {}
        }
    }
    let from_hss = FromHss {
        chapters,
        missing_fonts,
        unread_video,
        includes: includes.collect(),
        language: hss.header.language.unwrap_or_default(),
        title: hss.header.title.unwrap_or_default(),
        episode: hss.header.episode.unwrap_or_default(),
        seed: hss.header.seed.map(|seed| seed.to_string()),
        included_chapters_left_out: compiled
            .warnings
            .iter()
            .any(|warning| matches!(&warning.kind, ProblemKind::Source(kind) if dropped(kind))),
    };
    Ok((compiled.bytes, from_hss))
}

fn read_only(document: &SubtitleDocument, file: &Path) -> Option<NotCompiled> {
    let binding = HssBinding::of(document).filter(|binding| !binding.read_only().is_empty())?;
    let mut diagnostics = binding.diagnostics().iter();
    let error = diagnostics.find(|diagnostic| diagnostic.severity == HssSeverity::Error);
    Some(error.map_or(NotCompiled::ReadOnly, |error| {
        NotCompiled::Refused(Box::new(Problem {
            file: file.to_path_buf(),
            line: error.pos.line.max(1),
            column: error.pos.column.max(1),
            kind: ProblemKind::Source(error.kind.clone()),
        }))
    }))
}

fn not_compiled(failure: CompileFailure) -> NotCompiled {
    let CompileFailure::Refused { problems, .. } = failure else {
        return NotCompiled::NotSaveable;
    };
    let first = problems.into_iter().next();
    first.map_or(NotCompiled::NotSaveable, |problem| {
        NotCompiled::Refused(Box::new(problem))
    })
}

fn sort_by_start(chapters: &mut [ChapterAtom]) {
    chapters.sort_by_key(|chapter| chapter.start_ns);
    for chapter in chapters {
        sort_by_start(&mut chapter.children);
    }
}

/// The chapters of the default edition, nested ones too.
pub(super) fn chapter_count(chapters: &ChapterSet) -> usize {
    fn count(chapters: &[ChapterAtom]) -> usize {
        let nested = chapters.iter().map(|chapter| count(&chapter.children));
        chapters.len() + nested.sum::<usize>()
    }
    let default = chapters.editions.iter().find(|edition| edition.default);
    default.map_or(0, |edition| count(&edition.atoms))
}
