use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use gpui::{App, Global, SharedString, Task};
use hikari_api::host::WorkspaceDocument;
use hikari_api::{DocumentCopy, built_in_formats, document_from_import};
use hikari_ass::Loaded;
use hikari_document::{DocumentId, LineId, StagedOpen};
use hikari_export::{ExportFormat, ExportOptions};
use hikari_hss_session::is_new_hss;
use hikari_plugins_ui::{
    FormatProblem, PluginFormat, export_through_plugin, import_through_plugin,
    once_plugins_may_start, plugin_formats,
};
use hikari_shell::{FileFilter, WorkspaceHandle, document_settings_window, media_session_in};
use hikari_tools_ui::hss_export::{HssExport, HssNotExported};
use hikari_tools_ui::{
    PluginExport, PluginExportDone, PluginExportFormat, PluginExported, PluginExports,
};
use serde_json::{Value, json};

use crate::lifecycle::hss::is_hss_extension;
use crate::lifecycle::{tr, tr_args, video_frame_ms};

const LARGEST_FILE: u64 = 48 * 1024 * 1024;

/// The plugin formats that files were read or written with.
#[derive(Default)]
struct FileFormats(HashMap<PathBuf, String>);

impl Global for FileFormats {}

/// Records which plugin format `path` holds; `None` when HikariSub itself read or wrote it.
pub(crate) fn set_file_format(path: &Path, format: Option<String>, cx: &mut App) {
    let formats = &mut cx.default_global::<FileFormats>().0;
    match format {
        Some(format) => formats.insert(path.to_path_buf(), format),
        None => formats.remove(path),
    };
}

/// The id of the plugin format the document's file holds.
pub(crate) fn document_format(document: DocumentId, cx: &App) -> Option<String> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    file_format(workspace.destination(document)?, cx)
}

pub(crate) fn file_format(path: &Path, cx: &App) -> Option<String> {
    cx.try_global::<FileFormats>()?.0.get(path).cloned()
}

fn importing_formats(cx: &App) -> Vec<PluginFormat> {
    let mut formats = plugin_formats(cx);
    formats.retain(|format| format.format.imports);
    formats
}

fn exporting_formats(cx: &App) -> Vec<PluginFormat> {
    let mut formats = plugin_formats(cx);
    formats.retain(|format| format.format.exports);
    formats
}

/// The format of the document's file, while its plugin can write it.
pub(crate) fn writable_format(document: DocumentId, cx: &App) -> Option<PluginFormat> {
    let id = document_format(document, cx)?;
    let mut formats = exporting_formats(cx).into_iter();
    formats.find(|format| format.id == id)
}

fn format_name(format: &PluginFormat) -> String {
    format!("{} ({})", format.format.title, format.plugin_name)
}

fn filter_of(format: &PluginFormat) -> FileFilter {
    let extensions = format.format.extensions.iter();
    let patterns: Vec<String> = extensions.clone().map(|e| format!("*.{e}")).collect();
    let label = format!("{} ({})", format_name(format), patterns.join(" "));
    FileFilter::labelled(label, extensions.cloned())
}

pub(crate) fn open_filters(cx: &App) -> Vec<FileFilter> {
    importing_formats(cx).iter().map(filter_of).collect()
}

/// The filters for saving `document`, with its own plugin format apart from the others.
pub(crate) fn save_filters(
    document: DocumentId,
    cx: &App,
) -> (Option<FileFilter>, Vec<FileFilter>) {
    let own = writable_format(document, cx);
    let mut others = exporting_formats(cx);
    if has_own_file_format(document, cx) {
        others.clear();
    }
    others.retain(|format| Some(&format.id) != own.as_ref().map(|own| &own.id));
    (
        own.as_ref().map(filter_of),
        others.iter().map(filter_of).collect(),
    )
}

fn extension_of(path: &Path) -> String {
    let extension = path.extension().unwrap_or_default();
    extension.to_string_lossy().to_lowercase()
}

/// Whether only HikariSub writes `document`, because it holds more than plugins get.
fn has_own_file_format(document: DocumentId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).session(document, cx))
        .is_some_and(|session| {
            let document = session.document();
            document.parts().native.is_some() && !is_new_hss(document)
        })
}

fn opens_without_plugins(extension: &str) -> bool {
    let has = |known: &String| known == extension;
    let mut formats = built_in_formats().into_iter();
    is_hss_extension(extension)
        || formats.any(|format| format.can_import && format.extensions.iter().any(has))
}

fn saves_without_plugins(extension: &str) -> bool {
    let has = |known: &String| known == extension;
    let mut formats = built_in_formats().into_iter();
    is_hss_extension(extension)
        || formats.any(|format| {
            format.can_import && format.can_export && format.extensions.iter().any(has)
        })
}

/// The extensions plugins open, besides those HikariSub opens itself.
pub(crate) fn plugin_extensions(cx: &App) -> Vec<String> {
    let formats = importing_formats(cx).into_iter();
    let mut extensions: Vec<String> = formats
        .flat_map(|format| format.format.extensions)
        .map(|extension| extension.to_lowercase())
        .filter(|extension| !opens_without_plugins(extension))
        .collect();
    extensions.sort();
    extensions.dedup();
    extensions
}

pub(crate) fn only_plugins_open(path: &Path, cx: &App) -> bool {
    plugin_extensions(cx).contains(&extension_of(path))
}

/// The plugin formats that may hold `path`: the one it was read with, or those with its extension.
pub(crate) fn import_candidates(path: &Path, cx: &App) -> Vec<PluginFormat> {
    let mut formats = importing_formats(cx);
    let extension = extension_of(path);
    if is_hss_extension(&extension) {
        return Vec::new();
    }
    match file_format(path, cx) {
        Some(known) => formats.retain(|format| format.id == known),
        None => formats.retain(|format| format.has_extension(&extension)),
    }
    formats
}

pub(crate) type Imported = Box<dyn FnOnce(Result<StagedOpen, String>, &mut App)>;

struct Import {
    path: PathBuf,
    bytes: Vec<u8>,
    candidates: std::vec::IntoIter<PluginFormat>,
    /// Shown when no plugin can read the file; the first plugin's otherwise.
    problem: Option<String>,
    done: Imported,
}

/// Has the plugins in `candidates` read `path`, one after the other until one can. `problem` is why
/// HikariSub couldn't read it itself. `done` never runs before this returns.
pub(crate) fn import_file(
    path: PathBuf,
    candidates: Vec<PluginFormat>,
    problem: Option<String>,
    done: Imported,
    cx: &mut App,
) {
    let read = move |cx: &mut App| {
        cx.spawn(async move |cx| {
            let from = path.clone();
            let bytes = cx
                .background_executor()
                .spawn(async move { read_file(&from) })
                .await;
            cx.update(|cx| match bytes {
                Ok(bytes) => {
                    let candidates = candidates.into_iter();
                    let import = Import {
                        path,
                        bytes,
                        candidates,
                        problem,
                        done,
                    };
                    ask_next(import, cx);
                }
                Err(err) => {
                    let why = unread(&path, &err, cx);
                    done(Err(problem.unwrap_or(why)), cx);
                }
            });
        })
        .detach();
    };
    once_plugins_may_start(read, cx);
}

fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::new();
    file.take(LARGEST_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LARGEST_FILE {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

fn unread(path: &Path, err: &io::Error, cx: &App) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = ("arg1", name.into_owned());
    let text = if err.kind() == io::ErrorKind::FileTooLarge {
        tr_args(cx, "documents-is-larger-than-48-mib", &[name])
    } else {
        let args = [name, ("arg2", err.to_string())];
        tr_args(cx, "documents-couldn-t-be-read", &args)
    };
    text.to_string()
}

fn ask_next(mut import: Import, cx: &mut App) {
    let Some(format) = import.candidates.next() else {
        (import.done)(Err(import.problem.unwrap_or_default()), cx);
        return;
    };
    let name = import.path.file_name().unwrap_or_default();
    let (name, bytes) = (name.to_string_lossy().into_owned(), import.bytes.clone());
    let asked = format.clone();
    let answered = move |answer: Result<Value, FormatProblem>, cx: &mut App| {
        let mut import = import;
        let document = answer
            .and_then(|imported| document_from_import(&imported).map_err(FormatProblem::Failed));
        match document {
            Ok(document) => {
                set_file_format(&import.path, Some(format.id), cx);
                let loaded = Loaded {
                    document: document.parts().clone(),
                    diagnostics: Vec::new(),
                };
                let staged = StagedOpen {
                    path: import.path,
                    loaded,
                    file_bytes: import.bytes,
                    replaces: None,
                };
                (import.done)(Ok(staged), cx);
            }
            Err(problem) => {
                let why = match problem {
                    FormatProblem::NotRunning => tr(cx, "documents-it-isn-t-running").to_string(),
                    FormatProblem::Failed(why) => why,
                };
                let args = [("arg1", format.plugin_name), ("arg2", why)];
                let text = tr_args(cx, "documents-couldn-t-open-this-file", &args);
                import.problem.get_or_insert_with(|| text.to_string());
                ask_next(import, cx);
            }
        }
    };
    import_through_plugin(&asked, bytes, name, Box::new(answered), cx);
}

/// The plugin format a save to `path` writes, or `None` when HikariSub writes the file itself.
/// A new path's extension decides; the document's own format goes first, HikariSub's formats next.
pub(crate) fn format_to_save(
    document: DocumentId,
    path: &Path,
    is_new_path: bool,
    cx: &App,
) -> Option<String> {
    if has_own_file_format(document, cx) {
        return None;
    }
    if !is_new_path {
        return document_format(document, cx);
    }
    let extension = extension_of(path);
    if is_hss_extension(&extension) {
        return None;
    }
    if let Some(own) = writable_format(document, cx).filter(|own| own.has_extension(&extension)) {
        return Some(own.id);
    }
    if saves_without_plugins(&extension) {
        return None;
    }
    let mut formats = exporting_formats(cx).into_iter();
    formats
        .find(|format| format.has_extension(&extension))
        .map(|format| format.id)
}

/// The document as an exporter gets it.
struct Copied {
    json: String,
    lines: usize,
}

enum NotCopied {
    Unreadable,
    Hss(HssNotExported),
}

/// Copies the document as it is now, with all lines or only `lines`; the text is made in the
/// background, because that takes a while for a long document.
fn copy_document(
    document: DocumentId,
    mut lines: Option<BTreeSet<LineId>>,
    compiled_for: Option<(HssExport, PathBuf)>,
    cx: &App,
) -> Option<Task<Result<Copied, NotCopied>>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.session(document, cx)?;
    let path = workspace.destination(document);
    let name = workspace.name(document);
    let mut copy = DocumentCopy {
        document: session.document().clone(),
        revision: session.revision(),
        listed: WorkspaceDocument {
            id: document,
            title: name.unwrap_or_else(|| tr(cx, "documents-untitled").to_string()),
            path: path.map(|path| path.to_string_lossy().into_owned()),
            plugin_format: document_format(document, cx),
        },
    };
    Some(cx.background_executor().spawn(async move {
        if let Some((hss, output)) = compiled_for {
            let options = ExportOptions {
                lines: lines.take(),
                ..ExportOptions::default()
            };
            let made = hss.compile(&copy.document, &output, ExportFormat::Ass, &options);
            let (document, options) = made.map_err(NotCopied::Hss)?;
            copy.document = document;
            lines = options.lines;
        }
        let copy = copy.for_exporter(lines.as_ref());
        let copy = copy.map_err(|_| NotCopied::Unreadable)?;
        let lines = copy["lines"].as_array().map_or(0, Vec::len);
        let json = copy.to_string();
        Ok(Copied { json, lines })
    }))
}

/// What an exporter is told besides the document; `frame_rate` counts while no video is open.
fn export_options(document: DocumentId, frame_rate: Option<f64>, path: &Path, cx: &App) -> Value {
    let window = document_settings_window(document, cx);
    let media = media_session_in(window, cx);
    let video = media
        .as_ref()
        .and_then(|media| media.read(cx).timeline().video_path());
    let of_video = video_frame_ms(window, cx).map(|frame_ms| 1000.0 / frame_ms);
    let frame_rate = of_video.or(frame_rate).filter(|rate| *rate >= 1.0);
    json!({
        "frameRate": frame_rate,
        "video": video.map(|video| video.to_string_lossy()),
        "path": path.to_string_lossy(),
    })
}

pub(crate) type FileBytes = Box<dyn FnOnce(Result<Vec<u8>, SharedString>, &mut App)>;

/// Has the format's plugin write `document` for a save to `path`; an error says why it couldn't.
pub(crate) fn bytes_to_save(
    document: DocumentId,
    format: &str,
    path: &Path,
    done: FileBytes,
    cx: &mut App,
) {
    let mut formats = exporting_formats(cx).into_iter();
    let Some(format) = formats.find(|known| known.id == format) else {
        let why = tr(cx, "documents-the-plugin-that-writes-this");
        done(Err(why), cx);
        return;
    };
    let copy = copy_document(document, None, None, cx);
    let options = export_options(document, None, path, cx);
    let plugin = format.plugin_name.clone();
    let written = move |bytes: Result<Vec<u8>, FormatProblem>, cx: &mut App| {
        let bytes = bytes.map_err(|problem| match problem {
            FormatProblem::NotRunning => {
                tr_args(cx, "documents-isn-t-running-so-it", &[("arg1", plugin)])
            }
            FormatProblem::Failed(why) => format!("{plugin}: {why}").into(),
        });
        done(bytes, cx);
    };
    cx.spawn(async move |cx| {
        let copied = match copy {
            Some(copy) => copy.await,
            None => Err(NotCopied::Unreadable),
        };
        cx.update(|cx| match copied {
            Ok(copied) => {
                export_through_plugin(&format, copied.json, options, Box::new(written), cx);
            }
            Err(_) => {
                let why = tr(cx, "documents-the-document-couldn-t-be");
                written(Err(FormatProblem::Failed(why.to_string())), cx);
            }
        });
    })
    .detach();
}

/// Adds the plugins' formats to Export as.
pub(super) fn install(cx: &mut App) {
    cx.set_global(PluginExports {
        formats: |cx| {
            let formats = exporting_formats(cx).into_iter();
            formats
                .map(|format| PluginExportFormat {
                    name: format_name(&format),
                    extension: format.extension().to_owned(),
                    id: format.id,
                })
                .collect()
        },
        export: export_as,
    });
}

fn export_as(export: PluginExport, done: PluginExportDone, cx: &mut App) {
    let mut formats = exporting_formats(cx).into_iter();
    let format = formats.find(|format| format.id == export.format);
    let hss = HssExport::of(export.document, cx).map(|hss| (hss, export.destination.clone()));
    let copy = copy_document(export.document, export.lines, hss, cx);
    let options = export_options(export.document, export.frame_rate, &export.destination, cx);
    cx.spawn(async move |cx| {
        let copied = match copy {
            Some(copy) => copy.await,
            None => Err(NotCopied::Unreadable),
        };
        cx.update(|cx| {
            let (format, copied) = match (format, copied) {
                (Some(format), Ok(copied)) => (format, copied),
                (Some(_), Err(NotCopied::Hss(why))) => {
                    done(Err(why.text(cx)), cx);
                    return;
                }
                _ => {
                    let why = tr(cx, "export-there-is-nothing-to-export");
                    done(Err(why.to_string()), cx);
                    return;
                }
            };
            let lines = copied.lines;
            let plugin = ("arg1", format.plugin_name.clone());
            let written = move |bytes: Result<Vec<u8>, FormatProblem>, cx: &mut App| {
                let exported = bytes.map(|bytes| PluginExported { bytes, lines });
                done(
                    exported.map_err(|problem| not_exported(problem, plugin, cx)),
                    cx,
                );
            };
            export_through_plugin(&format, copied.json, options, Box::new(written), cx);
        });
    })
    .detach();
}

fn not_exported(problem: FormatProblem, plugin: (&'static str, String), cx: &App) -> String {
    let text = match problem {
        FormatProblem::NotRunning => tr_args(cx, "export-isn-t-running-so-it", &[plugin]),
        FormatProblem::Failed(why) => {
            let args = [plugin, ("arg2", why)];
            tr_args(cx, "export-couldn-t-export-this-file", &args)
        }
    };
    text.to_string()
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, env, fs, process, rc::Rc};

    use gpui::{AppContext as _, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_hss_session::open_hss;
    use hikari_plugin_protocol::manifest::parse_manifest;
    use hikari_plugin_protocol::registry::InstalledPlugin;
    use hikari_plugins_ui::{PluginRuntimeGlobal, PluginRuntimeState};
    use hikari_shell::WorkspaceEntity;

    use super::*;
    use crate::document_commands::save_and_then;

    const MANIFEST: &str = r#"{
        "id": "org.example.stl", "name": "STL", "version": "1.0.0", "api": 1, "authors": ["Ana"],
        "wasm": "plugin.wasm",
        "contributes": {"formats": [
            {"id": "stl", "title": "EBU STL", "extensions": ["stl", "hss"],
             "import": true, "export": true}
        ]}
    }"#;
    const STL: &str = "plugin:org.example.stl/stl";

    fn open(script: &str, cx: &mut TestAppContext) -> DocumentId {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
        });
        let document = SubtitleDocument::new(load_ass(script.as_bytes()).document);
        workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx))
    }

    #[gpui::test]
    fn a_save_its_plugin_cannot_write_leaves_the_file_and_the_edits(cx: &mut TestAppContext) {
        let folder = env::temp_dir().join(format!("hikari-plugin-formats-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("show.stl");
        fs::write(&file, "as it was").unwrap();
        let line = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Text\n";
        let document = open(&format!("[Events]\n{line}"), cx);
        let installed = InstalledPlugin {
            enabled: true,
            ..InstalledPlugin::default()
        };
        let plugin = PluginRuntimeState::snapshot_from_installed(
            "org.example.stl",
            &installed,
            parse_manifest(MANIFEST, 1).unwrap(),
            folder.join("data"),
        );
        let runtime = PluginRuntimeGlobal::new(None);
        runtime.with_state_mut(|state, _| state.plugins.insert(plugin.id.clone(), plugin));

        let save = |path: &Path, cx: &mut TestAppContext| {
            let saved = Rc::new(RefCell::new(None));
            let answer = Rc::clone(&saved);
            let done = move |result: Result<Value, _>, _: &mut App| {
                *answer.borrow_mut() = Some(result.is_ok());
            };
            let path = Some(path.to_path_buf());
            cx.update(|cx| save_and_then(document, path, Box::new(done), cx));
            cx.run_until_parked();
            saved.take().expect("the save has ended")
        };
        let is_dirty = |cx: &App| {
            let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
            workspace.session(document, cx).unwrap().is_dirty()
        };
        cx.update(|cx| {
            cx.set_global(runtime);
            let project = folder.join("show.hss");
            assert_eq!(format_to_save(document, &project, true, cx), None);
            assert!(import_candidates(&project, cx).is_empty());
            let source = "HikariSub Source 1\n\n@k3m5x2qa 1 2\nstyle: Default\n> One\n";
            let native = SubtitleDocument::new(open_hss(source.as_bytes(), None).document);
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            let native = workspace.update(cx, |ws, cx| ws.create_unsaved(native, cx));
            assert_eq!(format_to_save(native, &file, true, cx), None);
            workspace.update(cx, |ws, cx| ws.close(native, cx));
            assert_eq!(
                format_to_save(document, &file, true, cx).as_deref(),
                Some(STL)
            );
        });
        assert!(!save(&file, cx));
        assert_eq!(fs::read(&file).unwrap(), b"as it was");
        assert!(cx.read(is_dirty));

        let script = folder.join("show.ass");
        assert!(save(&script, cx));
        assert!(fs::read_to_string(&script).unwrap().contains("[Events]"));
        assert!(!cx.read(is_dirty));
        fs::remove_dir_all(&folder).unwrap();
    }
}
