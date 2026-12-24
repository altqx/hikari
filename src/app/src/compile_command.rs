//! `hikarisub compile`, which makes a subtitle file of a `.hss` without a window or a display.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf, absolute};
use std::process::ExitCode;
use std::rc::Rc;

use gpui::{App, SharedString};
use hikari_document::{SaveTarget, atomic_write};
use hikari_export::{ExportFormat, ExportOptions};
use hikari_hss::{GeneratorFailure, HssDiagnosticKind};
use hikari_hss_compile::{
    CompileFailure, CompileJob, Problem, ProblemKind, Target, compile_file, own_fonts,
};
use hikari_hss_generate::Stop;
use hikari_hss_session::HSS_EXTENSION;
use hikari_settings::UserFolder;
use hikari_tools_ui::hss_export::refusal_text;
use hikari_tools_ui::{problem_text, read_only_text};
use hikari_workspace::nearest_project_root;

use crate::lifecycle::dialog_window::{tr, tr_args};
use crate::line_generators::{SavedFileGenerators, install_for_command};
use crate::mux::open_saved_hss;
use crate::named_video::NamedVideo;

fn is_warning(kind: &ProblemKind) -> bool {
    !matches!(
        kind,
        ProblemKind::Source(HssDiagnosticKind::IncludeChaptersDropped { .. })
    )
}

const USAGE: &str = "\
hikarisub compile <in.hss> -o <out> [--format ass|srt|vtt|ttml|srv3] [--include-sources] [--embed-fonts]
                  [--trust]

  -o, --output <out>   The file to write. An existing one is replaced, but never the .hss or a file it uses.
  --format <format>    The format. Without it, the ending of <out> says which.
  --include-sources    Also write karaoke as Aegisub reads it. Only for ASS.
  --embed-fonts        Put the fonts and graphics of the .hss into the file. Only for ASS.
  --trust              Run the Lua in the .hss. Without it, that needs a folder that HikariSub trusts.

When a template, graph, effect or motion can't make its lines, nothing is written.

Exit codes: 0 done, 1 done with warnings, 2 failed. Messages are path:line:column: message.";

const FORMATS: [(&str, ExportFormat); 5] = [
    ("ass", ExportFormat::Ass),
    ("srt", ExportFormat::Srt),
    ("vtt", ExportFormat::WebVtt),
    ("ttml", ExportFormat::Ttml),
    ("srv3", ExportFormat::Srv3),
];

/// How a compile ended. The numbers are the exit codes, as those of `hikarisub mux`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    Done = 0,
    WithWarnings = 1,
    Failed = 2,
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let args = args.to_vec();
    let ended = Rc::new(Cell::new(Ended::Failed));
    let ending = Rc::clone(&ended);
    gpui_platform::headless().run(move |cx: &mut App| {
        let _ = crate::mux::install_for_command(cx);
        install_for_command(UserFolder::current().cache(), cx);
        ending.set(compile(&args, cx));
        // The event loop on Linux forgets a quit from before it runs.
        cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
    });
    ExitCode::from(ended.get() as u8)
}

fn compile(args: &[String], cx: &App) -> Ended {
    let wanted = match Wanted::parse(args) {
        Ok(Some(wanted)) => wanted,
        Ok(None) => {
            println!("{USAGE}");
            return Ended::Done;
        }
        Err(why) => {
            eprintln!("{}\n\n{USAGE}", why.text(cx));
            return Ended::Failed;
        }
    };
    match wanted.write(cx) {
        Ok(warnings) => {
            for warning in &warnings {
                let text = problem_text(&warning.kind, cx).to_string();
                let text = tr_args(cx, "hss-compile-warning", &[("text", text)]);
                eprintln!("{}: {text}", place(warning));
            }
            println!("{}", wanted.output.display());
            match warnings.is_empty() {
                true => Ended::Done,
                false => Ended::WithWarnings,
            }
        }
        Err(messages) => {
            for message in messages {
                eprintln!("{message}");
            }
            Ended::Failed
        }
    }
}

struct Wanted {
    input: PathBuf,
    output: PathBuf,
    format: ExportFormat,
    include_sources: bool,
    embed_fonts: bool,
    trust: bool,
}

#[derive(Debug, PartialEq)]
enum BadArguments {
    Unknown(String),
    MissingAfter(String),
    NoFormat(PathBuf),
    OnlyForAss(&'static str),
}

impl BadArguments {
    fn text(&self, cx: &App) -> SharedString {
        let (key, name, value) = match self {
            Self::Unknown(argument) => (
                "matroska-mux-error-bad-argument",
                "argument",
                argument.clone(),
            ),
            Self::MissingAfter(after) => (
                "matroska-mux-error-missing-argument",
                "after",
                after.clone(),
            ),
            Self::NoFormat(output) => (
                "hss-compile-no-format",
                "file",
                output.display().to_string(),
            ),
            Self::OnlyForAss(option) => {
                ("hss-compile-only-for-ass", "option", (*option).to_owned())
            }
        };
        tr_args(cx, key, &[(name, value)])
    }
}

impl Wanted {
    /// Reads the arguments after `compile`. `None` when they ask for help.
    fn parse(args: &[String]) -> Result<Option<Self>, BadArguments> {
        let unknown = |argument: &str| BadArguments::Unknown(argument.to_owned());
        let missing = |after: &str| BadArguments::MissingAfter(after.to_owned());
        let named = |name: &str| {
            let mut formats = FORMATS.into_iter();
            formats.find_map(|(id, format)| id.eq_ignore_ascii_case(name).then_some(format))
        };
        let (mut input, mut output, mut format) = (None, None, None);
        let (mut include_sources, mut embed_fonts, mut trust) = (false, false, false);
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-h" | "--help" => return Ok(None),
                "-o" | "--output" => {
                    output = Some(PathBuf::from(args.next().ok_or_else(|| missing(arg))?));
                }
                "--format" => {
                    let name = args.next().ok_or_else(|| missing(arg))?;
                    format = Some(named(name).ok_or_else(|| unknown(name))?);
                }
                "--include-sources" => include_sources = true,
                "--embed-fonts" => embed_fonts = true,
                "--trust" => trust = true,
                other if other.starts_with('-') || input.is_some() => return Err(unknown(other)),
                file => input = Some(PathBuf::from(file)),
            }
        }
        let input = input.ok_or_else(|| missing("compile"))?;
        let output = output.ok_or_else(|| missing("-o"))?;
        let ending = output.extension().and_then(|ending| ending.to_str());
        let format = format
            .or_else(|| ending.and_then(named))
            .ok_or_else(|| BadArguments::NoFormat(output.clone()))?;
        for (option, is_on) in [
            ("--include-sources", include_sources),
            ("--embed-fonts", embed_fonts),
        ] {
            if is_on && format != ExportFormat::Ass {
                return Err(BadArguments::OnlyForAss(option));
            }
        }
        Ok(Some(Self {
            input,
            output,
            format,
            include_sources,
            embed_fonts,
            trust,
        }))
    }

    /// Writes the output and gives the warnings, or writes nothing and gives the messages that say why.
    fn write(&self, cx: &App) -> Result<Vec<Problem>, Vec<String>> {
        let of_file = |file: &Path, why: SharedString| vec![format!("{}: {why}", file.display())];
        let not_written = |key: &str| of_file(&self.output, tr(cx, key));
        let output = SaveTarget::of(&self.output);
        if output == SaveTarget::of(&self.input) {
            return Err(not_written("hss-compile-over-its-source"));
        }
        let is_hss = |file: &Path| {
            let ending = file.extension();
            ending.is_some_and(|ending| ending.eq_ignore_ascii_case(HSS_EXTENSION))
        };
        let real = fs::canonicalize(&self.output);
        if is_hss(&self.output) || real.is_ok_and(|file| is_hss(&file)) {
            return Err(not_written("export-is-named-hss"));
        }

        let target = match self.format {
            ExportFormat::Ass => Target::Ass {
                include_sources: self.include_sources,
                embed_fonts: self.embed_fonts,
            },
            other => Target::Export(other),
        };
        let full_input = absolute(&self.input).unwrap_or_else(|_| self.input.clone());
        let project = nearest_project_root(&full_input);
        let source = fs::read(&self.input).unwrap_or_default();
        let (own, font_problems) = own_fonts(&self.input, project.as_deref(), &source);
        let generators = SavedFileGenerators::for_command(self.trust, Stop::default(), cx);
        let is_trusted = generators.trusts(&self.input);
        let others = crate::mux::fonts_of(project.as_deref(), is_trusted, cx);
        let generators = generators.with_fonts(others);
        let generators = generators.with_own_fonts(&self.input, &source, own, None);
        let compiled = generators.run(&self.input, |generators| {
            compile_file(&CompileJob {
                file: &self.input,
                project: project.as_deref(),
                output: &self.output,
                target,
                forced_only: false,
                no_sdh: false,
                app_version: &crate::app_version(),
                export: ExportOptions::default(),
                generators,
            })
        });
        let compiled = compiled.map_err(|why| match why {
            CompileFailure::Refused { problems, .. } if !problems.is_empty() => {
                self.messages(&problems, &source, cx)
            }
            CompileFailure::Refused { reasons, .. } => {
                of_file(&self.input, read_only_text(&reasons, cx))
            }
            CompileFailure::ExportRefused(reason) => {
                of_file(&self.input, refusal_text(&reason, cx).into())
            }
            CompileFailure::Unreadable(_)
            | CompileFailure::NotHss
            | CompileFailure::NotSaveable(_) => {
                of_file(&self.input, tr(cx, "hss-problem-unreadable"))
            }
        })?;
        if (compiled.parts.iter()).any(|part| SaveTarget::of(part) == output) {
            return Err(not_written("hss-compile-over-its-source"));
        }
        self.replace(&compiled.bytes)
            .ok_or_else(|| not_written("hss-compile-not-written"))?;
        let mut warnings = compiled.warnings;
        warnings.extend(font_problems);
        warnings.extend(generators.font_problems(&self.input, &source));
        warnings.retain(|warning| is_warning(&warning.kind));
        Ok(warnings)
    }

    fn messages(&self, problems: &[Problem], source: &[u8], cx: &App) -> Vec<String> {
        let no_times = ProblemKind::Generator(GeneratorFailure::NoFrameTimes);
        let text = |kind: &ProblemKind| {
            if *kind != no_times {
                return problem_text(kind, cx);
            }
            match NamedVideo::of(&open_saved_hss(source, &self.input), &self.input) {
                Some(video) => tr_args(cx, "hss-compile-video-unread", &[("video", video.name)]),
                None => tr(cx, "hss-compile-names-no-video"),
            }
        };
        let message = |it: &Problem| format!("{}: {}", place(it), text(&it.kind));
        problems.iter().map(message).collect()
    }

    fn replace(&self, bytes: &[u8]) -> Option<()> {
        let output = absolute(&self.output).ok()?;
        if !output.parent()?.is_dir() {
            return None;
        }
        let output = match output.is_symlink() {
            true => fs::canonicalize(output).ok()?,
            false => output,
        };
        atomic_write(&output, bytes, None).ok().map(|_| ())
    }
}

fn place(problem: &Problem) -> String {
    let file = problem.file.display();
    format!("{file}:{}:{}", problem.line, problem.column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api_host::ApiVideoDecoders;
    use crate::background_save::tests::Desk;
    use gpui::{AppContext as _, TestAppContext};
    use hikari_export::export_document;
    use hikari_ffms2::Ffms2DecoderFactory;
    use hikari_settings::Defaults;
    use hikari_shell::{CommandRegistry, SettingsEntity, SettingsHandle};
    use hikari_tools_ui::hss_export::{AssContents, HssExport};
    use serde_json::json;
    use std::sync::Arc;

    const EPISODE: &str = "HikariSub Source 1
playres: 1920 1080
font-file: a.ttf ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
include: op.hss

[style Default]
font: 72 Gandhi Sans
srv3: glow+soft karaoke #FFE45C - #000000

@aaaaaaaa 0:01.000 0:02.000
style: Default
> Where\\Nare {\\i1}you?

[karaoke cccccccc] 0:03.000 0:04.000
style: Default
~ 0 ka
~ 50 ra
";
    const OP: &str = "HikariSub Source 1

[style Song]
font: 40 Arial

@bbbbbbbb 0:01.000 0:02.000
style: Song
> La
";
    const GRAPH: &str = "
[graph gggggggg] Sparkles
body:
  {}
";

    #[gpui::test]
    fn a_compiled_file_has_the_bytes_of_an_export_and_its_sources_stay(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("compile", cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let at = |name: &str| desk.folder.join(name).display().to_string();
            for (name, text) in [("ep.hss", EPISODE), ("op.hss", OP), ("a.ttf", "abc")] {
                fs::write(at(name), text).unwrap();
            }
            let args = json!({ "file": at("ep.hss") });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            let run = |args: &[&str]| {
                let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
                compile(&args, cx)
            };

            for (name, format) in FORMATS {
                let output = at(&format!("out.{name}"));
                assert_eq!(run(&[&at("ep.hss"), "-o", &output]), Ended::Done, "{name}");
                let plain = AssContents {
                    embed_files: false,
                    include_sources: false,
                };
                let export = HssExport::of(id, cx).unwrap().with_contents(plain);
                let options = ExportOptions::default();
                let (document, options) = export
                    .compile(session.document(), Path::new(&output), format, &options)
                    .unwrap();
                let exported = export_document(&document, format, &options).bytes;
                let compiled = fs::read(&output).unwrap();
                assert!(!compiled.is_empty() && compiled == exported, "{name}");
            }
            let full = [&at("ep.hss"), "-o", &at("full"), "--format", "ass"];
            let full = [&full[..], &["--embed-fonts", "--include-sources"]].concat();
            assert_eq!(run(&full), Ended::Done);
            assert!(desk.text("full").contains("fontname: a.ttf"));

            for source in ["ep.hss", "op.hss", "a.ttf"] {
                let output = at(source);
                let args = [&at("ep.hss"), "-o", &output, "--format", "ass"];
                assert_eq!(run(&args), Ended::Failed, "{source}");
            }
            assert_eq!(desk.text("ep.hss"), EPISODE);
            assert_eq!(desk.text("a.ttf"), "abc");

            fs::write(at("op.hss"), format!("{OP}{GRAPH}")).unwrap();
            let wanted = Wanted::parse(&[at("ep.hss"), "-o".into(), at("out.srt")]);
            let why = wanted.unwrap().unwrap().write(cx).unwrap_err();
            let place = format!("{}:10:1: ", at("op.hss"));
            assert!(why[0].starts_with(&place), "{why:?}");
            assert!(
                desk.text("out.srt").contains("La"),
                "the earlier file stays"
            );
        });
    }

    const MOVED: &str = "playres: 1920 1080

[style Default]
font: 40 Arial

@aaaaaaaa 0:01.000 0:01.500
style: Default
> {\\fad(200,0)}Split

[effect eeeeeeee] frames
source: aaaaaaaa
animations: bake
";

    #[gpui::test]
    fn blocks_that_follow_the_video_get_the_frame_times_of_the_one_the_file_names(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let desk = Desk::new("compile-video", cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let decoders = Ffms2DecoderFactory::new(0, None, None);
            cx.set_global(ApiVideoDecoders(Arc::new(decoders)));
            let compile = |header: &str| {
                let (file, output) = (desk.folder.join("ep.hss"), desk.folder.join("ep.srt"));
                fs::write(&file, format!("HikariSub Source 1\n{header}{MOVED}")).unwrap();
                let args = [&file, Path::new("-o"), &output];
                let args = args.map(|arg| arg.display().to_string());
                let written = Wanted::parse(&args).unwrap().unwrap().write(cx);
                written.map(|_| desk.text("ep.srt").matches("Split").count())
            };
            let dummy = "video: ?dummy:10:100:1920:1080:47:163:254:\n";
            assert_eq!(compile(dummy), Ok(5));
            fs::write(
                desk.folder.join("times.txt"),
                "# timecode format v1\nAssume 20\n",
            )
            .unwrap();
            assert_eq!(compile(&format!("{dummy}timecodes: times.txt\n")), Ok(10));
            if hikari_font_sys::is_vcpkg_enabled() {
                let clip = "tests/fixtures/playback/h264-open-gop.mkv";
                let clip = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .join(clip);
                fs::copy(clip, desk.folder.join("raw.mkv")).unwrap();
                assert_eq!(compile("video: raw.mkv\n"), Ok(12));
            }
            let why = compile("").unwrap_err();
            assert!(why[0].contains("video: ep01.mkv"), "{why:?}");
            let why = compile("video: gone.mkv\n").unwrap_err();
            assert!(why[0].contains("gone.mkv"), "{why:?}");
        });
    }
}
