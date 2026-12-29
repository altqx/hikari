use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;
use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf, absolute};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, mpsc};

use async_signal::{Signal, Signals};
use futures::StreamExt as _;
use futures::executor::block_on;
use gpui::{App, AppContext as _};
use hikari_api::media_mux_ops::format_font_diff_details;
use hikari_font_sys::LibassFontService;
use hikari_fonts::catalogs::default_lower;
use hikari_fonts::{FontAttachment, FontListPlatform, load_external_fonts};
use hikari_matroska::mux::cli::{MuxCli, MuxCliTask};
use hikari_matroska::mux::presets::stays_inside;
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::recipes::{build_mkvmerge_options, format_command_line};
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome};
use hikari_matroska::mux::split::{FlacSplitMode, plan_flac_split_mode};
use hikari_matroska::mux::{MayReplace, MkvToolNixTools, MuxError};
use hikari_panel_explorer::ProjectFileSearch;
use hikari_settings::{Defaults, FileProblem, FileStore, UserFolder, WindowId, ids};
use hikari_shell::{I18nEntity, I18nHandle, OpenProject, SettingsEntity, SettingsHandle};
use hikari_workspace::nearest_project_root;
use hikari_workspace::project_file::ProjectFile;

use super::batch::{Batch, Episodes, Looked, NotQueued, Ready, is_cancelled, is_hss};
use super::fonts::is_ticked;
use super::presets::PresetList;
use super::recipe::{Chosen, Export, Part, import_as_recipe};
use super::{chosen_folder, find_tools, text};
use crate::lifecycle::dialog_window::{tr, tr_args, tr_count};
use crate::line_generators::{SavedFileGenerators, install_for_command};
use crate::projects;

const USAGE: &str = "\
hikarisub mux <file.hss|file.ass> [-o <out.mkv>] [--video <file>] [--preset <name>] [--force] [--dry-run] [--trust]
hikarisub mux --all [<folder>] [--preset <name>] [--jobs <1-4>] [--force] [--dry-run] [--trust]
hikarisub mux --changed [<folder>] [--preset <name>] [--jobs <1-4>] [--force] [--dry-run] [--trust]
hikarisub mux --export-recipe <file.hss|file.ass> [-o <name>] [--video <file>] [--preset <name>] [--force] [--trust]
hikarisub mux --import-mtxcfg <file.mtxcfg> -o <recipe.mux.hss> [--force]";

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
    stop_on_signals();
    let ended = Rc::new(Cell::new(Ended::Failed));
    let ending = Rc::clone(&ended);
    gpui_platform::headless().run(move |cx: &mut App| {
        let unread = install(cx);
        install_for_command(UserFolder::current().cache(), cx);
        ending.set(match (MuxCli::parse(&args), unread) {
            (Err(why), _) => {
                eprintln!("{}\n{USAGE}", text::error(&why, cx));
                Ended::Failed
            }
            (Ok(cli), Some(problem)) if !matches!(cli.task, MuxCliTask::Help) => {
                fail(&problem.file, problem.failure.message)
            }
            (Ok(cli), _) => run_task(cli, cx),
        });
        // The event loop on Linux forgets a quit from before it runs.
        cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
    });
    ExitCode::from(ended.get() as u8)
}

/// Set when the user or the system ends the command. A mux then removes its unfinished file.
static STOPPED: LazyLock<Arc<AtomicBool>> = LazyLock::new(Arc::default);

/// The first signal stops the muxes, the second one ends the process at once. A terminal that
/// closes can send its hang-up twice.
fn stop_on_signals() {
    const ENDED_BY_USER: i32 = 130;
    let ends: &[Signal] = if cfg!(windows) {
        &[Signal::Int]
    } else {
        &[Signal::Int, Signal::Term, Signal::Hup]
    };
    let ends = ends.iter().filter(|signal| !is_ignored(**signal));
    let Ok(mut signals) = Signals::new(ends) else {
        return;
    };
    std::thread::spawn(move || {
        while let Some(signal) = block_on(signals.next()) {
            let is_hang_up = matches!(signal, Ok(Signal::Hup));
            if STOPPED.swap(true, Ordering::SeqCst) && !is_hang_up {
                std::process::exit(ENDED_BY_USER);
            }
        }
    });
}

/// `nohup`, and a shell that starts a command in the background, let it ignore signals. Listening
/// to one would end that.
fn is_ignored(signal: Signal) -> bool {
    match fs::read_to_string("/proc/self/status") {
        Ok(status) => ignored_signals(&status) & (1 << (signal as u32 - 1)) != 0,
        Err(_) => cfg!(unix) && signal == Signal::Hup,
    }
}

fn ignored_signals(status: &str) -> u64 {
    let mut lines = status.lines();
    let mask = lines.find_map(|line| line.strip_prefix("SigIgn:"));
    mask.and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .unwrap_or_default()
}

/// Answers a settings file that couldn't be read. It stays as it is.
pub(crate) fn install(cx: &mut App) -> Option<FileProblem> {
    let defaults = Defaults::for_build(hikari_updates::is_prerelease_tag(&crate::app_version()));
    let store = FileStore::read_only(UserFolder::current().root(), defaults);
    let unread = store.files().problems().first().cloned();
    let settings = cx.new(|_| SettingsEntity::from_file_store(store));
    cx.set_global(SettingsHandle(settings.clone()));
    let i18n = cx.new(|cx| {
        let mut texts = I18nEntity::bundled_from_env();
        texts.bind_settings(&settings, WindowId(0), cx);
        texts
    });
    cx.set_global(I18nHandle(i18n));
    unread
}

fn run_task(cli: MuxCli, cx: &App) -> Ended {
    match &cli.task {
        MuxCliTask::Help => {
            println!("{USAGE}");
            Ended::Done
        }
        MuxCliTask::File(file) | MuxCliTask::ExportRecipe(file) => mux_file(&cli, file, cx),
        MuxCliTask::ImportMtxcfg(file) => import_settings(&cli, file, cx),
        MuxCliTask::All(folder) => mux_folder(&cli, folder.as_deref(), Episodes::All, cx),
        MuxCliTask::Changed(folder) => mux_folder(&cli, folder.as_deref(), Episodes::Changed, cx),
    }
}

fn fail(file: &Path, why: impl std::fmt::Display) -> Ended {
    eprintln!("{}: {why}", file.display());
    Ended::Failed
}

/// The path as the app would open it: its folder without links and `..`, which could hide that it
/// isn't in a trusted folder.
fn full_path(file: &Path) -> PathBuf {
    let file = &absolute(file).unwrap_or_else(|_| file.to_path_buf());
    match (file.parent(), file.file_name()) {
        (Some(folder), Some(name)) => projects::real_folder(folder).join(name),
        _ => projects::real_folder(file),
    }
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
    let unread = |why| fail(&project.root, text::preset_unread(&why, cx));
    presets.refuse_unread_project().map_err(unread)?;
    let preset = match &cli.preset {
        None => presets.for_batch().map_err(unread)?,
        Some(name) => {
            let named = presets.named(name).and_then(|id| presets.allowed(&id));
            named.ok_or_else(|| {
                let args = [("name", name.clone())];
                let why = tr_args(cx, "matroska-mux-cli-no-preset", &args);
                fail(&project.root, why)
            })?
        }
    };
    let tools = find_tools(chosen_folder(cx).as_deref());
    let tools = tools.map_err(|why| fail(&project.root, text::error(&why, cx)))?;
    let fonts = fonts_of(Some(&project.root), project.trusted, cx);
    let lines = SavedFileGenerators::for_command(cli.trust, Arc::clone(&STOPPED).into(), cx);
    let lines = lines.with_fonts(fonts.clone());
    Ok(Batch {
        project,
        preset,
        tools,
        fonts: Some((Arc::new(LibassFontService::new()), fonts)),
        lines,
        force: cli.force,
        made_twice: Vec::new(),
    })
}

/// The fonts in the Project's folders and in the one that Settings names.
pub(crate) fn fonts_of(project: Option<&Path>, trusted: bool, cx: &App) -> Vec<FontAttachment> {
    let mut folders = Vec::new();
    if let Some(root) = project {
        folders = ProjectFile::open(root).font_folders();
        folders.retain(|folder| trusted || stays_inside(folder, root));
    }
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
    let exports = matches!(cli.task, MuxCliTask::ExportRecipe(_));
    if let Some(output) = cli.output.as_ref().filter(|_| !exports) {
        prepared.set_output(full_path(output));
    }
    let left_out = prepared.left_out(cx);
    for note in &left_out {
        eprintln!("{}: {note}", file.display());
    }
    let mut ready = match batch.with_fonts(prepared, &STOPPED) {
        Ok(ready) => ready,
        Err(why) => return refused(why),
    };
    if cli.force {
        ready.replaces = MayReplace::anything();
    }
    let ended = if exports {
        export_recipe(cli, file, &ready, &batch.tools, cx)
    } else if cli.dry_run {
        show_plan(file, &ready, &batch.tools, cx)
    } else {
        let mut shown = None;
        let is_seen = std::io::stderr().is_terminal();
        let outcome = ready.run(&batch.tools, &STOPPED, |message| {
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

fn export_recipe(
    cli: &MuxCli,
    file: &Path,
    ready: &Ready,
    tools: &MkvToolNixTools,
    cx: &App,
) -> Ended {
    let chosen = Chosen {
        plan: &ready.plan,
        video: &ready.video,
        script: &ready.script,
        names: &ready.names,
        fonts: &ready.chosen_fonts,
    };
    let beside = || file.with_extension("");
    let name = full_path(&cli.output.clone().unwrap_or_else(beside));
    let exported = Export::new(&name, Part::ALL.to_vec(), chosen, &ready.script, tools)
        .map(|export| export.replacing(cli.force).proven_by(ready.proof.clone()))
        .and_then(|export| export.write(&STOPPED));
    let exported = match exported {
        Ok(exported) => exported,
        Err(why) => return not_written(file, &why, cx),
    };
    for written in &exported.files {
        println!("{}", written.display());
    }
    if let Some(note) = text::whole_fonts(&exported.whole_fonts, cx) {
        eprintln!("{}: {note}", file.display());
    }
    match tell_fonts(file, ready, cx) {
        true => Ended::WithWarnings,
        false => Ended::Done,
    }
}

fn import_settings(cli: &MuxCli, settings: &Path, cx: &App) -> Ended {
    let recipe = full_path(cli.output.as_deref().unwrap_or(settings));
    let imported = match import_as_recipe(&full_path(settings), &recipe, cli.force, &STOPPED) {
        Ok(imported) => imported,
        Err(why) => return not_written(settings, &why, cx),
    };
    for what in &imported.not_imported {
        eprintln!("{}: {}", settings.display(), text::not_imported(what, cx));
    }
    println!("{}", recipe.display());
    match imported.not_imported.is_empty() {
        true => Ended::Done,
        false => Ended::WithWarnings,
    }
}

fn not_written(file: &Path, why: &MuxError, cx: &App) -> Ended {
    let MuxError::OutputExists { files: taken } = why else {
        return fail(file, text::error(why, cx));
    };
    let taken: Vec<String> = taken
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    let (count, args) = (taken.len() as i64, [("file", taken.join(", "))]);
    fail(file, tr_count(cx, "matroska-mux-cli-exists", count, &args))
}

/// Says how the mux of `file` ended.
fn tell(file: &Path, ready: &Ready, outcome: Result<MuxRunOutcome, MuxError>, cx: &App) -> Ended {
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(why) => return not_written(file, &why, cx),
    };
    let fonts_differ = tell_fonts(file, ready, cx);
    for note in text::notes_of(&outcome, cx) {
        eprintln!("{}: {note}", file.display());
    }
    let (ended, state) = match outcome.state() {
        MuxJobState::Failed => return fail(file, tr(cx, "matroska-mux-state-failed")),
        MuxJobState::Done if !fonts_differ => (Ended::Done, "matroska-mux-state-done"),
        _ => (Ended::WithWarnings, "matroska-mux-state-done-with-warnings"),
    };
    for output in &outcome.outputs {
        println!("{}: {}", output.display(), tr(cx, state));
    }
    ended
}

fn tell_left_out(file: &Path, ready: &Ready, cx: &App) -> Ended {
    let notes = text::hss_left_out(ready.script.hss.as_ref(), cx);
    for note in &notes {
        eprintln!("{}: {note}", file.display());
    }
    match notes.is_empty() {
        true => Ended::Done,
        false => Ended::WithWarnings,
    }
}

/// Warns when the subtitles may look different. Answers whether it did.
fn tell_fonts(file: &Path, ready: &Ready, cx: &App) -> bool {
    let Some(fonts) = ready.fonts.as_ref() else {
        return false;
    };
    let ticks = fonts.ticks_in(&ready.plan);
    let restricted: Vec<&str> = fonts
        .fonts
        .iter()
        .filter(|font| font.used && font.restricted && !is_ticked(font, &ticks))
        .map(|font| font.name.as_str())
        .collect();
    for name in &restricted {
        let note = tr_args(
            cx,
            "matroska-mux-cli-font-restricted",
            &[("font", (*name).to_owned())],
        );
        eprintln!("{}: {note}", file.display());
    }
    let other_left_out = fonts
        .fonts
        .iter()
        .any(|font| font.used && !font.restricted && !is_ticked(font, &ticks));
    let (warning, is_warning) = text::fonts(fonts, &ticks, cx);
    let details = format_font_diff_details(&fonts.diff_items);
    let has_other_warning = restricted.is_empty()
        || other_left_out
        || !fonts.missing.is_empty()
        || !fonts.substituted.is_empty()
        || !fonts.without_characters.is_empty()
        || !fonts.looks_the_same
        || !details.is_empty();
    if (is_warning || !details.is_empty()) && has_other_warning {
        if details.is_empty() {
            eprintln!("{}: {warning}", file.display());
        } else if is_warning {
            eprintln!("{}: {warning}: {}", file.display(), details.join("; "));
        } else {
            eprintln!("{}: {}", file.display(), details.join("; "));
        }
    }
    is_warning || !restricted.is_empty() || !details.is_empty()
}

fn show_plan(file: &Path, ready: &Ready, tools: &MkvToolNixTools, cx: &App) -> Ended {
    let options = match build_mkvmerge_options(&ready.plan, tools.version) {
        Ok(options) => options,
        Err(why) => return fail(file, text::error(&why, cx)),
    };
    let fonts_differ = tell_fonts(file, ready, cx);
    let flac_mode = plan_flac_split_mode(&ready.plan);
    match &flac_mode {
        Some(FlacSplitMode::FfmpegSinglePart { .. }) => {
            eprintln!(
                "{}: FLAC audio track detected: mkvmerge --split does not support FLAC; execution will cut with ffmpeg stream copy (snapping to the preceding IDR keyframe) before muxing subtitles, fonts, and chapters with mkvmerge.",
                file.display()
            );
        }
        Some(FlacSplitMode::Unsupported { split }) => {
            return fail(
                file,
                format!(
                    "FLAC audio track detected: mkvmerge --split \"{split}\" does not support FLAC; use a single-part \"parts:<start>-<end>\" split to cut via ffmpeg stream copy."
                ),
            );
        }
        None => {}
    }
    let shown = file.display();
    println!("{shown}: {}", ready.plan.first_output().display());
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
    let there = ready.plan.existing_outputs();
    if let Err(why) = ready.replaces.refuse_others(tools, there, Some(&STOPPED)) {
        return not_written(file, &why, cx);
    }
    match fonts_differ || flac_mode.is_some() {
        true => Ended::WithWarnings,
        false => Ended::Done,
    }
}

enum Episode {
    UpToDate,
    NotQueued(NotQueued),
    Planned(Box<Ready>),
    Muxed(Box<Ready>, Result<MuxRunOutcome, MuxError>),
}

fn hss_files(folder: &Path, cx: &App) -> Vec<PathBuf> {
    let search = ProjectFileSearch::in_folder(folder.to_path_buf(), WindowId(0), cx);
    let files = search.map(ProjectFileSearch::run).unwrap_or_default();
    let files = files.into_iter().map(|file| file.path);
    files.filter(|file| is_hss(file)).collect()
}

fn mux_folder(cli: &MuxCli, folder: Option<&Path>, episodes: Episodes, cx: &App) -> Ended {
    let folder = projects::real_folder(folder.unwrap_or(Path::new(".")));
    if !folder.is_dir() {
        return fail(&folder, tr(cx, "matroska-mux-cli-no-folder"));
    }
    let root = nearest_project_root(&folder.join("episode")).unwrap_or_else(|| folder.clone());
    let mut batch = match batch_for(cli, root.clone(), cx) {
        Ok(batch) => batch,
        Err(ended) => return ended,
    };
    let files = hss_files(&folder, cx);
    let everywhere: BTreeSet<PathBuf> = match root == folder {
        true => files.iter().cloned().collect(),
        false => files.iter().cloned().chain(hss_files(&root, cx)).collect(),
    };
    batch.compare_outputs(everywhere, &STOPPED);
    let batch = batch;
    let files = Mutex::new(files.into_iter());
    let (sender, looked) = mpsc::channel();
    let work = |sender: mpsc::Sender<(PathBuf, Episode)>| {
        while !is_cancelled(&STOPPED) {
            let next = files.lock().unwrap_or_else(PoisonError::into_inner).next();
            let Some(file) = next else { return };
            let episode = match batch.look_at(&file, episodes, &STOPPED) {
                Err(why) => Episode::NotQueued(why),
                Ok(Looked::NoRecipe | Looked::NeverMade) => continue,
                Ok(Looked::UpToDate) => Episode::UpToDate,
                Ok(Looked::ToMux(ready)) if cli.dry_run => Episode::Planned(ready),
                Ok(Looked::ToMux(ready)) => {
                    let outcome = ready.run(&batch.tools, &STOPPED, |_| {});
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
            Episode::NotQueued(why) => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                fail(&file, text::not_queued(&why, &name, cx))
            }
            Episode::Planned(ready) => {
                let ended = show_plan(&file, &ready, &batch.tools, cx);
                ended.max(tell_left_out(&file, &ready, cx))
            }
            Episode::Muxed(ready, outcome) => {
                let ended = tell(&file, &ready, outcome, cx);
                ended.max(tell_left_out(&file, &ready, cx))
            }
        });
        let ended = ends.max();
        if is_cancelled(&STOPPED) {
            return fail(&folder, text::error(&MuxError::Cancelled, cx));
        }
        ended.unwrap_or_else(|| {
            let none = match episodes {
                Episodes::All => "matroska-mux-cli-no-recipes",
                Episodes::Changed => "matroska-mux-cli-none-muxed-before",
            };
            eprintln!("{}: {}", folder.display(), tr(cx, none));
            Ended::Done
        })
    })
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use gpui::TestAppContext;
    use hikari_matroska::mux::read_source;
    use hikari_settings::SettingValue;

    use super::*;

    fn required<T>(found: Option<T>, what: &str) -> Option<T> {
        let is_required = std::env::var_os("HIKARI_REQUIRE_MKVTOOLNIX").is_some();
        assert!(
            found.is_some() || !is_required,
            "HIKARI_REQUIRE_MKVTOOLNIX is set but {what} was not found"
        );
        if found.is_none() {
            eprintln!("mux test skipped: {what} was not found");
        }
        found
    }

    fn mkvtoolnix() -> Option<MkvToolNixTools> {
        let tools = find_tools(None).ok();
        let tools = tools.filter(|_| hikari_font_sys::is_vcpkg_enabled());
        required(tools, "MKVToolNix or the vcpkg font stack")
    }

    #[gpui::test]
    fn an_episode_is_muxed_once_until_it_changes_and_no_other_file_is_replaced(
        cx: &mut TestAppContext,
    ) {
        let Some(tools) = mkvtoolnix() else {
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
        let muxed = fs::read(&output).unwrap();
        assert_ne!(muxed, first);

        let export = [
            "--export-recipe".to_owned(),
            folder.join("ep01.hss").display().to_string(),
        ];
        let export = || cx.update(|cx| run_task(MuxCli::parse(&export).unwrap(), cx));
        assert_eq!(export(), Ended::Done);
        assert_eq!(export(), Ended::Failed);
        let recipe = fs::read_to_string(folder.join("ep01.mux.hss")).unwrap();
        assert!(!recipe.contains("source: "), "{recipe}");
        assert!(recipe.contains("[mux]"), "{recipe}");
        assert!(recipe.contains("[mux-track source video]"), "{recipe}");
        assert!(recipe.contains("[mux-track this]"), "{recipe}");
        let parsed = hikari_hss::parse_hss(recipe.as_bytes());
        assert!(
            parsed
                .diagnostics
                .iter()
                .all(|d| d.severity != hikari_hss::HssSeverity::Error),
            "{:?}\n{recipe}",
            parsed.diagnostics
        );
        fs::remove_file(&output).unwrap();
        let options = format!("@{}", folder.join("ep01.options.json").display());
        let ran = Command::new(&tools.mkvmerge).arg(options).output().unwrap();
        assert!(ran.status.success(), "{ran:?}");
        assert!(fs::read(&output).unwrap() == muxed);

        let script = |name: &str, more: &str| {
            let source = format!(
                "HikariSub Source 1\n\n[style Default]\nfont: 72 HikariAttachedTest\n\n\
                 @aaaaaaaa 0 1\nstyle: Default\n> Abc\n\n{more}"
            );
            fs::write(folder.join(name), source).unwrap();
        };
        fs::remove_file(folder.join("ep01.hss")).unwrap();
        fs::create_dir_all(folder.join("en")).unwrap();
        let to = "[mux]\nsource: ../raw.mkv\noutput: ../mux/new/../twice.mkv\n";
        script("en/ep03.hss", to);
        script(
            "ep03.hss",
            "[mux]\nsource: raw.mkv\noutput: mux/twice.mkv\n",
        );
        for _ in 0..2 {
            assert_eq!(run("--all --jobs 2"), Ended::Failed);
            assert!(!folder.join("mux/twice.mkv").exists());
        }
        let args = ["--all".to_owned(), folder.join("en").display().to_string()];
        let only_one = MuxCli::parse(&args).unwrap();
        assert_eq!(cx.update(|cx| run_task(only_one, cx)), Ended::Failed);
        assert!(!folder.join("mux/twice.mkv").exists());
        fs::remove_dir_all(folder.join("en")).unwrap();
        assert_eq!(run("--all"), Ended::Done);

        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn signals_that_were_ignored_at_the_start_stay_ignored() {
        let nohup =
            "SigBlk:\t0000000000000000\nSigIgn:\t0000000000001001\nSigCgt:\t0000000000000002\n";
        assert_eq!(ignored_signals(nohup) & 1, 1);
        assert_eq!(ignored_signals(nohup) & 2, 0);
        assert_eq!(ignored_signals("Name:\thikarisub\n"), 0);
    }

    #[gpui::test]
    fn an_unreadable_project_stops_the_run_and_a_path_cannot_hide_where_it_leads(
        cx: &mut TestAppContext,
    ) {
        let folder = std::env::temp_dir().join(format!("hikari-mux-root-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for inner in ["shows/.hikari", "away/x", "broken/.hikari"] {
            fs::create_dir_all(folder.join(inner)).unwrap();
        }
        let folder = projects::real_folder(&folder);
        let shows = folder.join("shows");
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings.update(cx, |settings, cx| {
            let trusted = SettingValue::List(vec![shows.display().to_string()]);
            settings.set(ids::TRUST_FOLDERS, trusted, cx).unwrap();
        });
        cx.update(|cx| cx.set_global(SettingsHandle(settings)));
        let file = full_path(&shows.join("../away/x/ep04.hss"));
        assert_eq!(file, folder.join("away/x/ep04.hss"));
        assert_eq!(nearest_project_root(&file), None);
        cx.update(|cx| {
            assert!(!projects::trusted(file.parent().unwrap(), cx));
            assert!(projects::trusted(&shows, cx));
        });

        let project_file = folder.join("broken/.hikari/project.toml");
        for text in [
            "version = 1\n[mux\n",
            "version = 1\n[mux]\nchapters = \"all\"\n",
        ] {
            fs::write(&project_file, text).unwrap();
            let args = ["--all", "--dry-run"].map(str::to_owned);
            let path = folder.join("broken").display().to_string();
            let cli = MuxCli::parse(&[&args[..], &[path]].concat()).unwrap();
            assert_eq!(cx.update(|cx| run_task(cli, cx)), Ended::Failed);
            assert_eq!(fs::read_to_string(&project_file).unwrap(), text);
        }
        let missing = [
            "--all".to_owned(),
            folder.join("shwos").display().to_string(),
        ];
        let missing = MuxCli::parse(&missing).unwrap();
        assert_eq!(cx.update(|cx| run_task(missing, cx)), Ended::Failed);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[gpui::test]
    fn cli_mux_preserves_track_order_exports_recipe_and_cuts_flac_via_ffmpeg(
        cx: &mut TestAppContext,
    ) {
        let Some(tools) = mkvtoolnix() else {
            return;
        };
        let ffmpeg = hikari_matroska::ffmpeg::find_ffmpeg(None, None).ok();
        let Some(ff) = required(ffmpeg, "ffmpeg") else {
            return;
        };
        let folder =
            std::env::temp_dir().join(format!("hikari-mux-flac-cli-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for inner in [".hikari", "fonts"] {
            fs::create_dir_all(folder.join(inner)).unwrap();
        }
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        fs::copy(
            fixtures.join("attachments/HikariAttachedTest.ttf"),
            folder.join("fonts/Test.ttf"),
        )
        .unwrap();
        fs::write(
            folder.join(".hikari/project.toml"),
            "version = 1\nfonts = [\"fonts\"]\n",
        )
        .unwrap();

        let flac_mkv = folder.join("clip_flac.mkv");
        let generated = Command::new(&ff.ffmpeg)
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=4:size=320x180:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=4:sample_rate=48000",
                "-c:v",
                "libx264",
                "-g",
                "24",
                "-keyint_min",
                "24",
                "-sc_threshold",
                "0",
                "-c:a",
                "flac",
                flac_mkv.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(generated.success());

        let write_hss = |name: &str, split_line: &str| {
            let source = format!(
                "HikariSub Source 1\n\n[style Default]\nfont: 40 HikariAttachedTest\n\n\
                 @aaaaaaaa 0:00:01.00 0:00:02.00\nstyle: Default\n> Abc\n\n\
                 [mux]\nsource: clip_flac.mkv\n{split_line}\n\
                 [mux-track this]\nname: Thai\nlanguage: th\ndefault: yes\n"
            );
            let path = folder.join(name);
            fs::write(&path, source).unwrap();
            path
        };

        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.update(|cx| cx.set_global(SettingsHandle(settings)));

        let plain_hss = write_hss("ed.hss", "");
        let recipe_out = folder.join("ed_recipe.hss");
        let export_args = [
            "--export-recipe".to_owned(),
            plain_hss.display().to_string(),
            "-o".to_owned(),
            recipe_out.display().to_string(),
        ];
        assert_eq!(
            cx.update(|cx| run_task(MuxCli::parse(&export_args).unwrap(), cx)),
            Ended::Done
        );
        let recipe_text = fs::read_to_string(folder.join("ed_recipe.mux.hss")).unwrap();
        assert!(!recipe_text.contains("source: "), "{recipe_text}");
        assert!(recipe_text.contains("[mux]"), "{recipe_text}");
        assert!(
            recipe_text.contains("[mux-track source video]"),
            "{recipe_text}"
        );
        assert!(
            recipe_text.contains("[mux-track source audio]"),
            "{recipe_text}"
        );
        assert!(recipe_text.contains("[mux-track this]"), "{recipe_text}");
        assert!(recipe_text.contains("name: Thai"), "{recipe_text}");
        assert!(recipe_text.contains("language: th"), "{recipe_text}");
        let parsed = hikari_hss::parse_hss(recipe_text.as_bytes());
        assert!(
            parsed
                .diagnostics
                .iter()
                .all(|d| d.severity != hikari_hss::HssSeverity::Error),
            "{:?}\n{recipe_text}",
            parsed.diagnostics
        );
        let options_json = fs::read_to_string(folder.join("ed_recipe.options.json")).unwrap();
        let options: Vec<String> = serde_json::from_str(&options_json).unwrap();
        let has_pair =
            |flag: &str, value: &str| options.windows(2).any(|pair| pair == [flag, value]);
        assert!(has_pair("--track-order", "0:0,0:1,1:0"), "{options:?}");
        assert!(!has_pair("--default-track", "0:0"), "{options:?}");
        assert!(!has_pair("--default-track", "1:0"), "{options:?}");

        let bad_split_hss = write_hss("bad_split.hss", "split: size:1G\n");
        let bad_dry = [bad_split_hss.display().to_string(), "--dry-run".to_owned()];
        assert_eq!(
            cx.update(|cx| run_task(MuxCli::parse(&bad_dry).unwrap(), cx)),
            Ended::Failed
        );

        let cut_hss = write_hss("cut.hss", "split: parts:00:00:01.000-00:00:03.000\n");
        let cut_out = folder.join("cut_out.mkv");
        let dry_args = [
            cut_hss.display().to_string(),
            "-o".to_owned(),
            cut_out.display().to_string(),
            "--dry-run".to_owned(),
        ];
        assert_eq!(
            cx.update(|cx| run_task(MuxCli::parse(&dry_args).unwrap(), cx)),
            Ended::WithWarnings
        );
        assert!(!cut_out.exists());

        let run_args = [
            cut_hss.display().to_string(),
            "-o".to_owned(),
            cut_out.display().to_string(),
        ];
        assert_eq!(
            cx.update(|cx| run_task(MuxCli::parse(&run_args).unwrap(), cx)),
            Ended::WithWarnings
        );
        let muxed = read_source(&tools, &cut_out, None).unwrap();
        let types: Vec<_> = muxed.tracks.iter().map(|t| t.track_type).collect();
        assert_eq!(
            types,
            [
                hikari_matroska::mux::TrackType::Video,
                hikari_matroska::mux::TrackType::Audio,
                hikari_matroska::mux::TrackType::Subtitles,
            ]
        );
        assert_eq!(muxed.tracks[1].codec, "FLAC");
        assert_eq!(muxed.tracks[2].name.as_deref(), Some("Thai"));
        assert_eq!(muxed.tracks[2].effective_language(), "th");
        assert_eq!(muxed.tracks[2].flags.default, Some(true));

        fs::write(
            folder.join("long.srt"),
            "1\n00:00:01,500 --> 00:00:02,000\nkept\n\n\
             2\n00:00:03,500 --> 00:00:30,000\nleft out\n",
        )
        .unwrap();
        for name in ["long.flac", "long.m4a"] {
            let generated = Command::new(&ff.ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=30"])
                .arg(folder.join(name))
                .status()
                .unwrap();
            assert!(generated.success());
        }
        let added_hss = write_hss(
            "added.hss",
            "split: parts:00:00:01.000-00:00:03.000\n\n\
             [mux-track long.srt#1]\n\n[mux-track long.flac#1]\n\n[mux-track long.m4a#1]\n",
        );
        let added_out = folder.join("added_out.mkv");
        let added_args = [
            added_hss.display().to_string(),
            "-o".to_owned(),
            added_out.display().to_string(),
        ];
        assert_eq!(
            cx.update(|cx| run_task(MuxCli::parse(&added_args).unwrap(), cx)),
            Ended::WithWarnings
        );
        let added = read_source(&tools, &added_out, None).unwrap();
        assert_eq!(added.tracks.len(), 6);
        let duration = added.duration_ns.unwrap();
        assert!(duration < 2_500_000_000, "{duration}");

        let dual_flac_mkv = folder.join("dual_flac.mkv");
        let dual_gen = Command::new(&ff.ffmpeg)
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=4:size=320x180:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=4:sample_rate=48000",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=880:duration=4:sample_rate=44100",
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-map",
                "2:a:0",
                "-c:v",
                "libx264",
                "-g",
                "24",
                "-keyint_min",
                "24",
                "-sc_threshold",
                "0",
                "-c:a",
                "flac",
                dual_flac_mkv.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(dual_gen.success());

        let reordered_hss = folder.join("reordered_dual_flac.hss");
        fs::write(
            &reordered_hss,
            "HikariSub Source 1\n\n[style Default]\nfont: 40 HikariAttachedTest\n\n\
             @aaaaaaaa 0:00:03.50 0:00:04.00\nstyle: Default\n> ShiftedIn\n\n\
             [mux]\nsource: dual_flac.mkv\nsplit: parts:00:00:01.000-00:00:03.000\n\n\
             [mux-track source video]\n\n\
             [mux-track source audio 2]\nname: Commentary\nlanguage: en\n\n\
             [mux-track source audio 1]\nname: Japanese\nlanguage: ja\n\n\
             [mux-track this]\nname: Thai\nlanguage: th\ndefault: yes\ndelay: -0:00:02.000\n",
        )
        .unwrap();

        let self_overwrite = [
            reordered_hss.display().to_string(),
            "-o".to_owned(),
            dual_flac_mkv.display().to_string(),
            "--force".to_owned(),
        ];
        assert_eq!(
            cx.update(|cx| run_task(MuxCli::parse(&self_overwrite).unwrap(), cx)),
            Ended::Failed
        );

        let reordered_out = folder.join("reordered_dual_out.mkv");
        let reordered_args = [
            reordered_hss.display().to_string(),
            "-o".to_owned(),
            reordered_out.display().to_string(),
        ];
        assert_eq!(
            cx.update(|cx| run_task(MuxCli::parse(&reordered_args).unwrap(), cx)),
            Ended::WithWarnings
        );
        let reordered = read_source(&tools, &reordered_out, None).unwrap();
        let reordered_types: Vec<_> = reordered.tracks.iter().map(|t| t.track_type).collect();
        assert_eq!(
            reordered_types,
            [
                hikari_matroska::mux::TrackType::Video,
                hikari_matroska::mux::TrackType::Audio,
                hikari_matroska::mux::TrackType::Audio,
                hikari_matroska::mux::TrackType::Subtitles,
            ]
        );
        assert_eq!(reordered.tracks[1].codec, "FLAC");
        assert_eq!(reordered.tracks[1].name.as_deref(), Some("Commentary"));
        assert_eq!(reordered.tracks[1].effective_language(), "en");
        assert_eq!(reordered.tracks[2].codec, "FLAC");
        assert_eq!(reordered.tracks[2].name.as_deref(), Some("Japanese"));
        assert_eq!(reordered.tracks[2].effective_language(), "ja");
        let probed = hikari_matroska::ffmpeg::probe_media(&ff, &reordered_out, None).unwrap();
        let audio_rates: Vec<_> = probed
            .streams
            .iter()
            .filter(|s| s.codec_type == "audio")
            .map(|s| s.sample_rate)
            .collect();
        assert_eq!(audio_rates, [Some(44_100), Some(48_000)]);
        assert_eq!(reordered.tracks[3].name.as_deref(), Some("Thai"));
        assert_eq!(reordered.tracks[3].effective_language(), "th");
        assert_eq!(reordered.tracks[3].flags.default, Some(true));

        let extracted_sub = folder.join("reordered_sub.ass");
        hikari_matroska::mux::extract_to_files(
            &tools,
            &reordered_out,
            hikari_matroska::mux::MatroskaPart::Tracks,
            &[(reordered.tracks[3].id, extracted_sub.clone())],
            None,
        )
        .unwrap();
        let sub_text = fs::read_to_string(&extracted_sub).unwrap();
        assert!(sub_text.contains("ShiftedIn"), "{sub_text}");

        fs::remove_dir_all(&folder).unwrap();
    }
}
