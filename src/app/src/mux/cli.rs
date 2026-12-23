use std::cell::Cell;
use std::collections::HashSet;
use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf, absolute};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use gpui::{App, AppContext as _};
use hikari_font_sys::LibassFontService;
use hikari_fonts::catalogs::default_lower;
use hikari_fonts::{FontAttachment, FontListPlatform, load_external_fonts};
use hikari_matroska::mux::cli::{MuxCli, MuxCliTask};
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::recipes::{build_mkvmerge_options, format_command_line};
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome};
use hikari_matroska::mux::{MkvToolNixTools, MuxError};
use hikari_panel_explorer::ProjectFileSearch;
use hikari_settings::{Defaults, FileStore, UserFolder, WindowId, ids};
use hikari_shell::{I18nEntity, I18nHandle, OpenProject, SettingsEntity, SettingsHandle};
use hikari_workspace::nearest_project_root;
use hikari_workspace::project_file::ProjectFile;

use super::batch::{Batch, Episodes, Looked, NotQueued, Ready, is_hss};
use super::fonts::FontTicks;
use super::presets::PresetList;
use super::{chosen_folder, find_tools, text};
use crate::lifecycle::dialog_window::{tr, tr_args};
use crate::projects;

const USAGE: &str = "\
hikarisub mux <file.hss|file.ass> [-o <out.mkv>] [--video <file>] [--preset <name>] [--force] [--dry-run] [--trust]
hikarisub mux --all [<folder>] [--preset <name>] [--jobs <1-4>] [--force] [--dry-run] [--trust]
hikarisub mux --changed [<folder>] [--preset <name>] [--jobs <1-4>] [--force] [--dry-run] [--trust]";

/// How a mux ended. The numbers are the exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Ended {
    Done = 0,
    WithWarnings = 1,
    Failed = 2,
}

/// Runs `hikarisub mux` without a window or a display.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let args = args.to_vec();
    let ended = Rc::new(Cell::new(Ended::Failed));
    let ending = Rc::clone(&ended);
    gpui_platform::headless().run(move |cx: &mut App| {
        install(cx);
        ending.set(match MuxCli::parse(&args) {
            Ok(cli) => run_task(cli, cx),
            Err(why) => {
                eprintln!("{}\n{USAGE}", text::error(&why, cx));
                Ended::Failed
            }
        });
        cx.quit();
    });
    ExitCode::from(ended.get() as u8)
}

fn install(cx: &mut App) {
    let defaults = Defaults::for_build(hikari_updates::is_prerelease_tag(&crate::app_version()));
    let store = FileStore::open(UserFolder::current().root(), defaults);
    let settings = cx.new(|_| SettingsEntity::from_file_store(store));
    cx.set_global(SettingsHandle(settings.clone()));
    let i18n = cx.new(|cx| {
        let mut texts = I18nEntity::bundled_from_env();
        texts.bind_settings(&settings, WindowId(0), cx);
        texts
    });
    cx.set_global(I18nHandle(i18n));
}

fn run_task(cli: MuxCli, cx: &App) -> Ended {
    match &cli.task {
        MuxCliTask::Help => {
            println!("{USAGE}");
            Ended::Done
        }
        MuxCliTask::File(file) => mux_file(&cli, file, cx),
        MuxCliTask::All(folder) => mux_folder(&cli, folder.as_deref(), Episodes::All, cx),
        MuxCliTask::Changed(folder) => mux_folder(&cli, folder.as_deref(), Episodes::Changed, cx),
    }
}

fn fail(file: &Path, why: impl std::fmt::Display) -> Ended {
    eprintln!("{}: {why}", file.display());
    Ended::Failed
}

fn full_path(path: &Path) -> PathBuf {
    absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// What every mux of this run shares, or how it failed.
fn batch_for(cli: &MuxCli, root: PathBuf, cx: &App) -> Result<Batch, Ended> {
    let project = OpenProject {
        name: String::new(),
        trusted: cli.trust || projects::trusted(&root, cx),
        root,
    };
    let personal = UserFolder::current().root().join("mux-presets");
    let presets = PresetList::of_project(project.clone(), Some(personal));
    let preset = match &cli.preset {
        None => presets.first(),
        Some(name) => Some(presets.named(name).ok_or_else(|| {
            let args = [("name", name.clone())];
            fail(
                &project.root,
                tr_args(cx, "matroska-mux-cli-no-preset", &args),
            )
        })?),
    };
    let preset = preset.and_then(|id| presets.allowed(&id));
    let tools = find_tools(chosen_folder(cx).as_deref());
    let tools = tools.map_err(|why| fail(&project.root, text::error(&why, cx)))?;
    let fonts = fonts_of(&project.root, cx);
    Ok(Batch {
        project,
        preset: preset.unwrap_or_default(),
        tools,
        fonts: Some((Arc::new(LibassFontService::new()), fonts)),
        force: cli.force,
    })
}

/// The fonts in the Project's folders and in the one that Settings names.
fn fonts_of(root: &Path, cx: &App) -> Vec<FontAttachment> {
    let mut folders = ProjectFile::open(root).font_folders();
    let settings = cx.global::<SettingsHandle>().0.read(cx);
    let own = settings.text(ids::FONTS_EXTERNAL_DIRECTORY, WindowId(0));
    folders.extend(
        Some(own.trim())
            .filter(|own| !own.is_empty())
            .map(PathBuf::from),
    );
    let lower = default_lower();
    let fonts = folders.iter().flat_map(|folder| {
        let all = folder.join("");
        load_external_fonts(
            &all.to_string_lossy(),
            lower.as_ref(),
            FontListPlatform::default(),
        )
        .fonts
    });
    fonts.collect()
}

fn mux_file(cli: &MuxCli, file: &Path, cx: &App) -> Ended {
    let path = full_path(file);
    let root = nearest_project_root(&path);
    let root = root.or_else(|| path.parent().map(Path::to_path_buf));
    let batch = match batch_for(cli, root.unwrap_or_default(), cx) {
        Ok(batch) => batch,
        Err(ended) => return ended,
    };
    let refused = |why: NotQueued| match why {
        NotQueued::NoVideo => fail(file, tr(cx, "matroska-mux-cli-no-video")),
        why => fail(file, text::not_queued(&why, &file.to_string_lossy(), cx)),
    };
    let video = cli.video.as_deref().map(full_path);
    let mut prepared = match batch.prepare(&path, video, false) {
        Ok(Some(prepared)) => prepared,
        Ok(None) => return fail(file, tr(cx, "matroska-mux-cli-no-lines")),
        Err(why) => return refused(why),
    };
    if let Some(output) = &cli.output {
        prepared.set_output(full_path(output));
    }
    let left_out = prepared.left_out(cx);
    for note in &left_out {
        eprintln!("{}: {note}", file.display());
    }
    let never = AtomicBool::new(false);
    let mut ready = match batch.with_fonts(prepared, &never) {
        Ok(ready) => ready,
        Err(why) => return refused(why),
    };
    ready.may_replace = cli.force;
    let ended = if cli.dry_run {
        show_plan(file, &ready, &batch.tools, cx)
    } else {
        let mut shown = None;
        let is_seen = std::io::stderr().is_terminal();
        let outcome = ready.run(&batch.tools, &never, |message| {
            if let GuiMessage::Progress(percent) = message
                && is_seen
                && shown.replace(*percent) != Some(*percent)
            {
                eprint!("\r{percent} %");
                let _ = std::io::stderr().flush();
            }
        });
        if shown.is_some() {
            eprintln!();
        }
        tell(file, &ready, outcome, cx)
    };
    match left_out.is_empty() {
        true => ended,
        false => ended.max(Ended::WithWarnings),
    }
}

/// Says how the mux of `file` ended.
fn tell(file: &Path, ready: &Ready, outcome: Result<MuxRunOutcome, MuxError>, cx: &App) -> Ended {
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(MuxError::OutputExists { file: output }) => {
            let args = [("file", output.display().to_string())];
            return fail(file, tr_args(cx, "matroska-mux-cli-exists", &args));
        }
        Err(why) => return fail(file, text::error(&why, cx)),
    };
    let fonts_differ = tell_fonts(file, ready, cx);
    for note in text::notes_of(&outcome, cx) {
        eprintln!("{}: {note}", file.display());
    }
    let output = outcome.final_output.display();
    let (ended, state) = match outcome.state() {
        MuxJobState::Failed => return fail(file, tr(cx, "matroska-mux-state-failed")),
        MuxJobState::Done if !fonts_differ => (Ended::Done, "matroska-mux-state-done"),
        _ => (Ended::WithWarnings, "matroska-mux-state-done-with-warnings"),
    };
    println!("{output}: {}", tr(cx, state));
    ended
}

/// Warns when the subtitles may look different. Answers whether it did.
fn tell_fonts(file: &Path, ready: &Ready, cx: &App) -> bool {
    let fonts = ready.fonts.as_ref();
    let summary = fonts.map(|fonts| text::fonts(fonts, &FontTicks::new(), cx));
    match summary {
        Some((warning, true)) => {
            eprintln!("{}: {warning}", file.display());
            true
        }
        _ => false,
    }
}

fn show_plan(file: &Path, ready: &Ready, tools: &MkvToolNixTools, cx: &App) -> Ended {
    let options = match build_mkvmerge_options(&ready.plan, tools.version) {
        Ok(options) => options,
        Err(why) => return fail(file, text::error(&why, cx)),
    };
    let fonts_differ = tell_fonts(file, ready, cx);
    let shown = file.display();
    println!("{shown}: {}", ready.plan.output_path.display());
    for track in ready.plan.tracks.iter().filter(|track| track.keep) {
        let kind = tr(cx, text::track_type(track.track_type));
        let parts = [
            Some(kind.as_ref()),
            Some(track.codec.as_str()),
            track.language.as_deref(),
            track.name.as_deref(),
        ];
        let parts: Vec<&str> = parts
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect();
        println!("{shown}: {}", parts.join(" · "));
    }
    println!(
        "{}",
        format_command_line(&tools.mkvmerge.to_string_lossy(), &options)
    );
    match fonts_differ {
        true => Ended::WithWarnings,
        false => Ended::Done,
    }
}

enum Episode {
    UpToDate,
    MadeTwice,
    NotQueued(NotQueued),
    Planned(Box<Ready>),
    Muxed(Box<Ready>, Result<MuxRunOutcome, MuxError>),
}

fn mux_folder(cli: &MuxCli, folder: Option<&Path>, episodes: Episodes, cx: &App) -> Ended {
    let folder = full_path(folder.unwrap_or(Path::new(".")));
    let root = nearest_project_root(&folder.join("episode")).unwrap_or_else(|| folder.clone());
    let batch = match batch_for(cli, root, cx) {
        Ok(batch) => batch,
        Err(ended) => return ended,
    };
    let search = ProjectFileSearch::in_folder(folder, WindowId(0), cx);
    let files = search.map(ProjectFileSearch::run).unwrap_or_default();
    let files = files.into_iter().map(|file| file.path);
    let files = Mutex::new(files.filter(|file| is_hss(file)));
    let outputs = Mutex::new(HashSet::new());
    let (sender, looked) = mpsc::channel();
    let work = |sender: mpsc::Sender<(PathBuf, Episode)>| {
        let never = AtomicBool::new(false);
        loop {
            let next = files.lock().unwrap_or_else(PoisonError::into_inner).next();
            let Some(file) = next else { return };
            let is_new = |output: &Path| {
                let mut outputs = outputs.lock().unwrap_or_else(PoisonError::into_inner);
                outputs.insert(output.to_path_buf())
            };
            let episode = match batch.look_at(&file, episodes, &never) {
                Err(why) => Episode::NotQueued(why),
                Ok(Looked::NoRecipe | Looked::NeverMade) => continue,
                Ok(Looked::UpToDate) => Episode::UpToDate,
                Ok(Looked::ToMux(ready)) if !is_new(&ready.plan.output_path) => Episode::MadeTwice,
                Ok(Looked::ToMux(ready)) if cli.dry_run => Episode::Planned(ready),
                Ok(Looked::ToMux(ready)) => {
                    let outcome = ready.run(&batch.tools, &never, |_| {});
                    Episode::Muxed(ready, outcome)
                }
            };
            let _ = sender.send((file, episode));
        }
    };
    std::thread::scope(|threads| {
        for _ in 0..cli.jobs {
            let sender = sender.clone();
            threads.spawn(|| work(sender));
        }
        drop(sender);
        let ends = looked.iter().map(|(file, episode)| match episode {
            Episode::UpToDate => {
                let up_to_date = tr(cx, "matroska-mux-cli-up-to-date");
                println!("{}: {up_to_date}", file.display());
                Ended::Done
            }
            Episode::MadeTwice => fail(&file, tr(cx, "matroska-mux-cli-twice")),
            Episode::NotQueued(why) => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                fail(&file, text::not_queued(&why, &name, cx))
            }
            Episode::Planned(ready) => show_plan(&file, &ready, &batch.tools, cx),
            Episode::Muxed(ready, outcome) => tell(&file, &ready, outcome, cx),
        });
        ends.max().unwrap_or(Ended::Done)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::TestAppContext;
    use hikari_matroska::mux::read_source;

    use super::*;

    #[gpui::test]
    fn an_episode_is_muxed_once_until_it_changes_and_no_other_file_is_replaced(
        cx: &mut TestAppContext,
    ) {
        let Some(tools) = find_tools(None)
            .ok()
            .filter(|_| hikari_font_sys::is_vcpkg_enabled())
        else {
            return;
        };
        let folder = std::env::temp_dir().join(format!("hikari-mux-cli-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for inner in [".hikari", "fonts"] {
            fs::create_dir_all(folder.join(inner)).unwrap();
        }
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let copies = [
            ("playback/h264-open-gop.mkv", "raw.mkv"),
            ("attachments/HikariAttachedTest.ttf", "fonts/Test.ttf"),
        ];
        for (fixture, name) in copies {
            fs::copy(fixtures.join(fixture), folder.join(name)).unwrap();
        }
        let project = "version = 1\nfonts = [\"fonts\"]\n\n[mux]\noutput = \"mux/{hss}.mkv\"\n";
        fs::write(folder.join(".hikari/project.toml"), project).unwrap();
        let write = |name: &str, line: &str| {
            let source = format!(
                "HikariSub Source 1\n\n[style Default]\nfont: 72 HikariAttachedTest\n\n\
                 @aaaaaaaa 0 1\nstyle: Default\n> {line}\n\n[mux]\nsource: raw.mkv\n"
            );
            fs::write(folder.join(name), source).unwrap();
        };
        write("ep01.hss", "Abc");
        write("ep02.hss", "Abc");
        fs::create_dir_all(folder.join("mux")).unwrap();
        fs::write(folder.join("mux/ep02.mkv"), "not ours").unwrap();

        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.update(|cx| cx.set_global(SettingsHandle(settings)));
        let run = |args: &str| {
            let args = format!("{args} {}", folder.display());
            let args: Vec<String> = args.split(' ').map(str::to_owned).collect();
            cx.update(|cx| run_task(MuxCli::parse(&args).unwrap(), cx))
        };
        let output = folder.join("mux/ep01.mkv");
        assert_eq!(run("--all --dry-run --jobs 2"), Ended::Failed);
        assert!(!output.exists());
        assert_eq!(run("--all --jobs 2"), Ended::Failed);
        let muxed = read_source(&tools, &output, None).unwrap();
        assert_eq!((muxed.tracks.len(), muxed.attachments.len()), (2, 1));
        let ep02 = folder.join("mux/ep02.mkv");
        assert_eq!(fs::read(&ep02).unwrap(), b"not ours");

        fs::remove_file(folder.join("ep02.hss")).unwrap();
        let first = fs::read(&output).unwrap();
        let time = fs::metadata(&output).unwrap().modified().unwrap();
        assert_eq!(run("--all"), Ended::Done);
        assert_eq!(fs::metadata(&output).unwrap().modified().unwrap(), time);
        write("ep01.hss", "Cba");
        assert_eq!(run("--changed"), Ended::Done);
        assert_ne!(fs::read(&output).unwrap(), first);
        fs::remove_dir_all(&folder).unwrap();
    }
}
