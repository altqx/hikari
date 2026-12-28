//! `hikarisub compile`, which makes a subtitle file of a `.hss` without a window or a display.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf, absolute};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, SharedString};
use hikari_document::{SaveTarget, atomic_write};
use hikari_export::{ExportFormat, ExportOptions};
use hikari_hss::{GeneratorFailure, HssDiagnosticKind, ReadOnlyReason, describe_problem};
use hikari_hss_compile::{
    CompileFailure, CompileJob, Problem, ProblemKind, SemanticWarning, SyntaxHintContext, Target,
    compile_file, own_fonts,
};
use hikari_hss_generate::{DEFAULT_LUA_TIMEOUT, MAX_LUA_TIMEOUT, MIN_LUA_TIMEOUT, Stop};
use hikari_hss_session::HSS_EXTENSION;
use hikari_settings::UserFolder;
use hikari_tools_ui::hss_export::refusal_text;
use hikari_tools_ui::{problem_text, read_only_text};
use hikari_workspace::nearest_project_root;
use serde::Serialize;

use crate::lifecycle::dialog_window::{tr, tr_args};
use crate::line_generators::{SavedFileGenerators, install_for_command};
use crate::mux::open_saved_hss;
use crate::named_video::NamedVideo;

const USAGE: &str = "\
hikarisub compile <in.hss> -o <out> [--format ass|srt|vtt|ttml|srv3] [--include-sources] [--embed-fonts]
                  [--trust] [--timeout <seconds>] [--json] [--english]

  -o, --output <out>   The file to write. An existing one is replaced, but never the .hss or a file it uses.
  --format <format>    The format. Without it, the ending of <out> says which.
  --include-sources    Also write karaoke as Aegisub reads it. Only for ASS.
  --embed-fonts        Put the fonts and graphics of the .hss into the file. Only for ASS.
  --trust              Run the Lua in the .hss. Without it, that needs a folder that HikariSub trusts.
  --timeout <seconds>  Maximum Lua execution time in seconds (default: 10).
  --json               Write a single JSON result object to stdout in English.
  --english            Write CLI diagnostics in English instead of the app locale.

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

#[derive(Debug, PartialEq, Eq)]
struct CommandOutput {
    ended: Ended,
    stdout: String,
    stderr: String,
}

#[derive(Serialize)]
struct CompileJson {
    ok: bool,
    output: Option<String>,
    warnings: Vec<DiagnosticJson>,
    errors: Vec<DiagnosticJson>,
}

#[derive(Serialize)]
struct DiagnosticJson {
    file: String,
    line: Option<usize>,
    column: Option<usize>,
    severity: &'static str,
    code: &'static str,
    message: String,
    excerpt: Option<String>,
    hint: Option<String>,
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
    let lc_all = std::env::var("LC_ALL").ok();
    let lang = std::env::var("LANG").ok();
    let out = compile_with_env(args, lc_all.as_deref(), lang.as_deref(), cx);
    if !out.stderr.is_empty() {
        eprint!("{}", out.stderr);
    }
    if !out.stdout.is_empty() {
        print!("{}", out.stdout);
    }
    out.ended
}

fn compile_with_env(
    args: &[String],
    lc_all: Option<&str>,
    lang: Option<&str>,
    cx: &App,
) -> CommandOutput {
    let env_english = prefers_english_from_env(lc_all, lang);
    let wanted = match Wanted::parse(args) {
        Ok(Some(wanted)) => wanted,
        Ok(None) => {
            return CommandOutput {
                ended: Ended::Done,
                stdout: format!("{USAGE}\n"),
                stderr: String::new(),
            };
        }
        Err(why) => {
            let (wants_json, wants_english) = scan_output_flags(args);
            if wants_json {
                let payload = CompileJson {
                    ok: false,
                    output: None,
                    warnings: Vec::new(),
                    errors: vec![DiagnosticJson {
                        file: String::new(),
                        line: None,
                        column: None,
                        severity: "error",
                        code: "bad_arguments",
                        message: why.english(),
                        excerpt: None,
                        hint: None,
                    }],
                };
                return CommandOutput {
                    ended: Ended::Failed,
                    stdout: format!("{}\n", serde_json::to_string(&payload).unwrap_or_default()),
                    stderr: String::new(),
                };
            }
            let reason = if env_english || wants_english {
                why.english()
            } else {
                why.text(cx).to_string()
            };
            return CommandOutput {
                ended: Ended::Failed,
                stdout: String::new(),
                stderr: format!("{reason}\n\n{USAGE}\n"),
            };
        }
    };

    let use_english = wanted.english || env_english;
    match wanted.execute(cx) {
        Ok(ok) => {
            let has_warnings = !ok.warnings.is_empty() || !ok.semantic_warnings.is_empty();
            let ended = if has_warnings {
                Ended::WithWarnings
            } else {
                Ended::Done
            };
            if wanted.json {
                let extra_sources =
                    load_extra_sources_all(&ok.warnings, &ok.semantic_warnings, &wanted.input);
                let root_ctx = SyntaxHintContext::new(&ok.source);
                let extra_ctxs = build_extra_contexts(&extra_sources);
                let mut warnings: Vec<DiagnosticJson> = ok
                    .warnings
                    .iter()
                    .map(|warning| {
                        let ctx =
                            context_for_file(&warning.file, &wanted.input, &root_ctx, &extra_ctxs);
                        diagnostic_json_of_problem(warning, "warning", ctx)
                    })
                    .collect();
                warnings.extend(ok.semantic_warnings.iter().map(|warning| {
                    let ctx =
                        context_for_file(&warning.file, &wanted.input, &root_ctx, &extra_ctxs);
                    diagnostic_json_of_semantic(warning, ctx)
                }));
                let payload = CompileJson {
                    ok: true,
                    output: Some(wanted.output.display().to_string()),
                    warnings,
                    errors: Vec::new(),
                };
                return CommandOutput {
                    ended,
                    stdout: format!("{}\n", serde_json::to_string(&payload).unwrap_or_default()),
                    stderr: String::new(),
                };
            }
            let mut stderr = String::new();
            if has_warnings {
                let extra_sources =
                    load_extra_sources_all(&ok.warnings, &ok.semantic_warnings, &wanted.input);
                let root_ctx = SyntaxHintContext::new(&ok.source);
                let extra_ctxs = build_extra_contexts(&extra_sources);
                for warning in &ok.warnings {
                    let ctx =
                        context_for_file(&warning.file, &wanted.input, &root_ctx, &extra_ctxs);
                    let line = format_warning_line(warning, ctx, use_english, cx);
                    let _ = writeln!(stderr, "{line}");
                }
                for warning in &ok.semantic_warnings {
                    let line = format_semantic_warning_line(warning, use_english, cx);
                    let _ = writeln!(stderr, "{line}");
                }
            }
            CommandOutput {
                ended,
                stdout: format!("{}\n", wanted.output.display()),
                stderr,
            }
        }
        Err(error) => {
            if wanted.json {
                let payload = CompileJson {
                    ok: false,
                    output: None,
                    warnings: Vec::new(),
                    errors: wanted.error_diagnostics_json(&error),
                };
                return CommandOutput {
                    ended: Ended::Failed,
                    stdout: format!("{}\n", serde_json::to_string(&payload).unwrap_or_default()),
                    stderr: String::new(),
                };
            }
            let mut stderr = String::new();
            for message in wanted.format_error_messages(&error, use_english, cx) {
                let _ = writeln!(stderr, "{message}");
            }
            CommandOutput {
                ended: Ended::Failed,
                stdout: String::new(),
                stderr,
            }
        }
    }
}

fn scan_output_flags(args: &[String]) -> (bool, bool) {
    let (mut json, mut english) = (false, false);
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-o" | "--output" | "--format" | "--timeout" => {
                let _ = iter.next();
            }
            "--json" => json = true,
            "--english" => english = true,
            _ => {}
        }
    }
    (json, english)
}

fn prefers_english_from_env(lc_all: Option<&str>, lang: Option<&str>) -> bool {
    let is_c_or_posix = |value: &str| {
        let base = value.split('.').next().unwrap_or(value);
        base.eq_ignore_ascii_case("C") || base.eq_ignore_ascii_case("POSIX")
    };
    match lc_all.filter(|value| !value.is_empty()) {
        Some(value) => is_c_or_posix(value),
        None => lang.is_some_and(is_c_or_posix),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Wanted {
    input: PathBuf,
    output: PathBuf,
    format: ExportFormat,
    include_sources: bool,
    embed_fonts: bool,
    trust: bool,
    timeout: Duration,
    json: bool,
    english: bool,
}

struct CompiledOk {
    warnings: Vec<Problem>,
    semantic_warnings: Vec<SemanticWarning>,
    source: Vec<u8>,
}

enum CompileError {
    OverItsSource,
    OutputNamedHss,
    NotWritten,
    Problems {
        problems: Vec<Problem>,
        source: Vec<u8>,
    },
    ReadOnly(Vec<ReadOnlyReason>),
    ExportRefused(String),
    Unreadable,
}

#[derive(Debug, PartialEq)]
enum BadArguments {
    Unknown(String),
    MissingAfter(String),
    NoFormat(PathBuf),
    OnlyForAss(&'static str),
    InvalidTimeout(String),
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
            Self::InvalidTimeout(raw) => (
                "matroska-mux-error-bad-argument",
                "argument",
                format!("--timeout {raw}"),
            ),
        };
        tr_args(cx, key, &[(name, value)])
    }

    fn english(&self) -> String {
        match self {
            Self::Unknown(argument) => format!("Unknown argument {argument}"),
            Self::MissingAfter(after) => format!("Missing value after {after}"),
            Self::NoFormat(output) => {
                format!(
                    "Can't infer format from {}. Pass --format.",
                    output.display()
                )
            }
            Self::OnlyForAss(option) => format!("{option} works only for ASS."),
            Self::InvalidTimeout(raw) => {
                format!(
                    "Invalid timeout `{raw}`. Pass a number of seconds between 0.001 and 86400."
                )
            }
        }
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
        let (mut json, mut english) = (false, false);
        let mut timeout = DEFAULT_LUA_TIMEOUT;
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
                "--timeout" => {
                    let raw = args.next().ok_or_else(|| missing(arg))?;
                    let secs = raw
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .ok_or_else(|| BadArguments::InvalidTimeout(raw.clone()))?;
                    let parsed = Duration::try_from_secs_f64(secs)
                        .map_err(|_| BadArguments::InvalidTimeout(raw.clone()))?;
                    if parsed < MIN_LUA_TIMEOUT || parsed > MAX_LUA_TIMEOUT {
                        return Err(BadArguments::InvalidTimeout(raw.clone()));
                    }
                    timeout = parsed;
                }
                "--json" => json = true,
                "--english" => english = true,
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
            timeout,
            json,
            english,
        }))
    }

    fn execute(&self, cx: &App) -> Result<CompiledOk, CompileError> {
        let output = SaveTarget::of(&self.output);
        if output == SaveTarget::of(&self.input) {
            return Err(CompileError::OverItsSource);
        }
        let is_hss = |file: &Path| {
            let ending = file.extension();
            ending.is_some_and(|ending| ending.eq_ignore_ascii_case(HSS_EXTENSION))
        };
        let real = fs::canonicalize(&self.output);
        if is_hss(&self.output) || real.is_ok_and(|file| is_hss(&file)) {
            return Err(CompileError::OutputNamedHss);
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
        let generators = SavedFileGenerators::for_command_with_timeout(
            self.trust,
            self.timeout,
            Stop::default(),
            cx,
        );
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
                CompileError::Problems {
                    problems,
                    source: source.clone(),
                }
            }
            CompileFailure::Refused { reasons, .. } => CompileError::ReadOnly(reasons),
            CompileFailure::ExportRefused(reason) => CompileError::ExportRefused(reason),
            CompileFailure::Unreadable(_)
            | CompileFailure::NotHss
            | CompileFailure::NotSaveable(_) => CompileError::Unreadable,
        })?;
        if (compiled.parts.iter()).any(|part| SaveTarget::of(part) == output) {
            return Err(CompileError::OverItsSource);
        }
        self.replace(&compiled.bytes)
            .ok_or(CompileError::NotWritten)?;
        let mut warnings = compiled.warnings;
        warnings.extend(font_problems);
        warnings.extend(generators.font_problems(&self.input, &source));
        Ok(CompiledOk {
            warnings,
            semantic_warnings: compiled.semantic_warnings,
            source,
        })
    }

    #[cfg(test)]
    fn write(&self, cx: &App) -> Result<Vec<Problem>, Vec<String>> {
        self.execute(cx)
            .map(|ok| ok.warnings)
            .map_err(|error| self.format_error_messages(&error, self.english, cx))
    }

    fn format_error_messages(&self, error: &CompileError, english: bool, cx: &App) -> Vec<String> {
        let of_file = |file: &Path, why: String| vec![format!("{}: {why}", file.display())];
        match error {
            CompileError::OverItsSource => of_file(
                &self.output,
                if english {
                    "Output path matches a source file of this .hss; nothing written. Choose another name."
                        .to_owned()
                } else {
                    tr(cx, "hss-compile-over-its-source").to_string()
                },
            ),
            CompileError::OutputNamedHss => of_file(
                &self.output,
                if english {
                    "Exported files can't use the .hss extension. Choose another name.".to_owned()
                } else {
                    tr(cx, "export-is-named-hss").to_string()
                },
            ),
            CompileError::NotWritten => of_file(
                &self.output,
                if english {
                    "Couldn't write file. Any existing file is unchanged.".to_owned()
                } else {
                    tr(cx, "hss-compile-not-written").to_string()
                },
            ),
            CompileError::Problems { problems, source } => {
                self.format_problem_messages(problems, source, english, cx)
            }
            CompileError::ReadOnly(reasons) => of_file(
                &self.input,
                if english {
                    english_read_only(&self.input, reasons)
                } else {
                    read_only_text(reasons, cx).to_string()
                },
            ),
            CompileError::ExportRefused(reason) => of_file(
                &self.input,
                if english {
                    reason.clone()
                } else {
                    refusal_text(reason, cx)
                },
            ),
            CompileError::Unreadable => of_file(
                &self.input,
                if english {
                    "This file can't be read.".to_owned()
                } else {
                    tr(cx, "hss-problem-unreadable").to_string()
                },
            ),
        }
    }

    fn format_problem_messages(
        &self,
        problems: &[Problem],
        source: &[u8],
        english: bool,
        cx: &App,
    ) -> Vec<String> {
        let no_times = ProblemKind::Generator(GeneratorFailure::NoFrameTimes);
        let extra_sources = load_extra_sources(problems, &self.input);
        let root_ctx = SyntaxHintContext::new(source);
        let extra_ctxs = build_extra_contexts(&extra_sources);

        problems
            .iter()
            .map(|problem| {
                let ctx = context_for_problem(problem, &self.input, &root_ctx, &extra_ctxs);
                let text = if problem.kind == no_times {
                    match NamedVideo::of(&open_saved_hss(source, &self.input), &self.input) {
                        Some(video) if english => format!(
                            "Can't read {} for frame times. Fix the \"video:\" header in the .hss, or export from HikariSub.",
                            video.name
                        ),
                        Some(video) => {
                            tr_args(cx, "hss-compile-video-unread", &[("video", video.name)])
                                .to_string()
                        }
                        None if english => {
                            "This block needs video frame times. Set \"video: ep01.mkv\" in the .hss header, or export from HikariSub."
                                .to_owned()
                        }
                        None => tr(cx, "hss-compile-names-no-video").to_string(),
                    }
                } else if english {
                    let (_, base, hint) = describe_with_context(problem, ctx);
                    if matches!(problem.kind, ProblemKind::Source(HssDiagnosticKind::SyntaxError)) {
                        let excerpt = ctx.and_then(|c| c.excerpt(problem.line));
                        format_with_hint_and_excerpt(&base, hint.as_deref(), excerpt.as_deref())
                    } else {
                        base
                    }
                } else {
                    let base = problem_text(&problem.kind, cx).to_string();
                    if matches!(problem.kind, ProblemKind::Source(HssDiagnosticKind::SyntaxError)) {
                        let (_, _, hint) = describe_with_context(problem, ctx);
                        let excerpt = ctx.and_then(|c| c.excerpt(problem.line));
                        format_with_hint_and_excerpt(&base, hint.as_deref(), excerpt.as_deref())
                    } else {
                        base
                    }
                };
                format!("{}: {text}", place(problem))
            })
            .collect()
    }

    fn error_diagnostics_json(&self, error: &CompileError) -> Vec<DiagnosticJson> {
        let single = |file: &Path, code: &'static str, message: String| {
            vec![DiagnosticJson {
                file: file.display().to_string(),
                line: None,
                column: None,
                severity: "error",
                code,
                message,
                excerpt: None,
                hint: None,
            }]
        };
        match error {
            CompileError::OverItsSource => single(
                &self.output,
                "output_overwrites_source",
                "Output path matches a source file of this .hss; nothing written. Choose another name."
                    .to_owned(),
            ),
            CompileError::OutputNamedHss => single(
                &self.output,
                "output_named_hss",
                "Exported files can't use the .hss extension. Choose another name.".to_owned(),
            ),
            CompileError::NotWritten => single(
                &self.output,
                "write_failed",
                "Couldn't write file. Any existing file is unchanged.".to_owned(),
            ),
            CompileError::Problems { problems, source } => {
                let extra_sources = load_extra_sources(problems, &self.input);
                let root_ctx = SyntaxHintContext::new(source);
                let extra_ctxs = build_extra_contexts(&extra_sources);
                problems
                    .iter()
                    .map(|problem| {
                        let ctx =
                            context_for_problem(problem, &self.input, &root_ctx, &extra_ctxs);
                        diagnostic_json_of_problem(problem, "error", ctx)
                    })
                    .collect()
            }
            CompileError::ReadOnly(reasons) => single(
                &self.input,
                "cannot_compile",
                english_read_only(&self.input, reasons),
            ),
            CompileError::ExportRefused(reason) => {
                single(&self.input, "export_refused", reason.clone())
            }
            CompileError::Unreadable => single(
                &self.input,
                "unreadable",
                "This file can't be read.".to_owned(),
            ),
        }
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

fn load_extra_sources(problems: &[Problem], input: &Path) -> HashMap<PathBuf, Vec<u8>> {
    load_extra_sources_all(problems, &[], input)
}

fn load_extra_sources_all(
    problems: &[Problem],
    semantic: &[SemanticWarning],
    input: &Path,
) -> HashMap<PathBuf, Vec<u8>> {
    let mut extra = HashMap::new();
    let files = problems
        .iter()
        .map(|p| &p.file)
        .chain(semantic.iter().map(|w| &w.file));
    for file in files {
        if file != input
            && !extra.contains_key(file)
            && let Ok(bytes) = fs::read(file)
        {
            extra.insert(file.clone(), bytes);
        }
    }
    extra
}

fn build_extra_contexts(
    extra_sources: &HashMap<PathBuf, Vec<u8>>,
) -> HashMap<&Path, SyntaxHintContext<'_>> {
    extra_sources
        .iter()
        .map(|(path, bytes)| (path.as_path(), SyntaxHintContext::new(bytes)))
        .collect()
}

fn context_for_problem<'a>(
    problem: &Problem,
    input: &Path,
    root_ctx: &'a SyntaxHintContext<'a>,
    extra_ctxs: &'a HashMap<&'a Path, SyntaxHintContext<'a>>,
) -> Option<&'a SyntaxHintContext<'a>> {
    context_for_file(&problem.file, input, root_ctx, extra_ctxs)
}

fn context_for_file<'a>(
    file: &Path,
    input: &Path,
    root_ctx: &'a SyntaxHintContext<'a>,
    extra_ctxs: &'a HashMap<&'a Path, SyntaxHintContext<'a>>,
) -> Option<&'a SyntaxHintContext<'a>> {
    if file == input {
        Some(root_ctx)
    } else {
        extra_ctxs.get(file)
    }
}

fn describe_with_context(
    problem: &Problem,
    ctx: Option<&SyntaxHintContext<'_>>,
) -> (&'static str, String, Option<String>) {
    match ctx {
        Some(ctx) => ctx.describe_problem(problem),
        None => {
            let (code, message) = describe_problem(problem);
            (code, message, None)
        }
    }
}

fn format_warning_line(
    warning: &Problem,
    ctx: Option<&SyntaxHintContext<'_>>,
    english: bool,
    cx: &App,
) -> String {
    if english {
        let (_, text, _) = describe_with_context(warning, ctx);
        format!("{}: Warning: {text}", place(warning))
    } else {
        let text = problem_text(&warning.kind, cx).to_string();
        let text = tr_args(cx, "hss-compile-warning", &[("text", text)]);
        format!("{}: {text}", place(warning))
    }
}

fn format_semantic_warning_line(warning: &SemanticWarning, english: bool, cx: &App) -> String {
    let text = warning.kind.message();
    let place = format!(
        "{}:{}:{}",
        warning.file.display(),
        warning.line,
        warning.column
    );
    if english {
        format!("{place}: Warning: {text}")
    } else {
        let wrapped = tr_args(cx, "hss-compile-warning", &[("text", text)]);
        format!("{place}: {wrapped}")
    }
}

fn diagnostic_json_of_semantic(
    warning: &SemanticWarning,
    ctx: Option<&SyntaxHintContext<'_>>,
) -> DiagnosticJson {
    DiagnosticJson {
        file: warning.file.display().to_string(),
        line: Some(warning.line),
        column: Some(warning.column),
        severity: "warning",
        code: warning.kind.code(),
        message: warning.kind.message(),
        excerpt: ctx.and_then(|c| c.excerpt(warning.line)),
        hint: None,
    }
}

fn diagnostic_json_of_problem(
    problem: &Problem,
    severity: &'static str,
    ctx: Option<&SyntaxHintContext<'_>>,
) -> DiagnosticJson {
    let (code, message, hint) = describe_with_context(problem, ctx);
    let excerpt = ctx.and_then(|c| c.excerpt(problem.line));
    DiagnosticJson {
        file: problem.file.display().to_string(),
        line: Some(problem.line),
        column: Some(problem.column),
        severity,
        code,
        message,
        excerpt,
        hint,
    }
}

fn english_read_only(file: &Path, reasons: &[ReadOnlyReason]) -> String {
    let problem = Problem {
        file: file.to_path_buf(),
        line: 1,
        column: 1,
        kind: ProblemKind::CannotCompile(reasons.to_vec()),
    };
    describe_problem(&problem).1
}

fn format_with_hint_and_excerpt(base: &str, hint: Option<&str>, excerpt: Option<&str>) -> String {
    let mut out = base.to_owned();
    if let Some(hint) = hint {
        out.push(' ');
        out.push_str(hint);
    }
    if let Some(excerpt) = excerpt {
        let _ = write!(out, " (near: {excerpt:?})");
    }
    out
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
    use hikari_i18n::I18n;
    use hikari_settings::Defaults;
    use hikari_shell::{CommandRegistry, I18nEntity, I18nHandle, SettingsEntity, SettingsHandle};
    use hikari_tools_ui::hss_export::{AssContents, HssExport};
    use serde_json::{Value, json};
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
    const BROKEN_KARAOKE: &str = "HikariSub Source 1

[style Default]
font: 48 Arial

[karaoke cccccccc] 0:01.000 0:03.000
style: Default
~ 0 ka
/
  + 53
";
    const WARNING_KARAOKE: &str = "HikariSub Source 1

[style Default]
font: 48 Arial

[karaoke cccccccc] 0:01.000 0:02.000
style: Default
~ 0 ka
~ 999 late
";

    #[test]
    fn wanted_parse_handles_json_english_and_locale_env_detection() {
        let parsed = Wanted::parse(&[
            "in.hss".into(),
            "-o".into(),
            "out.ass".into(),
            "--timeout".into(),
            "0.25".into(),
            "--json".into(),
            "--english".into(),
        ])
        .unwrap()
        .unwrap();
        assert!(parsed.json);
        assert!(parsed.english);
        assert_eq!(parsed.format, ExportFormat::Ass);
        assert_eq!(parsed.timeout, Duration::from_millis(250));
        for (raw, expected) in [
            ("0.001", Duration::from_millis(1)),
            ("86400", Duration::from_secs(86_400)),
        ] {
            let ok = Wanted::parse(&[
                "in.hss".into(),
                "-o".into(),
                "out.ass".into(),
                "--timeout".into(),
                raw.into(),
            ])
            .unwrap()
            .unwrap();
            assert_eq!(ok.timeout, expected, "{raw}");
        }
        for bad in ["-1", "0", "NaN", "inf", "1e-10", "1e19", "86401", "abc"] {
            assert_eq!(
                Wanted::parse(&[
                    "in.hss".into(),
                    "-o".into(),
                    "out.ass".into(),
                    "--timeout".into(),
                    bad.into(),
                ]),
                Err(BadArguments::InvalidTimeout(bad.into())),
                "{bad}"
            );
        }

        assert_eq!(
            scan_output_flags(&["in.hss".into(), "-o".into(), "--json".into()]),
            (false, false)
        );
        assert_eq!(
            scan_output_flags(&[
                "in.hss".into(),
                "--output".into(),
                "--english".into(),
                "--format".into(),
                "--json".into(),
            ]),
            (false, false)
        );
        assert_eq!(
            scan_output_flags(&[
                "in.hss".into(),
                "-o".into(),
                "out.ass".into(),
                "--json".into(),
                "--english".into(),
            ]),
            (true, true)
        );

        assert!(prefers_english_from_env(Some("C"), Some("ja_JP.UTF-8")));
        assert!(prefers_english_from_env(Some("POSIX"), Some("th_TH.UTF-8")));
        assert!(prefers_english_from_env(Some("C.UTF-8"), None));
        assert!(prefers_english_from_env(None, Some("C")));
        assert!(prefers_english_from_env(Some(""), Some("POSIX")));
        assert!(!prefers_english_from_env(Some("ja_JP.UTF-8"), Some("C")));
        assert!(!prefers_english_from_env(None, Some("th_TH.UTF-8")));
        assert!(!prefers_english_from_env(None, None));
    }

    #[gpui::test]
    fn compile_json_and_english_locale_modes_report_karaoke_syntax_hint(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("compile-json-hints", cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let mut japanese = I18n::bundled();
            assert!(japanese.set_language("ja"));
            let i18n = cx.new(|_| I18nEntity::new(japanese));
            cx.set_global(I18nHandle(i18n));

            let valid_in = desk.folder.join("valid.hss");
            let valid_out = desk.folder.join("valid.ass");
            fs::write(&valid_in, OP).unwrap();
            let valid_args = vec![
                valid_in.display().to_string(),
                "-o".into(),
                valid_out.display().to_string(),
                "--json".into(),
            ];
            let valid_res = compile_with_env(&valid_args, None, None, cx);
            assert_eq!(valid_res.ended, Ended::Done);
            assert!(valid_res.stderr.is_empty());
            let valid_json: Value = serde_json::from_str(valid_res.stdout.trim()).unwrap();
            assert_eq!(valid_json["ok"], json!(true));
            assert_eq!(valid_json["output"], json!(valid_out.display().to_string()));
            assert_eq!(valid_json["warnings"], json!([]));
            assert_eq!(valid_json["errors"], json!([]));

            let warn_in = desk.folder.join("warn.hss");
            let warn_out = desk.folder.join("warn.ass");
            fs::write(&warn_in, WARNING_KARAOKE).unwrap();
            let warn_args = vec![
                warn_in.display().to_string(),
                "-o".into(),
                warn_out.display().to_string(),
                "--json".into(),
            ];
            let warn_res = compile_with_env(&warn_args, None, None, cx);
            assert_eq!(warn_res.ended, Ended::WithWarnings);
            assert!(warn_res.stderr.is_empty());
            let warn_json: Value = serde_json::from_str(warn_res.stdout.trim()).unwrap();
            assert_eq!(warn_json["ok"], json!(true));
            assert_eq!(warn_json["output"], json!(warn_out.display().to_string()));
            assert_eq!(warn_json["errors"], json!([]));
            let warnings = warn_json["warnings"].as_array().unwrap();
            assert_eq!(warnings.len(), 1);
            assert_eq!(warnings[0]["severity"], json!("warning"));
            assert_eq!(warnings[0]["code"], json!("syllable_past_block_end"));
            assert_eq!(warnings[0]["line"], json!(9));
            assert_eq!(warnings[0]["excerpt"], json!("~ 999 late"));
            assert_eq!(warnings[0]["hint"], Value::Null);

            let overwrite_args = vec![
                valid_in.display().to_string(),
                "-o".into(),
                valid_in.display().to_string(),
                "--format".into(),
                "ass".into(),
                "--json".into(),
            ];
            let overwrite_res = compile_with_env(&overwrite_args, None, None, cx);
            assert_eq!(overwrite_res.ended, Ended::Failed);
            assert!(overwrite_res.stderr.is_empty());
            let overwrite_json: Value = serde_json::from_str(overwrite_res.stdout.trim()).unwrap();
            assert_eq!(overwrite_json["ok"], json!(false));
            assert_eq!(overwrite_json["output"], Value::Null);
            assert_eq!(
                overwrite_json["errors"][0]["code"],
                json!("output_overwrites_source")
            );

            let bad_json_res = compile_with_env(
                &[
                    valid_in.display().to_string(),
                    "-o".into(),
                    desk.folder.join("bad.srt").display().to_string(),
                    "--include-sources".into(),
                    "--json".into(),
                ],
                None,
                None,
                cx,
            );
            assert_eq!(bad_json_res.ended, Ended::Failed);
            assert!(bad_json_res.stderr.is_empty());
            let bad_json: Value = serde_json::from_str(bad_json_res.stdout.trim()).unwrap();
            assert_eq!(bad_json["ok"], json!(false));
            assert_eq!(bad_json["errors"][0]["code"], json!("bad_arguments"));
            assert_eq!(
                bad_json["errors"][0]["message"],
                json!("--include-sources works only for ASS.")
            );

            let not_json_res = compile_with_env(
                &[valid_in.display().to_string(), "-o".into(), "--json".into()],
                Some("C"),
                None,
                cx,
            );
            assert_eq!(not_json_res.ended, Ended::Failed);
            assert!(not_json_res.stdout.is_empty());
            assert!(not_json_res.stderr.contains("Can't infer format from --json"));

            let broken_in = desk.folder.join("OP2v1.hss");
            let broken_out = desk.folder.join("OP2v1.ass");
            fs::write(&broken_in, BROKEN_KARAOKE).unwrap();
            let base_args = vec![
                broken_in.display().to_string(),
                "-o".into(),
                broken_out.display().to_string(),
            ];

            let mut json_args = base_args.clone();
            json_args.push("--json".into());
            let json_res = compile_with_env(&json_args, None, None, cx);
            assert_eq!(json_res.ended, Ended::Failed);
            assert!(json_res.stderr.is_empty());
            let payload: Value = serde_json::from_str(json_res.stdout.trim()).unwrap();
            assert_eq!(payload["ok"], json!(false));
            assert_eq!(payload["output"], Value::Null);
            assert_eq!(payload["warnings"], json!([]));
            let errors = payload["errors"].as_array().unwrap();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0]["file"], json!(broken_in.display().to_string()));
            assert_eq!(errors[0]["line"], json!(10));
            assert_eq!(errors[0]["column"], json!(1));
            assert_eq!(errors[0]["severity"], json!("error"));
            assert_eq!(errors[0]["code"], json!("syntax_error"));
            assert_eq!(errors[0]["message"], json!("Syntax error in .hss source."));
            assert_eq!(errors[0]["excerpt"], json!("+ 53"));
            assert_eq!(
                errors[0]["hint"],
                json!("Highlight '+' must immediately follow a '~' syllable before a '/' word break.")
            );

            let localized_res = compile_with_env(&base_args, None, Some("ja_JP.UTF-8"), cx);
            assert_eq!(localized_res.ended, Ended::Failed);
            assert!(localized_res.stdout.is_empty());
            assert!(
                !localized_res.stderr.contains("Syntax error in .hss source."),
                "localized mode should use GUI locale base text: {}",
                localized_res.stderr
            );
            assert!(
                localized_res.stderr.contains(
                    "Highlight '+' must immediately follow a '~' syllable before a '/' word break. (near: \"+ 53\")"
                ),
                "{}",
                localized_res.stderr
            );

            let mut english_args = base_args.clone();
            english_args.push("--english".into());
            let english_res = compile_with_env(&english_args, None, Some("ja_JP.UTF-8"), cx);
            assert_eq!(english_res.ended, Ended::Failed);
            assert_eq!(
                english_res.stderr.trim(),
                format!(
                    "{}:10:1: Syntax error in .hss source. Highlight '+' must immediately follow a '~' syllable before a '/' word break. (near: \"+ 53\")",
                    broken_in.display()
                )
            );

            let lc_all_res = compile_with_env(&base_args, Some("C"), Some("ja_JP.UTF-8"), cx);
            assert_eq!(lc_all_res.ended, Ended::Failed);
            assert_eq!(lc_all_res.stderr, english_res.stderr);
        });
    }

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

    #[gpui::test]
    fn compile_cli_emits_semantic_warnings_duplicate_id_codes_and_bom_free_srv3(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let desk = Desk::new("compile-semantics-srv3", cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));

            let inc = desk.folder.join("inc.hss");
            fs::write(
                &inc,
                "HikariSub Source 1\n\n[chapter cccccccc] 0:01.000\nname: Opening\n",
            )
            .unwrap();
            let main = desk.folder.join("main.hss");
            fs::write(
                &main,
                "HikariSub Source 1\ninclude: inc.hss\n\n[style Default]\nfont: 48 Arial\nfakestylekey: 123\nx-ok: 1\n\n\
                 @aaaaaaaa 0:05.000 0:02.000\nstyle: Default\n> Reversed\n\n\
                 @bbbbbbbb 0:03.000 0:04.000\nstyle: DoesNotExist\n> Missing\n",
            )
            .unwrap();
            let out_ass = desk.folder.join("main.ass");
            let res = compile_with_env(
                &[
                    main.display().to_string(),
                    "-o".into(),
                    out_ass.display().to_string(),
                    "--json".into(),
                ],
                None,
                None,
                cx,
            );
            assert_eq!(res.ended, Ended::WithWarnings);
            let payload: Value = serde_json::from_str(res.stdout.trim()).unwrap();
            assert_eq!(payload["ok"], json!(true));
            let codes: Vec<&str> = payload["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|w| w["code"].as_str())
                .collect();
            for expected in [
                "unknown_field",
                "include_chapters_dropped",
                "reversed_timestamp",
                "undefined_style",
            ] {
                assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
            }

            let clean = desk.folder.join("clean.hss");
            fs::write(&clean, OP).unwrap();
            let out_srv3 = desk.folder.join("clean.srv3");
            let srv3_res = compile_with_env(
                &[
                    clean.display().to_string(),
                    "-o".into(),
                    out_srv3.display().to_string(),
                    "--format".into(),
                    "srv3".into(),
                ],
                None,
                None,
                cx,
            );
            assert_eq!(srv3_res.ended, Ended::Done);
            let srv3_bytes = fs::read(&out_srv3).unwrap();
            assert!(!srv3_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
            assert!(srv3_bytes.starts_with(b"<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
        });
    }
}
