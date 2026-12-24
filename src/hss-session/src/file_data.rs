use crate::binding::{HssBinding, IncludeSource, document_info};
use crate::edit::HssEditError;
use crate::fs_includes::FsIncludeResolver;
use crate::includes::ChangedIncludes;
use crate::info::InfoPair;
use crate::project::{effective_styles, info_pairs};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, HssBlock, IncludeError, IncludeResolver, IncludeSpec, parse_hss, srv3_of,
};
use hikari_subtitle::{LineId, NativeSource};
use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;

/// What the header of a `.hss` says about its episode and languages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpisodeInfo {
    pub episode: String,
    pub language: String,
    pub source_language: String,
}

/// An entry for the list of included files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeEntry {
    pub spec: IncludeSpec,
    /// Its place in the file's list so far, or `None` for a file to add.
    pub was: Option<usize>,
}

/// What an included file itself holds, without the files it includes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IncludeContents {
    pub lines: usize,
    pub styles: usize,
}

impl HssBinding {
    pub fn episode_info(&self) -> EpisodeInfo {
        let header = &self.hss.header;
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        EpisodeInfo {
            episode: text(&header.episode),
            language: text(&header.language),
            source_language: text(&header.source_language),
        }
    }

    pub fn included_files(&self) -> Vec<IncludeEntry> {
        let specs = self.hss.header.includes.iter().cloned().enumerate();
        specs
            .map(|(at, spec)| IncludeEntry {
                spec,
                was: Some(at),
            })
            .collect()
    }
}

/// Reads the file an `include:` with `path` names.
pub fn include_contents(
    resolver: &dyn IncludeResolver,
    path: &str,
) -> Result<IncludeContents, IncludeError> {
    let read = parse_hss(&resolver.load(path)?);
    if read.document.is_read_only() {
        let first = read.diagnostics.first();
        return Err(IncludeError::UnreadableInclude {
            path: path.to_owned(),
            pos: first.map(|found| found.pos).unwrap_or_default(),
        });
    }
    let mut contents = IncludeContents::default();
    for block in &read.document.blocks {
        match block {
            HssBlock::Line(_) | HssBlock::Karaoke(_) => contents.lines += 1,
            HssBlock::Style(_) => contents.styles += 1,
            _ => {}
        }
    }
    Ok(contents)
}

fn editable<E>(document: &SubtitleDocument) -> Result<HssBinding, HssEditError<E>> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    if binding.hss.is_read_only() {
        return Err(HssEditError::ReadOnly);
    }
    Ok(binding.clone())
}

/// Changes the header's episode and languages; an empty text leaves its field out. Run it in a Command.
pub fn set_episode_info(
    document: &mut SubtitleDocument,
    info: &EpisodeInfo,
) -> Result<(), HssEditError<Infallible>> {
    let mut binding = editable(document)?;
    if binding.episode_info() == *info {
        return Ok(());
    }
    let field = |text: &str| {
        let text = text.split(['\n', '\r']).next().unwrap_or("").trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let header = &mut Arc::make_mut(&mut binding.hss).header;
    header.episode = field(&info.episode);
    header.language = field(&info.language);
    header.source_language = field(&info.source_language);
    header.meta.edited = true;
    document.set_native(Some(NativeSource::new(binding)));
    Ok(())
}

/// Changes which files the `.hss` at `file` includes, and the Lines and styles the Document shows of them.
///
/// Run it in a Command. On an error the Document is unchanged. A file that couldn't be read before may stay so.
pub fn set_included_files(
    document: &mut SubtitleDocument,
    files: &[IncludeEntry],
    file: &Path,
    project: Option<&Path>,
) -> Result<(), HssEditError<IncludeError>> {
    let root = file.file_name().unwrap_or_default().to_string_lossy();
    let resolver = FsIncludeResolver::new(file, project);
    include_from(document, files, &root, &resolver)
}

/// As [`set_included_files`], for a file named `root` with its includes from `resolver`.
pub fn include_from(
    document: &mut SubtitleDocument,
    files: &[IncludeEntry],
    root: &str,
    resolver: &dyn IncludeResolver,
) -> Result<(), HssEditError<IncludeError>> {
    let before = editable(document)?;
    let source = IncludeSource {
        root_path: root,
        resolver,
        unsaved: false,
        folder: None,
    };
    let list = |includes: &mut Vec<IncludeSpec>| {
        *includes = files.iter().map(|file| file.spec.clone()).collect();
    };
    let changed = ChangedIncludes::read(document, list, &source).ok_or(HssEditError::NotHss)?;
    let failed = |path: &str| {
        let mut problems = before.include_problems().iter();
        problems.any(|held| held.path == path)
    };
    let mut problems = changed.problems().iter();
    if let Some(new) = problems.find(|problem| !failed(&problem.path)) {
        return Err(HssEditError::Edit(new.error.clone()));
    }
    if !changed.apply(document) {
        return Err(HssEditError::OtherBlocks);
    }
    let Some(mut binding) = HssBinding::of(document).cloned() else {
        return Err(HssEditError::NotHss);
    };
    show_style_options(document, &style_options(&before), &style_options(&binding));
    let header = &mut Arc::make_mut(&mut binding.hss).header;
    keep_comments(&before.hss.header.meta, &mut header.meta, files);
    document.set_native(Some(NativeSource::new(binding)));
    Ok(())
}

fn keep_comments(before: &BlockMeta, after: &mut BlockMeta, files: &[IncludeEntry]) {
    const KEY: &str = "include";
    let comments = files.iter().map(|file| {
        let was = file.was.map(|nth| before.comments_at(KEY, nth));
        (KEY.to_owned(), was.unwrap_or_default().to_vec())
    });
    after.field_comments.retain(|(key, _)| key != KEY);
    after.field_comments.extend(comments);
}

fn only_style_options(pairs: Vec<InfoPair>) -> Vec<InfoPair> {
    let is_option = |(key, value): &InfoPair| {
        let (key, value) = (String::from_utf8_lossy(key), String::from_utf8_lossy(value));
        srv3_of(&key, value.trim()).is_some()
    };
    pairs.into_iter().filter(is_option).collect()
}

fn style_options(binding: &HssBinding) -> Vec<InfoPair> {
    let styles = effective_styles(&binding.hss, binding.included.as_deref());
    only_style_options(info_pairs(&binding.hss, &styles))
}

/// The styles' YouTube options are properties of the Document.
fn show_style_options(document: &mut SubtitleDocument, before: &[InfoPair], after: &[InfoPair]) {
    let has = |pairs: &[InfoPair], value: &[u8]| pairs.iter().any(|(_, held)| held == value);
    for (key, value) in only_style_options(document_info(document)) {
        if has(before, &value) && !has(after, &value) {
            document.remove_script_info(&key);
        }
    }
    let shown = only_style_options(document_info(document));
    let is_new = |value: &[u8]| !has(before, value) && !has(&shown, value);
    for (_, value) in after.iter().filter(|(_, value)| is_new(value)) {
        let free = (1..)
            .map(|n| format!("Hikari srv3 {n}"))
            .find(|key| document.script_info(key.as_bytes()).is_none());
        if let Some(key) = free {
            document.set_script_info(key.as_bytes(), value.clone());
        }
    }
}

/// Whether an included Line that `before` had is gone or changed only because another file is included now.
pub(crate) fn includes_agree(after: &SubtitleDocument, line: LineId) -> bool {
    let Some(binding) = HssBinding::of(after) else {
        return false;
    };
    match (binding.origin(line), after.line(line)) {
        (None, None) => true,
        (Some(origin), Some(now)) => Arc::ptr_eq(&origin.shown, now.as_arc()),
        _ => false,
    }
}
